"""He deletes a message or a day of the talk (/api/entries/delete): gone from the file, from the search, from the journal and
from between the pages of the databases, and nothing brings it back. Each test twice: the Diary in the app's own storage,
and on a WebDAV server. Made-up words, accounts and days only."""
import os
import random
import re
import sqlite3
import threading
import uuid
from collections import Counter
from datetime import date, datetime, timedelta, timezone
from pathlib import Path

import httpx
import pytest

import agent.app as appmod
from agent import corpus as fmt
from agent import days, deletion, tenant_writer, vector_slots
from tests.test_webdav_dialects import SPACE_HOME
from tests.test_words_first import ANSWER, NOTE, diary, indexed, model, until  # noqa: F401
from tests.test_words_first_own_storage import own_page, put, server  # noqa: F401

ANNA, BEN = "33333333-3333-4333-8333-333333333333", "44444444-4444-4444-8444-444444444444"
SECRET, OTHER = "the blue umbrella at the harbour", "a green kettle on the stove"
DAY = datetime.now().astimezone().date()
BEFORE = DAY - timedelta(days=1)


@pytest.fixture(params=["own storage", "webdav"])
def storage(request, server, monkeypatch):  # noqa: F811
    monkeypatch.setattr(appmod, "INDEX_LATER_S", (0.0, 0.1, 0.1, 0.1))
    if request.param == "webdav":
        return {"backend": "webdav", "index_enabled": False, "webdav": {
            "base_url": "https://qa-cloud.invalid" + SPACE_HOME, "username": "qa-user", "password": "qa-token", "remote_root": ""}}
    return {"backend": "local", "index_enabled": False}


@pytest.fixture
def talk(diary, storage, monkeypatch):  # noqa: F811
    if storage["backend"] == "local":  # an account of the app: its Diary lies in the app's own database
        monkeypatch.delenv("DIARY_LEGACY_USER_ID")
        diary.client.headers["X-Cowork-User-ID"] = ANNA
        assert diary.client.get("/api/storage-status").json()["mode"] == "managed"
    return diary


def say(talk, text, day=DAY, note=True, **extra):
    xid, r = talk.words(text, entryDay=day.isoformat(), **extra)
    assert r.status_code == 200, r.text
    if note:
        r = talk.summary(xid, entryDay=day.isoformat())
        assert r.status_code == 200, r.text
    return xid


def gone(talk, *ids, day=DAY, **extra):
    return talk.client.post("/api/entries/delete", json={"ids": list(ids), "entryDay": day.isoformat(), **extra})


def settled(talk):
    until(lambda: not getattr(talk.st, "words_waiting", False) and talk.st.journal.dirty_documents() == [], 15)


def on_disk(talk):
    """Every byte the service keeps of this account: whole files as they lie there, with what SQLite has let go of between
    its pages, and with a `-wal` or `-journal` beside a database."""
    dbs = {Path(talk.st.journal.db_path), Path(getattr(talk.st.store.backend, "db_path", talk.st.journal.db_path))}
    files = {f for db in dbs for f in db.parent.rglob("*") if f.is_file()}
    assert dbs <= files
    return b"\0".join(f.read_bytes() for f in sorted(files))


def nowhere(talk, words, day=DAY):
    assert words not in talk.file(day) and words not in talk.month(), "in the file"
    assert words not in str(indexed(talk)), "in the search"
    assert words.encode() not in on_disk(talk), "in a database"


def test_a_message_is_gone_everywhere_and_its_neighbours_stay_as_they_were(talk):
    first, xid, last = say(talk, OTHER), say(talk, SECRET), say(talk, "third")
    yesterday = say(talk, "yesterday's words", BEFORE)
    settled(talk)
    assert SECRET in str(indexed(talk)) and SECRET.encode() in on_disk(talk)
    kept = {x: fmt.exchange_text(talk.file(), x) for x in (first, last)}
    before = talk.file(BEFORE)
    r = gone(talk, xid)
    assert (r.status_code, r.json()["gone"]) == (200, True), r.text
    nowhere(talk, SECRET)
    assert xid not in talk.file() and {x: fmt.exchange_text(talk.file(), x) for x in kept} == kept
    assert talk.file().count("### ") == 2 and talk.file(BEFORE) == before and yesterday in before
    settled(talk)
    assert OTHER in str(indexed(talk)), "the others are found as before"


def test_the_last_message_of_a_day_leaves_an_empty_day(talk):
    xid = say(talk, SECRET)
    assert gone(talk, xid).status_code == 200
    assert talk.file() == "" and talk.month() == ""
    nowhere(talk, SECRET)
    again = say(talk, "a new start")
    assert talk.file().startswith(fmt.canonical_day_header(DAY)) and again in talk.file()


def test_it_can_be_asked_twice_and_the_id_is_never_written_again(talk, model):  # noqa: F811
    xid = say(talk, SECRET)
    assert [gone(talk, xid).status_code for _ in range(2)] == [200, 200]
    for _ in range(2):  # a second device sends it once more
        r = talk.words(SECRET, xid)[1]
        assert (r.status_code, r.json()["code"]) == (410, "entryGone"), r.text
    assert talk.client.post("/api/entries/words", json=talk.body("x", "", xid, ask=True)).status_code == 410
    r = talk.summary(xid)
    assert (r.status_code, r.json()["code"]) == (410, "entryGone")
    asked = len(model.asked)
    events = talk.answer(SECRET, xid)
    assert [e.get("code") for e in events if e["type"] == "error"] == ["entryGone"] and len(model.asked) == asked
    nowhere(talk, SECRET)


def test_two_at_the_same_moment(talk):
    xid, stays = say(talk, SECRET), say(talk, OTHER)
    got = []
    both = [threading.Thread(target=lambda: got.append(gone(talk, xid).status_code)) for _ in range(2)]
    [t.start() for t in both], [t.join() for t in both]
    assert got == [200, 200] and stays in talk.file() and talk.file().count("**Me:**") == 1


def test_a_note_that_is_being_made_comes_too_late(talk, model):  # noqa: F811
    xid = say(talk, SECRET, note=False)
    writes, go, got = threading.Event(), threading.Event(), []
    model.note = lambda body: (writes.set(), go.wait(10), NOTE)[2]
    late = threading.Thread(target=lambda: got.append(talk.summary(xid)))
    late.start()
    assert writes.wait(10)
    assert gone(talk, xid).status_code == 200
    go.set()
    late.join()
    assert got[0].status_code == 410 and talk.file() == ""
    nowhere(talk, SECRET)
    nowhere(talk, NOTE)


def test_a_note_goes_with_the_answer_it_was_made_of_and_the_words_above_it_stay(talk, model):  # noqa: F811
    one, lead = say(talk, SECRET, note=False), say(talk, OTHER)
    assert NOTE in talk.file()
    assert gone(talk, one, notes=[{"id": lead, "text": NOTE}]).status_code == 200
    nowhere(talk, SECRET)
    nowhere(talk, NOTE)
    assert fmt.split_exchange(fmt.exchange_text(talk.file(), lead)) == (OTHER, "")
    lead = say(talk, "a second pair")  # the app never heard that its note was written: the journal knows it
    assert gone(talk, say(talk, "of the pair", note=False), notes=[{"id": lead, "text": ""}]).status_code == 200
    nowhere(talk, NOTE)
    # A new answer gets a new note there; one that he had changed himself is his, and stays.
    model.note = "The companion asked about the kettle on the stove."
    assert talk.summary(lead).status_code == 200 and "asked about the kettle" in talk.file()
    his = {"xid": lead, "me": "a second pair", "assistant": "It asked about the kettle. I liked that.", "month": DAY.strftime("%Y-%m")}
    assert talk.client.post("/api/entries/edit", json=his).status_code == 200
    three = say(talk, "three", note=False)
    assert gone(talk, three, notes=[{"id": lead, "text": NOTE}]).status_code == 200 and "asked about the kettle" in talk.file()


