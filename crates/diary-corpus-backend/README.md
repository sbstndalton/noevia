# diary-corpus-backend

The Diary's corpus storage for tenants that are not on app-managed storage, ported from
noevia-services `diary/agent/` (pinned in `tests/oracle-services.ref`):

| Python | Rust |
|---|---|
| `storage.py` `CorpusBackend`, `create_backend` | `CorpusBackend` trait, `factory::backend_spec` |
| `dedicated_storage.py` `tenant_volume`, `check_volume` | `volume` |
| `local_storage.py` `LocalCorpusBackend` | `LocalBackend` |
| `diary_migration.py` `snapshot`, `corpus_settings`, `LegacyWriteGuard` | `snapshot`, `guard` |
| `managed_storage.py` `safe_key` | `snapshot::safe_key` |

The WebDAV and S3 corpus backends are not ported yet (track R17 steps c and d).

**Inert.** Nothing selects this crate. The binary `diary-corpus-backend json-v1` is the leaf the
Python Diary calls only with `DIARY_CORPUS_BACKEND_IMPL=rust` (default `python`); the Rust Diary
process does not link it yet.

**Proof.** `tests/generate_fixtures.py` runs the pinned Python on synthetic tenants in temporary
directories (volumes, symlinks, escapes, permissions-free error paths, listings with fixed
times, import listings at and over every limit, the write guard's lock order) and
`tests/differential.rs` replays the recording. CI (`.github/workflows/diary-corpus-backend.yml`)
records afresh, replays the fresh recording, then requires the committed one to equal it.
Python's path handling is reproduced step for step (`realpath`: CPython 3.12's
`posixpath.realpath(strict=False)` and `Path.resolve()`, pathlib's `mkdir(parents=True)` error
precedence, `tempfile.mkstemp`'s mode 0600 and name alphabet), because "inside the corpus root"
is decided on those results.

## Named differences
- **D3** One write lock per backend instead of one per resolved path (stricter).
- **D4** A file name that is not UTF-8 is refused (`UnicodeEncodeError`); Python carries it as
  surrogate escapes.
- **D5** `DIARY_LOCAL_VOLUMES` JSON that Python reads but serde_json does not (`NaN`,
  `Infinity`, integers beyond 64 bits) makes the configuration invalid; with both an invalid
  entry and a symlink-loop root present, the error raised can differ (key order, not file order).
- **D6** A `corpus.backend` that is a list or object is refused with a fixed message (Python
  reports its `str()`); `factory::BackendSpec::open_local` refuses a non-string root or identity
  and a reader uid that is not a non-negative 32-bit integer (Python passes them on).
- **D7** `float()` of a configuration string accepts ASCII digits only (Python also reads other
  Unicode decimal digits); `~user` roots are refused (`~` and `~/` use `HOME`).
- `repr()` in messages treats unassigned code points as printable (Python escapes them).
