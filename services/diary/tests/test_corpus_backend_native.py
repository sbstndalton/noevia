"""DIARY_CORPUS_BACKEND_IMPL: the local corpus backend and the dedicated-volume check in the Rust leaf.

The selector defaults to python (unchanged behaviour). With rust, every LocalCorpusBackend file operation
and tenant_volume() is one leaf call whose reply maps back to the Python exceptions; a failed or malformed
call is LeafUnavailable, never a fallback. The real-binary differential runs only when
DIARY_CORPUS_BACKEND_BIN names a built noevia-rs `diary-corpus-backend` (synthetic temporary folders only).
"""
import json
import os
from pathlib import Path

import pytest

from agent import corpus_backend_native as native
from agent import dedicated_storage
from agent.corpus_store import StoreClosed
from agent.dedicated_storage import StorageUnavailable
from agent.leaf_native import LeafUnavailable
from agent.local_storage import LocalCorpusBackend

TENANT = "0f8e2d1c-3b4a-4c5d-9e6f-a1b2c3d4e5f6"


class FakeLeaf:
    def __init__(self, replies):
        self.replies, self.requests, self.limits = list(replies), [], []

    def __call__(self, binary, payload, timeout=10, max_in=None, max_out=None):
        assert binary == native.DEFAULT_BIN
        self.requests.append(payload)
        self.limits.append((payload.get("op"), timeout, max_in, max_out))
        reply = self.replies.pop(0)
        return reply(payload) if callable(reply) else reply


def test_python_by_default_never_calls_the_leaf(tmp_path, monkeypatch):
    monkeypatch.delenv(native.SELECTOR, raising=False)
    monkeypatch.setattr(native, "call", lambda *a, **k: pytest.fail("leaf called with the selector unset"))
    backend = LocalCorpusBackend(str(tmp_path / "c"))
    assert backend.put("a.md", b"x")[0]
    assert backend.get("a.md")[0] == b"x"
    assert [e["name"] for e in backend.list_dir("")] == ["a.md"]
    monkeypatch.setenv("DIARY_LOCAL_VOLUMES", "{}")
    assert dedicated_storage.tenant_volume(TENANT) is None


def test_requests_and_replies(tmp_path, monkeypatch):
    monkeypatch.setenv(native.SELECTOR, "rust")
    root = str(tmp_path / "resolved")
    leaf = FakeLeaf([
        {"value": {"root": root}},
        {"value": {"b64": None, "version": None}},
        {"value": {"ok": True, "version": '"sha256:ab"', "status": 201}},
        {"value": {"b64": "eA==", "version": '"sha256:ab"'}},
        {"value": {"b64": "eA==", "version": '"sha256:ab"'}},
        {"value": True},
        {"value": [{"name": "a.md", "path": "d/a.md", "etag": '"stat:1-1"', "lastmod": 1.5, "is_dir": False}]},
        {"value": None},
    ])
    monkeypatch.setattr(native, "call", leaf)
    monkeypatch.setenv("HOME", "/qa-home")
    backend = LocalCorpusBackend("~/ignored", volume_identity=None, reader_uid=7)
    assert backend.root == Path(root)
    assert backend.get("d/a.md") == (None, None)
    assert backend.put("d/a.md", b"x", if_match=None) == (True, '"sha256:ab"', 201)
    assert backend.get_text("d/a.md") == ("x", '"sha256:ab"')
    assert backend.get_bounded("d/a.md", 5) == (b"x", '"sha256:ab"')
    assert backend.exists("d/a.md") is True
    assert backend.list_dir("d")[0]["path"] == "d/a.md"
    assert backend.create_directory("e") is None
    common = {"root": root, "volume_identity": None, "reader_uid": 7}
    assert leaf.requests == [
        {"op": "open", "root": "/qa-home/ignored", "volume_identity": None, "reader_uid": 7},
        {"op": "get", "path": "d/a.md", **common},
        {"op": "put", "path": "d/a.md", "b64": "eA==", "if_match": None, "if_none_match": "*", **common},
        {"op": "get", "path": "d/a.md", **common},
        {"op": "get_bounded", "path": "d/a.md", "limit": 5, **common},
        {"op": "exists", "path": "d/a.md", **common},
        {"op": "list_dir", "path": "d", **common},
        {"op": "create_directory", "path": "e", **common},
    ]
    cap = native.CAPACITY
    assert leaf.limits == [(op, 60 if op in ("put", "create_directory") else 10, cap, cap)
                           for op in ("open", "get", "put", "get", "get_bounded", "exists", "list_dir", "create_directory")]
    backend.close()
    with pytest.raises(StoreClosed):
        backend.put("d/b.md", b"y")
    assert len(leaf.requests) == 8  # a closed store refuses before any leaf call


