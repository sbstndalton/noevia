"""Opt-in adapter for diary-corpus-backend (noevia-rs crates/diary-corpus-backend).

With DIARY_CORPUS_BACKEND_IMPL=rust (default python) the local corpus backend's file operations
(LocalCorpusBackend) and the dedicated-volume configuration check (tenant_volume) run in the Rust
leaf. Its replies are mapped back to the exceptions the Python raises (OSError subclasses by errno,
ValueError, StorageUnavailable, RuntimeError, StoreClosed). A failed or malformed leaf call, and a
file name the leaf cannot carry (not UTF-8), is LeafUnavailable: never a silent Python fallback.
Every reply is checked for the exact shape the Python path returns.
Capacity: requests and replies up to 96 MiB, so a 64 MiB file (the import's per-file limit) passes in
base64. Deadline: 10 s per read, 60 s per write; a write the deadline cuts off is uncertain (the leaf may
have renamed its file into place, or left its `.<name>.XXXXXXXX.tmp` behind), as any LeafUnavailable is.
"""
import base64
import os

from .leaf_native import LeafUnavailable, call, selected

SELECTOR = 'DIARY_CORPUS_BACKEND_IMPL'
DEFAULT_BIN = '/usr/local/bin/diary-corpus-backend'
CAPACITY = 96 * 1024 * 1024
WRITES = frozenset({'put', 'create_directory'})


def enabled():
    return selected(SELECTOR)


def _error(err):
    if not isinstance(err, dict):
        return LeafUnavailable('Diary leaf reply is malformed')
    kind, message = err.get('type'), err.get('message')
    if not isinstance(kind, str):  # an unhashable type would raise TypeError below: permanent to the journal
        return LeafUnavailable('Diary leaf reply is malformed')
    if kind == 'OSError':
        errno, filename, filename2 = err.get('errno'), err.get('filename'), err.get('filename2')
        if type(errno) is not int or not 0 < errno < 4096 or not all(
                f is None or isinstance(f, str) for f in (filename, filename2)):
            return LeafUnavailable('Diary leaf reply is malformed')
        # OSError(errno, ...) picks the subclass (FileNotFoundError, IsADirectoryError, ...).
        if filename is None and filename2 is None:
            return OSError(errno, os.strerror(errno))
        return OSError(errno, os.strerror(errno), filename, None, filename2)
    if not isinstance(message, str):
        return LeafUnavailable('Diary leaf failed')
    if kind == 'StorageUnavailable':
        from .dedicated_storage import StorageUnavailable
        return StorageUnavailable(message)
    if kind == 'StoreClosed':
        from .corpus_store import StoreClosed
        return StoreClosed(message)
    simple = {'ValueError': ValueError, 'RuntimeError': RuntimeError, 'TypeError': TypeError,
              'NotADirectoryError': NotADirectoryError}
    if kind in simple:
        return simple[kind](message)
    return LeafUnavailable('Diary leaf failed')


def invoke(**payload):
    timeout = 60 if payload.get('op') in WRITES else 10
    reply = call(DEFAULT_BIN, payload, timeout=timeout, max_in=CAPACITY, max_out=CAPACITY)
    if not isinstance(reply, dict) or ('value' in reply) == ('error' in reply):
        raise LeafUnavailable('Diary leaf reply is malformed')
    if 'error' in reply:
        raise _error(reply['error'])
    return reply['value']


def field(value, key, kind):
    """value[key] when value is an object holding a `kind`; anything else is a malformed reply."""
    if not isinstance(value, dict) or key not in value or not isinstance(value[key], kind):
        raise LeafUnavailable('Diary leaf reply is malformed')
    return value[key]


def file_reply(value):
    """A get/get_bounded reply as (None, None) or (bytes, version str). An empty version is malformed: it
    would travel on as If-Match, be refused every time and end with the pending write quarantined."""
    try:
        data, version = value['b64'], value['version']
        if data is None and version is None:
            return None, None
        if isinstance(data, str) and isinstance(version, str) and version:
            return base64.b64decode(data, validate=True), version
    except (TypeError, KeyError, ValueError):
        pass
    raise LeafUnavailable('Diary leaf reply is malformed')


def put_reply(value):
    """A put reply as the (ok, version, status) the Python path returns: (True, version, 201 or 204) for a
    write that happened, (False, None, 412) for a refused precondition. Anything else is malformed: an
    `ok` without a version or with a status that is not a success would acknowledge a write that did not happen."""
    if isinstance(value, dict) and set(value) == {'ok', 'version', 'status'}:
        ok, version, status = value['ok'], value['version'], value['status']
        if ok is True and isinstance(version, str) and version and type(status) is int and status in (201, 204):
            return True, version, status
        if ok is False and version is None and type(status) is int and status == 412:
            return False, None, 412
    raise LeafUnavailable('Diary leaf reply is malformed')


def _number(value):
    return value is None or (isinstance(value, (int, float)) and not isinstance(value, bool))


def entries(value):
    """A list_dir reply: rows of exactly the shape the Python listing returns."""
    keys = {'name', 'path', 'etag', 'lastmod', 'is_dir'}
    if not isinstance(value, list) or not all(
            isinstance(row, dict) and set(row) == keys and isinstance(row['name'], str) and isinstance(row['path'], str)
            and (row['etag'] is None or isinstance(row['etag'], str)) and _number(row['lastmod'])
            and isinstance(row['is_dir'], bool) for row in value):
        raise LeafUnavailable('Diary leaf reply is malformed')
    return value


def volume(value):
    """A tenant_volume reply: None, or a volume with an absolute root, a str prefix and an optional uid."""
    from pathlib import PurePosixPath
    found = field(value, 'volume', (dict, type(None)))
    if found is None:
        return None
    uid = found.get('reader_uid')
    if (isinstance(found.get('root'), str) and PurePosixPath(found['root']).is_absolute()
            and isinstance(found.get('prefix'), str)
            and (uid is None or (type(uid) is int and uid >= 0))):
        return found
    raise LeafUnavailable('Diary leaf reply is malformed')


def encode(data):
    return base64.b64encode(bytes(data)).decode('ascii')
