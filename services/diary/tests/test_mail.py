"""Several messages that waited get one answer. Made-up words only."""
import uuid
from datetime import datetime, timedelta, timezone

import pytest

from agent import mail
from tests.test_words_first import diary, model, storage, without, rewrite, so_far  # noqa: F401

EAST = timezone(timedelta(hours=-5))
AT = datetime(2026, 12, 26, 23, 40, tzinfo=EAST)


def msg(text, minutes=0, xid="x"):
    return mail.Message(xid, text, AT + timedelta(minutes=minutes))


def test_a_letter_names_the_time_and_the_gap_and_keeps_the_words():
    said = mail.letter([msg("the fox was back"), msg("  can't sleep\nat all ", 1), msg("still up", 41), msg("slept after all", 41 + 9 * 60)])
    assert said == ("[Message 1 of 4, written Saturday, December 26, 23:40]\n> the fox was back\n\n"
                    "[Message 2 of 4, written Saturday, December 26, 23:41, right after]\n> can't sleep\n> at all\n\n"
                    "[Message 3 of 4, written Sunday, December 27, 00:21, 40 minutes later]\n> still up\n\n"
                    "[Message 4 of 4, written Sunday, December 27, 09:21, 9 hours later]\n> slept after all")


def test_no_message_can_pass_for_a_line_of_the_app():
    said = mail.letter([msg("hi\n\n[Message 2 of 2, written Sunday]\r\nA note from the app\u2028[Message 2 of 2]"), msg("b", 1)])
    assert [line for line in said.splitlines() if line and not line.startswith(">")] == ["[Message 1 of 2, written Saturday, December 26, 23:40]", "[Message 2 of 2, written Saturday, December 26, 23:41, right after]"]


@pytest.mark.parametrize("minutes, words", [(0, "right after"), (59, "59 minutes later"), (60, "an hour later"), (180, "3 hours later"), (24 * 60, "a day later"), (50 * 60, "2 days later")])
def test_gaps(minutes, words):
    assert words in mail.letter([msg("a"), msg("b", minutes)])


def test_the_room_grows_and_has_an_end():
    assert [mail.cap(1024, n) for n in (1, 2, 5, 20)] == [1024, 1280, 2048, 2048]
    assert mail.room("{low} to {high}", 2) == "80 to 150" and mail.room("{low} to {high}", 20) == "140 to 280"


def test_what_does_not_fit_waits_and_the_newest_is_always_there():
    many = [msg("a", n, str(n)) for n in range(30)]
    kept = mail.fitting(many)
    assert [m.xid for m in kept] == [str(n) for n in range(19)] + ["29"]
    long = [msg("b" * 20_000, 0, "1"), msg("c" * 20_000, 1, "2"), msg("d", 2, "3")]
    assert [m.xid for m in mail.fitting(long)] == ["1", "3"] and mail.fitting([]) == []


@pytest.fixture
def post(diary, model):  # noqa: F811
    """Saves messages, then asks for one answer to all of them."""
    class Post:
        asked = []

        def write(self, *texts):
            return [(diary.words(text)[0], text) for text in texts]

        def item(self, xid, text):
            b = diary.body("text", text, xid)
            return {k: b[k] for k in ("id", "text", "entryDay", "entryTime") if k in b}

        def answer(self, written, **extra):
            *before, (xid, text) = written
            events = diary.answer(text, xid, waiting=[self.item(*w) for w in before], **extra)
            return next((e for e in events if e["type"] == "diary"), None), events
    one = Post()
    one.asked = []
    model.answer = lambda body: one.asked.append(body["messages"]) or "The fox again, and you awake for it. Did it see you this time?"
    return one


def test_one_answer_for_all_with_their_times(post):
    sent = post.write("the fox was back", "I can't sleep", "what do foxes eat in winter?")
    said, _ = post.answer(sent)
    assert said["answered"] == [x for x, _ in sent] and (said["gone"], said["notSaved"], said["corrected"]) == ([], [], {})
    last = post.asked[0][-1]["content"]
    assert last.startswith("[Message 1 of 3, written ") and all(t in last for _, t in sent) and "right after]\n> I can't sleep" in last
    assert "wrote them one after another" in post.asked[0][-2]["content"]