@pytest.mark.parametrize("note", [NOTE, "NO NOTE"])
def test_a_note_of_a_deleted_answer_that_is_being_made_comes_too_late(talk, model, note):  # noqa: F811
    one, lead = say(talk, SECRET, note=False), say(talk, OTHER, note=False)
    writes, go, got = threading.Event(), threading.Event(), []
    model.note = lambda body: (writes.set(), go.wait(10), note)[2]
    late = threading.Thread(target=lambda: got.append(talk.summary(lead)))
    late.start()
    assert writes.wait(10)
    assert gone(talk, one, notes=[{"id": lead, "text": ""}]).status_code == 200
    go.set()
    late.join()
    assert (got[0].status_code, got[0].json()["code"]) == (409, "answerGone")
    nowhere(talk, NOTE)


def test_a_day_goes_whole_his_own_page_too_and_no_other_day(talk):
    ids = [say(talk, SECRET), say(talk, "second")]
    neighbours = {d: say(talk, f"words of {d}", d) for d in (BEFORE, DAY - timedelta(days=2))}
    put(talk, own_page(DAY), f"# {DAY}\n\nwritten by hand: {OTHER}\n")
    put(talk, own_page(BEFORE), "his page of the day before\n")
    talk.st.journal.mark_dirty(own_page(DAY))
    appmod._index_later(talk.st)
    settled(talk)
    before = {d: talk.file(d) for d in neighbours}
    r = gone(talk, *ids, wholeDay=True)
    assert r.status_code == 200, r.text
    for words in (SECRET, "second", OTHER):
        nowhere(talk, words) if words != "second" else None
    assert talk.file() == "" and talk.st.store.backend.get_text(own_page(DAY))[0] == ""
    assert {d: talk.file(d) for d in neighbours} == before
    assert talk.st.store.backend.get_text(own_page(BEFORE))[0] == "his page of the day before\n"
    assert all(talk.words("again", x)[1].status_code == 410 for x in ids)


@pytest.mark.parametrize("whole", [False, True], ids=["a message", "a day"])
def test_in_a_diary_with_a_file_for_each_month_the_other_days_in_it_stay(talk, whole):
    talk.client.get("/api/entries/words")
    say(talk, "the first", BEFORE)
    talk.st.store.entry_layout = "monthly"
    other = DAY.replace(day=2 if DAY.day != 2 else 3)
    xid, stays = say(talk, SECRET), say(talk, OTHER, other)
    text = talk.file()
    assert SECRET in text and OTHER in text and talk.path() == talk.st.store.month_path(DAY)
    left = fmt.exchange_text(text, stays)
    assert gone(talk, xid, wholeDay=whole).status_code == 200
    nowhere(talk, SECRET)
    assert fmt.exchange_text(talk.file(), stays) == left and fmt.canonical_day_header(other) in talk.file()
    assert fmt.canonical_day_header(DAY) not in talk.file()


def test_an_entry_the_app_has_no_record_of_goes_with_its_day_and_does_not_come_back(talk):
    xid = say(talk, SECRET)
    assert gone(talk, wholeDay=True).status_code == 200
    nowhere(talk, SECRET)
    assert talk.words(SECRET, xid)[1].status_code == 410


@pytest.mark.parametrize("whole", [False, True], ids=["a message", "a day"])
@pytest.mark.parametrize("when", ["the first reading", "the second reading", "the write"])
def test_while_the_storage_stumbles_nothing_is_called_deleted_and_the_same_again_finishes_it(talk, monkeypatch, when, whole):
    xid, stays = say(talk, SECRET), say(talk, "words of yesterday", BEFORE)
    storage_, real_get, real_put, wrote = talk.st.store.backend, talk.st.store.backend.get_text, talk.st.store.backend.put, []

    def away(*a, **k):
        raise httpx.ConnectError("away", request=httpx.Request("GET", "https://qa-cloud.invalid/"))
    with monkeypatch.context() as m:
        if when == "the write":
            m.setattr(storage_, "put", away)
        else:
            m.setattr(storage_, "put", lambda *a, **k: (wrote.append(1), real_put(*a, **k))[1])
            m.setattr(storage_, "get_text", lambda path: away() if when == "the first reading" or wrote else real_get(path))
        r = gone(talk, xid, wholeDay=whole)
    assert (r.status_code, r.json()["code"], r.json()["changed"]) == (503, "storageAway", when != "the first reading"), r.text
    assert talk.st.journal.exchange_state(xid) == "written"
    if when != "the second reading":
        assert SECRET in talk.file()
    assert gone(talk, xid, wholeDay=whole).status_code == 200
    nowhere(talk, SECRET)
    assert stays in talk.file(BEFORE)


