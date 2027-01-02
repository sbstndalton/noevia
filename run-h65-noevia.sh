#!/usr/bin/env bash
set -euo pipefail

# H65 Option B Top-Level T3 Flag verification runner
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

T3_RS="rs/bins/noevia-server/src/t3_bridge.rs"
SELF_SH="run-h65-noevia.sh"

echo "=== SHA-256 of modified and pinned files ==="
sha256sum "$T3_RS" "rs/Cargo.toml" "rs/Cargo.lock" "$SELF_SH"

TMPDIR_BAK="$(mktemp -d)"
MANIFEST="$TMPDIR_BAK/orig.sha256"
sha256sum "$T3_RS" > "$MANIFEST"
cp -f "$T3_RS" "$TMPDIR_BAK/t3_bridge.rs"

restore_all() {
  if [[ "$ACTUAL_HEAD" != "no-git" ]]; then
    git checkout -- "$T3_RS"
  else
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
    NOEVIA_RUST_CANON=0 cargo test -p noevia-server --lib t3_bridge::tests
    NOEVIA_RUST_CANON=0 cargo test -p noevia-server --lib bearer::tests
    NOEVIA_RUST_CANON=0 cargo test -p noevia-server --test egress_chokepoint
    if [[ "$with_clippy" == "with-clippy" ]]; then
      echo "=== Running scoped Clippy check on H65 target file ==="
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
      if printf '%s\n' "$clippy_out" | grep -E 't3_bridge\.rs(:[0-9]+)*: (warning|error)(\[|:)'; then
        echo "FAIL: Clippy emitted warning/error in t3_bridge.rs" >&2
        exit 1
      fi
      echo "PASS: zero Clippy warnings/errors in t3_bridge.rs"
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
  (cd rs && NOEVIA_RUST_CANON=0 cargo test -p noevia-server --lib "$test_filter")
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
  "FAULT1_RED_drop_top_level_frame_origin_guard" \
  "$T3_RS" \
  "t3_bridge::tests::h65_top_level_flag_validation_and_default_off" \
  '        if top_level && frame_origin.is_none() {' \
  '        if false && top_level && frame_origin.is_none() {'

plant_and_verify_red \
  "FAULT2_RED_allow_api_paths_to_redirect_302" \
  "$T3_RS" \
  "t3_bridge::tests::h65_top_level_status_and_unauth_html_redirect_contract" \
  $'        && !upstream_path.starts_with("/api/")\n        && upstream_path != "/api"' \
  '        && true'

echo "=== Final clean re-run after restoring byte-identical SHA-256 ==="
sha256sum -c "$MANIFEST"
run_clean_suite "with-clippy"

echo "H65_ALL_CHECKS_PASS"
echo "H65_RC=0"
