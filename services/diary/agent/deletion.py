"""He deletes a message of the talk with his Diary, or a whole day of it, and it is gone from his Diary. Only ever on his own
request (/api/entries/delete): nothing here runs by itself, by age or by number.

In this order, all under the account's writer lock: the day's files without it; the same files read again, whole, and it is
in none of them; the search index; the journal, which kept every text it ever wrote. The caller deletes the whole answer
only after all of that. A reading that failed, or is shorter than what was just written, is no reading: then nothing is
called deleted, and the same request can be sent again. An id that was deleted stays known, without a word of its text, so
that nothing writes it again."""
from __future__ import annotations

import logging
import re
import sqlite3
from contextlib import closing, nullcontext
from datetime import date, datetime, timedelta, timezone
from pathlib import Path
from typing import Dict, Iterable, List, Optional, Set, Tuple

from . import corpus as fmt
from . import tenant_writer
from .corpus_store import CorpusDocument, CorpusError, StorageUnread, StoreClosed
from .days import day_of_heading, owners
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
        day_ends = rest == len(lines) or day_of_heading(lines[rest]) is not None
        head = above(start)
        if head >= 0 and fmt.SUB_HEADER_RE.match(lines[head]) and (day_ends or re.match(r"#{1,3} ", lines[rest])):
            start, head = head, above(head)
            if head >= 0 and day_ends and lines[head].startswith("## ") and day_of_heading(lines[head]) is not None:
                start = head
        text = _joined(lines[:start], lines[end + 1:])
    return text


def without_day(text: str, day: date, fallback: Optional[date]) -> str:
    """`text` without every line that the Diary shows on this day. `fallback`: the day of the file itself, None for a
    month's file. What stands under another day, or under none, stays."""
    parts: List[List[str]] = [[]]
    cut = False
    for line, whose in zip(text.split("\n"), owners(text, fallback)):
        if whose != day:
            parts[-1].append(line)
        elif line.strip() or cut:
            cut = True
            if parts[-1]:
                parts.append([])
    if not cut:
        return text
    kept: List[str] = []
    for part in parts:
        kept = _joined(kept, part).split("\n")
    out = "\n".join(kept)
    if not out.strip():
        return ""
    if _shows(out, day, fallback):
        # Lines that belonged to no day (under a "## Garden" of his in the day's own file) would now be shown on it. With
        # the day's heading above them they are what they were.
        head = next((line for line in text.split("\n") if line.startswith("## ") and day_of_heading(line) == day), None)
        out = _joined([head], out.split("\n")) if head else out
    return out


def _shows(text: str, day: date, fallback: Optional[date] = None) -> bool:
    """Whether anything but headings of its own is shown on this day."""
    return any(whose == day and line.strip() and day_of_heading(line) != day for line, whose in zip(text.split("\n"), owners(text, fallback)))


def without_note(text: str, xid: str, note: str) -> str:
    """`text` with the place under this entry's words empty again, if exactly this note stands there. Another one is his."""
    block = fmt.exchange_text(text, xid)
    if block is None or not note.strip() or fmt.split_exchange(block)[1] != fmt.escape_entry_text(note.strip()).strip():
        return text
    lines, start, end = fmt._exchange_bounds(text, xid)
    at = next(i for i in range(start + 1, end) if fmt.ASSISTANT_RE.match(lines[i]))
    return "\n".join([*lines[:at], "**Assistant:** ", "", *lines[end:]])


# ---------------- what it does not reach ----------------


UNKNOWN = "unknown"


def _last_day(moment: datetime) -> date:
    """The day it was then where the day is furthest ahead (UTC+14): nobody's calendar had a later one."""
    return (moment.astimezone(timezone.utc) + timedelta(hours=14)).date()


