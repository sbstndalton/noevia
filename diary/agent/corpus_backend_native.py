"""Opt-in adapter for diary-corpus-backend (noevia-rs crates/diary-corpus-backend).

With DIARY_CORPUS_BACKEND_IMPL=rust (default python) the local corpus backend's file operations
(LocalCorpusBackend) and the dedicated-volume configuration check (tenant_volume) run in the Rust
leaf. Its replies are mapped back to the exceptions the Python raises (OSError subclasses by errno,
ValueError, StorageUnavailable, RuntimeError, StoreClosed). A failed or malformed leaf call, and a
file name the leaf cannot carry (not UTF-8), is LeafUnavailable: never a silent Python fallback.
Leaf capacity: a read reply above 8 MiB (files of about 6 MiB) and a write above 4 MiB of request
(about 3 MiB of data) are LeafUnavailable.
"""
import base64
import os

from .leaf_native import LeafUnavailable, call, selected

SELECTOR = 'DIARY_CORPUS_BACKEND_IMPL'
DEFAULT_BIN = '/usr/local/bin/diary-corpus-backend'


def enabled():
    return selected(SELECTOR)


def _error(err):
    if not isinstance(err, dict):
        return LeafUnavailable('Diary leaf reply is malformed')
    kind, message = err.get('type'), err.get('message')
    if kind == 'OSError' and isinstance(err.get('errno'), int):
        errno = err['errno']
        # OSError(errno, ...) picks the subclass (FileNotFoundError, IsADirectoryError, ...).
        return OSError(errno, os.strerror(errno), err.get('filename'), None, err.get('filename2'))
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
    reply = call(DEFAULT_BIN, payload)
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
    """A get/get_bounded reply as (bytes or None, version or None)."""
    try:
        data = value['b64']
        return (None if data is None else base64.b64decode(data, validate=True)), value['version']
    except (TypeError, KeyError, ValueError):
        raise LeafUnavailable('Diary leaf reply is malformed') from None


def encode(data):
    return base64.b64encode(bytes(data)).decode('ascii')
