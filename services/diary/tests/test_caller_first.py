"""Who asks is checked before anything of the account is touched: its storage, its writer lock, its folder. Synthetic
accounts, keys and signatures only."""
import asyncio
import json
import secrets
import sqlite3
import time

import pytest

import agent.app as appmod
from agent import rust_forward, tenant_assertion, tenant_writer
from agent.config import Config
from agent.managed_storage import ManagedCorpusBackend
from tests.test_rust_forward_d5 import SpyApp

UID, NOBODY = '12345678-1234-4234-8234-123456789abc', '99999999-1234-4234-8234-123456789abc'
ROUTES = sorted((m, r.path) for r in appmod.app.routes for m in (getattr(r, 'methods', None) or ())
                if m not in ('GET', 'HEAD', 'OPTIONS'))
BODY = json.dumps({'source_path': 'x', 'rel_path': 'y', 'path': 'a.md', 'content': 'synthetic', 'version': None, 'message': 'synthetic',
                   'xid': 'abcdef12', 'me': 'x', 'claude': '', 'id': '0b5f6c1e-3a2d-4c8e-9f10-1a2b3c4d5e6f', 'text': 'synthetic', 'note': 'synthetic',
                   'entryTime': '2030-01-06T12:00:00+00:00', 'requestId': '0b5f6c1e-3a2d-4c8e-9f10-1a2b3c4d5e6f', 'month': '2030-01', 'user': 'x', 'assistant': 'x', 'new_me': 'x', 'new_claude': '',
                   'messages': [{'role': 'user', 'content': 'synthetic'}]}).encode()


@pytest.fixture
def rig(tmp_path, monkeypatch):
    state = tmp_path / 'state'
    state.mkdir()
    cfg = Config({'corpus': {'root': '', 'monthly_prefix': '', 'index_file': 'INDEX.md'}, 'retrieval': {'db_path': str(state / 'index.db')},
                  'llm': {'base_url': 'http://stub', 'chat_model': 'm', 'embed_model': 'e', 'aux': {'base_url': 'http://stub', 'model': 'a'}},
                  'ui': {'auth_token': 'synthetic-token'}})
    monkeypatch.setattr(appmod, '_base_cfg', cfg)
    monkeypatch.setattr(appmod, '_state', appmod.AppState(cfg))
    monkeypatch.setattr(appmod, '_tenant_states', type(appmod._tenant_states)())
    monkeypatch.setattr(appmod, '_deleted_tenants', {})
    ManagedCorpusBackend(state / 'users' / UID, UID)
    tenant_writer.configure_data_root(state)
    yield Rig(state, monkeypatch)
    tenant_writer.configure_data_root(None)
    for one in (appmod._state, *appmod._tenant_states.values()):
        appmod._close_state(one)


class Rig:
    def __init__(self, state, monkeypatch):
        self.state, self.monkeypatch, self.opened, self.good = state, monkeypatch, [], set()
        monkeypatch.setattr(tenant_assertion, 'verify', self.verify)

    def verify(self, key, headers, *a, **k):
        return None if headers.get(tenant_assertion.HEADER) in self.good else 'signature mismatch'

    def app(self, target, writers=frozenset(), ready=False):
        self.monkeypatch.setattr(tenant_writer, '_writers', writers)
        server = rust_forward.RustServer(lambda p, t, f: {}, port=1, restart_delays=())
        server.ready, server.forward_secret = ready, 'synthetic'
        return appmod.TenantAssertionMiddleware(rust_forward.ForwardMiddleware(
            target, server=server, routes={}, writers=writers,
            is_service=lambda scope: appmod.check_auth(appmod.Request(scope))))

    def watch(self):
        """Every database that is opened from now on."""
        real = sqlite3.connect
        self.monkeypatch.setattr(sqlite3, 'connect', lambda database, *a, **k: (self.opened.append(str(database)), real(database, *a, **k))[1])

    def headers(self, user=UID, token='synthetic-token', signed=None):
        out = {'content-type': 'application/json', 'content-length': str(len(BODY)), 'authorization': f'Bearer {token}'}
        if user:
            out['x-cowork-user-id'] = user
        if signed is not None:
            out[tenant_assertion.HEADER.lower()] = f'v2.{int(time.time())}.{secrets.token_hex(16)}.' + 'A' * 43
            if signed:
                self.good.add(out[tenant_assertion.HEADER.lower()])
        return [(k.encode(), v.encode()) for k, v in out.items()]

    def locked(self):
        db = sqlite3.connect(self.state / 'users' / UID / 'managed-diary.db', isolation_level=None, check_same_thread=False)
        db.execute('BEGIN EXCLUSIVE')
        return db