def written_until(databases: Iterable[Path]) -> Optional[str]:
    """A day after which nothing was written to any of these index databases, of those that are not certainly empty: never
    too early, at most a day too late. None: there is none. UNKNOWN: it cannot be told whether there is one, or of when.

    The time of the file alone could be too early: SQLite may still have the newest beside it, and a copy can carry an
    older time than what is in it. So the files beside it count, and what the database itself says about when it was
    written. It is opened as if it could not change (`immutable`): nothing is written, locked or made beside it."""
    days = []
    for path in databases:
        try:
            times = [path.stat().st_mtime]
        except (FileNotFoundError, NotADirectoryError):
            continue
        except OSError:
            return UNKNOWN
        try:
            beside = False
            for tail in ("-wal", "-journal"):
                try:
                    there = Path(f"{path}{tail}").stat()
                except FileNotFoundError:
                    continue
                times.append(there.st_mtime)
                beside = beside or there.st_size > 0
            moments = [datetime.fromtimestamp(t, timezone.utc) for t in times]
            with closing(tenant_writer.connect(path.as_uri() + "?mode=ro&immutable=1", uri=True, timeout=1)) as db:
                chunk, entry = db.execute("SELECT (SELECT max(updated_at) FROM chunks), "
                                          "(SELECT max(max(created_at, coalesce(applied_at, ''))) FROM journal)").fetchone()
                let_go = db.execute("PRAGMA freelist_count").fetchone()[0]
            if chunk is None and entry is None and not let_go and not beside:
                continue
            if chunk is not None:
                moments.append(datetime.fromisoformat(chunk).replace(tzinfo=timezone.utc))  # SQLite's datetime('now')
            if entry is not None:
                moments.append(datetime.fromisoformat(entry).astimezone())  # the service's own clock (journal.py)
            days.append(max(map(_last_day, moments)))
        except (OSError, OverflowError, ValueError, TypeError, sqlite3.Error):
            return UNKNOWN
    return max(days).isoformat() if days else None


# ---------------- the deletion ----------------


def delete(store, retrieval, ids: Iterable[str], day: date, whole_day: bool = False,
           notes: Iterable[Tuple[str, str]] = ()) -> bool:
    """The entries `ids` of `day`, or with `whole_day` everything the Diary shows on it. `notes`: [(id, text)] of entries
    that stay, whose note was made of an answer that goes. Returns when all of it is gone; raises NotDeleted otherwise,
    also in every case of doubt. True: something is left in a file of that day which the Diary shows on no day, or on
    another; it is not touched, and that has to be said."""
    ids = {x.lower() for x in ids}
    guard = getattr(store.backend, "write_transaction", nullcontext)
    with store._write_lock:
        if getattr(store, "closed", False):
            raise StoreClosed("store is closed")
        with guard():
            return _Deletion(store, retrieval, ids, day, whole_day, [(x, note) for x, note in notes if x not in ids]).run()


