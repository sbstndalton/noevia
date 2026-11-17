# model-folder-sync

noevia-core's model folder sync (`server/model-folder-sync.cjs`, started by `server/index.cjs` when
`MODEL_LOADER_URL` is set) as Rust over a synchronous `Host`: new model files are registered with safe
defaults and the presets reloaded once, refused files are remembered in `model-folder-sync.json`, a busy
engine or a refused maintenance hold defers the scan. Nothing calls this crate yet; the front's host is
`bins/noevia-server/src/folder_sync.rs` behind `NOEVIA_RUST_FOLDER_SYNC` (off).

## Oracle

`tests/record.cjs` drives the pinned core module (sha256 checked) over 32 hand scenarios and 300 seeded
ones; `tests/node_replay.rs` replays every case through `tests/common/mod.rs`'s scripted host and compares
the reports, the host calls in order, the log lines and the state file. `tests/rules.rs` ports core's
`model-folder-sync.test.cjs` case by case.

Record on the builder (never on MS02):

```
git -C ~/noevia-work/noevia-core worktree add --detach ~/noevia-work/wt/<name>-core-ref origin/main
~/bin/n5run --with ~/noevia-work/wt/<name>-core-ref --pull -- 'NOEVIA_CORE_CHECKOUT=/home/sebastian/noevia-work/wt/<name>-core-ref node crates/model-folder-sync/tests/record.cjs > crates/model-folder-sync/tests/fixtures/node-folder-sync.v1.json'
~/bin/n5run -- cargo test -p model-folder-sync
```

The replay (`tests/node_replay.rs`) fails without the committed fixture. CI (`.github/workflows/model-folder-sync.yml`)
records again from the core commit in `tests/oracle-core.ref` and compares bytes; after a core change to
`model-folder-sync.cjs`, move that pin and the sha256 in `record.cjs`/`node_replay.rs`, and record again.

## Named differences

See the crate documentation (`src/lib.rs`): non-string stems, non-string state entries, `stop()`
during a scan (Node re-arms its timer), a stem listed twice in one answer (registered once; Node's
second register is refused and remembers a model it has just set up; the recorder hands Node the
de-duplicated listing), and noevia#2841 items 3 and 4:

- a 404 is permanent only as the manager's own "no such file" answer (`Fault::missing_file`, read by the
  front from the manager's `detail`); any other 404 is retried at the next scan. The recorder hands Node
  such a 404 as a 503 (scenario faults without `"missing": true`), which Node treats the same way.
- a lease lost after the held write (`HoldFault::Lost`) still reports `{added, failed, error}`
  (`Report::Lost`) and logs the set-up and could-not lines before the failure line. The recorder rewrites
  Node's output for those scans into this shape from the batch Node wrote.

`bins/noevia-server/tests/folder_sync_writes.rs` drives the front's host over a scripted manager on
127.0.0.1: the manager's 404 bodies, 400/409, and a two-scan run with the state file.
