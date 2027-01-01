#!/usr/bin/env bash
set -euo pipefail

# H40 Step 1 Backend verification runner (remote build host only).
EXPECTED_HEAD="${EXPECTED_HEAD:-}"
ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
cd "$ROOT_DIR"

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

TARGET_FILES=(
  "rs/bins/noevia-server/src/t3_bridge.rs"
  "rs/bins/noevia-server/src/fork_door/mod.rs"
  "rs/bins/noevia-server/src/fork_door/wire.rs"
  "rs/bins/noevia-server/src/config.rs"
  "rs/bins/noevia-server/src/lib.rs"
  "rs/bins/noevia-server/src/account_routes.rs"
)

echo "=== SHA-256 of modified files ==="
sha256sum "${TARGET_FILES[@]}"

BRIDGE_RS="rs/bins/noevia-server/src/t3_bridge.rs"
BACKUP="$(mktemp)"
trap 'cp -f "$BACKUP" "$BRIDGE_RS"; rm -f "$BACKUP"' EXIT
cp -f "$BRIDGE_RS" "$BACKUP"
ORIG_SHA="$(sha256sum "$BRIDGE_RS" | awk '{print $1}')"

run_clean_suite() {
  local with_clippy="$1"
  echo "=== Running clean cargo test suite (clippy=$with_clippy) ==="
  (
    cd rs
    cargo test -p noevia-server --lib t3_bridge::tests -- --nocapture
    cargo test -p noevia-server --lib bearer::tests
    cargo test -p noevia-server --lib fork_door::tests
    if [[ "$with_clippy" == "with-clippy" ]]; then
      echo "=== Running scoped Clippy check (once, post-restore) ==="
      local clippy_out
      set +e
      clippy_out="$(cargo clippy -p noevia-server --lib --message-format=short -- -A clippy::result_unit_err -A clippy::mem_replace_option_with_some -A clippy::useless_conversion 2>&1)"
      local clippy_rc=$?
      set -e
      if [[ "$clippy_rc" -ne 0 ]]; then
        printf '%s\n' "$clippy_out" | tail -n 80
        echo "FAIL: Clippy failed with exit=$clippy_rc" >&2
        exit 1
      fi
      if printf '%s\n' "$clippy_out" | grep -E '(t3_bridge\.rs|fork_door/mod\.rs|fork_door/wire\.rs|config\.rs|lib\.rs|account_routes\.rs)(:[0-9]+)*: (warning|error)(\[|:)'; then
        echo "FAIL: Clippy emitted warning/error in H40 target files" >&2
        exit 1
      fi
      echo "PASS: zero Clippy warnings/errors in H40 target files"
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
if count != 1:
    raise SystemExit(f"Expected exactly 1 match for {needle!r}, found {count}")
open(path, "w", encoding="utf-8").write(data.replace(needle, replacement, 1))
PY
  touch "$BRIDGE_RS"
  set +e
  (cd rs && cargo test -p noevia-server --lib t3_bridge::tests)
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
  "1_allow_non_loopback_upstream" \
  "if !addr.ip().is_loopback() || addr.port() == 0 {" \
  "if addr.port() == 0 {"

plant_and_verify_red \
  "2_bypass_person_session_wall" \
  "if !code_routes::started_by_person(id) {" \
  "if false && !code_routes::started_by_person(id) {"

plant_and_verify_red \
  "3_bypass_diary_wall" \
  "if is_diary_target(raw_path, raw_query) {" \
  "if false && is_diary_target(raw_path, raw_query) {"

echo "=== Final clean re-run after restoring byte-identical SHA-256 ==="
FINAL_SHA="$(sha256sum "$BRIDGE_RS" | awk '{print $1}')"
if [[ "$FINAL_SHA" != "$ORIG_SHA" ]]; then
  echo "FAIL: Final SHA-256 mismatch ($FINAL_SHA != $ORIG_SHA)" >&2
  exit 1
fi
run_clean_suite "with-clippy"

echo "=== Final bearer & egress_chokepoint verification ==="
(
  cd rs
  NOEVIA_RUST_CANON=0 cargo test -p noevia-server --lib bearer::tests
  NOEVIA_RUST_CANON=0 cargo test -p noevia-server --test egress_chokepoint workspace_network_primitives_confined_to_egress_chokepoint_and_audited_allowlist
)

echo "H40_ALL_CHECKS_PASS"
echo "H40_RC=0"
