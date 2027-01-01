#!/usr/bin/env bash
set -euo pipefail

# H63 Option C frame-host mutating-method Origin + Sec-Fetch-Site CSRF hardening
# verification runner (remote Linux build host only — never run cargo/rustc on Darwin).
if [[ "$(uname -s)" == "Darwin" ]]; then
  echo "FAIL: refusing to run cargo/rustc on Darwin; run on the remote Linux build host" >&2
  exit 1
fi

EXPECTED_HEAD="${EXPECTED_HEAD:-}"
ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
cd "$ROOT_DIR"

export NOEVIA_RUST_CANON=0

echo "HOST=$(hostname)"
echo "DATE_UTC=$(date -u +%Y-%m-%dT%H:%M:%SZ)"
ACTUAL_HEAD="$(git rev-parse HEAD 2>/dev/null || echo 'no-git')"
echo "ACTUAL_HEAD=$ACTUAL_HEAD"
if [[ -n "$EXPECTED_HEAD" ]]; then
  echo "EXPECTED_HEAD=$EXPECTED_HEAD"
  if [[ "$ACTUAL_HEAD" == "no-git" ]]; then
    echo "ACTUAL_HEAD=no-git (tar-staged; relying on SHA-256)"
  elif [[ "$ACTUAL_HEAD" != "$EXPECTED_HEAD" ]]; then
    echo "FAIL: HEAD mismatch ($ACTUAL_HEAD != $EXPECTED_HEAD)" >&2
    exit 1
  fi
fi

BRIDGE_RS="rs/bins/noevia-server/src/t3_bridge.rs"
SELF_SH="run-h63-noevia.sh"

echo "=== SHA-256 of modified files ==="
sha256sum "$BRIDGE_RS" "rs/Cargo.toml" "rs/Cargo.lock" "$SELF_SH"

BACKUP="$(mktemp)"
restore_bridge() {
  if [[ "$ACTUAL_HEAD" != "no-git" ]]; then
    git checkout -- "$BRIDGE_RS"
  else
    cp -f "$BACKUP" "$BRIDGE_RS"
  fi
}
trap 'restore_bridge; rm -f "$BACKUP"' EXIT
cp -f "$BRIDGE_RS" "$BACKUP"
ORIG_SHA="$(sha256sum "$BRIDGE_RS" | awk '{print $1}')"

run_clean_pre() {
  echo "=== Running clean pre-fault t3_bridge::tests (NOEVIA_RUST_CANON=$NOEVIA_RUST_CANON) ==="
  (
    cd rs
    NOEVIA_RUST_CANON=0 cargo test -p noevia-server --lib t3_bridge::tests
  )
}

run_clean_final() {
  echo "=== Running final clean cargo suite + scoped Clippy (NOEVIA_RUST_CANON=$NOEVIA_RUST_CANON) ==="
  (
    cd rs
    NOEVIA_RUST_CANON=0 cargo test -p noevia-server --lib t3_bridge::tests
    NOEVIA_RUST_CANON=0 cargo test -p noevia-server --lib bearer::tests
    NOEVIA_RUST_CANON=0 cargo test -p noevia-server --test egress_chokepoint
    echo "=== Running scoped Clippy check on H63 target file ==="
    local clippy_out
    set +e
    clippy_out="$(NOEVIA_RUST_CANON=0 cargo clippy -p noevia-server --lib --test egress_chokepoint --message-format=short -- -A clippy::result_unit_err -A clippy::mem_replace_option_with_some -A clippy::useless_conversion 2>&1)"
    local clippy_rc=$?
    set -e
    if [[ "$clippy_rc" -ne 0 ]]; then
      printf '%s\n' "$clippy_out" | tail -n 80
      echo "FAIL: Clippy failed with exit=$clippy_rc" >&2
      exit 1
    fi
    if printf '%s\n' "$clippy_out" | grep -E '(t3_bridge\.rs)(:[0-9]+)*: (warning|error)(\[|:)'; then
      echo "FAIL: Clippy emitted warning/error in t3_bridge.rs" >&2
      exit 1
    fi
    echo "PASS: zero Clippy warnings/errors in t3_bridge.rs"
  )
}

