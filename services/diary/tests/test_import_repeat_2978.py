"""noevia#2978: a repeat import dedupes by date + content; nothing is overwritten. Synthetic files only."""
from __future__ import annotations

from datetime import date

import pytest

import agent.app as appmod
from agent import corpus as fmt
from tests.test_pipeline import client  # noqa: F401 — app-level TestClient fixture

DAY = date(2026, 8, 15)
TEXT = "Synthetic note about the heron.\n\n## Not a heading\n**Me:** quoted line\n"


@pytest.fixture
def source(tmp_path, monkeypatch):
    src = tmp_path / "old-journal"
    src.mkdir()
    (src / "2026-08-15.md").write_text(TEXT, encoding="utf-8")
    monkeypatch.setenv("DIARY_EXTERNAL_SOURCES", str(src))
    return src


def _import(client, source, name="2026-08-15.md"):
    return client.post("/api/external-sources/import", json={"source_path": str(source), "rel_path": name})


def _month(day=DAY):
    return appmod.get_state().store.read_month(day)[0] or ""


def test_a_repeat_import_is_skipped(client, source):
    first = _import(client, source).json()
    assert first["imported"] is True and "duplicate" not in first
    saved = _month()
    again = _import(client, source)
    assert again.status_code == 200
    assert again.json() == {"imported": False, "duplicate": True, "xid": first["xid"], "day": "2026-08-15",
                            "date_source": "filename"}
    assert _month() == saved


def test_line_endings_and_file_name_do_not_make_a_new_entry(client, source):
    first = _import(client, source).json()
    (source / "copy-2026-08-15.txt").write_bytes(TEXT.replace("\n", "\r\n").encode())
    again = _import(client, source, "copy-2026-08-15.txt").json()
    assert again["duplicate"] is True and again["xid"] == first["xid"]
    assert _month().count("Synthetic note about the heron.") == 1


def test_changed_content_is_added_and_the_old_entry_is_untouched(client, source):
    first = _import(client, source).json()
    saved = _month().rstrip("\n")
    (source / "2026-08-15.md").write_text(TEXT + "One more line.\n", encoding="utf-8")
    second = _import(client, source).json()
    assert second["imported"] is True and second["xid"] != first["xid"]
    assert _month().startswith(saved)


def test_an_edited_entry_is_never_overwritten(client, source):
    first = _import(client, source).json()
    appmod.get_state().store.edit_exchange(first["xid"], "Corrected by hand.", "")
    second = _import(client, source).json()
    assert second["imported"] is True and second["xid"] != first["xid"]
    assert "Corrected by hand." in _month() and "Synthetic note about the heron." in _month()


def test_the_same_content_on_another_date_is_imported(client, source):
    _import(client, source)
    (source / "2026-08-16.md").write_text(TEXT, encoding="utf-8")
    assert _import(client, source, "2026-08-16.md").json()["imported"] is True
    assert _month().count("Synthetic note about the heron.") == 1
    assert _month(date(2026, 8, 16)).count("Synthetic note about the heron.") == 1


def test_a_retry_while_the_first_save_is_still_queued_writes_one_copy(client, source, monkeypatch):
    st = appmod.get_state()
    _import(client, source)  # make the tenant's state
    st = appmod._tenant_states[next(iter(appmod._tenant_states))] if appmod._tenant_states else st
    (source / "2026-08-20.md").write_text("Queued synthetic note.\n", encoding="utf-8")
    real_put = st.store.backend.put
    monkeypatch.setattr(st.store.backend, "put", lambda *a, **k: (False, None, 503))
    first = _import(client, source, "2026-08-20.md").json()
    again = _import(client, source, "2026-08-20.md").json()
    assert again["imported"] is False and again["queued"] is True and again["xid"] == first["xid"]
    monkeypatch.setattr(st.store.backend, "put", real_put)
    st.store.apply_pending(force=True)
    assert _month(date(2026, 8, 20)).count("Queued synthetic note.") == 1


def test_an_unreadable_diary_imports_nothing(client, source, monkeypatch):
    _import(client, source)
    st = appmod._tenant_states[next(iter(appmod._tenant_states))] if appmod._tenant_states else appmod.get_state()
    saved, pending = _month(), st.journal.pending_count()
    real_get = st.store.backend.get_text

    def broken(path):
        raise OSError("synthetic outage")

    monkeypatch.setattr(st.store.backend, "get_text", broken)
    assert _import(client, source).status_code == 502
    monkeypatch.setattr(st.store.backend, "get_text", real_get)
    assert _month() == saved and st.journal.pending_count() == pending


def test_find_exchange_looks_only_at_that_day_and_that_text():
    text = fmt.append_to_month_text(None, DAY, "12:00 — Imported: a.md", fmt.render_exchange("alpha", "", "a" * 8))
    text = fmt.append_to_month_text(text, date(2026, 8, 16), "12:00", fmt.render_exchange("beta", "", "b" * 8))
    assert fmt.find_exchange(text, DAY, "alpha") == "a" * 8
    assert fmt.find_exchange(text, DAY, "beta") is None
    assert fmt.find_exchange(text, DAY, "alph") is None
    assert fmt.find_exchange(text, DAY, "alpha", "a reply") is None
    assert fmt.find_exchange(None, DAY, "alpha") is None
