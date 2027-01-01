"""Who answered: `**Assistant:**` (the home model), `**Claude:**` (old days), `**Novie:**`. The cases of answer-labels.json
are read by the Rust crates too (diary-corpus-parse, diary-corpus-write), so both halves read a day the same way."""
import json
import struct
from datetime import date
from pathlib import Path

import pytest

from agent import corpus as fmt, corpus_parse, entity_focus

CASES = json.loads((Path(__file__).resolve().parents[3] / "rs/crates/diary-corpus-parse/tests/answer-labels.json").read_text())


@pytest.mark.parametrize("case", CASES["read"], ids=lambda c: c["name"])
def test_a_day_is_read_with_who_answered(case):
    got = [[e.me, e.claude, e.xid, e.by] for d in fmt.parse_diary(case["text"]) for s in d.subsections for e in s.exchanges]
    assert got == case["exchanges"]
    assert [c[2] for c in corpus_parse.parse(case["text"]).chunks] == case["chunks"]
    for me, claude, xid, by in case["exchanges"]:
        block = fmt.exchange_text(case["text"], xid)
        if block is not None:
            assert (fmt.answered_by(block), *fmt.split_exchange(block)) == (by or "Assistant", me, claude)


@pytest.mark.parametrize("case", CASES["edit"], ids=lambda c: c["name"])
def test_an_edit_keeps_who_answered(case):
    assert fmt.replace_exchange_text(case["text"], case["xid"], case["me"], case["claude"]) == case["result"]


@pytest.mark.parametrize("typed, kept", CASES["escape"])
def test_a_line_of_the_persons_own_that_looks_like_a_label_stays_theirs(typed, kept):
    assert fmt.escape_entry_text(typed) == kept and fmt.unescape_entry_text(kept) == typed


@pytest.mark.parametrize("by", ["Assistant", "Claude", "Novie"])
def test_a_note_goes_under_the_words_with_the_label_of_who_answered(by):
    text = "## Saturday, December 26, 2026\n\n### 09:00\n\n**Me:** a\n\\*\\*Novie:** typed by hand\n\n<!-- xid:aa-1 -->\n"
    out = fmt.put_note(text, "aa-1", "**Novie:** said\nshe", by)
    e = fmt.parse_diary(out).pop().subsections[0].exchanges[0]
    assert (e.me, e.claude, e.xid, e.by) == ("a\n\\*\\*Novie:** typed by hand", "\\*\\*Novie:** said\nshe", "aa-1", by)
    assert fmt.put_note(out, "aa-1", "another") == out, "what stands there stays"
    with pytest.raises(ValueError):
        fmt.put_note(text, "aa-1", "x", "Somebody")


def test_her_label_is_no_name_in_a_search():
    assert "Novie" not in entity_focus._clean("**Me:** hello\n\n**Novie:** hi")
    assert "Novie" in entity_focus._clean("**Me:** I told Novie")


def frame(exchange):
    """The Rust program's reply for a day with this one exchange."""
    entry = fmt.Exchange(exchange["me"], exchange["claude"], exchange["xid"], "Novie" if exchange.get("by") == "Novie" else "")
    day = fmt.DaySection("## Saturday, December 26, 2026", date(2026, 12, 26), [fmt.SubSection("### 09:00", [entry])])
    sub = day.subsections[0]
    days = [{"header": day.header, "date": "2026-12-26", "subsections": [{"header": sub.header, "time": sub.time, "topic": sub.topic, "exchanges": [exchange]}]}]
    chunks = [dict(zip(("day", "header", "text", "content_hash"), c)) for c in corpus_parse._chunks([day])]
    body = json.dumps({"version": 1, "days": days, "chunks": chunks}).encode()
    return b"DCR1" + struct.pack(">Q", len(body)) + body + b"END1"


@pytest.mark.parametrize("more, by", [({}, ""), ({"by": "Novie"}, "Novie"), ({"by": "Somebody"}, None), ({"by": 7}, None), ({"who": "Novie"}, None)])
def test_the_parser_of_the_other_half_may_say_that_it_is_hers_and_nothing_else(more, by):
    raw = frame({"me": "a", "claude": "b", "xid": None, **more})
    if by is None:
        with pytest.raises(corpus_parse.ParseUnavailable):
            corpus_parse._frame(raw)
    else:
        [entry] = corpus_parse._frame(raw).days[0].subsections[0].exchanges
        assert (entry.me, entry.claude, entry.by) == ("a", "b", by)


@pytest.mark.parametrize("above, below", [("Novie", "Assistant"), ("Novie", "Novie"), ("Assistant", "Novie")])
def test_two_notes_without_a_mark_between_are_refused_with_her_label(above, below):
    xid = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa"
    text = f"**Me:** earlier\n\n**{above}:** first note\n\nleftover words\n\n**{below}:** second note\n\n<!-- xid:{xid} -->\n"
    assert fmt.exchange_text(text, xid) is None
    assert fmt.replace_exchange_text(text, xid, "new", "note") is None


def test_her_unescaped_label_directly_under_words_still_allows_editing():
    xid = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa"
    text = f"**Me:** words\n**Novie:** quoted\n\n**Assistant:** note\n\n<!-- xid:{xid} -->\n"
    assert fmt.exchange_text(text, xid) is not None
    assert fmt.replace_exchange_text(text, xid, "new", "note") == f"**Me:** new\n\n**Assistant:** note\n\n<!-- xid:{xid} -->\n"