@pytest.mark.parametrize("error, raised, message", [
    ({"type": "OSError", "errno": 2, "filename": "/r/x", "filename2": None}, FileNotFoundError, None),
    ({"type": "OSError", "errno": 21, "filename": "/r/d", "filename2": None}, IsADirectoryError, None),
    ({"type": "OSError", "errno": 17, "filename": "/r/d", "filename2": None}, FileExistsError, None),
    ({"type": "OSError", "errno": 20, "filename": None, "filename2": None}, NotADirectoryError, None),
    ({"type": "NotADirectoryError", "message": "d/f.md"}, NotADirectoryError, "d/f.md"),
    ({"type": "ValueError", "message": "corpus path escapes configured root: '../x'"}, ValueError,
     "corpus path escapes configured root: '../x'"),
    ({"type": "StorageUnavailable", "message": "Dedicated Diary storage is unavailable; restore its configured volume."},
     StorageUnavailable, "Dedicated Diary storage is unavailable; restore its configured volume."),
    ({"type": "RuntimeError", "message": "Symlink loop from '/r/l'"}, RuntimeError, "Symlink loop from '/r/l'"),
    ({"type": "StoreClosed", "message": "storage is closed"}, StoreClosed, "storage is closed"),
    ({"type": "UnicodeEncodeError"}, LeafUnavailable, None),
    ({"type": "Surprise", "message": "x"}, LeafUnavailable, None),
    ({"type": "OSError", "errno": True, "filename": None, "filename2": None}, LeafUnavailable, None),
    ({"type": "OSError", "errno": 2 ** 40, "filename": None, "filename2": None}, LeafUnavailable, None),
    ({"type": "OSError", "errno": 2, "filename": 5, "filename2": None}, LeafUnavailable, None),
    ("not an object", LeafUnavailable, None),
    # A type that is not a string (unhashable ones included) must not escape as TypeError: the journal
    # treats anything but an OSError as permanent and quarantines the pending write.
    ({"type": [], "message": "x"}, LeafUnavailable, None),
    ({"type": {}, "message": "x"}, LeafUnavailable, None),
    ({"type": None, "message": "x"}, LeafUnavailable, None),
    ({"type": 7, "message": "x"}, LeafUnavailable, None),
    ({"message": "x"}, LeafUnavailable, None),
])
def test_errors_map_to_python_exceptions(monkeypatch, error, raised, message):
    monkeypatch.setenv(native.SELECTOR, "rust")
    monkeypatch.setattr(native, "call", FakeLeaf([{"value": {"root": "/r"}}, {"error": error}]))
    backend = LocalCorpusBackend("/r")
    with pytest.raises(raised) as caught:
        backend.get("x")
    if message is not None:
        assert str(caught.value) == message
    if raised is not LeafUnavailable and isinstance(error, dict) and error.get("errno"):
        assert caught.value.errno == error["errno"] and caught.value.filename == error["filename"]


@pytest.mark.parametrize("reply", [
    {}, {"value": 1, "error": {}}, {"value": {"ok": "yes", "version": None, "status": 201}},
    {"value": {"ok": True, "version": None}}, [1],
    # ok needs a version and a success status; a refusal is exactly (False, None, 412).
    {"value": {"ok": True, "version": None, "status": 412}}, {"value": {"ok": True, "version": None, "status": 201}},
    {"value": {"ok": True, "version": '"v"', "status": 412}}, {"value": {"ok": True, "version": '"v"', "status": 200}},
    {"value": {"ok": True, "version": '"v"', "status": 500}}, {"value": {"ok": True, "version": "", "status": 201}},
    {"value": {"ok": True, "version": '"v"', "status": True}}, {"value": {"ok": True, "version": '"v"', "status": 201.0}},
    {"value": {"ok": True, "version": 7, "status": 201}}, {"value": {"ok": 1, "version": '"v"', "status": 201}},
    {"value": {"ok": False, "version": '"v"', "status": 412}}, {"value": {"ok": False, "version": None, "status": 204}},
    {"value": {"ok": False, "version": None, "status": 409}}, {"value": {"ok": None, "version": None, "status": 412}},
    {"value": {"ok": True, "version": '"v"', "status": 201, "extra": 1}}, {"value": None}, {"value": "ok"},
])
def test_malformed_put_replies_are_unavailable(monkeypatch, reply):
    monkeypatch.setenv(native.SELECTOR, "rust")
    monkeypatch.setattr(native, "call", FakeLeaf([{"value": {"root": "/r"}}, reply]))
    with pytest.raises(LeafUnavailable):
        LocalCorpusBackend("/r").put("x.md", b"x")


