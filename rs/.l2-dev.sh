#!/usr/bin/env bash
set -u
export CARGO_TARGET_DIR=/cache/tgt-model-library CARGO_BUILD_JOBS=8
f() { grep -E "^test result|FAILED|failed|error(\[|:)|panicked|-->" | tail -${1:-25}; }
echo "--- lib model_library"
cargo test --locked -p noevia-server --lib model_library 2>&1 | f 40
echo "--- routes + config"
cargo test --locked -p noevia-server --lib routes:: 2>&1 | f 20
cargo test --locked -p noevia-server --lib config:: 2>&1 | f 10
echo "--- clippy"
cargo clippy --locked -p noevia-server --all-targets -- -D warnings 2>&1 | grep -E "^(warning|error)|-->" | tail -80
echo "GATE DONE"