class _Deletion:
    def __init__(self, store, retrieval, ids, day, whole_day, notes):
        self.store, self.retrieval, self.journal = store, retrieval, store.journal
        self.ids, self.day, self.whole_day, self.notes = set(ids), day, whole_day, notes
        self.changed = False

    def fail(self, code: str, cause: Optional[BaseException] = None):
        if cause is not None:
            log.warning("a deletion was not finished: %s", describe_failure(cause))
        raise NotDeleted(code, self.changed) from cause

    # ---------------- what the Diary shows, read as the page reads it ----------------

    def documents(self) -> Tuple[List[CorpusDocument], List[CorpusDocument]]:
        """(the files of the month as the page lists them, the others to look through). A message is looked for in all of
        the Diary: he may have moved it, and a copy of it with its mark is still that message."""
        errors: list = []
        month = self.store.discover_documents(year=self.day.year, month=self.day.month, errors=errors)
        rest = [] if self.whole_day else self.store.discover_documents(errors=errors)
        if errors:
            self.fail("storageAway", errors[0])
        known = {doc.path for doc in month}
        # The names under which this service writes and reads a day by itself, listed or not.
        for kind, path, day in (("editor", self.store.editor_path(self.day), self.day.day), ("daily", self.store.daily_path(self.day), self.day.day),
                                ("monthly", self.store.month_path(self.day), None)):
            if path not in known:
                known.add(path)
                month.append(CorpusDocument(path, kind, self.day.year, self.day.month, day, path.rsplit("/", 1)[-1]))
        return month, [doc for doc in rest if doc.path not in known]

    def read(self, docs) -> Dict[str, Optional[str]]:
        paths = [doc.path for doc in docs]
        texts = self.store._read_many(paths)
        bad = next((text for text in texts if isinstance(text, Exception)), None)
        if bad is not None or len(texts) != len(paths):
            self.fail("storageAway", bad or StorageUnread())
        return dict(zip(paths, texts))

    def cut(self, doc, text: Optional[str]) -> Optional[str]:
        if not text:
            return text
        if self.whole_day:
            left = without_day(text, self.day, doc.day and date(doc.year, doc.month, doc.day))
            self.ids.update(marks(text) - marks(left))
            return left
        for xid in self.ids:
            text = without_entry(text, xid)
            if text is None:
                self.fail("byHand")
        for xid, note in self.notes:
            text = without_note(text, xid, note)
        return text

    def still_shown(self, month, texts) -> bool:
        """The month as the page gets it (corpus_store.month_text_of) and splits it (days.owners): is any of it there?"""
        order = {"editor": 0, "daily": 1, "monthly": 2}
        docs = sorted(month, key=lambda doc: (doc.day or 0, order[doc.kind], doc.path))
        shown = self.store.month_text_of(self.day.year, self.day.month, docs, [texts[doc.path] for doc in docs], include_xids=True)
        if self.whole_day:
            return _shows(shown, self.day)
        return bool(self.ids & marks(shown)) or any(self.ids & marks(text) for text in texts.values())

    # ---------------- in this order ----------------

    def run(self) -> bool:
        """Whatever goes wrong, wherever: it is not deleted, and the answer says whether it was begun."""
        try:
            return self._run()
        except (NotDeleted, StoreClosed):
            raise
        except tenant_writer.WriterBusy as exc:
            self.fail("busy", exc)
        except Exception as exc:  # noqa: BLE001
            self.fail("storageAway", exc)

    def _run(self) -> bool:
        journal = self.journal
        # A change of a neighbour's entry that still waits would bring the note back that goes now.
        if any(journal.unapplied_exchange_edit(x) for x, _ in self.notes):
            self.store.apply_pending(force=True)
            if any(journal.unapplied_exchange_edit(x) for x, _ in self.notes):
                self.fail("storageAway")
        self.notes = [(x, text) for x, told in self.notes for text in dict.fromkeys([told, *journal.notes_of(x)])]
        month, rest = self.documents()
        docs = month + rest
        seen = self.read(docs)
        if all(text is None for text in seen.values()):  # not one file of it: is this storage there at all?
            errors: list = []
            if not self.store.discover_documents(errors=errors) or errors:
                self.fail("storageAway", errors[0] if errors else StorageUnread())
        dirty = set(journal.dirty_documents())
        if all(self.cut(doc, seen[doc.path]) == seen[doc.path] for doc in docs):  # nothing of it is there
            for doc in month:  # but the search has text of a file that is read as empty, and nobody here emptied it
                if not (seen[doc.path] or "").strip() and doc.path not in dirty and self.retrieval.holds(doc.path):
                    self.fail("storageAway", StorageUnread())
        written = set()
        for _ in range(TRIES):
            want = {doc.path: self.cut(doc, seen[doc.path]) for doc in docs}  # all of them, before the first is written
            for doc in docs:
                if want[doc.path] == seen[doc.path]:
                    continue
                journal.mark_dirty(doc.path)  # out of the search from here on
                self.changed = True
                written.add(doc.path)
                self.store._guarded_write(doc.path, lambda text, doc=doc: (self.cut(doc, text), self.cut(doc, text) != text))
            again = self.read(docs)
            if all((again[path] or "") == (want[path] or "") for path in want):
                break
            # Less than what was left there is a reading that broke off, or none; more is somebody else's new text: once more.
            if any(want[p] and (again[p] is None or (again[p] != want[p] and want[p].startswith(again[p]))) for p in want):
                self.fail("storageAway", StorageUnread())
            seen = again
        else:
            self.fail("storageAway", StorageUnread())
        if self.still_shown(month, again):
            self.fail("stillThere")
        # The words are in no file any more. Now what else kept them: whatever fails here, it is not deleted yet.
        self.changed = True
        for path in dict.fromkeys([*written, *(doc.path for doc in month if doc.day in (self.day.day, None)), *dirty]):
            if path in again:
                _out_of_the_search(self.retrieval, path, again[path])
        journal.forget(self.ids, self.day.isoformat(), self.whole_day, [x for x, _ in self.notes])
        for path in (journal.db_path, getattr(self.store.backend, "db_path", None)):
            if path is not None:
                tenant_writer.rewrite(path)
        return self.whole_day and any((again[doc.path] or "").strip() for doc in month if doc.day == self.day.day)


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