@pytest.mark.parametrize("value, result", [
    ({"ok": True, "version": '"v"', "status": 201}, (True, '"v"', 201)),
    ({"ok": True, "version": '"v"', "status": 204}, (True, '"v"', 204)),
    ({"ok": False, "version": None, "status": 412}, (False, None, 412)),
])
def test_well_formed_put_replies_pass(monkeypatch, value, result):
    monkeypatch.setenv(native.SELECTOR, "rust")
    monkeypatch.setattr(native, "call", FakeLeaf([{"value": {"root": "/r"}}, {"value": value}]))
    assert LocalCorpusBackend("/r").put("x.md", b"x") == result


def test_a_malformed_reply_is_retryable_for_the_journal():
    """LeafUnavailable is an OSError, the class the journal retries instead of quarantining."""
    from agent.corpus_store import is_transient_failure
    assert issubclass(LeafUnavailable, OSError) and is_transient_failure(LeafUnavailable("Diary leaf reply is malformed"))


@pytest.mark.parametrize("reply", [{"value": None}, {"value": {"volumes": None}}, {"value": {"volume": "x"}}, {},
                                   {"value": {"volume": {}}}, {"value": {"volume": {"prefix": ""}}},
                                   {"value": {"volume": {"root": "relative", "prefix": ""}}},
                                   {"value": {"volume": {"root": "/v", "prefix": 1}}},
                                   {"value": {"volume": {"root": "/v", "prefix": "", "reader_uid": True}}},
                                   {"value": {"volume": {"root": "/v", "prefix": "", "reader_uid": -1}}}])
def test_malformed_volume_reply_fails_closed(monkeypatch, reply):
    """'No dedicated volume' would send the tenant to other storage: a bad reply must never mean that."""
    monkeypatch.setenv(native.SELECTOR, "rust")
    monkeypatch.setattr(native, "call", FakeLeaf([reply]))
    with pytest.raises(LeafUnavailable):
        dedicated_storage.tenant_volume(TENANT)


@pytest.mark.parametrize("op, reply", [
    ("get", {"value": {"b64": "eA==", "version": 7}}),
    ("get", {"value": {"b64": None, "version": '"v"'}}),
    ("get", {"value": {"b64": "eA==", "version": ""}}),
    ("get", {"value": {"b64": "eA==", "version": None}}),
    ("get", {"value": {"b64": "eA=="}}),
    ("get", {"value": None}),
    ("get", {"value": {"b64": "not base64!", "version": '"v"'}}),
    ("list_dir", {"value": [1]}),
    ("list_dir", {"value": [{"name": "a", "path": "a", "etag": None, "lastmod": None}]}),
    ("list_dir", {"value": [{"name": "a", "path": "a", "etag": None, "lastmod": True, "is_dir": False}]}),
    ("list_dir", {"value": [{"name": "a", "path": "a", "etag": 1, "lastmod": None, "is_dir": False}]}),
    ("create_directory", {"value": "made"}),
    ("exists", {"value": "yes"}),
])
def test_malformed_replies_are_unavailable(monkeypatch, op, reply):
    monkeypatch.setenv(native.SELECTOR, "rust")
    monkeypatch.setattr(native, "call", FakeLeaf([{"value": {"root": "/r"}}, reply]))
    with pytest.raises(LeafUnavailable):
        getattr(LocalCorpusBackend("/r"), op)("x")


def test_relative_open_root_is_unavailable(monkeypatch):
    monkeypatch.setenv(native.SELECTOR, "rust")
    monkeypatch.setattr(native, "call", FakeLeaf([{"value": {"root": "relative"}}]))
    with pytest.raises(LeafUnavailable):
        LocalCorpusBackend("/r")


def test_volume_request(monkeypatch):
    monkeypatch.setenv(native.SELECTOR, "rust")
    monkeypatch.setenv("DIARY_LOCAL_VOLUMES", '{"x": 1}')
    leaf = FakeLeaf([{"value": {"volume": {"root": "/v", "prefix": ""}}}, {"value": {"volume": None}}])
    monkeypatch.setattr(native, "call", leaf)
    assert dedicated_storage.tenant_volume(TENANT) == {"root": "/v", "prefix": ""}
    monkeypatch.delenv("DIARY_LOCAL_VOLUMES")
    assert dedicated_storage.tenant_volume(TENANT) is None
    assert leaf.requests == [{"op": "tenant_volume", "volumes": '{"x": 1}', "user_id": TENANT},
                             {"op": "tenant_volume", "volumes": None, "user_id": TENANT}]


