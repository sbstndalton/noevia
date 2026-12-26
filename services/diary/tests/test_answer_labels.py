"""Who answered: `**Assistant:**` (the home model), `**Claude:**` (old days), `**Novie:**`. The cases of answer-labels.json
are read by the Rust crates too (diary-corpus-parse, diary-corpus-write), so both halves read a day the same way."""
import json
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


def test_the_parser_of_the_other_half_may_say_who_answered_and_nothing_else():
    """The Rust program's reply: `by` is new, and only the three labels are taken."""
    assert set(fmt.ANSWERED_BY) == {"Assistant", "Claude", "Novie"}
