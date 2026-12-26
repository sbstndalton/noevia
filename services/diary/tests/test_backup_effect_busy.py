"""An account's storage that is just being written says nothing about a backup: it is waited for, and called busy when it stays
so. A backup that is unsettled, and every other error, still closes the account to writes. Synthetic accounts only."""
import asyncio
import json
import sqlite3
import threading
import time

import pytest

from agent import backup_effect, rust_forward, tenant_writer
from agent.managed_storage import ManagedCorpusBackend
from tests.test_rust_forward_d5 import SpyApp, asgi

UID = '12345678-1234-4234-8234-123456789abc'
INTENT = "INSERT INTO meta VALUES ('backup_effect_pending','synthetic')"
PUT = "INSERT INTO files VALUES (?,?,'v',1)"


class Storage:
    def __init__(self, root):
        self.root = root / 'users' / UID
        self.backend = ManagedCorpusBackend(self.root, UID)
        self.path = self.backend.db_path

    def written_for(self, seconds, then=None):
        """Another connection writes (as a slow commit does: nobody may read) for that long."""
        db = sqlite3.connect(self.path, isolation_level=None, check_same_thread=False)
        db.execute('BEGIN EXCLUSIVE')
        if then:
            db.execute(then)

        def done():
            db.execute('COMMIT')
            db.close()
        timer = threading.Timer(seconds, done)
        timer.start()
        return timer

    def files(self):
        with sqlite3.connect(self.path) as db:
            return [r[0] for r in db.execute('SELECT path FROM files ORDER BY path')]


@pytest.fixture
def storage(tmp_path):
    tenant_writer.configure_data_root(tmp_path)
    try:
        yield Storage(tmp_path)
    finally:
        tenant_writer.configure_data_root(None)


@pytest.fixture
def patience():
    token = tenant_writer.PATIENCE_S.set(0.3)
    yield
    tenant_writer.PATIENCE_S.reset(token)


def test_a_commit_that_takes_longer_than_a_second_is_waited_for(storage):
    writing = storage.written_for(1.6)
    assert storage.backend.put('a.md', b'synthetic')[0]
    writing.join()
    assert storage.files() == ['a.md']


def test_what_the_commit_leaves_behind_is_what_counts(storage):
    """The other writer was a backup leaving its intent: after the wait the account is closed, not open and not busy."""
    writing = storage.written_for(0.4, then=INTENT)
    with pytest.raises(sqlite3.DatabaseError, match='not authorized') as refused:
        storage.backend.put('a.md', b'synthetic')
    writing.join()
    assert not isinstance(refused.value, tenant_writer.StorageLocked) and storage.files() == []
    assert backup_effect.pending(storage.root) is True


def test_a_storage_that_stays_busy_is_called_busy_and_nothing_is_written(storage, patience):
    # A connection that knows its tables already, so the first thing to meet the lock is the question itself.
    db = tenant_writer.connect(storage.path, timeout=0.1)
    assert db.execute('SELECT * FROM files').fetchall() == []
    with storage.backend.db():  # open, and nothing written in it yet: it knows no more than anybody
        writing = storage.written_for(0.6)
        with pytest.raises(tenant_writer.StorageLocked):
            tenant_writer.effect_blocked(UID)
    writing.join()
    writing = storage.written_for(1.2)
    began = time.monotonic()
    for ask in (lambda: db.execute(PUT, ('a.md', b'x')), lambda: db.executemany(PUT, [('a.md', b'x')]),
                lambda: backup_effect.require_clear(storage.root)):
        with pytest.raises(tenant_writer.StorageLocked) as busy:
            ask()
        assert isinstance(busy.value, tenant_writer.WriterBusy) and UID not in str(busy.value)
    assert time.monotonic() - began < 1.2, 'no longer than the patience of who asks'
    writing.join()
    assert storage.files() == []
    db.execute(PUT, ('a.md', b'x'))
    db.commit()
    assert storage.files() == ['a.md']
    with sqlite3.connect(storage.path) as other:
        other.execute(INTENT)
    with pytest.raises(sqlite3.DatabaseError, match='not authorized') as closed:
        db.execute(PUT, ('b.md', b'x'))
    assert not isinstance(closed.value, tenant_writer.StorageLocked), 'busy once is not busy for ever'
    db.close()


@pytest.mark.parametrize('code', [sqlite3.SQLITE_IOERR, sqlite3.SQLITE_CANTOPEN, sqlite3.SQLITE_CORRUPT, sqlite3.SQLITE_NOTADB,
                                  sqlite3.SQLITE_FULL, sqlite3.SQLITE_PERM, sqlite3.SQLITE_AUTH, sqlite3.SQLITE_READONLY, None])
