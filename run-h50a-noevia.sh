#!/usr/bin/env bash
set -euo pipefail

# H50a Unix-domain socket upstream transport verification runner (remote Linux build host only).
if [[ "$(uname -s)" == "Darwin" ]]; then
  echo "FAIL: refusing to run cargo/rustc on Darwin; run on the remote Linux build host" >&2
  exit 1
fi

EXPECTED_HEAD="${EXPECTED_HEAD:-}"
ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
cd "$ROOT_DIR"

export NOEVIA_RUST_CANON=0

echo "HOST=$(hostname)"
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
CHOKEPOINT_RS="rs/bins/noevia-server/tests/egress_chokepoint.rs"

echo "=== SHA-256 of target files ==="
sha256sum "$BRIDGE_RS" "$CHOKEPOINT_RS" "rs/Cargo.toml" "rs/Cargo.lock"

BACKUP="$(mktemp)"
trap 'cp -f "$BACKUP" "$BRIDGE_RS"; rm -f "$BACKUP"' EXIT
cp -f "$BRIDGE_RS" "$BACKUP"
ORIG_SHA="$(sha256sum "$BRIDGE_RS" | awk '{print $1}')"

run_clean_suite() {
  local with_clippy="$1"
  echo "=== Running clean cargo suite (clippy=$with_clippy, NOEVIA_RUST_CANON=$NOEVIA_RUST_CANON) ==="
  (
    cd rs
    NOEVIA_RUST_CANON=0 cargo check -p noevia-server --tests
    NOEVIA_RUST_CANON=0 cargo test -p noevia-server --lib t3_bridge
    NOEVIA_RUST_CANON=0 cargo test -p noevia-server --lib fork_door
    NOEVIA_RUST_CANON=0 cargo test -p noevia-server --lib bearer::tests
    NOEVIA_RUST_CANON=0 cargo test -p noevia-server --test egress_chokepoint
    if [[ "$with_clippy" == "with-clippy" ]]; then
      echo "=== Running scoped Clippy check on H50a target files ==="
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
      if printf '%s\n' "$clippy_out" | grep -E '(t3_bridge\.rs|egress_chokepoint\.rs)(:[0-9]+)*: (warning|error)(\[|:)'; then
        echo "FAIL: Clippy emitted warning/error in H50a target files" >&2
        exit 1
      fi
      echo "PASS: zero Clippy warnings/errors in H50a target files"
    fi
  )
}

plant_and_verify_red() {
  local label="$1"
  local needle="$2"
  local replacement="$3"
  echo "=== Planted fault: $label ==="
  cp -f "$BACKUP" "$BRIDGE_RS"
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
  set +e
  (cd rs && NOEVIA_RUST_CANON=0 cargo test -p noevia-server --lib t3_bridge)
  local rc=$?
  set -e
  cp -f "$BACKUP" "$BRIDGE_RS"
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
  echo "PASS (RED confirmed + restored byte-identical): $label (exit=$rc)"
}

run_clean_suite "no-clippy"

plant_and_verify_red \
  "1_allow_diary_unix_socket_path" \
  '    if path_targets_forbidden_area(raw) {' \
  '    if false && path_targets_forbidden_area(raw) {'

plant_and_verify_red \
  "2_allow_both_tcp_and_unix_env" \
  '    if !raw_origin.is_empty() && !raw_unix.is_empty() {' \
  '    if false && !raw_origin.is_empty() && !raw_unix.is_empty() {'

echo "=== Final clean re-run after restoring byte-identical SHA-256 ==="
FINAL_SHA="$(sha256sum "$BRIDGE_RS" | awk '{print $1}')"
if [[ "$FINAL_SHA" != "$ORIG_SHA" ]]; then
  echo "FAIL: Final SHA-256 mismatch ($FINAL_SHA != $ORIG_SHA)" >&2
  exit 1
fi
run_clean_suite "with-clippy"

echo "H50A_ALL_CHECKS_PASS"
echo "H50A_RC=0"
