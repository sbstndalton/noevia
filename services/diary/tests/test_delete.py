"""He deletes a message or a day of the talk (/api/entries/delete): gone from the file, from the search, from the journal and
from between the pages of the databases, and nothing brings it back. Each test twice: the Diary in the app's own storage,
and on a WebDAV server. Made-up words, accounts and days only."""
import re
import threading
import uuid
from datetime import date, datetime, timedelta

import httpx
import pytest

import agent.app as appmod
from agent import corpus as fmt
from agent import deletion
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
    """Every byte the service keeps of this account (the pages of its databases, whatever is let go of too)."""
    dbs = {str(talk.st.journal.db_path), str(getattr(talk.st.store.backend, "db_path", talk.st.journal.db_path))}
    return b"".join(open(p, "rb").read() for p in dbs)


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


def test_a_note_of_a_deleted_answer_that_is_being_made_comes_too_late(talk, model):  # noqa: F811
    one, lead = say(talk, SECRET, note=False), say(talk, OTHER, note=False)
    writes, go, got = threading.Event(), threading.Event(), []
    model.note = lambda body: (writes.set(), go.wait(10), NOTE)[2]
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
    assert deletion.without_day(whole, D1, False) == "his preamble\n\n" + month((D2, [two]))
    assert deletion.without_day(whole, D2, False) == "his preamble\n\n" + month((D1, [one]))
    assert deletion.without_day(month((D1, [one])), D1, False) == ""
    assert deletion.without_day(whole, date(2030, 6, 1), False) == whole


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