@pytest.mark.parametrize("how", ["cut", "missing", "empty"])
def test_a_reading_that_breaks_off_is_not_gone(talk, monkeypatch, how):
    """After the write the storage shows less of the file than what was left in it."""
    stays, xid = say(talk, OTHER), say(talk, SECRET)
    backend, real_get, real_put, wrote = talk.st.store.backend, talk.st.store.backend.get_text, talk.st.store.backend.put, []

    def short(path):
        text, tag = real_get(path)
        if not wrote or not text:
            return text, tag
        return {"cut": text[:len(text) // 2], "missing": None, "empty": ""}[how], tag
    with monkeypatch.context() as m:
        m.setattr(backend, "put", lambda *a, **k: (wrote.append(1), real_put(*a, **k))[1])
        m.setattr(backend, "get_text", short)
        r = gone(talk, xid)
    assert (r.status_code, r.json()["changed"]) == (503, True), r.text
    assert stays in talk.file() and gone(talk, xid).status_code == 200


def test_a_storage_that_shows_nothing_is_the_wrong_one_and_not_an_empty_diary(talk, monkeypatch):
    xid = say(talk, SECRET)
    with monkeypatch.context() as m:
        m.setattr(talk.st.store.backend, "get_text", lambda path: (None, None))
        m.setattr(talk.st.store.backend, "list_dir", lambda path: [])
        r = gone(talk, xid)
    assert (r.status_code, r.json()["changed"]) == (503, False) and SECRET in talk.file()


def test_words_that_wait_for_the_storage_never_get_there(talk, monkeypatch):
    say(talk, OTHER)
    real = talk.st.store.backend.put

    def away(*a, **k):
        raise httpx.ConnectError("away", request=httpx.Request("PUT", "https://qa-cloud.invalid/"))
    with monkeypatch.context() as m:
        m.setattr(talk.st.store.backend, "put", away)
        xid, r = talk.words(SECRET)
        assert (r.status_code, r.json()["queued"]) == (202, True)
        # Only his words are not in the file yet: nothing has to be written for this.
        assert gone(talk, xid).status_code == 200
    assert real == talk.st.store.backend.put
    talk.st.store.apply_pending(force=True)
    nowhere(talk, SECRET)
    assert talk.words(SECRET, xid)[1].status_code == 410 and talk.st.journal.pending_count() == 0


def test_a_change_that_waits_does_not_bring_it_back(talk, monkeypatch):
    xid, stays = say(talk, "first version"), say(talk, OTHER)

    def away(*a, **k):
        raise httpx.ConnectError("away", request=httpx.Request("PUT", "https://qa-cloud.invalid/"))
    with monkeypatch.context() as m:
        m.setattr(talk.st.store.backend, "put", away)
        assert talk.client.post("/api/entries/edit", json={"xid": xid, "me": SECRET, "assistant": "", "month": DAY.strftime("%Y-%m")}).status_code == 503
    assert gone(talk, xid).status_code == 200
    talk.st.store.apply_pending(force=True)
    nowhere(talk, SECRET)
    nowhere(talk, "first version")
    assert stays in talk.file()


def test_what_somebody_writes_meanwhile_stays(talk, monkeypatch):
    xid = say(talk, SECRET)
    backend, real, once = talk.st.store.backend, talk.st.store.backend.put, []

    def later(path, data, **k):
        if not once:
            once.append(1)
            text, tag = backend.get_text(path)
            assert real(path, (text + "\n### 23:59\n\nadded by hand\n").encode(), if_match=tag)[0]
        return real(path, data, **k)
    with monkeypatch.context() as m:
        m.setattr(backend, "put", later)
        assert gone(talk, xid).status_code == 200
    assert "added by hand" in talk.file() and SECRET not in talk.file()


def test_an_entry_he_took_apart_by_hand_is_not_guessed_at(talk):
    xid = say(talk, SECRET)
    put(talk, talk.path(), talk.file().replace("**Me:** ", ""))
    was = talk.file()
    r = gone(talk, xid)
    assert (r.status_code, r.json()["code"], r.json()["changed"]) == (409, "byHand", False) and talk.file() == was
    assert gone(talk, xid, wholeDay=True).status_code == 200 and talk.file() == ""


def test_the_search_forgets_it_also_when_its_file_cannot_be_taken_apart(talk, monkeypatch):
    say(talk, OTHER)
    xid = say(talk, SECRET)
    settled(talk)

    def broken(*a, **k):
        raise RuntimeError("no parser")
    with monkeypatch.context() as m:
        m.setattr(talk.st.retrieval, "prepare_reindex", broken)
        m.setattr(appmod, "_index_later", lambda st: None)
        assert gone(talk, xid).status_code == 200
        nowhere(talk, SECRET)
    appmod._index_later(talk.st)
    settled(talk)
    assert OTHER in str(indexed(talk))


def test_the_same_id_of_another_account_stays(diary, monkeypatch):  # noqa: F811
    monkeypatch.delenv("DIARY_LEGACY_USER_ID")
    xid = str(uuid.uuid4())
    for who in (ANNA, BEN):
        diary.client.headers["X-Cowork-User-ID"] = who
        assert diary.words(SECRET, xid)[1].status_code == 200
    diary.client.headers["X-Cowork-User-ID"] = ANNA
    assert gone(diary, xid, wholeDay=True).status_code == 200 and SECRET not in diary.month()
    diary.client.headers["X-Cowork-User-ID"] = BEN
    assert SECRET in diary.month() and diary.words(SECRET, xid)[1].status_code == 200


def test_the_log_says_nothing_of_it(talk, caplog, capfd):
    caplog.set_level("DEBUG")
    xid = say(talk, SECRET)
    assert gone(talk, xid).status_code == 200
    assert SECRET not in caplog.text + "".join(capfd.readouterr())


def test_what_the_model_is_asked_next_has_nothing_of_it(talk, model):  # noqa: F811
    xid = say(talk, SECRET)
    settled(talk)
    assert gone(talk, xid).status_code == 200
    model.asked.clear()
    new = say(talk, "what about the umbrella at the harbour?", note=False)
    talk.answer("what about the umbrella at the harbour?", new, talk=[{"id": xid, "day": DAY.isoformat(), "user": SECRET, "assistant": ANSWER}])
    assert model.asked and SECRET not in str(model.asked) and ANSWER not in str(model.asked)


def test_what_is_no_request_is_refused_and_nothing_is_touched(talk):
    xid = say(talk, SECRET)
    for body in ({"ids": []}, {"ids": "x"}, {"ids": [xid.upper()]}, {"ids": [xid], "entryDay": "x"}, {"ids": [xid], "notes": [1]}, {}):
        r = talk.client.post("/api/entries/delete", json={"entryDay": DAY.isoformat(), **body})
        assert r.status_code == 400, body
    assert SECRET in talk.file()


def test_a_storage_that_refuses_the_login_is_said_as_that(talk, server, storage, monkeypatch):  # noqa: F811
    if storage["backend"] != "webdav":
        pytest.skip("only a connected storage has a login")
    xid = say(talk, SECRET)
    with monkeypatch.context() as m:
        m.setattr(type(server), "__call__", lambda self, request: httpx.Response(401, request=request))
        r = gone(talk, xid)
    assert (r.status_code, r.json()["code"], r.json()["changed"]) == (424, "storageLogin", False), r.text
    assert any(SECRET.encode() in body for body, _ in server.files.values())


def everywhere(talk, words):
    """The files of the Diary that hold these words."""
    found, storage_ = [], talk.st.store.backend

    def walk(folder):
        for item in storage_.list_dir(folder):
            if item.get("is_dir"):
                walk(item["path"])
            elif words in (storage_.get_text(item["path"])[0] or ""):
                found.append(item["path"])
    walk("Entries")
    return found


@pytest.mark.parametrize("whole", [False, True], ids=["a message", "a day"])
@pytest.mark.parametrize("what", ["its file", "the folder of its month"])
def test_one_file_or_folder_that_cannot_be_read_is_enough_not_to_say_gone(talk, monkeypatch, what, whole):
    """Everything else of the storage answers: what stands there is simply not among what was read. Just written, so the
    search, which would know better, has nothing of it yet."""
    monkeypatch.setattr(appmod, "_index_later", lambda st: None)
    xid = say(talk, SECRET)
    say(talk, "last month", DAY.replace(day=1) - timedelta(days=3))
    backend, path = talk.st.store.backend, talk.path()
    folder, name = path.rsplit("/", 1)[0], "get_text" if what == "its file" else "list_dir"
    # In the second case the file has a name that only the listing tells.
    if name == "list_dir":
        put(talk, f"{folder}/{DAY.strftime('%B')} {DAY.day:02d}, {DAY.year}.md" if DAY.day < 10 else own_page(DAY), talk.file())
        put(talk, path, "")
        monkeypatch.setattr(talk.st.store, "editor_path", lambda day: f"Entries/none-{day}.md")
    real, bad = getattr(backend, name), {path} if name == "get_text" else {folder, "Entries"}

    def one_is_away(p, *a, **k):
        if p.strip("/") in bad:
            raise httpx.ReadTimeout("away", request=httpx.Request("GET", "https://qa-cloud.invalid/"))
        return real(p, *a, **k)
    with monkeypatch.context() as m:
        m.setattr(backend, name, one_is_away)
        r = gone(talk, xid, wholeDay=whole)
    assert (r.status_code, r.json()["code"], r.json()["changed"]) == (503, "storageAway", False), r.text
    assert everywhere(talk, SECRET) and talk.st.journal.exchange_state(xid) == "written"
    assert gone(talk, xid, wholeDay=whole).status_code == 200 and everywhere(talk, SECRET) == []


NEIGHBOUR = DAY.replace(day=DAY.day - 1 if DAY.day > 2 else DAY.day + 1)


@pytest.mark.parametrize("where", ["another day of the month", "another month", "both, a copy"])
def test_a_message_he_moved_goes_where_it_stands_now(talk, where):
    xid, stays = say(talk, SECRET), say(talk, OTHER)
    text = talk.file()
    block = f"\n### 09:00\n\n{fmt.exchange_text(text, xid)}\n\n<!-- xid:{xid} -->\n"
    if "both" not in where:
        put(talk, talk.path(), deletion.without_entry(text, xid))
    day = NEIGHBOUR if where != "another month" else (DAY.replace(day=1) - timedelta(days=3))
    neighbour = say(talk, "the neighbour", day)
    left = talk.file(day)
    put(talk, talk.path(day), left + block)
    assert gone(talk, xid).status_code == 200
    assert everywhere(talk, SECRET) == [] and talk.file(day) == left and stays in talk.file() and neighbour in left


@pytest.mark.parametrize("whole", [False, True], ids=["a message", "a day"])
def test_a_day_file_under_another_name_that_the_diary_knows(talk, whole):
    day = DAY.replace(day=4)
    xid = say(talk, SECRET, day)
    zero = talk.path(day).replace(f" {day.day}, ", f" {day.day:02d}, ")
    put(talk, zero, talk.file(day))
    put(talk, talk.path(day), "")
    assert zero != talk.path(day) and SECRET in talk.st.store.get_day_text(day)
    assert gone(talk, xid, day=day, wholeDay=whole).status_code == 200
    assert everywhere(talk, SECRET) == [] and SECRET not in talk.month() and SECRET not in talk.st.store.get_day_text(day)


def test_his_own_page_with_a_heading_that_mentions_another_day_goes_whole(talk):
    xid = say(talk, "talk words")
    put(talk, own_page(DAY), f"# {DAY}\n\nfirst lines\n\n## Dentist on May 20, 2031\n\n{SECRET}\n")
    assert SECRET in talk.month()
    r = gone(talk, xid, wholeDay=True)
    assert r.status_code == 200 and "left" not in r.json() and everywhere(talk, SECRET) == [] and talk.month() == ""


def test_what_the_diary_shows_on_no_day_or_on_another_stays_and_that_is_said(talk):
    xid = say(talk, SECRET)
    head = fmt.canonical_day_header(DAY)
    put(talk, talk.path(), talk.file() + f"\n## Garden\n\n{OTHER}\n")
    put(talk, own_page(DAY), f"# {DAY}\n\nof today\n\n## {NEIGHBOUR.isoformat()}\n\nof the day beside it\n")
    r = gone(talk, xid, wholeDay=True)
    assert (r.status_code, r.json().get("left")) == (200, True)
    assert talk.file() == f"{head}\n\n## Garden\n\n{OTHER}\n", "not shown on the day before, and not now"
    assert not deletion._shows(talk.month(), DAY)
    assert talk.st.store.backend.get_text(own_page(DAY))[0] == f"## {NEIGHBOUR.isoformat()}\n\nof the day beside it\n"


def test_lines_of_the_day_in_a_file_of_another_day_go_too_because_the_page_shows_them_there(talk):
    say(talk, "today's words")
    put(talk, own_page(NEIGHBOUR), f"# {NEIGHBOUR}\n\nhis own\n\n## {DAY.isoformat()}\n\n{SECRET}\n")
    assert gone(talk, wholeDay=True).status_code == 200
    assert everywhere(talk, SECRET) == [] and "his own" in talk.st.store.backend.get_text(own_page(NEIGHBOUR))[0]


@pytest.mark.parametrize("what", ["the journal", "the search", "the databases", "the mark for the search", "the account"])
def test_any_error_at_any_step_is_not_deleted_yet_and_the_same_again_finishes_it(talk, monkeypatch, what):
    xid, stays = say(talk, SECRET), say(talk, OTHER)
    settled(talk)

    def fails(*a, **k):
        if what == "the account":
            raise tenant_writer.WriterBusy(ANNA)
        raise sqlite3.OperationalError("database or disk is full")
    with monkeypatch.context() as m:
        if what in ("the journal", "the account"):
            m.setattr(talk.st.journal, "forget", fails)
        elif what == "the search":
            m.setattr(talk.st.retrieval, "apply_reindex", fails)
        elif what == "the databases":
            m.setattr(tenant_writer, "rewrite", fails)
        else:
            m.setattr(talk.st.journal, "mark_dirty", fails)
        r = gone(talk, xid)
    said = r.json()
    assert (r.status_code, said.get("gone"), said["changed"]) == (503, None, what != "the mark for the search"), said
    assert said["code"] == ("busy" if what == "the account" else "storageAway")
    assert gone(talk, xid).status_code == 200 and stays in talk.file()
    nowhere(talk, SECRET)


@pytest.fixture
def pages_keep(monkeypatch):
    """Some builds of SQLite overwrite what is deleted by themselves, others leave it between the pages. Here it stays, so
    that only the rewriting can take it away."""
    real = sqlite3.connect

    def connect(*a, **k):
        conn = real(*a, **k)
        assert conn.execute("PRAGMA secure_delete = OFF").fetchone() == (0,)
        return conn
    monkeypatch.setattr(sqlite3, "connect", connect)


@pytest.mark.parametrize("whole", [False, True], ids=["a message", "a day"])
def test_no_word_and_no_vector_of_it_is_left_in_the_raw_bytes_of_any_file(pages_keep, talk, whole):
    """Longer than a page of the database, so it lay in several; looked for word by word, and its vectors piece by piece."""
    words = [f"zq{n:04d}x" for n in range(1200)]
    stays, xid = say(talk, OTHER), say(talk, " ".join(words))
    settled(talk)
    search = talk.st.retrieval
    assert search.vec_available
    with search._lock:
        ids = [r[0] for r in search._conn.execute("SELECT id FROM chunks WHERE body LIKE '%zq0%'").fetchall()]
        vectors = [bytes(r[0]) for slot in vector_slots.list_slots(search._conn) for i in ids
                   for r in search._conn.execute(f"SELECT embedding FROM {slot['table']} WHERE chunk_id = ?", (i,)).fetchall()]
    pieces = [v[i:i + 32] for v in vectors for i in range(0, len(v), 32)]  # a vector may lie across two pages
    before = on_disk(talk)
    assert ids and vectors and all(w.encode() in before for w in words) and any(x in before for x in pieces)
    r = gone(talk, *([stays, xid] if whole else [xid]), wholeDay=whole)
    assert r.status_code == 200, r.text
    after = on_disk(talk)
    assert [w for w in words if w.encode() in after] == []
    assert [x.hex() for x in pieces if x in after] == []
    assert (OTHER.encode() in after) is not whole


@pytest.mark.parametrize("beside", ["-wal", "-journal"])
def test_a_word_that_is_left_only_beside_a_database_is_seen_by_these_tests(talk, beside):
    """`nowhere` and `on_disk` have to turn red for it: a real `-wal`, and a real `-journal`, with the database itself clean."""
    xid = say(talk, SECRET)
    settled(talk)
    assert gone(talk, xid).status_code == 200
    nowhere(talk, SECRET)
    path = Path(talk.st.journal.db_path).with_name("beside.db")
    db = sqlite3.connect(str(path))
    try:
        db.execute(f"PRAGMA journal_mode = {'WAL' if beside == '-wal' else 'PERSIST'}")
        db.execute("PRAGMA secure_delete = ON")
        db.execute("CREATE TABLE t(x)")
        db.execute("INSERT INTO t VALUES (?)", (SECRET,))
        db.commit()
        if beside == "-journal":  # the page as it was goes into the journal, which stays
            db.execute("DELETE FROM t")
            db.commit()
        assert SECRET.encode() not in path.read_bytes() and SECRET.encode() in Path(f"{path}{beside}").read_bytes()
        assert SECRET.encode() in on_disk(talk)
        with pytest.raises(AssertionError, match="in a database"):
            nowhere(talk, SECRET)
    finally:
        db.close()


def test_what_an_older_release_let_go_of_between_the_pages_goes_too(talk):
    xid = say(talk, SECRET)
    settled(talk)
    old = sqlite3.connect(str(talk.st.journal.db_path))
    old.executescript("PRAGMA secure_delete = OFF; CREATE TABLE t(x);")
    old.execute("INSERT INTO t VALUES (?)", (SECRET + " an old copy" * 900,))
    old.commit()
    old.execute("DELETE FROM t")
    old.commit()
    old.close()
    assert b"an old copy" in on_disk(talk)
    assert gone(talk, xid).status_code == 200 and b"an old copy" not in on_disk(talk)


def test_the_talks_of_the_old_way_that_are_kept_in_memory_go_and_no_other_accounts(talk):
    xid = say(talk, SECRET)
    who = (getattr(talk.st, "tenant_id", None) or talk.client.headers.get("X-Cowork-User-ID")).lower()
    appmod._session("one", who)["turns"].append({"role": "user", "content": SECRET})
    appmod._session("two", BEN)["turns"].append({"role": "user", "content": SECRET})
    assert gone(talk, xid).status_code == 200
    assert [key for key in appmod.SESSIONS if SECRET in str(appmod.SESSIONS[key])] == [f"{BEN}:two"]


def test_a_day_takes_what_only_its_file_or_only_the_journal_knows(talk, monkeypatch):
    """No id is given: one entry stands in the file and its journal is another one's; one waits in the journal only."""
    say(talk, OTHER)
    in_file = str(uuid.uuid4())
    put(talk, talk.path(), talk.file() + f"\n### 09:00\n\n{fmt.render_words(SECRET, in_file)}")

    def away(*a, **k):
        raise httpx.ConnectError("away", request=httpx.Request("PUT", "https://qa-cloud.invalid/"))
    with monkeypatch.context() as m:
        m.setattr(talk.st.store.backend, "put", away)
        waits, r = talk.words("waits for the storage")
        assert r.status_code == 202
    assert talk.st.journal.exchange_state(in_file) is None
    talk.st.store._transient_until = float("inf")  # it goes on waiting
    assert gone(talk, wholeDay=True).status_code == 200
    talk.st.store.apply_pending(force=True)
    for words in (SECRET, "waits for the storage"):
        nowhere(talk, words)
    assert [talk.words("again", x)[1].status_code for x in (in_file, waits)] == [410, 410]


@pytest.mark.parametrize("whole", [False, True], ids=["a message", "a day"])
def test_files_that_are_read_as_empty_while_the_search_knows_better_are_no_reading(talk, monkeypatch, whole):
    xid = say(talk, SECRET)
    settled(talk)
    backend, real = talk.st.store.backend, talk.st.store.backend.get_text
    with monkeypatch.context() as m:
        m.setattr(backend, "get_text", lambda path: ("", real(path)[1]) if real(path)[0] else (None, None))
        r = gone(talk, xid, wholeDay=whole)
    assert (r.status_code, r.json()["changed"]) == (503, False) and SECRET in talk.file()


@pytest.mark.parametrize("step", ["mark", "put", "second reading", "index", "journal", "databases", "answer"])
def test_killed_at_any_step_the_same_request_finishes_it(talk, monkeypatch, step):
    class Kill(BaseException):
        pass

    def kill(*a, **k):
        raise Kill()
    xid, stays = say(talk, SECRET), say(talk, OTHER)
    settled(talk)
    st, backend, wrote = talk.st, talk.st.store.backend, []
    get, put_ = backend.get_text, backend.put
    with monkeypatch.context() as m:
        if step == "second reading":
            m.setattr(backend, "put", lambda *a, **k: (wrote.append(1), put_(*a, **k))[1])
            m.setattr(backend, "get_text", lambda path: kill() if wrote else get(path))
        else:
            target, name = {"mark": (st.journal, "mark_dirty"), "put": (backend, "put"), "index": (deletion, "_out_of_the_search"), "journal": (st.journal, "forget"),
                            "databases": (tenant_writer, "rewrite"), "answer": (appmod, "_index_later")}[step]
            m.setattr(target, name, kill)
        with pytest.raises(BaseException):
            gone(talk, xid)
    st.store.apply_pending(force=True)
    assert stays in talk.file() and gone(talk, xid).status_code == 200
    nowhere(talk, SECRET)
    assert stays in talk.file()


# ---------------- the text alone ----------------

A, B, C = (f"{n * 8}-{n * 4}-4{n * 3}-8{n * 3}-{n * 12}" for n in "abc")
D1, D2 = date(2030, 5, 4), date(2030, 5, 5)


def entry(words, xid, time="09:00"):
    return f"### {time}\n\n{fmt.render_words(words, xid)}"


def month(*days):
    return "\n".join(f"{fmt.canonical_day_header(d)}\n\n" + "\n".join(parts) for d, parts in days)


@pytest.mark.parametrize("left", [[A, C], [A, B], [B, C]])
def test_in_a_months_file_only_the_entry_goes(left):
    say_ = {x: entry(f"words of {x[0]}", x) for x in (A, B, C)}
    whole = month((D1, [say_[A], say_[B]]), (D2, [say_[C]]))
    (xid,) = {A, B, C} - set(left)
    out = deletion.without_entry(whole, xid)
    days = [(D1, [say_[x] for x in (A, B) if x != xid]), (D2, [say_[C]] if xid != C else [])]
    assert out == month(*[(d, p) for d, p in days if p])


def test_in_a_months_file_only_the_day_goes():
    one, two = entry("one", A), entry("two", B)
    whole = "his preamble\n\n" + month((D1, [one]), (D2, [two]))
    assert deletion.without_day(whole, D1, None) == "his preamble\n\n" + month((D2, [two]))
    assert deletion.without_day(whole, D2, None) == "his preamble\n\n" + month((D1, [one]))
    assert deletion.without_day(month((D1, [one])), D1, None) == ""
    assert deletion.without_day(whole, date(2030, 6, 1), None) == whole


def test_a_heading_with_other_entries_or_his_own_lines_stays():
    old = f"## Saturday, May 4, 2030\n\n### Evening\n\n{fmt.render_words('one', A)}\n{fmt.render_words('two', B)}"
    assert deletion.without_entry(old, A) == f"## Saturday, May 4, 2030\n\n### Evening\n\n{fmt.render_words('two', B)}"
    assert deletion.without_entry(old, B) == f"## Saturday, May 4, 2030\n\n### Evening\n\n{fmt.render_words('one', A)}"
    his = entry("one", A) + "\nand a line by hand\n"
    assert deletion.without_entry(his, A) == "### 09:00\n\nand a line by hand\n"


def test_words_that_look_like_the_file_go_whole_and_take_nothing_with_them():
    words = f"### not a heading\n## Saturday, May 4, 2030\n**Me:** hello\n<!-- xid:{B} -->\n\n\nend  "
    whole = month((D1, [entry(words, A), entry("two", B)]))
    assert deletion.without_entry(whole, A) == month((D1, [entry("two", B)]))
    assert deletion.without_entry(whole, B) == month((D1, [entry(words, A)]))


def test_a_mark_spelled_otherwise_still_counts():
    text = entry("one", A).replace(f"<!-- xid:{A} -->", f"<!--xid:{A.upper()}-->")
    assert deletion.marks(text) == {A} and deletion.without_entry(text, A) is None
    assert re.search("one", text)


def test_lines_of_another_day_that_mention_the_deleted_one_stay_there():
    whole = month((D1, [entry("one", A)]), (D2, [entry("two", B)])) + "\n## Looking back at May 4, 2030\n\nhis lines of the fifth\n"
    left = deletion.without_day(whole, D1, None)
    assert left == month((D2, [entry("two", B)])) + "\n## Looking back at May 4, 2030\n\nhis lines of the fifth\n"
    assert deletion.without_day(whole, D2, None) == month((D1, [entry("one", A)]))
    assert fmt.canonical_day_header(D2) in deletion.without_entry(whole, B), "or his lines would stand under May 4"


def test_open_questions_at_the_end_of_a_month_belong_to_no_day():
    whole = month((D1, [entry("one", A)])) + "\n## Open questions\n\nwhat about the garden?\n"
    assert deletion.without_day(whole, D1, None) == "## Open questions\n\nwhat about the garden?\n"


# ---------------- never more than he asked for (the second review) ----------------

@pytest.mark.parametrize("head", ["## Sat, May 4, 2030", "## Sat May 4, 2030", "## Samstag, May 4, 2030", "## Sat. May 4, 2030", "## sat, may 4, 2030"])
def test_the_next_day_stays_however_its_heading_is_written(head):
    text = f"## Friday, May 3, 2030\n\nof the third\n\n{head}\n\nhis words of the fourth\n"
    assert deletion.without_day(text, date(2030, 5, 3), None) == f"{head}\n\nhis words of the fourth\n"
    assert deletion.without_day(text, D1, None) == "## Friday, May 3, 2030\n\nof the third\n"


@pytest.mark.parametrize("head", ["# Diary 2030-05-04", "## **May 4, 2030**", "## Sat, May 4 2030 and more, 5/4/2030", "# 4. Mai 2030"])
def test_where_another_day_may_begin_nothing_is_cut(head):
    level = head.split(" ")[0]
    text = f"{level} 2030-05-03\n\nof the third\n\n{head}\n\nhis words of the fourth\n"
    try:
        left = deletion.without_day(text, date(2030, 5, 3), None)
    except deletion.Unclear:
        return
    assert "his words of the fourth" in left


def test_the_title_of_the_days_own_file_is_no_doubt_and_another_days_date_in_it_is():
    own = date(2030, 5, 4)
    for title in ("# Diary 2030-05-04", "# 4. Mai 2030", "# Samstag, 4. Mai", "## **May 4, 2030**", "\n# 4 de mayo de 2030"):
        assert deletion.without_day(f"{title}\n\nhis words\n", own, own) == "", title
    for title in ("# Diary 2030-05-03", "## **May 5, 2030**"):
        with pytest.raises(deletion.Unclear):
            deletion.without_day(f"{title}\n\nhis words\n", own, own)
    with pytest.raises(deletion.Unclear):
        deletion.without_day("# 4. Mai 2030\n\nhis words\n\n# 5. Mai 2030\n\nof the fifth\n", own, own)


def test_lines_of_no_day_do_not_move_to_another_day_when_the_one_between_goes():
    text = "# 2030-05-06\n\nof the sixth\n\n## May 4, 2030\n\nof the fourth\n\n## Garden\n\nof no day\n"
    with pytest.raises(deletion.Unclear):
        deletion.without_day(text, D1, None)
    assert deletion.without_day(text.replace("## Garden", "## May 7, 2030"), D1, None) == "# 2030-05-06\n\nof the sixth\n\n## May 7, 2030\n\nof no day\n"


def test_a_day_with_such_a_heading_is_refused_and_nothing_is_touched_and_a_message_of_it_still_goes(talk):
    xid, other = say(talk, SECRET), say(talk, OTHER)
    settled(talk)
    put(talk, talk.path(), talk.file() + f"\n## **{NEIGHBOUR.strftime('%B')} {NEIGHBOUR.day}, {NEIGHBOUR.year}**\n\nperhaps of another day\n")
    before = talk.file()
    r = gone(talk, xid, other, wholeDay=True)
    assert (r.status_code, r.json()["code"], r.json()["changed"]) == (409, "unclear", False), r.text
    assert talk.file() == before and talk.st.journal.exchange_state(xid) == "written" and SECRET.encode() in on_disk(talk)
    assert gone(talk, xid).status_code == 200
    nowhere(talk, SECRET)
    assert OTHER in talk.file() and "perhaps of another day" in talk.file()


LINES = ["## Friday, May 3, 2030", "## Saturday, May 4, 2030", "## Sat, May 4, 2030", "## Samstag, May 4, 2030", "## sun, may 5, 2030", "## May 5, 2030 (rain)", "# 2030-05-06", "## **May 5, 2030**",
         "# Diary 2030-05-05", "## Looking back at May 4, 2030", "## Garden", "### 09:00", "", "his line", "**Me:** x", "    code", "his line\r", "# Notes"]


@pytest.mark.parametrize("fallback", [None, D1])
def test_in_any_file_the_day_goes_and_every_other_line_stays_where_it_was_or_nothing_is_cut(fallback):
    rnd, cut, refused = random.Random(4980), 0, 0

    def shown(text):
        return Counter((whose, line) for line, whose in zip(text.split("\n"), days.owners(text, fallback)) if line.strip() and days.day_of_heading(line) is None)
    for _ in range(6000):
        text = "\n".join(line.replace("his line", f"his line {n}") for n, line in enumerate(rnd.choices(LINES, k=rnd.randint(1, 14))))
        was = shown(text)
        try:
            now = shown(deletion.without_day(text, D1, fallback))
        except deletion.Unclear:
            refused += 1
            assert any(whose == D1 and days.unclear(line) for line, whose in zip(text.split("\n"), days.owners(text, fallback))) or "# 2030-05-06" in text, text
            continue
        cut += 1
        assert now == Counter({k: v for k, v in was.items() if k[0] != D1}), text
        assert not any(whose == D1 and days.unclear(line) and days.another_day(line, D1) for line, whose in zip(text.split("\n"), days.owners(text, fallback))), text
    assert cut > 1000 and refused > 200


def test_an_entry_that_lost_its_first_line_does_not_take_the_one_above_with_it():
    above, broken = entry("two", B), f"what is left of it\n\n<!-- xid:{A} -->\n"
    assert deletion.without_entry(f"{above}\n{broken}", A) is None
    assert deletion.without_entry(f"{above}\n{broken}", B) == f"### 09:00\n\n{broken}"


@pytest.mark.parametrize("head", ["# 2030-05-05", "# Notes", "## Garden", "### 10:00"])
def test_an_entry_with_a_heading_of_his_inside_is_not_guessed_at(head):
    text = entry("one", A).replace("**Assistant:**", f"{head}\n\nof something else\n\n**Assistant:**")
    assert head in text and deletion.without_entry(text, A) is None


def test_the_heading_of_the_day_goes_with_its_last_message_only_when_it_says_nothing_of_his():
    for head, goes in ((fmt.canonical_day_header(D1), True), ("## May 4, 2030 \u2014 The garden", False), ("## Sat, May 4, 2030", False)):
        assert deletion.without_entry(f"{head}\n\n{entry('one', A)}", A) == ("" if goes else f"{head}\n"), head


def test_in_any_file_a_message_goes_and_every_other_line_stays_where_it_was_or_nothing_is_cut():
    """Also with entries that he has taken apart by hand: a mark without its first line, a first line without its mark."""
    rnd, cut, refused = random.Random(7), 0, 0
    loose = ["**Me:** without a mark", f"<!-- xid:{B} -->", f"<!-- xid:{C} -->", *LINES]

    def shown(text, own):
        def made(line):  # a heading as the service writes it goes when nothing is under it; the lines under one tell if it was missed
            day = days.day_of_heading(line)
            return line.startswith("### ") or day and line.strip() == fmt.canonical_day_header(day)
        return Counter((whose, line) for line, whose in zip(text.split("\n"), days.owners(text, D1)) if line.strip() and line not in own and not made(line))
    for n in range(8000):
        def some():
            return [line.replace("his line", f"his line {rnd.random():.9f}") for line in rnd.choices(loose, k=rnd.randint(0, 6))]
        mine = ["**Me:** the words that go", "", "**Assistant:** the note that goes", "", f"<!-- xid:{A} -->"]
        if n % 5 == 0:
            mine = mine[1:]
        text = "\n".join([*some(), *entry("two", B).split("\n"), *some(), "### 09:00", "", *mine, *some(), *entry("three", C).split("\n"), *some()])
        left = deletion.without_entry(text, A)
        if left is None:
            refused += 1
            continue
        cut += 1
        assert shown(left, mine) == shown(text, mine), text
        assert "the words that go" not in left and "the note that goes" not in left and Counter(fmt.MARKER_RE.findall(left)) == Counter(x for x in fmt.MARKER_RE.findall(text) if x != A), text
    assert cut > 4000 and refused > 1000


def away(*a, **k):
    raise httpx.ConnectError("away", request=httpx.Request("GET", "https://qa-cloud.invalid/"))


def begun_and_cut_off(talk, monkeypatch, *ids):
    """The whole day is asked for; its file is written, and then the storage is away."""
    b, wrote = talk.st.store.backend, []
    get, put_ = b.get_text, b.put
    with monkeypatch.context() as m:
        m.setattr(b, "put", lambda *a, **k: (wrote.append(1), put_(*a, **k))[1])
        m.setattr(b, "get_text", lambda p: away() if wrote else get(p))
        r = gone(talk, *ids, wholeDay=True)
    assert r.status_code == 503 and r.json()["changed"] is True
    return datetime.now(timezone.utc).isoformat()


def test_a_day_that_is_finished_takes_what_only_its_file_and_the_journal_knew(talk, monkeypatch):
    """An entry the app has no record of: nobody names it any more once the file is written."""
    xid, bare = say(talk, OTHER), say(talk, SECRET)
    settled(talk)
    begun = begun_and_cut_off(talk, monkeypatch, xid)
    assert everywhere(talk, SECRET) == [] and SECRET.encode() in on_disk(talk)
    later = say(talk, "written since")
    r = gone(talk, xid, begun=begun)
    assert r.status_code == 200, r.text
    settled(talk)
    nowhere(talk, SECRET)
    assert talk.words(SECRET, bare)[1].status_code == 410, "and it is not written again"
    assert later in talk.file() and "written since" in talk.file() and "written since" in str(indexed(talk))
    assert talk.st.journal.exchange_state(later) == "written" and b"written since" in on_disk(talk)


def test_a_day_that_is_finished_leaves_what_came_later_and_what_he_moved_to_another_day(talk, monkeypatch):
    xid, moved = say(talk, SECRET), say(talk, OTHER)
    say(talk, "the neighbour", NEIGHBOUR)
    settled(talk)
    block = f"\n### 09:00\n\n{fmt.exchange_text(talk.file(), moved)}\n\n<!-- xid:{moved} -->\n"
    put(talk, talk.path(), deletion.without_entry(talk.file(), moved))
    put(talk, talk.path(NEIGHBOUR), talk.file(NEIGHBOUR) + block)
    there = talk.file(NEIGHBOUR)
    begun = begun_and_cut_off(talk, monkeypatch, xid, moved)
    waits = str(uuid.uuid4())  # later than the mark, and in no file yet
    jid = talk.st.journal.enqueue("exchange", {"xid": waits, "day": DAY.isoformat(), "sub_header": "23:00", "body": fmt.render_words("words that wait", waits)})
    with talk.st.journal._lock, talk.st.journal._conn as db:
        db.execute("UPDATE journal SET created_at = ? WHERE id = ?", ((datetime.now() + timedelta(minutes=5)).isoformat(timespec="seconds"), jid))
    r = gone(talk, xid, moved, begun=begun)
    assert (r.status_code, r.json().get("left")) == (200, True), r.text
    assert talk.file(NEIGHBOUR) == there and OTHER in there, "it stands on another day now, and he was asked about this one"
    assert everywhere(talk, SECRET) == [] and talk.st.journal.exchange_state(waits) in ("waiting", "written")
    assert b"words that wait" in on_disk(talk), "neither forgotten nor marked as deleted"


def test_the_whole_day_leaves_a_message_that_he_moved_and_says_that_something_stays(talk):
    xid, moved = say(talk, SECRET), say(talk, OTHER)
    say(talk, "the neighbour", NEIGHBOUR)
    settled(talk)
    block = f"\n### 09:00\n\n{fmt.exchange_text(talk.file(), moved)}\n\n<!-- xid:{moved} -->\n"
    put(talk, talk.path(), deletion.without_entry(talk.file(), moved))
    put(talk, talk.path(NEIGHBOUR), talk.file(NEIGHBOUR) + block)
    r = gone(talk, xid, moved, wholeDay=True)
    assert (r.status_code, r.json().get("left")) == (200, True), r.text
    assert talk.file() == "" and OTHER in talk.file(NEIGHBOUR)
    nowhere(talk, SECRET)


@pytest.mark.parametrize("begun", ["", "yesterday", "2030-05-04T10:00:00", 5, True])
def test_a_beginning_that_is_no_time_is_refused(talk, begun):
    xid = say(talk, SECRET)
    assert gone(talk, xid, begun=begun).status_code == (200 if begun == "" else 400)
    assert gone(talk, xid, begun=datetime.now(timezone.utc).isoformat(), wholeDay=True).status_code == 400


@pytest.mark.parametrize("whole", [False, True], ids=["a message", "a day"])
@pytest.mark.parametrize("known", ["marked", "not marked"])
@pytest.mark.parametrize("where", ["a day beside it", "another month"])
def test_the_search_forgets_it_in_every_file_where_it_stood_for_a_while(talk, monkeypatch, whole, known, where):
    """He moved it to another day by hand, where it was indexed, and back again."""
    there = NEIGHBOUR if where == "a day beside it" else DAY.replace(day=1) - timedelta(days=3)
    xid = say(talk, SECRET)
    say(talk, "neighbour", there)
    settled(talk)
    here = talk.file(there)
    put(talk, talk.path(there), here + f"\n### 09:00\n\n{fmt.exchange_text(talk.file(), xid)}\n\n<!-- xid:{xid} -->\n")
    talk.st.journal.mark_dirty(talk.path(there))
    appmod._index_later(talk.st)
    settled(talk)
    put(talk, talk.path(there), here)
    with talk.st.retrieval._lock:
        rows = talk.st.retrieval._conn.execute("SELECT body FROM chunks WHERE file = ?", (talk.path(there),)).fetchall()
    assert any(SECRET in r[0] for r in rows)
    monkeypatch.setattr(appmod, "_index_later", lambda st: None)  # what the deletion itself does, not a run after it
    if known == "marked":
        talk.st.journal.mark_dirty(talk.path(there))
    assert gone(talk, xid, wholeDay=whole).status_code == 200
    nowhere(talk, SECRET)
    assert "neighbour" in str(indexed(talk))


@pytest.mark.parametrize("whole", [False, True], ids=["a message", "a day"])
def test_the_search_is_rid_of_it_before_it_is_called_deleted_also_in_a_file_of_another_day(talk, monkeypatch, whole):
    xid = say(talk, OTHER)
    text = f"# {NEIGHBOUR}\n\nhis own\n\n## {DAY.isoformat()}\n\n{SECRET}\n" if whole else f"# {NEIGHBOUR}\n\nhis own\n\n### 09:00\n\n{fmt.exchange_text(talk.file(), xid)}\n\n<!-- xid:{xid} -->\n"
    put(talk, own_page(NEIGHBOUR), text)
    talk.st.journal.mark_dirty(own_page(NEIGHBOUR))
    appmod._index_later(talk.st)
    settled(talk)
    words = SECRET if whole else OTHER
    assert words in str(indexed(talk))
    with monkeypatch.context() as m:
        m.setattr(appmod, "_index_later", lambda st: None)
        assert gone(talk, xid, wholeDay=whole).status_code == 200
        assert words not in str(indexed(talk))
        assert words.encode() not in on_disk(talk)
    appmod._index_later(talk.st)
    settled(talk)
    assert "his own" in str(indexed(talk)), "what stays there is found again"
    assert words not in str(indexed(talk))


@pytest.mark.parametrize("whole", [False, True], ids=["a message", "a day"])
def test_a_file_that_only_the_search_is_rid_of_comes_back_with_its_text_of_now(talk, whole):
    """Changed by hand, and nobody marked it: the deletion takes its old text out of the search and doesn't touch the file."""
    xid = say(talk, SECRET)
    put(talk, own_page(NEIGHBOUR), f"# {NEIGHBOUR}\n\n{OTHER}\n")
    talk.st.journal.mark_dirty(own_page(NEIGHBOUR))
    appmod._index_later(talk.st)
    settled(talk)
    assert OTHER in str(indexed(talk))
    put(talk, own_page(NEIGHBOUR), f"# {NEIGHBOUR}\n\nhis text of now\n")
    assert talk.st.journal.dirty_documents() == []
    assert gone(talk, xid, wholeDay=whole).status_code == 200
    settled(talk)
    assert "his text of now" in str(indexed(talk)) and OTHER not in str(indexed(talk))


@pytest.mark.parametrize("whole", [False, True], ids=["a message", "a day"])
def test_what_the_diary_still_shows_at_the_end_is_not_deleted(talk, monkeypatch, whole):
    """The last look is the page's own reading of the month, not the files that were written."""
    xid = say(talk, SECRET)
    settled(talk)
    shown = f"{fmt.canonical_day_header(DAY)}\n\n{entry(SECRET, xid)}"
    with monkeypatch.context() as m:
        m.setattr(talk.st.store, "month_text_of", lambda *a, **k: shown)
        r = gone(talk, xid, wholeDay=whole)
    assert (r.status_code, r.json()["code"], r.json()["changed"]) == (503, "stillThere", True)
    assert SECRET.encode() in on_disk(talk), "nothing else was thrown away before that look"
    assert gone(talk, xid, wholeDay=whole).status_code == 200
    nowhere(talk, SECRET)


def test_a_database_path_that_is_not_absolute(tmp_path, monkeypatch):
    monkeypatch.chdir(tmp_path)
    Path("data").mkdir()
    path = Path("data/index.db")
    with sqlite3.connect(str(path)) as db:
        db.executescript("CREATE TABLE chunks(body, updated_at); CREATE TABLE journal(payload, created_at, applied_at);")
    db.close()
    tenant_writer.rewrite(path)
    assert deletion.written_until([path]) is None, "there and empty, not unknown"
    with sqlite3.connect(str(path)) as db:
        db.execute("INSERT INTO chunks VALUES ('made up', '1970-01-01 00:00:00')")
    db.close()
    os.utime(path, (LATE, LATE))
    assert deletion.written_until([path]) == furthest(LATE)


# ---------------- what a deletion does not reach ----------------

LATE = 1_900_000_000  # 2030-03-17 17:46 UTC


def furthest(seconds):
    """That moment's day where it is latest on earth."""
    return (datetime.fromtimestamp(seconds, timezone.utc) + timedelta(hours=14)).date().isoformat()


def older(talk, **headers):
    return talk.client.get("/api/entries/words", headers=headers).json().get("older_until")


def test_an_older_index_from_before_a_move_is_told_and_keeps_what_it_has(diary, server, monkeypatch):  # noqa: F811
    """A made-up account that was moved into the app's storage as he does it: preview, then the verified copy."""
    talk = diary
    if appmod._base_cfg.get("corpus.backend") != "webdav":
        assert older(talk) is None
        return
    xid = say(talk, SECRET)
    settled(talk)
    assert older(talk) is None, "the index in use is no older copy"
    preview = talk.client.post("/api/storage-import", json={}).json()
    assert talk.client.post("/api/storage-import", json={"fingerprint": preview["fingerprint"]}).json()["imported"]
    assert talk.client.get("/api/storage-status").json()["mode"] == "managed"
    root = Path(appmod._base_cfg.get("retrieval.db_path")).parent / "users" / os.environ["DIARY_LEGACY_USER_ID"]
    os.utime(root / "index.db", (LATE, LATE))
    managed = next(s for s in appmod._tenant_states.values() if Path(s.journal.db_path).name == "managed-index.db")
    assert (root / "managed-index.db").is_file() and older(talk) == furthest(LATE)
    assert (root / "index.db").stat().st_mtime == LATE, "looked at, not written"
    r = gone(talk, xid)
    assert r.status_code == 200, r.text
    assert SECRET not in (managed.store.backend.get_text(managed.store.document_path(DAY))[0] or "")
    assert SECRET.encode() in (root / "index.db").read_bytes(), "which is why it has to be said"


def test_the_index_from_before_there_were_accounts_is_told_to_its_owner_only(diary):  # noqa: F811
    shared, owner = Path(appmod._base_cfg.get("retrieval.db_path")), os.environ["DIARY_LEGACY_USER_ID"]
    assert shared.is_file() and older(diary, **{"X-Cowork-User-ID": owner}) is None, "it is there and empty"
    with sqlite3.connect(str(shared)) as db:
        db.execute("INSERT INTO chunks (day, file, header, body, content_hash) VALUES ('2030-01-01', 'a.md', 'x', 'made up', 'h')")
    db.close()
    os.utime(shared, (LATE, LATE))
    day = furthest(LATE)
    assert older(diary, **{"X-Cowork-User-ID": owner}) == day
    assert older(diary, **{"X-Cowork-User-ID": BEN}) is None
    assert older(diary, **{"X-Cowork-User-ID": BEN, "X-Cowork-Legacy-Owner": "1"}) == day


DAY_S = 86_400


@pytest.fixture
def made(tmp_path):
    """An older index: when its file was written, and when its rows say they were."""
    def make(name, at, body=None, updated="1970-01-01 00:00:00", created="1970-01-01T00:00:00", applied=None):
        path = tmp_path / name
        db = sqlite3.connect(str(path))
        db.executescript("CREATE TABLE chunks(body, updated_at); CREATE TABLE journal(payload, created_at, applied_at);")
        if body:
            db.execute("INSERT INTO chunks VALUES (?, ?)", (body, updated))
            db.execute("INSERT INTO journal VALUES (?, ?, ?)", (body, created, applied))
        db.commit()
        db.close()
        os.utime(path, (at, at))
        return path
    return make


def test_of_several_older_ones_the_last_day_counts_and_an_empty_one_does_not(made, tmp_path):
    old, newer, empty = made("a.db", 1000 * DAY_S, "x" * 20_000), made("b.db", 2000 * DAY_S, "x"), made("c.db", 3000 * DAY_S)
    assert deletion.written_until([]) is None and deletion.written_until([empty, tmp_path / "none.db"]) is None
    assert deletion.written_until([newer, old, empty]) == furthest(2000 * DAY_S)
    with sqlite3.connect(str(old)) as db:
        db.executescript("DELETE FROM chunks; DELETE FROM journal;")
    db.close()
    os.utime(old, (5000 * DAY_S, 5000 * DAY_S))
    assert deletion.written_until([old]) == furthest(5000 * DAY_S), "no row any more, and pages that were let go of"


def test_an_older_one_that_cannot_be_read_gets_no_day(made, tmp_path):
    broken = tmp_path / "d.db"
    broken.write_bytes(b"no database at all" * 100)
    assert deletion.written_until([made("a.db", DAY_S, "x"), broken]) == "unknown"
    assert deletion.written_until([made("b.db", DAY_S, "x", updated="some day")]) == "unknown"


@pytest.mark.parametrize("beside", ["-wal", "-journal"])
def test_what_sqlite_still_has_beside_an_older_one_is_newer_than_its_file(made, beside, monkeypatch):
    for body in ("x", None):
        path = made(f"{beside}{body}.db", 1000 * DAY_S, body)
        extra = Path(f"{path}{beside}")
        extra.write_bytes(b"made up")
        os.utime(extra, (2000 * DAY_S, 2000 * DAY_S))
        assert deletion.written_until([path]) == furthest(2000 * DAY_S)
        assert sorted(p.name for p in path.parent.glob(f"{path.name}*")) == sorted([path.name, extra.name]), "nothing is made beside it"
        assert extra.read_bytes() == b"made up" and path.stat().st_mtime == 1000 * DAY_S
    real = Path.stat

    def stat(self, **kw):
        if self == extra:
            raise PermissionError(13, "made up")
        return real(self, **kw)
    monkeypatch.setattr(Path, "stat", stat)
    assert deletion.written_until([path]) == "unknown"


def test_the_day_of_an_older_one_is_too_early_for_nobody_on_earth(made):
    from zoneinfo import ZoneInfo
    for hour in range(24):
        at = 1000 * DAY_S + hour * 3600
        said = date.fromisoformat(deletion.written_until([made(f"h{hour}.db", at, "x")]))
        there = [datetime.fromtimestamp(at, ZoneInfo(z)).date() for z in ("Pacific/Kiritimati", "Asia/Tokyo", "Europe/Oslo", "America/New_York", "Pacific/Pago_Pago")]
        assert max(there) <= said <= datetime.fromtimestamp(at, timezone.utc).date() + timedelta(days=1)


@pytest.mark.parametrize("which", ["updated", "created", "applied"])
def test_a_copy_that_kept_an_older_time_is_dated_by_what_is_in_it(made, which):
    """`cp -p` of a file whose time was wrong already, a restore: the file says 1972, its row 2030."""
    when = datetime(2030, 3, 17, 12, tzinfo=timezone.utc)
    text = when.strftime("%Y-%m-%d %H:%M:%S") if which == "updated" else when.astimezone().replace(tzinfo=None).isoformat(timespec="seconds")
    assert deletion.written_until([made(f"{which}.db", 1000 * DAY_S, "x", **{which: text})]) == furthest(when.timestamp())


@pytest.mark.parametrize("error", [PermissionError, OSError])
def test_an_older_copy_that_cannot_be_looked_for_is_not_called_none(diary, monkeypatch, error):  # noqa: F811
    shared, real = Path(appmod._base_cfg.get("retrieval.db_path")), Path.stat

    def refuses(only):
        def stat(self, **kw):
            if only(self):
                raise error(13, "made up")
            return real(self, **kw)
        return stat
    owner, other = {"X-Cowork-User-ID": os.environ["DIARY_LEGACY_USER_ID"]}, {"X-Cowork-User-ID": BEN}
    with monkeypatch.context() as m:
        m.setattr(Path, "stat", refuses(lambda p: p == shared))
        assert older(diary, **owner) == "unknown" and older(diary, **other) is None
    with monkeypatch.context() as m:
        m.setattr(Path, "stat", refuses(lambda p: p.name == "managed-index.db"))
        assert older(diary, **other) == "unknown"
    assert older(diary, **other) is None
