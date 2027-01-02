#!/usr/bin/env bash
set -euo pipefail

# H66 S7 Thin Fail-Closed Novie Rooms Status Bridge verification runner
# (remote Linux build host only — never run cargo/rustc on Darwin).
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

NOVIE_RS="rs/bins/noevia-server/src/novie_tab.rs"
T3_RS="rs/bins/noevia-server/src/t3_bridge.rs"
SELF_SH="run-h66-noevia.sh"

echo "=== SHA-256 of modified and pinned files ==="
sha256sum "$NOVIE_RS" "$T3_RS" "$SELF_SH" "rs/Cargo.toml" "rs/Cargo.lock"

TMPDIR_BAK="$(mktemp -d)"
MANIFEST="$TMPDIR_BAK/orig.sha256"
sha256sum "$NOVIE_RS" "$T3_RS" > "$MANIFEST"
cp -f "$NOVIE_RS" "$TMPDIR_BAK/novie_tab.rs"
cp -f "$T3_RS" "$TMPDIR_BAK/t3_bridge.rs"

restore_all() {
  if [[ "$ACTUAL_HEAD" != "no-git" ]]; then
    git checkout -- "$NOVIE_RS" "$T3_RS"
  else
    cp -f "$TMPDIR_BAK/novie_tab.rs" "$NOVIE_RS"
    cp -f "$TMPDIR_BAK/t3_bridge.rs" "$T3_RS"
  fi
}
trap 'restore_all; rm -rf "$TMPDIR_BAK"' EXIT

run_clean_suite() {
  local with_clippy="$1"
  echo "=== Running clean cargo suite (clippy=$with_clippy, NOEVIA_RUST_CANON=$NOEVIA_RUST_CANON) ==="
  (
    cd rs
    NOEVIA_RUST_CANON=0 cargo check -p noevia-server --tests
    NOEVIA_RUST_CANON=0 cargo test --lib -p noevia-server t3_bridge::tests
    NOEVIA_RUST_CANON=0 cargo test --lib -p noevia-server novie_tab::
    NOEVIA_RUST_CANON=0 cargo test --lib -p noevia-server bearer::tests
    NOEVIA_RUST_CANON=0 cargo test --test egress_chokepoint -p noevia-server
    if [[ "$with_clippy" == "with-clippy" ]]; then
      echo "=== Running scoped Clippy check on H66 target files ==="
      local clippy_out
      set +e
      clippy_out="$(NOEVIA_RUST_CANON=0 cargo clippy --lib -p noevia-server --test egress_chokepoint --message-format=short -- -A clippy::result_unit_err -A clippy::mem_replace_option_with_some -A clippy::useless_conversion 2>&1)"
      local clippy_rc=$?
      set -e
      if [[ "$clippy_rc" -ne 0 ]]; then
        printf '%s\n' "$clippy_out" | tail -n 80
        echo "FAIL: Clippy failed with exit=$clippy_rc" >&2
        exit 1
      fi
      if printf '%s\n' "$clippy_out" | grep -E '(t3_bridge|novie_tab)\.rs(:[0-9]+)*: (warning|error)(\[|:)'; then
        echo "FAIL: Clippy emitted warning/error in t3_bridge.rs or novie_tab.rs" >&2
        exit 1
      fi
      echo "PASS: zero Clippy warnings/errors in t3_bridge.rs and novie_tab.rs"
    fi
  )
}

plant_and_verify_red() {
  local label="$1"
  local target_file="$2"
  local test_filter="$3"
  local needle="$4"
  local replacement="$5"
  echo "=== Planted fault: $label ==="
  restore_all
  python3 - "$target_file" "$needle" "$replacement" <<'PY'
import sys
path, needle, replacement = sys.argv[1], sys.argv[2], sys.argv[3]
data = open(path, "r", encoding="utf-8").read()
count = data.count(needle)
print(f"ANCHOR_COUNT={count}")
if count != 1:
    raise SystemExit(f"Expected exactly 1 match for {needle!r}, found {count}")
open(path, "w", encoding="utf-8").write(data.replace(needle, replacement, 1))
PY
  touch "$target_file"
  set +e
  (cd rs && NOEVIA_RUST_CANON=0 cargo test --lib -p noevia-server "$test_filter")
  local rc=$?
  set -e
  restore_all
  touch "$target_file"
  sha256sum -c "$MANIFEST"
  if [[ "$rc" -eq 0 ]]; then
    echo "FAIL: Planted fault $label unexpectedly PASSED (expected RED)" >&2
    exit 1
  fi
  echo "PASS (RED confirmed + restored byte-identical): $label (exit=$rc)"
}

run_clean_suite "no-clippy"

plant_and_verify_red \
  "FAULT1_RED_drop_novie_status_intercept_option_b" \
  "$T3_RS" \
  "t3_bridge::tests::h66_novie_status_option_b_auth_walls_headers_and_zero_upstream_hits" \
  $'    if state.is_session_revoked(&session_id_hash) {\n        return unauthorized_response();\n    }\n    if upstream_path == NOVIE_STATUS_UPSTREAM_PATH {' \
  $'    if state.is_session_revoked(&session_id_hash) {\n        return unauthorized_response();\n    }\n    if false && upstream_path == NOVIE_STATUS_UPSTREAM_PATH {'

plant_and_verify_red \
  "FAULT2_RED_drop_non_open_content_stripping" \
  "$NOVIE_RS" \
  "novie_tab::room_status_tests::non_open_modes_strip_all_content_and_force_computer_not_ready" \
  '    if privacy_mode != "open" {' \
  '    if false && privacy_mode != "open" {'

echo "=== Final clean re-run after restoring byte-identical SHA-256 ==="
sha256sum -c "$MANIFEST"
run_clean_suite "with-clippy"

echo "H66_ALL_CHECKS_PASS"
echo "H66_RC=0"
