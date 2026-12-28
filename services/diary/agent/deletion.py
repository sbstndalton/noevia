"""He deletes a message of the talk with his Diary, or a whole day of it, and it is really gone. Only ever on his own
request (/api/entries/delete): nothing here runs by itself, by age or by number.

In this order, all under the account's writer lock: the day's files without it; the same files read again, whole, and it is
in none of them; the search index; the journal, which kept every text it ever wrote. The caller deletes the whole answer
only after all of that. A reading that failed, or is shorter than what was just written, is no reading: then nothing is
called deleted, and the same request can be sent again. An id that was deleted stays known, without a word of its text, so
that nothing writes it again."""
from __future__ import annotations

import logging
from contextlib import nullcontext
from datetime import date
from typing import Dict, Iterable, List, Optional, Set, Tuple

from . import corpus as fmt
from . import tenant_writer
from .corpus_store import CorpusError, StorageUnread, StoreClosed, _heading_date
from .retrieval import ReindexPlan
from .streaming import describe_failure

log = logging.getLogger(__name__)
TRIES = 4


class NotDeleted(CorpusError):
    """It is not deleted, or nobody can say. `changed`: a file may be another one by now, so it has to be finished."""

    def __init__(self, code: str, changed: bool):
        super().__init__("The deletion was not finished")
        self.code, self.changed = code, changed


# ---------------- the text of a file ----------------


def marks(text: Optional[str]) -> Set[str]:
    """The ids of all entries in it, however their hidden mark is spelled."""
    return {m["xid"].lower() for m in fmt.MARKER_RE.finditer(text or "")}


def _joined(before: List[str], after: List[str]) -> str:
    """Two parts of a file that stand together now, one empty line between them."""
    before, after = list(before), list(after)
    while before and not before[-1].strip():
        before.pop()
    while after and not after[0].strip():
        after.pop(0)
    if not after:
        return "\n".join(before) + "\n" if before else ""
    return "\n".join([*before, *([""] if before else []), *after])


def without_entry(text: str, xid: str) -> Optional[str]:
    """`text` without this entry, and without the headings that stood over nothing else. Not a character of anything else
    changes but blank lines where it stood. None: it is there in a shape nobody can cut out safely (changed by hand)."""
    while xid in marks(text):
        bounds = fmt._exchange_bounds(text, xid)
        if bounds is None or bounds[0][bounds[2]].strip() != f"<!-- xid:{xid} -->":
            return None
        lines, start, end = bounds

        def above(at: int) -> int:
            return next((i for i in range(at - 1, -1, -1) if lines[i].strip()), -1)
        rest = next((i for i in range(end + 1, len(lines)) if lines[i].strip()), len(lines))
        day_ends = rest == len(lines) or _heading_date(lines[rest].strip()) is not None
        head = above(start)
        if head >= 0 and fmt.SUB_HEADER_RE.match(lines[head]) and (day_ends or fmt.SUB_HEADER_RE.match(lines[rest])):
            start, head = head, above(head)
            if head >= 0 and day_ends and fmt.DAY_HEADER_RE.match(lines[head]):
                start = head
        text = _joined(lines[:start], lines[end + 1:])
    return text


def without_day(text: str, day: date, whole: bool) -> str:
    """`text` without everything of this day. `whole`: the file belongs to the day, so what stands above the first
    heading with a date is the day's too. What stands under the date of another day stays."""
    current: Optional[date] = day if whole else None
    parts: List[List[str]] = [[]]
    cut = False
    for line in text.split("\n"):
        current = _heading_date(line.strip()) or current
        if current != day:
            parts[-1].append(line)
        else:
            cut = True
            if parts[-1]:
                parts.append([])
    if not cut:
        return text
    kept: List[str] = []
    for part in parts:
        kept = _joined(kept, part).split("\n")
    out = "\n".join(kept)
    return out if out.strip() else ""


def without_note(text: str, xid: str, note: str) -> str:
    """`text` with the place under this entry's words empty again, if exactly this note stands there. Another one is his."""
    block = fmt.exchange_text(text, xid)
    if block is None or not note.strip() or fmt.split_exchange(block)[1] != fmt.escape_entry_text(note.strip()).strip():
        return text
    lines, start, end = fmt._exchange_bounds(text, xid)
    at = next(i for i in range(start + 1, end) if fmt.ASSISTANT_RE.match(lines[i]))
    return "\n".join([*lines[:at], "**Assistant:** ", "", *lines[end:]])


# ---------------- the deletion ----------------