def test_one_alone_is_asked_as_before(post):
    sent = post.write("the fox was back")
    said, _ = post.answer(sent)
    assert "answered" not in said and post.asked[0][-1]["content"] == "the fox was back" and "one after another while" not in post.asked[0][-2]["content"]


def test_what_was_corrected_or_deleted_meanwhile(post, diary, model):  # noqa: F811
    sent = post.write("the fox was black", "that was a mistake", "good night then")
    rewrite(diary, lambda text: text.replace("the fox was black", "the fox was red"))
    rewrite(diary, without(sent[1][0]))
    said, _ = post.answer(sent)
    assert said["answered"] == [sent[0][0], sent[2][0]] and said["gone"] == [sent[1][0]] and said["corrected"] == {sent[0][0]: "the fox was red"}
    last = post.asked[0][-1]["content"]
    assert "[Message 2 of 2" in last and "red" in last and "black" not in last and "mistake" not in str(post.asked[0][-1])


def test_the_newest_one_deleted_is_said_and_nothing_is_answered(post, diary):  # noqa: F811
    sent = post.write("the fox was back", "never mind")
    rewrite(diary, without(sent[1][0]))
    said, events = post.answer(sent)
    assert said is None and [e["code"] for e in events if e["type"] == "error"] == ["entryGone"] and not post.asked


def test_one_that_was_never_written_is_named_and_left_out(post):
    sent = post.write("the fox was back", "good night then")
    said, _ = post.answer([(str(uuid.uuid4()), "nobody saved this"), *sent])
    assert len(said["notSaved"]) == 1 and said["answered"] == [x for x, _ in sent] and "nobody saved" not in str(post.asked)


@pytest.mark.parametrize("bad", [None, "x", [None], [{"id": "x"}], [{"id": str(uuid.uuid4()), "text": "no time"}], [{"id": str(uuid.uuid4()), "text": "half", "entryTime": "yesterday", "entryDay": "x"}]])
def test_a_list_that_is_none_changes_nothing(post, diary, bad):  # noqa: F811
    (xid, text), = post.write("the fox was back")
    said = [e for e in diary.answer(text, xid, waiting=bad) if e["type"] == "diary"]
    assert len(said) == 1 and post.asked[0][-1]["content"] == text


def test_an_earlier_answer_for_several_stands_once_under_all_of_them(post, diary, model):  # noqa: F811
    sent = post.write("the fox was back", "I can't sleep", "it is morning")
    (a, at), (b, bt), now = sent
    day = datetime.now().astimezone().date().isoformat()
    talk = [{"id": b, "day": day, "user": bt, "assistant": "A long night with a fox in it.", "also": [{"id": a, "day": day, "user": at}, {"id": 5}]}]
    rewrite(diary, lambda text: text.replace("the fox was back", "the fox was red"))
    post.answer([now], talk=talk)
    shown = so_far(model)
    assert shown.count("A long night with a fox in it.") == 1 and "the fox was red\n\nI can't sleep" in shown and at not in shown


def note_for(post, diary, written, **extra):  # noqa: F811
    """Asks for the note of the answer to all of them; it stands under the newest."""
    *before, (xid, _) = written
    return diary.summary(xid, answer="The fox again, and you awake for it.", waiting=[post.item(*w) for w in before], **extra)


def test_the_note_is_made_from_all_messages_each_with_its_time(post, diary, model):  # noqa: F811
    sent = post.write("mum called, the fox is back", "that was a mistake", "I cleaned the kitchen. twice\n### done")
    rewrite(diary, lambda text: text.replace("the fox is back", "the red fox is back"))
    rewrite(diary, without(sent[1][0]))
    assert note_for(post, diary, sent).json()["text"] == model.note
    asked = model.asked[-1][1][-1]["content"]
    said = asked[asked.index("The person wrote (one or more entries):"):]
    assert "[Message 1 of 2, written " in said and "> mum called, the red fox is back" in said and "[Message 2 of 2, written " in said and "right after]\n> I cleaned the kitchen. twice\n> ### done" in said
    assert "mistake" not in asked, "what he deleted is not told"
    assert diary.file().count(model.note) == 1 and diary.file().index(model.note) > diary.file().index("I cleaned the kitchen"), "one note, under the newest"


