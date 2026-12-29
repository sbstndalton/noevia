"""One rule for where a day begins (agent/days.py), for the service's readings, the deletion and the page: the table is shared."""
import json
from datetime import date
from pathlib import Path

import pytest

from agent import corpus as fmt
from agent import days
from agent.corpus_store import _split_month_days

TABLE = json.loads((Path(__file__).resolve().parents[3] / "web" / "tests" / "fixtures" / "day-headings.json").read_text(encoding="utf-8"))
iso = lambda d: d and d.isoformat()  # noqa: E731


@pytest.mark.parametrize("line, day", TABLE["headings"], ids=[repr(h[0]) for h in TABLE["headings"]])
def test_a_heading_begins_a_day_only_when_it_is_one(line, day):
    assert iso(days.day_of_heading(line)) == day


@pytest.mark.parametrize("text", TABLE["texts"], ids=[t["name"] for t in TABLE["texts"]])
def test_whose_the_lines_are(text):
    fallback = text["fallback"] and date.fromisoformat(text["fallback"])
    got = days.owners("\n".join(line for line, _ in text["lines"]), fallback)
    assert [iso(d) for d in got] == [day for _, day in text["lines"]]


def test_the_month_reading_goes_by_it():
    text = "## May 4, 2030\n\none\n\n## May 5, 2030\n\ntwo\n\n## Looking back at May 4, 2030\n\nhis lines of the fifth"
    _, by_day = _split_month_days(text, 2030, 5)
    assert "his lines of the fifth" in by_day[5][0] and len(by_day[4]) == 1


def test_what_the_other_reader_and_the_rust_half_take_for_a_day_is_one_here_too():
    """corpus.DAY_HEADER_RE reads days for the assembler and the writing; the Rust crates are held to it."""
    names = ["", "Saturday, ", "Sat, ", "Samstag, ", "x, ", "SATURDAY, "]
    seen = 0
    for name in names:
        for month in ("May", "may", "MAY", "September", "Mai", "Garden"):
            for day, year in ((4, 2030), (31, 2030), (30, 1999), (32, 2030)):
                line = f"## {name}{month} {day}, {year}"
                m = fmt.DAY_HEADER_RE.match(line)
                theirs = fmt._parse_day_date(m)
                assert days.day_of_heading(line) == theirs, line
                assert theirs is not None or days.unclear(line), line
                seen += theirs is not None
    assert seen > 40


@pytest.mark.parametrize("line", TABLE["unclear"])
def test_a_heading_he_may_have_meant_as_a_day_is_unclear(line):
    assert days.day_of_heading(line) is None and days.unclear(line)


@pytest.mark.parametrize("line", TABLE["clear"])
def test_one_that_is_a_day_or_clearly_his_own_words_is_not(line):
    assert not days.unclear(line)
