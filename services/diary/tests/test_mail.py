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