def delete(store, retrieval, ids: Iterable[str], day: date, whole_day: bool = False,
           notes: Iterable[Tuple[str, str]] = ()) -> None:
    """The entries `ids` of `day`, or with `whole_day` everything of it. `notes`: [(id, text)] of entries of the same day
    that stay, whose note was made of an answer that goes. Returns when all of it is gone; raises NotDeleted otherwise.
    No other day's text is touched, in whichever file it stands."""
    ids, notes = {x.lower() for x in ids}, [(x, note) for x, note in notes if x not in ids]
    guard = getattr(store.backend, "write_transaction", nullcontext)
    with store._write_lock:
        if getattr(store, "closed", False):
            raise StoreClosed("store is closed")
        with guard():
            _delete(store, retrieval, set(ids), day, whole_day, notes)


def _delete(store, retrieval, ids, day, whole_day, notes) -> None:
    journal, month = store.journal, store.month_path(day)
    paths = list(dict.fromkeys((store.editor_path(day), store.daily_path(day), month)))
    changed = False

    def fail(code: str, cause: Optional[BaseException] = None):
        if cause is not None:
            log.warning("a deletion was not finished: %s", describe_failure(cause))
        raise NotDeleted(code, changed) from cause

    def read() -> Dict[str, Optional[str]]:
        try:
            return {path: store.backend.get_text(path)[0] for path in paths}
        except Exception as exc:  # noqa: BLE001 - whatever it is: nobody can say what stands there
            fail("storageAway", exc)

    def cut(path: str, text: Optional[str]) -> Optional[str]:
        if text is None:
            return None
        if whole_day:
            left = without_day(text, day, path != month)
            ids.update(marks(text) - marks(left))
            return left
        for xid in ids:
            text = without_entry(text, xid)
            if text is None:
                fail("byHand")
        for xid, note in notes:
            text = without_note(text, xid, note)
        return text

    # A change of a neighbour's entry that still waits would bring the note back that goes now.
    if any(journal.unapplied_exchange_edit(x) for x, _ in notes):
        store.apply_pending(force=True)
        if any(journal.unapplied_exchange_edit(x) for x, _ in notes):
            fail("storageAway")
    notes = [(x, text) for x, told in notes for text in dict.fromkeys([told, *journal.notes_of(x)])]
    seen = read()
    if all(text is None for text in seen.values()):  # not one of the day's files: is this storage there at all?
        errors: list = []
        if not store.discover_documents(errors=errors) or errors:
            fail("storageAway", errors[0] if errors else StorageUnread())
    for _ in range(TRIES):
        want = {path: cut(path, text) for path, text in seen.items()}  # all of them, before the first is written
        for path in paths:
            if want[path] == seen[path]:
                continue
            journal.mark_dirty(path)  # out of the search from here on
            changed = True
            try:
                store._guarded_write(path, lambda text, path=path: (cut(path, text), cut(path, text) != text))
            except NotDeleted:
                raise
            except Exception as exc:  # noqa: BLE001
                fail("storageAway", exc)
        again = read()
        if all((again[path] or "") == (want[path] or "") for path in paths):
            break
        # Less than what was left there is a reading that broke off, or none; more is somebody else's new text: once more.
        if any(want[path] and (again[path] is None or (again[path] != want[path] and want[path].startswith(again[path]))) for path in paths):
            fail("storageAway", StorageUnread())
        seen = again
    else:
        fail("storageAway", StorageUnread())
    # The words are in none of the day's files. Now what else kept them.
    changed = True
    try:
        for path in paths:
            _out_of_the_search(retrieval, path, again[path])
        journal.forget(ids, day.isoformat(), whole_day, [x for x, _ in notes])
    except Exception as exc:  # noqa: BLE001
        fail("storageAway", exc)
    for path in (journal.db_path, getattr(store.backend, "db_path", None)):
        try:
            if path is not None:
                tenant_writer.rewrite(path)
        except Exception as exc:  # noqa: BLE001 - what goes from here on is overwritten anyway (tenant_writer.connect)
            log.warning("a database was not written anew after a deletion: %s", describe_failure(exc))


def _out_of_the_search(retrieval, path: str, text: Optional[str]) -> None:
    """Nothing of `path` stays in the index but what stands in `text`. No engine is asked: what is new waits for its run."""
    if not retrieval.holds(path):
        return
    try:
        plan = retrieval.prepare_reindex(path, text, embed="later")
        retrieval.apply_reindex(plan)
        if retrieval.hashes(path) <= {row[3] for row in plan.rows}:
            return
    except Exception as exc:  # noqa: BLE001
        log.warning("a file leaves the search whole after a deletion: %s", describe_failure(exc))
    retrieval.apply_reindex(ReindexPlan(path, [], {}, True))
