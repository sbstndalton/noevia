"""Read the native backup's durable write-ahead intent. Never infer settlement here.

The remote DAV protocol has no operation-receipt endpoint. A transport failure or
process loss therefore keeps this intent indefinitely, even if later GETs find
matching bytes. Recovery requires externally establishing that the original
remote request cannot execute again; there is deliberately no automatic reset.
"""
from pathlib import Path
import sqlite3
import time
from fastapi import HTTPException

MESSAGE = 'Diary backup settlement is uncertain. Saving and deletion remain paused.'


# SQLITE_READONLY_ROLLBACK: a read-only connection found a hot rollback journal, left by a
# writer that died inside a transaction (a crashed or killed native server), and may not roll it
# back itself.
_READONLY_ROLLBACK = 776


def _is_locked(exc):
    """SQLITE_BUSY or SQLITE_LOCKED, with their extended codes: another connection is just writing. That says nothing
    about a backup, so it is never read as an answer."""
    return (getattr(exc, 'sqlite_errorcode', None) or 0) & 0xff in (sqlite3.SQLITE_BUSY, sqlite3.SQLITE_LOCKED)


def _read(db):
    if not db.execute("SELECT 1 FROM sqlite_master WHERE type='table' AND name='meta'").fetchone():
        return False  # construction has not exposed a managed tenant to the native path
    return bool(db.execute("SELECT 1 FROM meta WHERE key='backup_effect_pending'").fetchone())


def pending(root, wait_s=1.0):
    """Is a backup of this account unsettled? Every error counts as yes, except that the file is just being written: then it is
    waited for, `wait_s` at most, and if it is still busy that is said (tenant_writer.StorageLocked), not a yes or a no."""
    path = (Path(root) / 'managed-diary.db').resolve()
    if not path.exists():
        return False
    from . import tenant_writer
    from contextlib import closing
    until = time.monotonic() + wait_s
    try:
        with closing(tenant_writer.connect(path.as_uri() + '?mode=ro', uri=True, timeout=wait_s)) as db:
            return _read(db)
    except sqlite3.Error as exc:
        if _is_locked(exc):
            raise tenant_writer.StorageLocked(Path(root).name) from None
        if getattr(exc, 'sqlite_errorcode', None) != _READONLY_ROLLBACK:
            return True
    except OSError:
        return True
    # Recover the dead writer's transaction the way any read-write open does: SQLite takes the
    # exclusive lock and restores the last committed state, so an intent that was never committed
    # is gone and a committed one stays. Without this a crash mid-write would refuse every save
    # as "backup unsettled" until something else happened to open the file read-write. The file
    # must already exist (mode=rw never creates it); only a read is issued.
    try:
        with closing(tenant_writer.connect(path.as_uri() + '?mode=rw', uri=True, timeout=max(0.0, until - time.monotonic()))) as db:
            return _read(db)
    except sqlite3.Error as exc:
        if _is_locked(exc):
            raise tenant_writer.StorageLocked(Path(root).name) from None
        return True
    except OSError:
        return True


def require_clear(root):
    from .tenant_writer import patience
    if pending(root, patience()):
        raise HTTPException(503, MESSAGE)
