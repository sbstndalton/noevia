"""Where a day begins in a Diary file, and whose each line is. One rule for everything here that reads days and for the
deletion; the page has it as `dayOfHeading` and `splitDays` (web/src/shared/diary-data.ts). Both are held to one table,
web/tests/fixtures/day-headings.json."""
from __future__ import annotations

import re
from datetime import date
from typing import List, Optional

_MONTHS = ("January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December")
# A date, a weekday before it if there is one, and a title after a dash, a colon, a comma or in brackets. A heading that only
# mentions a date begins no day.
_DAY = re.compile(r"(?:#{1,2}) +(?:(?:Mon|Tues|Wednes|Thurs|Fri|Satur|Sun)day,? +)?"
                  r"(?:([0-9]{4})-([0-9]{2})-([0-9]{2})|(" + "|".join(_MONTHS) + r") ([0-9]{1,2}), ([0-9]{4}))"
                  r"(?=[ \t\r]*$|[ \t]*[\u2014\u2013:,(]|[ \t]+-[ \t])")
_ANY_DATE = re.compile(r"\b([0-9]{4})-([0-9]{2})-([0-9]{2})\b|\b(" + "|".join(_MONTHS) + r") ([0-9]{1,2}), ([0-9]{4})\b")


def _day(m) -> Optional[date]:
    try:
        if m[1]:
            return date(int(m[1]), int(m[2]), int(m[3]))
        return date(int(m[6]), _MONTHS.index(m[4]) + 1, int(m[5]))
    except ValueError:
        return None


def day_of_heading(line: str) -> Optional[date]:
    """The day this line begins, or None."""
    m = _DAY.match(line)
    return m and _day(m)


def _mentions_a_day(line: str) -> bool:
    m = _ANY_DATE.search(line)
    return bool(m and _day(m))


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
