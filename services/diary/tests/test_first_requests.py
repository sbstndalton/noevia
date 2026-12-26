"""The first requests of a brand-new account at the same moment: one of them makes it, and all of them are answered."""
import os
import threading
import uuid
from datetime import datetime

import pytest
from starlette.testclient import TestClient

import agent.app as appmod
from agent import managed_storage, tenant_writer
from agent.dedicated_storage import StorageUnavailable
from tests.test_words_first import diary, model, storage  # noqa: F401


@pytest.fixture(params=[True, False], ids=["writes shared with the Rust half", "written by Python"])
def writer(request):
    return request.param


@pytest.mark.parametrize("round_", range(5))
@pytest.mark.parametrize("index_file", ["not there yet", "just created by another request"])
def test_four_first_messages_at_once_are_all_saved_once(diary, monkeypatch, writer, index_file, round_):  # noqa: F811
    uid, built, out, gate = str(uuid.uuid4()), [], [], threading.Barrier(4)
    monkeypatch.setattr(tenant_writer, "_writers", frozenset({uid}) if writer else frozenset())
    activate, init, begin = managed_storage.ManagedCorpusBackend.activate, appmod.AppState.__init__, managed_storage.ManagedCorpusBackend.__init__
    if index_file == "just created by another request":  # what sqlite's connect leaves for a moment
        monkeypatch.setattr(managed_storage.ManagedCorpusBackend, "activate",
                            lambda self, *a, **k: (activate(self, *a, **k), (self.root / "managed-index.db").touch())[0])
    monkeypatch.setattr(appmod.AppState, "__init__", lambda self, *a, **k: (built.append(1), init(self, *a, **k))[1])
    seen = set()

    def together(self, *a, **k):
        begin(self, *a, **k)
        if threading.current_thread() in crowd and threading.get_ident() not in seen:  # all four have found that the account isn't there yet
            seen.add(threading.get_ident())
            try:
                gate.wait(5)
            except threading.BrokenBarrierError:
                pass
    monkeypatch.setattr(managed_storage.ManagedCorpusBackend, "__init__", together)
    texts = [f"first {i}." for i in range(4)]

    def send(text):
        try:
            r = TestClient(appmod.app).post("/api/entries/words", headers={"X-Cowork-User-ID": uid}, json={
                "id": str(uuid.uuid4()), "text": text, "entryTime": datetime.now().astimezone().isoformat()})
            out.append(r.status_code)
        except Exception as exc:  # noqa: BLE001 - what the service would answer with 500
            out.append(type(exc).__name__)
    crowd = [threading.Thread(target=send, args=(t,)) for t in texts]
    [t.start() for t in crowd]
    [t.join(40) for t in crowd]
    assert out == [200] * 4 and len(built) == 1
    log = TestClient(appmod.app).get("/api/day", headers={"X-Cowork-User-ID": uid}).text
    assert [log.count(t) for t in texts] == [1] * 4
    assert sum(uid in key for key in appmod._tenant_states) == 1


def test_a_look_between_the_marker_and_the_commit_waits_for_the_activation(tmp_path, monkeypatch):
    uid, root = str(uuid.uuid4()), tmp_path / "account"
    one, inside, go = managed_storage.ManagedCorpusBackend(root, uid), threading.Event(), threading.Event()

    class Slowly:
        def __getattr__(self, name):
            return getattr(os, name)

        def fsync(self, fd):
            inside.set()
            go.wait(5)
            os.fsync(fd)
    monkeypatch.setattr(managed_storage, "os", Slowly())

    def activate():
        with one.migration_lock(writer=False):
            one.activate({}, {})
    first = threading.Thread(target=activate)
    first.start()
    assert inside.wait(5)
    threading.Timer(0.3, go.set).start()
    assert managed_storage.ManagedCorpusBackend(root, uid).active()
    first.join()
    # An activation that really was cut off is still refused.
    with one.db() as db:
        one.set_meta(db, "active", 0)
    with pytest.raises(StorageUnavailable, match="incomplete"):
        managed_storage.ManagedCorpusBackend(root, uid)
    (root / "managed-diary.active").write_text("somebody else")
    with pytest.raises(StorageUnavailable, match="wrong identity"):
        managed_storage.ManagedCorpusBackend(root, uid)
