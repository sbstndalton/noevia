#!/usr/bin/env bash
# Brain gate (noevia#3488): fmt, clippy -D warnings, Rust tests of the touched crates, Core tests.
set -u
export CARGO_TARGET_DIR=/cache/target/brain-wire CARGO_BUILD_JOBS=8
echo "HEAD=b33fee94e3dcdda6bc5c440b25e84db0708d0c06"
echo "--- fmt"; cargo fmt --check 2>&1 | grep "^Diff in" | sed "s/:[0-9]*:$//" | sort -u; echo "FMT done"
echo "--- test"
cargo test --locked -p chat-graph-writer -p server-features -p server-projects -p chat-mirror-sched -p chat-prepare -p noevia-server --no-fail-fast 2>&1 | grep -E "^test result|FAILED|failed|error(\[|:)|panicked|^test .* FAILED" | tail -60
echo "TEST rc=${PIPESTATUS[0]}"
echo "--- clippy"
cargo clippy --locked -p chat-graph-writer -p server-features -p server-projects -p chat-mirror-sched -p chat-prepare -p noevia-server --all-targets -- -D warnings 2>&1 | grep -E "^(warning|error)|-->" | tail -40
echo "CLIPPY rc=${PIPESTATUS[0]}"
echo "--- core"
cd ../core && (npm ci --no-audit --no-fund >/dev/null 2>&1; node --test server/feature-*.test.cjs server/chat-framing.test.cjs server/routing-modes.test.cjs server/rust-chat-mirror.test.cjs 2>&1 | grep -E "^# (tests|pass|fail)|^not ok" | tail -30; echo "CORE rc=${PIPESTATUS[0]}")
echo "GATE DONE"
