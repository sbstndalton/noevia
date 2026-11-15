# model-folder-sync

noevia-core's model folder sync (`server/model-folder-sync.cjs`, started by `server/index.cjs` when
`MODEL_LOADER_URL` is set) as Rust over a synchronous `Host`: new model files are registered with safe
defaults and the presets reloaded once, refused files are remembered in `model-folder-sync.json`, a busy
engine or a refused maintenance hold defers the scan. Nothing calls this crate yet; the front's host is
`bins/noevia-server/src/folder_sync.rs` behind `NOEVIA_RUST_FOLDER_SYNC` (off).

## Oracle

`tests/record.cjs` drives the pinned core module (sha256 checked) over 28 hand scenarios and 300 seeded
ones; `tests/node_replay.rs` replays every case through `tests/common/mod.rs`'s scripted host and compares
the reports, the host calls in order, the log lines and the state file. `tests/rules.rs` ports core's
`model-folder-sync.test.cjs` case by case.

Record on the builder (never on MS02):

```
git -C ~/noevia-work/noevia-core worktree add --detach ~/noevia-work/wt/<name>-core-ref origin/main
~/bin/n5run --with ~/noevia-work/wt/<name>-core-ref --pull -- 'NOEVIA_CORE_CHECKOUT=/home/sebastian/noevia-work/wt/<name>-core-ref node crates/model-folder-sync/tests/record.cjs > crates/model-folder-sync/tests/fixtures/node-folder-sync.v1.json'
~/bin/n5run -- 'MODEL_FOLDER_SYNC_ORACLE_REQUIRED=1 cargo test -p model-folder-sync'
```

## Named differences

See the crate documentation (`src/lib.rs`): non-string stems, non-string state entries, `stop()`
during a scan (Node re-arms its timer), and a stem listed twice in one answer (registered once; Node's
second register is refused and remembers a model it has just set up; the recorder hands Node the
de-duplicated listing).