plant_and_verify_red() {
  local label="$1"
  local needle="$2"
  local replacement="$3"
  echo "=== Planted fault: $label ==="
  restore_bridge
  python3 - "$BRIDGE_RS" "$needle" "$replacement" <<'PY'
import sys
path, needle, replacement = sys.argv[1], sys.argv[2], sys.argv[3]
data = open(path, "r", encoding="utf-8").read()
count = data.count(needle)
print(f"ANCHOR_COUNT={count}")
if count != 1:
    raise SystemExit(f"Expected exactly 1 match for {needle!r}, found {count}")
open(path, "w", encoding="utf-8").write(data.replace(needle, replacement, 1))
PY
  touch "$BRIDGE_RS"
  local test_out
  set +e
  test_out="$(cd rs && NOEVIA_RUST_CANON=0 cargo test -p noevia-server --lib t3_bridge::tests::option_c_frame_mutating_origin_and_sec_fetch_site_csrf 2>&1)"
  local rc=$?
  set -e
  printf '%s\n' "$test_out"
  restore_bridge
  touch "$BRIDGE_RS"
  local restored_sha
  restored_sha="$(sha256sum "$BRIDGE_RS" | awk '{print $1}')"
  if [[ "$restored_sha" != "$ORIG_SHA" ]]; then
    echo "FAIL: SHA-256 restore mismatch after $label ($restored_sha != $ORIG_SHA)" >&2
    exit 1
  fi
  if [[ "$rc" -eq 0 ]]; then
    echo "FAIL: Planted fault $label unexpectedly PASSED (expected RED)" >&2
    exit 1
  fi
  if ! printf '%s\n' "$test_out" | grep -q 'test result: FAILED'; then
    echo "FAIL: Planted fault $label did not report test result: FAILED (possible compile/filter error)" >&2
    exit 1
  fi
  echo "PASS (RED confirmed + restored byte-identical): $label (exit=$rc)"
}

run_clean_pre

plant_and_verify_red \
  "FAULT1_RED_disable_mutating_origin_check" \
  '    if !is_ws
        && !matches!(*req.method(), Method::GET | Method::HEAD)
        && (!header_origin_equals(req.headers(), frame_origin, true)
            || !sec_fetch_site_same_origin_or_absent(req.headers()))
    {' \
  '    if !is_ws
        && !matches!(*req.method(), Method::GET | Method::HEAD)
        && (false
            || !sec_fetch_site_same_origin_or_absent(req.headers()))
    {'

plant_and_verify_red \
  "FAULT2_RED_disable_mutating_sec_fetch_site_check" \
  '    if !is_ws
        && !matches!(*req.method(), Method::GET | Method::HEAD)
        && (!header_origin_equals(req.headers(), frame_origin, true)
            || !sec_fetch_site_same_origin_or_absent(req.headers()))
    {' \
  '    if !is_ws
        && !matches!(*req.method(), Method::GET | Method::HEAD)
        && (!header_origin_equals(req.headers(), frame_origin, true)
            || false)
    {'

echo "=== Restored SHA-256 verification ==="
RESTORED_SHA="$(sha256sum "$BRIDGE_RS" | awk '{print $1}')"
echo "ORIG_SHA=$ORIG_SHA"
echo "RESTORED_SHA=$RESTORED_SHA"
printf '%s  %s\n' "$ORIG_SHA" "$BRIDGE_RS" | sha256sum -c -
if [[ "$RESTORED_SHA" != "$ORIG_SHA" ]]; then
  echo "FAIL: Final SHA-256 mismatch ($RESTORED_SHA != $ORIG_SHA)" >&2
  exit 1
fi

run_clean_final

echo "H63_ALL_CHECKS_PASS"
echo "H63_RC=0"
