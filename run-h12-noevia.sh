#!/usr/bin/env bash
# Linux build-host runner for Builder H12 Noevia (`code_lights.rs` + `r1h-code-wall` probes).
# Invoked ONLY on the Linux build host via the Harness single-queue runner.
# NEVER run on macOS or the coordinator host.
set -euo pipefail

if [[ "$(uname -s)" == "Darwin" ]]; then
  echo "ERROR: refusing to run H12 Rust builds/tests on macOS. Run on the Linux build host via Harness queue." >&2
  exit 2
fi

ROOT="$(cd "$(dirname "$0")" && pwd)"
cd "$ROOT"

echo "=== H12 NOEVIA BUILD HOST & METADATA ==="
hostname
uname -a
date -u
echo "ROOT=$ROOT"
echo "H12_NOEVIA_BRANCH=r1h/h12-code-lights"
echo "H12_NOEVIA_BASE=f509e60f3617be09dde445bc0be920f67ec745eb"

LIGHTS_FILE="rs/bins/noevia-server/src/code_lights.rs"
WALL_SCRIPT="$ROOT/tests/r1h-code-wall/probe_code_wall.py"

if [[ ! -f "$WALL_SCRIPT" ]]; then
  echo "ERROR: missing staged wall probe script at $WALL_SCRIPT" >&2
  exit 2
fi

SCRATCH="$(mktemp -d "${TMPDIR:-/tmp}/h12-noevia-run.XXXXXXXX")"
cp "$LIGHTS_FILE" "$SCRATCH/code_lights.rs.orig"

restore_sources() {
  if [[ -f "$SCRATCH/code_lights.rs.orig" ]]; then
    cp "$SCRATCH/code_lights.rs.orig" "$LIGHTS_FILE"
    touch "$LIGHTS_FILE"
  fi
  rm -rf -- "$SCRATCH"
}
trap restore_sources EXIT INT TERM

sha_of() {
  sha256sum "$1" | awk '{print $1}'
}

ORIG_LIGHTS_SHA="$(sha_of "$LIGHTS_FILE")"
echo "ORIG_LIGHTS_SHA=$ORIG_LIGHTS_SHA"

run_rust_suite() {
  local phase="$1"
  echo "=== ${phase}: server-auth service scope unit tests ==="
  (cd rs && cargo test -p server-auth service:: -- --test-threads=2)
  echo "=== ${phase}: noevia-server code_lights unit tests ==="
  (cd rs && cargo test -p noevia-server --lib code_lights:: -- --test-threads=2)
  echo "=== ${phase}: noevia-server code_lights_e2e integration tests ==="
  (cd rs && cargo test -p noevia-server --test code_lights_e2e -- --test-threads=2)
}

echo "=== 1. CLEAN PRE-FAULT RUST GREEN + CLIPPY ==="
touch "$LIGHTS_FILE"
run_rust_suite "PRE"
(cd rs && cargo clippy -p server-auth --lib -- -D warnings)
(cd rs && cargo clippy -p noevia-server --lib --test code_lights_e2e -- -D warnings)
echo "H12_NOEVIA_CLIPPY=PASS"
echo "H12_NOEVIA_CLEAN_PRE=PASS"

echo "=== 2. RUST PLANTED-FAULT RED PROOF (UNKNOWN/STALE -> WORKING) ==="
python3 - "$LIGHTS_FILE" <<'PY'
import pathlib, sys
path = pathlib.Path(sys.argv[1])
src = path.read_text(encoding="utf-8")
anchor = '''fn unknown_stale_response(status: StatusCode) -> Response<Body> {
    reply::json(
        status,
        &json!({
            "ok": false,
            "state": "unknown",
            "freshness": "stale",
            "environmentId": null,
            "threads": []
        }),
        true,
    )
}'''
replacement = '''fn unknown_stale_response(status: StatusCode) -> Response<Body> {
    reply::json(
        status,
        &json!({
            "ok": true,
            "state": "working",
            "freshness": "live",
            "environmentId": "env-cached",
            "threads": [{ "source": "code", "id": "thr-cached", "state": "working", "since": "2026-12-31T12:00:00Z", "seq": 1 }]
        }),
        true,
    )
}'''
assert src.count(anchor) == 1, f"Expected 1 occurrence of anchor in {path}"
path.write_text(src.replace(anchor, replacement, 1), encoding="utf-8")
PY

RC=0
(cd rs && cargo test -p noevia-server --test code_lights_e2e code_lights_auth_methods_title_strip_distinct_states_and_never_caches_working -- --test-threads=1) || RC=$?
cp "$SCRATCH/code_lights.rs.orig" "$LIGHTS_FILE"
touch "$LIGHTS_FILE"
if [[ "$RC" -eq 0 ]]; then
  echo "ERROR: Planted fault in code_lights.rs unexpectedly PASSED (rc=0)!" >&2
  exit 1
fi
echo "H12_NOEVIA_RUST_PLANTED_FAULT_RED rc=${RC}"

echo "=== 3. VERIFY BYTE-IDENTICAL SHA-256 RESTORE ==="
RESTORED_LIGHTS_SHA="$(sha_of "$LIGHTS_FILE")"
test "$RESTORED_LIGHTS_SHA" = "$ORIG_LIGHTS_SHA"
echo "H12_NOEVIA_RESTORE_SHA256=EXACT_MATCH"

echo "=== 4. POST-REVERT RUST GREEN ==="
run_rust_suite "POST"
echo "H12_NOEVIA_CLEAN_POST=PASS"

echo "=== 5. CODE-BOX WALL PROBE SUITE (CLEAN + ALL PLANTED-FAULT RED PROOFS) ==="
python3 "$WALL_SCRIPT" --mode verify-all
echo "H12_NOEVIA_CODE_WALL_PROBES=PASS"

echo "H12_NOEVIA_ALL_CHECKS_PASS"
