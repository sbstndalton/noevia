"""Where a day begins in a Diary file, and whose each line is. One rule for everything here that reads days and for the
deletion; the page has it as `dayOfHeading` and `splitDays` (web/src/shared/diary-data.ts). Both are held to one table,
web/tests/fixtures/day-headings.json. What `corpus.DAY_HEADER_RE` takes for a day is one here too, by that same pattern:
the Rust half is held to it (rs/crates/diary-corpus-parse)."""
from __future__ import annotations

import re
from datetime import date
from typing import List, Optional

from .corpus import DAY_HEADER_RE

_MONTHS = ("January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December")
_NAMES = "|".join(_MONTHS)
# A date, before it a weekday (whole or short) or any one word with a comma, if there is one, and a title after a dash, a
# colon, a comma or in brackets. A heading that only mentions a date begins no day.
_DAY = re.compile(r"#{1,2} +(?:(?:Mon|Tue|Tues|Wed|Weds|Wednes|Thu|Thur|Thurs|Fri|Sat|Satur|Sun)(?:day)?\.?,? +|[^\W\d_]+\.?, +)?"
                  r"(?:([0-9]{4})-([0-9]{2})-([0-9]{2})|(" + _NAMES + r") ([0-9]{1,2}), ([0-9]{4}))"
                  r"(?=[ \t\r]*$|[ \t]*[\u2014\u2013:,(]|[ \t]+-[ \t])", re.I)
_ANY = r"\b([0-9]{4})-([0-9]{2})-([0-9]{2})\b|\b(" + _NAMES + r") ([0-9]{1,2}), ([0-9]{4})\b"
_ANY_DATE, _ANY_DATE_ANY_CASE = re.compile(_ANY), re.compile(_ANY, re.I)
# What a person may write for a date, in any language that uses these figures; only to see that one is meant.
_SHORT = "|".join(m[:3] + (f"(?:{m[3:]})?" if m[3:] else "") for m in _MONTHS)
_DATE_LIKE = re.compile(r"\b[0-9]{4}[-./][0-9]{1,2}[-./][0-9]{1,2}\b|\b[0-9]{1,2}[-./] ?[0-9]{1,2}[-./] ?[0-9]{2,4}\b"
                        r"|\b[^\W\d_]{3,}\.? [0-9]{1,2}(?:st|nd|rd|th)?,? [0-9]{4}\b"
                        r"|\b[0-9]{1,2}(?:\.|st|nd|rd|th|er|\u00ba)?(?: de| of)? [^\W\d_]{3,}\.?,?(?: de)? [0-9]{4}\b"
                        r"|\b(?:" + _SHORT + r")\.? [0-9]{1,2}(?:st|nd|rd|th)?\b|\b[0-9]{1,2}(?:\.|st|nd|rd|th)? (?:" + _SHORT + r")\b", re.I)


def _day(m) -> Optional[date]:
    try:
        if m[1]:
            return date(int(m[1]), int(m[2]), int(m[3]))
        return date(int(m[6]), _MONTHS.index(m[4].capitalize()) + 1, int(m[5]))
    except ValueError:
        return None


def day_of_heading(line: str) -> Optional[date]:
    """The day this line begins, or None."""
    m = _DAY.match(line)
    return m and _day(m)


def _mentions_a_day(line: str) -> bool:
    m = _ANY_DATE.search(line)
    return bool(m and _day(m))


def unclear(line: str) -> bool:
    """A heading that begins no day by the rule above, and that a person may well have meant as one: with a date, and at
    most one word beside it; or beginning with the date; or ending with it after a comma, a colon, a dash or a bracket. The
    reading has to put the lines below it somewhere. A deletion must not."""
    if not re.match(r"#{1,2} ", line) or day_of_heading(line) is not None:
        return False
    if DAY_HEADER_RE.match(line):
        return True  # a day that no calendar has, or a month nobody knows
    text = line.lstrip("#")
    m = _DATE_LIKE.search(text)
    if not m:
        return False
    before, after = text[:m.start()], text[m.end():]
    if len(re.findall(r"[^\W_]+", f"{before} {after}")) <= 1 or not re.search(r"[^\W_]", before):
        return True
    return not re.search(r"[^\W_]", after) and bool(re.search(r"[-\u2013\u2014:,;|/(\[][\s*_\"'\u201c\u201e]*$", before))


def says_a_day(line: str) -> Optional[date]:
    """The day whose date stands anywhere in this line, as far as this service can read it."""
    m = _ANY_DATE_ANY_CASE.search(line)
    return m and _day(m)


def another_day(line: str, day: date) -> bool:
    """Whether another day than this one may begin at an `unclear` heading."""
    return says_a_day(line) != day


def owners(text: str, fallback: Optional[date] = None) -> List[Optional[date]]:
    """The day of each line of `text` (split at newlines), or None. `fallback`: the day of the file itself, until a heading
    says another. An undated `## ` ends a day that a `## ` began (a month file's "## Open questions"), and none else."""
    out: List[Optional[date]] = []
    current, level = fallback, 0
    for line in text.split("\n"):
        heading = re.match(r"(#{1,2}) ", line)
        if heading:
            day = day_of_heading(line)
            if day is not None:
                current, level = day, len(heading[1])
            elif len(heading[1]) == 2 and level == 2 and not _mentions_a_day(line):
                current = None
        out.append(current)
    return out
