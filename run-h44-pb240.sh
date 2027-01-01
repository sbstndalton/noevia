#!/usr/bin/env bash
# Linux build-host runner for P0 pb240 hotfix (H44): bearer + egress_chokepoint invariants.
# NEVER run on macOS.
set -euo pipefail

if [[ "$(uname -s)" == "Darwin" ]]; then
  echo "ERROR: refusing to run H44 Rust builds/tests on macOS. Run on the Linux build host." >&2
  exit 2
fi

ROOT="$(cd "$(dirname "$0")" && pwd)"
cd "$ROOT"

export NOEVIA_RUST_CANON=0

BASE_HEAD="154d0e88ea4eca91bd8e1327088fc30702c94d68"
EXPECTED_CODE_LIGHTS_SHA="dd12cd797560de18085cc2e7ca1eea0c5784dbd905aa0b0391b12fda9a732f6d"
EXPECTED_EGRESS_TEST_SHA="d682be3e4b12d5d4b9270e09a2e286bf3bf46a778205cdd346d270d46dcc58e6"

HOST="$(hostname)"
ACTUAL_HEAD="$(git rev-parse HEAD 2>/dev/null || echo 'no-git')"
EXPECTED_HEAD="${EXPECTED_HEAD:-$ACTUAL_HEAD}"

echo "=== H44 PB240 BUILD HOST & METADATA ==="
echo "HOST=$HOST"
echo "BASE_HEAD=$BASE_HEAD"
echo "EXPECTED_HEAD=$EXPECTED_HEAD"
echo "ACTUAL_HEAD=$ACTUAL_HEAD"
echo "NOEVIA_RUST_CANON=$NOEVIA_RUST_CANON"
date -u

if [[ "$ACTUAL_HEAD" != "no-git" && "$ACTUAL_HEAD" != "$EXPECTED_HEAD" ]]; then
  echo "ERROR: HEAD mismatch (expected $EXPECTED_HEAD, got $ACTUAL_HEAD)" >&2
  exit 2
fi

sha_of() {
  if command -v sha256sum >/dev/null 2>&1; then
    sha256sum "$1" | awk '{print $1}'
  else
    shasum -a 256 "$1" | awk '{print $1}'
  fi
}

check_sha() {
  local file="$1"
  local expected="$2"
  local actual
  actual="$(sha_of "$file")"
  echo "SHA256 $file = $actual"
  if [[ "$actual" != "$expected" ]]; then
    echo "ERROR: SHA-256 mismatch for $file (expected $expected, got $actual)" >&2
    exit 2
  fi
}

echo "=== H44 PB240 SHA-256 VERIFICATION ==="
check_sha "rs/bins/noevia-server/src/code_lights.rs" "$EXPECTED_CODE_LIGHTS_SHA"
check_sha "rs/bins/noevia-server/tests/egress_chokepoint.rs" "$EXPECTED_EGRESS_TEST_SHA"
echo "SHA256 rs/crates/autorouter/src/t3_bridge_allowlist.rs = $(sha_of "rs/crates/autorouter/src/t3_bridge_allowlist.rs")"

echo "=== 1/6: cargo test -p noevia-server --lib bearer::tests ==="
(cd rs && cargo test -p noevia-server --lib bearer::tests)

echo "=== 2/6: cargo test -p noevia-server --test egress_chokepoint ==="
(cd rs && cargo test -p noevia-server --test egress_chokepoint)

echo "=== 3/6: cargo test -p noevia-server --lib code_lights ==="
(cd rs && cargo test -p noevia-server --lib code_lights)

echo "=== 4/6: cargo test -p autorouter --lib t3_bridge_allowlist ==="
(cd rs && cargo test -p autorouter --lib t3_bridge_allowlist)

echo "=== 5/6: cargo test -p autorouter --bin noevia-t3-bridge-filter ==="
(cd rs && cargo test -p autorouter --bin noevia-t3-bridge-filter)

echo "=== 6/6: cargo clippy -p noevia-server -p autorouter --lib --bins -- -D warnings ==="
(cd rs && cargo clippy -p noevia-server -p autorouter --lib --bins -- -D warnings)

echo "H44_PB240_ALL_CHECKS_PASS"