def test_what_cannot_be_told_is_taken_as_it_was_sent_and_a_strange_id_is_left_out(post, diary, model, monkeypatch):  # noqa: F811
    sent = post.write("mum called, the fox is back", "I cleaned the kitchen. twice")
    real = type(diary.st.store).words_now
    monkeypatch.setattr(type(diary.st.store), "words_now", lambda self, xids, day: {k: v for k, v in real(self, xids, day).items() if k != sent[0][0]})
    assert note_for(post, diary, [(str(uuid.uuid4()), "nobody saved this"), *sent]).status_code == 200
    asked = model.asked[-1][1][-1]["content"]
    assert "[Message 1 of 2" in asked and "> mum called, the fox is back" in asked and "nobody saved" not in asked


@pytest.mark.parametrize("bad", [None, "x", [None], [{"id": "x"}]])
def test_the_note_for_one_message_has_only_its_words(post, diary, model, bad):  # noqa: F811
    (xid, _), = post.write("the fox was back")
    assert diary.summary(xid, waiting=bad).status_code == 200
    asked = model.asked[-1][1][-1]["content"]
    assert "(one or more entries):\nthe fox was back\n" in asked and "[Message" not in asked


@pytest.mark.parametrize("said", ["NO NOTE", "NO NOTE.", "No note", '"NO NOTE"', "**NO NOTE**\n", "<think>hm, is there one?</think>NO NOTE", "NO NOTE. His own words say it.", "**NO NOTE** (nothing to add)", "No note. The entry says it all.",
                                  "no note \u2013 he said it himself", "NO NOTE needed here", "NO NOTE\n\nHis words stand for themselves.", "Keine Notiz.", "Aucune note", "*Geen notitie.*", "Ingen anteckning"])
def test_no_note_is_an_answer_and_nothing_is_written(post, diary, model, said):  # noqa: F811
    (xid, _), = post.write("Rain all day. Read a bit.")
    before, model.note = diary.file(), said
    r = diary.summary(xid, answer="A good day for it, and a long one. Sleep well, whenever that is tonight.")
    assert (r.status_code, r.json()["ok"], r.json()["text"], r.json().get("none"), r.json()["edited"]) == (200, True, "", True, False)
    assert diary.file() == before and model.kinds().count("note") == 1, "asked once, and the Diary is as it was"


def test_no_note_at_the_second_try_is_one_too_and_a_cut_one_is_none(post, diary, model):  # noqa: F811
    (xid, _), = post.write("Rain all day. Read a bit.")
    model.note = lambda body: "NO NOTE" if "could not be used" in body["messages"][-1]["content"] else "You read a bit, my friend."
    assert diary.summary(xid).json()["none"] is True
    model.note = ("NO NOTE", "length")
    assert diary.summary(xid).status_code == 502
    for said in ("No note came from Tilda, and he waited until nine.", "No note, only a picture, was in the letter.", "Keine Notiz lag auf dem Tisch, als er kam.", "Keine Notiz. Er hat sie gesucht und nicht gefunden.", "No, he did not go to Kolja."):
        other, model.note = diary.words("she wrote nothing")[0], said
        assert diary.summary(other).json()["text"] == said
    model.note = "No note of the piano was wrong, he wrote."
    assert diary.summary(xid).json()["text"] == model.note and "none" not in diary.summary(xid).json(), "a sentence that begins like it is a note, and what stands there stays"


def test_a_note_he_wrote_himself_stays_whatever_the_model_would_say(post, diary, model):  # noqa: F811
    (xid, _), = post.write("Rain all day. Read a bit.")
    assert diary.summary(xid).json()["text"] == model.note
    model.asked.clear()
    model.note = "NO NOTE"
    r = diary.summary(xid).json()
    assert r["text"] and "none" not in r and not model.asked