def ask(app, headers, method, path):
    sent, body = [], [BODY]

    async def receive():
        return {'type': 'http.request', 'body': body.pop() if body else b'', 'more_body': False}

    async def send(message):
        sent.append(message)
    scope = {'type': 'http', 'asgi': {'version': '3.0'}, 'http_version': '1.1', 'method': method, 'scheme': 'http', 'path': path,
             'raw_path': path.encode(), 'query_string': b'', 'root_path': '', 'headers': headers, 'client': ('127.0.0.1', 1),
             'server': ('127.0.0.1', 8010), 'state': {}}
    began = time.monotonic()
    asyncio.run(asyncio.wait_for(app(scope, receive, send), 20))
    return sent[0]['status'], b''.join(m.get('body', b'') for m in sent[1:]), time.monotonic() - began


@pytest.mark.parametrize('ready', [False, True], ids=['alone', 'beside the Rust process'])
@pytest.mark.parametrize('writers', [frozenset(), frozenset({UID, NOBODY})], ids=['', 'writer account'])
@pytest.mark.parametrize('who', ['signed wrongly', 'not signed', 'no account named', 'wrong token', 'wrong token, no key'])
def test_an_unknown_caller_is_refused_at_once_on_every_route(rig, monkeypatch, who, writers, ready):
    if 'no key' in who:
        monkeypatch.delenv('DIARY_TENANT_KEY', raising=False)
    else:
        monkeypatch.setenv('DIARY_TENANT_KEY', 'synthetic-key')
    monkeypatch.setenv('DIARY_LEGACY_USER_ID', UID)  # whom a request without an account would be
    app = rig.app(appmod.app, writers, ready)
    lock = rig.locked()
    rig.watch()
    before = sorted(str(p) for p in rig.state.rglob('*'))
    assert ('PUT', '/api/file') in ROUTES and ('POST', '/api/entries/words') in ROUTES and len(ROUTES) > 12
    for method, path in ROUTES:
        for user in (UID, NOBODY):
            token = 'wrong' if 'wrong token' in who else 'synthetic-token'
            signed = {'signed wrongly': False, 'wrong token': True}.get(who)
            status, body, took = ask(app, rig.headers(None if who == 'no account named' else user, token, signed), method, path)
            # Our own service without an account: some routes look at the form of the request first.
            assert status in ((400, 401) if who == 'no account named' else (401,)), (who, method, path, status, body)
            assert took < 0.5, (who, method, path, took)
    assert [p for p in rig.opened if '/users/' in p] == []
    assert sorted(str(p) for p in rig.state.rglob('*')) == before
    assert tenant_assertion._pending_count() == 0
    lock.close()


@pytest.mark.parametrize('ready', [False, True], ids=['alone', 'beside the Rust process'])
def test_a_known_caller_waits_for_the_storage_as_before(rig, monkeypatch, ready):
    import threading
    monkeypatch.setenv('DIARY_TENANT_KEY', 'synthetic-key')
    monkeypatch.setattr(tenant_writer, 'TALK_PATIENCE_S', 0.3)
    spy = SpyApp()
    app = rig.app(spy, ready=ready)
    lock = rig.locked()
    status, body, took = ask(app, rig.headers(signed=True), 'POST', '/api/entries/words')
    assert (status, body) == (503, rust_forward.TALK_BUSY) and took >= 0.3 and spy.calls == []
    threading.Timer(0.6, lambda: lock.execute('COMMIT')).start()
    status, _, took = ask(app, rig.headers(signed=True), 'PUT', '/api/file')
    assert status == 200 and took >= 0.5 and len(spy.calls) == 1
    lock.close()


def test_a_request_that_may_write_is_never_handed_on_unchecked(rig, monkeypatch):
    monkeypatch.setenv('DIARY_TENANT_KEY', 'synthetic-key')
    forward = rig.app(SpyApp(), frozenset({UID}), ready=True).app
    forward.routes = {'/api/months': 'GET', '/api/file': 'POST'}

    def scope(method, path):
        return {'type': 'http', 'method': method, 'path': path, 'state': {},
                'headers': [h for h in rig.headers(signed=True) if h[0] != b'content-length']}
    for method, path in [*ROUTES, ('PATCH', '/anything')]:
        assert not forward.delegates(scope(method, path)), (method, path)
    read = scope('GET', '/api/months')
    assert forward.delegates(read), 'a read is still checked by the Rust process alone'
    tenant_assertion.release(read['state']['rust_claim'])