def test_missing_binary_never_falls_back(tmp_path, monkeypatch):
    monkeypatch.setenv(native.SELECTOR, "rust")
    monkeypatch.setattr(native, "DEFAULT_BIN", "/missing/diary-corpus-backend")
    with pytest.raises(LeafUnavailable):
        LocalCorpusBackend(str(tmp_path / "c"))
    with pytest.raises(LeafUnavailable):
        dedicated_storage.tenant_volume(TENANT)


# --- real binary ---------------------------------------------------------------------------------------

def _scenario(root: Path, outside: Path):
    """The same operations on a fresh tree; results with the tree's path replaced."""
    (outside / "secret.md").write_text("no")
    (root / "in").mkdir(parents=True)
    (root / "escape").symlink_to(outside)
    (root / "B.md").write_text("b")
    out = []

    def run(label, fn):
        try:
            value = fn()
        except Exception as exc:  # noqa: BLE001 - the exception is the result
            value = {"raised": type(exc).__name__, "errno": getattr(exc, "errno", None),
                     "filename": getattr(exc, "filename", None), "message": str(exc) if not isinstance(exc, OSError) or exc.errno is None else None}
        out.append([label, json.loads(json.dumps(value, default=lambda b: b.hex()).replace(str(root), "$ROOT"))])

    backend = LocalCorpusBackend(str(root))
    run("put-create", lambda: backend.put("diary/2026-11.md", b"# November\n"))
    run("put-again", lambda: backend.put("diary/2026-11.md", b"x"))
    run("get", lambda: backend.get("diary/2026-11.md"))
    run("get-text", lambda: backend.get_text("diary/2026-11.md"))
    run("bounded-over", lambda: backend.get_bounded("diary/2026-11.md", 3))
    run("escape", lambda: backend.put("../x.md", b"x"))
    run("escape-link", lambda: backend.get("escape/secret.md"))
    run("is-dir", lambda: backend.get("in"))
    run("mkdir", lambda: backend.create_directory("made"))
    run("mkdir-again", lambda: backend.create_directory("made"))
    run("mkdir-no-parent", lambda: backend.create_directory("no/parent"))
    run("exists", lambda: [backend.exists(p) for p in ("B.md", "in", "missing", "escape")])
    run("list-file", lambda: backend.list_dir("B.md"))
    run("list-missing", lambda: backend.list_dir("missing"))
    names = lambda: [(e["name"], e["path"], e["is_dir"], e["etag"] is None) for e in backend.list_dir("")]  # noqa: E731
    run("list", names)
    backend.close()
    run("closed", lambda: backend.put("z.md", b"z"))
    return out


def test_real_binary_matches_python(tmp_path, monkeypatch):
    binary = os.environ.get("DIARY_CORPUS_BACKEND_BIN")
    if not binary:
        # CI sets DIARY_CORPUS_BACKEND_REQUIRED=1 whenever the pinned noevia-rs has the leaf: no skip then.
        assert os.environ.get("DIARY_CORPUS_BACKEND_REQUIRED") != "1", "DIARY_CORPUS_BACKEND_BIN is required and not set"
        pytest.skip("DIARY_CORPUS_BACKEND_BIN is not set")
    assert os.access(binary, os.X_OK), "required executable missing"
    monkeypatch.setattr(native, "DEFAULT_BIN", binary)
    monkeypatch.delenv(native.SELECTOR, raising=False)
    (tmp_path / "py-out").mkdir()
    expected = _scenario(tmp_path / "py", tmp_path / "py-out")
    monkeypatch.setenv(native.SELECTOR, "rust")
    (tmp_path / "rs-out").mkdir()
    got = _scenario(tmp_path / "rs", tmp_path / "rs-out")
    assert got == expected

    volume = tmp_path / "vol"
    volume.mkdir()
    (volume / ".noevia-diary-volume").write_text(TENANT + "\n")
    for config in ["", "[]", json.dumps({TENANT: {"root": str(volume), "prefix": "d"}}),
                   json.dumps({TENANT: {"root": "relative", "prefix": ""}}),
                   json.dumps({TENANT.upper(): {"root": str(volume), "prefix": ""}})]:
        monkeypatch.setenv("DIARY_LOCAL_VOLUMES", config)
        results = []
        for impl in ("python", "rust"):
            monkeypatch.setenv(native.SELECTOR, impl)
            try:
                results.append(dedicated_storage.tenant_volume(TENANT))
            except StorageUnavailable as exc:
                results.append(str(exc))
        assert results[0] == results[1], config
