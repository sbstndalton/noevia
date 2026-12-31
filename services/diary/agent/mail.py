"""Several messages that waited, as one letter for the model: each with the time it was written. No text is changed."""
from __future__ import annotations

from datetime import datetime
from typing import List, NamedTuple

# What one answer takes together. What is over that waits for the next one (the caller sends it again).
MOST = 20
MOST_CHARS = 24_000


class Message(NamedTuple):
    xid: str
    text: str
    when: datetime


def _gap(seconds: float) -> str:
    minutes = round(seconds / 60)
    if minutes < 2:
        return "right after"
    if minutes < 60:
        return f"{minutes} minutes later"
    hours = round(minutes / 60)
    if hours < 24:
        return "an hour later" if hours == 1 else f"{hours} hours later"
    days = round(hours / 24)
    return "a day later" if days == 1 else f"{days} days later"


def _clock(when: datetime) -> str:
    return f"{when:%A, %B} {when.day}, {when:%H:%M}"


def letter(messages: List[Message]) -> str:
    """The messages in their order, each under a line of its own with number, time and gap. "> " before every line of
    theirs: nothing they write can pass for one of these lines, or for a note from the app."""
    out, before = [], None
    for n, m in enumerate(messages, 1):
        gap = "" if before is None else f", {_gap(max(0.0, (m.when - before).total_seconds()))}"
        out.append(f"[Message {n} of {len(messages)}, written {_clock(m.when)}{gap}]\n" + "\n".join(f"> {line}".rstrip() for line in m.text.strip().splitlines()))
        before = m.when
    return "\n\n".join(out)


def room(template: str, count: int) -> str:
    """The note about the length, which grows with what there is to answer."""
    low = min(140, 40 + 20 * count)
    return template.replace("{low}", str(low)).replace("{high}", str(low + 40 + min(100, 15 * count)))


def cap(tokens: int, count: int) -> int:
    """The answer's length limit: a quarter more for every further message, twice as much at most."""
    return min(2 * tokens, tokens + tokens // 4 * (count - 1))


def fitting(messages: List[Message]) -> List[Message]:
    """The newest one always, and the oldest of the others for as long as there is room."""
    if not messages:
        return []
    *others, last = messages
    kept, size = [], len(last.text)
    for m in others[:MOST - 1]:
        size += len(m.text)
        if size > MOST_CHARS:
            break
        kept.append(m)
    return [*kept, last]