def test_every_other_error_closes_the_account(storage, monkeypatch, code):
    def fails(db):
        exc = sqlite3.OperationalError('database is locked')  # the words do not count, the code does
        if code is not None:
            exc.sqlite_errorcode = code
        raise exc
    monkeypatch.setattr(backup_effect, '_read', fails)
    assert backup_effect.pending(storage.root) is True
    with pytest.raises(tenant_writer.WriterBusy) as closed:
        tenant_writer.acquire(UID, deadline_s=.01)
    assert closed.value.reason == 'backup settlement uncertain'
    db = tenant_writer.connect(storage.path)
    with pytest.raises(sqlite3.DatabaseError, match='not authorized'):
        db.execute(PUT, ('a.md', b'x'))
    db.close()
    assert storage.files() == []


@pytest.mark.parametrize('megabytes', [1, 3, 8])
def test_a_large_transaction_does_not_shut_out_its_own_question(storage, patience, megabytes):
    with storage.backend.db() as db:
        db.execute(PUT, ('a.md', b'x' * megabytes * 1_000_000))
        db.execute(PUT, ('b.md', b'x'))
        db.execute(PUT, ('c.md', b'x'))
        assert tenant_writer.effect_blocked(UID) is False  # and for whoever asks inside it: the index, the lock
    assert storage.files() == ['a.md', 'b.md', 'c.md']


def test_an_intent_inside_the_own_transaction_closes_it_too(storage):
    with pytest.raises(sqlite3.DatabaseError, match='not authorized'), storage.backend.db() as db:
        db.execute(PUT, ('a.md', b'x' * 3_000_000))
        db.execute(INTENT)
        db.execute(PUT, ('b.md', b'x'))
    assert storage.files() == []


def test_a_script_ends_the_transaction_and_what_was_asked_in_it(storage):
    db = tenant_writer.connect(storage.path)
    db.execute(PUT, ('a.md', b'x'))
    with pytest.raises(sqlite3.DatabaseError, match='not authorized'):
        db.executescript(INTENT + "; INSERT INTO files VALUES ('b.md',x'00','v',1)")
    db.close()
    assert storage.files() == ['a.md']


def test_an_intent_closes_the_index_and_a_transaction_that_only_read(storage):
    index = tenant_writer.connect(storage.root / 'managed-index.db')
    index.execute('CREATE TABLE t(a)')
    reading = tenant_writer.connect(storage.path)
    with sqlite3.connect(storage.path) as db:
        db.execute(INTENT)
    with pytest.raises(sqlite3.DatabaseError, match='not authorized'):
        index.execute('INSERT INTO t VALUES (1)')
    reading.execute('BEGIN')
    reading.execute('SELECT * FROM files').fetchall()
    with pytest.raises(sqlite3.DatabaseError, match='not authorized'):
        reading.execute(PUT, ('a.md', b'x'))
    index.close()
    reading.close()


@pytest.mark.parametrize('writers', [frozenset(), frozenset({UID})])
def test_the_lock_waits_for_the_storage_and_no_other_account_waits_with_it(storage, monkeypatch, writers):
    monkeypatch.setattr(tenant_writer, '_writers', writers)
    writing = storage.written_for(0.5)
    with pytest.raises(tenant_writer.WriterBusy) as busy:
        tenant_writer.acquire(UID, deadline_s=.1)
    assert busy.value.reason is None
    waiting = threading.Thread(target=lambda: tenant_writer.acquire(UID, deadline_s=5).release())
    waiting.start()
    with tenant_writer._cond:  # what every account's lock goes through
        began = time.monotonic()
        assert tenant_writer._try(UID, object()) == 'busy'
        assert time.monotonic() - began < 0.2
    waiting.join()
    writing.join()

    async def both():
        """The event loop goes on while a write waits on it."""
        writing = storage.written_for(0.4)
        turns = 0
        lock = asyncio.ensure_future(tenant_writer.acquire_async(UID, time.monotonic() + 5))
        while not lock.done():
            await asyncio.sleep(0.01)
            turns += 1
        (await lock).release()
        writing.join()
        return turns
    assert asyncio.run(both()) > 10


@pytest.mark.parametrize('path,body', [('/api/file', rust_forward.BUSY), ('/api/entries/words', rust_forward.TALK_BUSY)])
def test_a_request_hears_busy_and_never_uncertain(storage, monkeypatch, path, body):
    monkeypatch.setattr(tenant_writer, 'DEADLINE_S', 0.3 if path == '/api/file' else 5)
    monkeypatch.setattr(tenant_writer, 'TALK_PATIENCE_S', 0.2)
    spy = SpyApp()
    middleware = rust_forward.ForwardMiddleware(spy, routes={}, writers=frozenset())
    ask = lambda: asyncio.run(asgi(middleware, [(b'x-cowork-user-id', UID.encode())], [b'{}'], method='POST', path=path))
    writing = storage.written_for(0.8)
    reply = ask()
    assert reply[0] == 503 and body in reply and spy.calls == [], reply
    writing.join()
    ask()
    assert len(spy.calls) == 1, 'the same request goes through once the storage is free'
    with sqlite3.connect(storage.path) as db:
        db.execute(INTENT)
    reply = ask()
    assert reply[0] == 503 and any(isinstance(p, bytes) and json.loads(p) == {'detail': backup_effect.MESSAGE} for p in reply if p)
    assert len(spy.calls) == 1
