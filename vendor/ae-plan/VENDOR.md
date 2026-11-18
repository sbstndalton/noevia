# ae-plan (vendored, not edited)

The autoengine planner, owned by the B50 thread (autoengine repository, not on GitHub). Noevia only runs its binary
(`bins/noevia-server` autoengine_tune.rs through `crates/autoengine-link`); nothing here is changed in this repository.
To update: take the next bundle B50 posts in agents/inbox.md, check its SHA256SUMS, replace this directory's files
with the tarball's `rust/ae-plan/` and the bundle's `rules.json` / `ms02-hw-gpu0.json`, and update the table below.

| file | sha256 | source |
|---|---|---|
| ae-plan-src-2c097963.tar.gz | 5afc5739953c8a8170e2c6893b270a861800c66b2db384a1f73e63f4ae5f7f4b | autoengine commit 2c097963 (single-GPU planning fix), git archive of rust/ae-plan + rules.json, gzip -n |
| share/rules.json | b69784e7e09f44ad49ed62be10c831a64435d4d2933865d52f97a1d6f07b655a | the planner's `--rules` |
| share/ms02-hw-gpu0.json | 1535d15e91684b726a574c9671683615a256d27563dd22ba3ec02513dd35e945 | the planner's `--hw` for the production engine (GPU0 only) |

`SHA256SUMS` lists every vendored file (generated from the bundle after `sha256sum -c` of B50's SHA256SUMS); the web
image build checks it before compiling.

Excluded from the workspace (root Cargo.toml `exclude`) and built with its own `Cargo.lock`: its `serde_json`
`preserve_order` feature must not reach the workspace's crates. The web image builds it
in its own stage (`cargo build --release --locked --manifest-path vendor/ae-plan/Cargo.toml`) and installs the
binary as `/opt/autoengine/ae-plan` and `share/` as `/opt/autoengine/share/`.
