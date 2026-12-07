"""noevia#2979: when Diary search fails there is no answer and nothing is saved. Synthetic data only."""
from __future__ import annotations

import json
from datetime import date

import pytest

import agent.app as appmod
from agent.retrieval import SEARCH_UNAVAILABLE_TEXT, Retriever, SearchUnavailable
from agent.retrieval_trace import RetrievalTrace
from tests.test_pipeline import client  # noqa: F401 — app-level TestClient fixture
from tests.test_retrieval_context import StubLLM
from tests.test_retrieval_trace import (WORDS_A, _assembler, _break_embed_dim, _break_embed_failed,
                                        _break_index_unavailable, _break_no_slot, _break_sql, _retriever)

DAY = date(2026, 9, 1)


def _new_model_not_indexed(tmp_path):
    _retriever(tmp_path, "s6", WORDS_A).close()
    llm = StubLLM()
    llm.embed_model = "another-synthetic-embedder"
    r = Retriever(tmp_path / "s6.db", llm)  # entries indexed, none for this model
    return r


def _never_indexed_with_entries_waiting(tmp_path):
    r = Retriever(tmp_path / "s7.db", StubLLM())
    r._conn.execute("INSERT INTO dirty_documents (document) VALUES ('2026-08.md')")
    r._conn.commit()
    return r


@pytest.mark.parametrize("make, status", [
    (_break_index_unavailable, "index_unavailable"),
    (_new_model_not_indexed, "index_unavailable"),
    (_never_indexed_with_entries_waiting, "index_unavailable"),
    (_break_embed_failed, "embed_failed"),
    (_break_embed_dim, "embed_dim_mismatch"),
    (_break_sql, "search_error"),
])
@pytest.mark.parametrize("traced", [False, True])
def test_a_failed_search_builds_no_context(tmp_path, make, status, traced):
    asm = _assembler(make(tmp_path))
    trace = RetrievalTrace() if traced else None
    with pytest.raises(SearchUnavailable):
        asm.build(DAY, "tell me about the entries", trace=trace)
    if traced:
        assert trace.data["status"] == status


def test_a_diary_with_nothing_to_search_is_not_a_failure(tmp_path):
    trace = RetrievalTrace()
    _assembler(_break_no_slot(tmp_path)).build(DAY, "tell me about the entries", trace=trace)
    assert trace.data["status"] == "index_unavailable"


def _snapshot(st):
    return dict(st.dav.files), st.journal.pending_count()


@pytest.fixture
def broken(client, monkeypatch):
    first = client.post("/v1/chat/completions", json={"messages": [{"role": "user", "content": "Seed entry."}]})
    assert first.status_code == 200
    st = appmod._tenant_states[next(iter(appmod._tenant_states))] if appmod._tenant_states else appmod.get_state()
    called = []

    def down(*a, **k):
        raise RuntimeError("synthetic embedding outage")

    monkeypatch.setattr(st.retrieval, "search", down)
    monkeypatch.setattr(st.llm_main, "chat", lambda *a, **k: called.append(1) or "answer\n\n[LOG: ok]")
    appmod.SESSIONS.clear()
    return client, st, called


def _nothing_happened(st, before, called):
    assert _snapshot(st) == before and not called
    assert all(not entry["turns"] for entry in appmod.SESSIONS.values())


def test_v1_refuses_without_answering_or_saving(broken):
    client, st, called = broken
    before = _snapshot(st)
    r = client.post("/v1/chat/completions", json={"messages": [{"role": "user", "content": "What did I say?"}]})
    assert r.status_code == 503
    assert r.json()["error"] == {"message": SEARCH_UNAVAILABLE_TEXT, "type": "api_error", "code": "context_unavailable"}
    _nothing_happened(st, before, called)


def test_the_stream_says_so_and_saves_nothing(broken):
    client, st, called = broken
    before = _snapshot(st)
    r = client.post("/v1/chat/completions", json={"stream": True, "diary_events": True,
                                                  "messages": [{"role": "user", "content": "What did I say?"}]})
    events = [json.loads(line[6:]) for line in r.text.splitlines() if line.startswith("data: ")]
    assert {"type": "error", "code": "contextUnavailable", "saved": False, "text": SEARCH_UNAVAILABLE_TEXT} in events
    assert not any(e["type"] in ("diary", "done", "answer", "delta") for e in events)
    _nothing_happened(st, before, called)
