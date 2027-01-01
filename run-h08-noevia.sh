#!/usr/bin/env bash
# Linux build-host runner for Builder H08 (noevia Rust server).
# Invoked ONLY on the Linux build host via the Harness single-queue runner.
# NEVER run on macOS or the coordinator host.
set -euo pipefail

if [[ "$(uname -s)" == "Darwin" ]]; then
  echo "ERROR: refusing to run H08 Rust builds/tests on macOS. Run on the Linux build host via Harness queue." >&2
  exit 2
fi

ROOT="$(cd "$(dirname "$0")" && pwd)"
cd "$ROOT"

echo "=== H08 NOEVIA BUILD HOST & METADATA ==="
hostname
uname -a
date -u
echo "ROOT=$ROOT"
echo "H08_NOEVIA_BRANCH=r1h/h08-earlier-files-wall"
echo "H08_NOEVIA_BASE=f509e60f3617be09dde445bc0be920f67ec745eb"
ACTUAL_HEAD="$(git rev-parse HEAD 2>/dev/null || echo "unavailable")"
echo "H08_NOEVIA_HEAD=$ACTUAL_HEAD"
echo "H08_NOEVIA_EXPECTED_HEAD=${EXPECTED_HEAD:-unset}"
if [[ -n "${EXPECTED_HEAD:-}" && "$ACTUAL_HEAD" != "unavailable" && "$ACTUAL_HEAD" != "$EXPECTED_HEAD" ]]; then
  echo "ERROR: H08_NOEVIA_HEAD ($ACTUAL_HEAD) != EXPECTED_HEAD ($EXPECTED_HEAD)" >&2
  exit 1
fi

INPUT_FILES=(
  "rs/bins/noevia-server/src/brain_path_deny.rs"
  "rs/bins/noevia-server/src/earlier_handoff.rs"
  "rs/bins/noevia-server/src/lib.rs"
  "rs/bins/noevia-server/tests/files_wall_e2e.rs"
  "rs/crates/server-projects/src/assets.rs"
  "rs/crates/server-projects/src/upload.rs"
  "rs/crates/server-projects/src/uploads_ingest.rs"
  "rs/crates/upload-sniff/src/lib.rs"
)

echo "=== PRE-FAULT INPUT SHA-256 ==="
sha256sum "${INPUT_FILES[@]}"

EARLIER_FILE="rs/bins/noevia-server/src/earlier_handoff.rs"
ASSETS_FILE="rs/crates/server-projects/src/assets.rs"

SCRATCH="$(mktemp -d "${TMPDIR:-/tmp}/h08-noevia-run.XXXXXXXX")"
cp "$EARLIER_FILE" "$SCRATCH/earlier_handoff.rs.orig"
cp "$ASSETS_FILE" "$SCRATCH/assets.rs.orig"

restore_sources() {
  if [[ -f "$SCRATCH/earlier_handoff.rs.orig" ]]; then
    cp "$SCRATCH/earlier_handoff.rs.orig" "$EARLIER_FILE"
    touch "$EARLIER_FILE"
  fi
  if [[ -f "$SCRATCH/assets.rs.orig" ]]; then
    cp "$SCRATCH/assets.rs.orig" "$ASSETS_FILE"
    touch "$ASSETS_FILE"
  fi
}

cleanup() {
  restore_sources
  rm -rf -- "$SCRATCH"
}
trap cleanup EXIT INT TERM

sha_of() {
  sha256sum "$1" | awk '{print $1}'
}

ORIG_EARLIER_SHA="$(sha_of "$EARLIER_FILE")"
ORIG_ASSETS_SHA="$(sha_of "$ASSETS_FILE")"

echo "ORIG_EARLIER_SHA=$ORIG_EARLIER_SHA"
echo "ORIG_ASSETS_SHA=$ORIG_ASSETS_SHA"

run_targeted_green() {
  local phase="$1"
  echo "=== ${phase}: upload-sniff (lib + differential + properties) ==="
  (cd rs && cargo test -p upload-sniff -- --test-threads=2)
  echo "=== ${phase}: server-projects (assets + upload + uploads_ingest) ==="
  (cd rs && cargo test -p server-projects --lib assets:: -- --test-threads=2)
  (cd rs && cargo test -p server-projects --lib upload:: -- --test-threads=2)
  (cd rs && cargo test -p server-projects --lib uploads_ingest:: -- --test-threads=2)
  echo "=== ${phase}: noevia-server lib (brain_path_deny + earlier_handoff) ==="
  (cd rs && cargo test -p noevia-server --lib brain_path_deny:: -- --test-threads=2)
  (cd rs && cargo test -p noevia-server --lib earlier_handoff:: -- --test-threads=2)
  echo "=== ${phase}: noevia-server files_wall_e2e + brain_path_deny integration ==="
  (cd rs && cargo test -p noevia-server --test files_wall_e2e -- --test-threads=2)
  (cd rs && cargo test -p noevia-server --test brain_path_deny -- --test-threads=2)
}

echo "=== 1. CLEAN PRE-FAULT GREEN ==="
touch "$EARLIER_FILE" "$ASSETS_FILE"
run_targeted_green "PRE"
echo "H08_NOEVIA_CLEAN_PRE=PASS"

echo "=== 2. ISOLATED PLANTED-FAULT RED PROOFS (2 FAULTS) ==="
run_planted_fault() {
  local name="$1"
  local target_file="$2"
  local orig_copy="$3"
  local anchor="$4"
  local replacement="$5"
  local test_cmd="$6"

  restore_sources
  cp "$orig_copy" "$target_file"

  python3 - "$target_file" "$name" "$anchor" "$replacement" <<'PY'
import pathlib, sys
path = pathlib.Path(sys.argv[1])
name, anchor, replacement = sys.argv[2:5]
src = path.read_text(encoding="utf-8")
count = src.count(anchor)
assert count == 1, f"Expected 1 occurrence of anchor for {name} in {path}, found {count}"
path.write_text(src.replace(anchor, replacement, 1), encoding="utf-8")
PY

  local rc=0
  (cd rs && bash -c "$test_cmd") || rc=$?
  restore_sources

  if [[ "$rc" -eq 0 ]]; then
    echo "ERROR: Planted fault '${name}' unexpectedly PASSED (rc=0)!" >&2
    exit 1
  fi
  echo "H08_NOEVIA_PLANTED_FAULT_RED name=${name} rc=${rc}"
}

# Fault 1: Bypass server-side Earlier full-history Diary check
run_planted_fault \
  "1_bypass_server_earlier_diary_check" \
  "$EARLIER_FILE" \
  "$SCRATCH/earlier_handoff.rs.orig" \
  '    if inspect_full_history_diary_taint(data_dir, &user_dir, user_id, &safe_id, &archived, &active)' \
  '    if false && inspect_full_history_diary_taint(data_dir, &user_dir, user_id, &safe_id, &archived, &active)' \
  "cargo test -p noevia-server --test files_wall_e2e earlier_handoff_refuses_archived_diary_chat_403_zero_t3_writes_and_approves_clean_chat -- --test-threads=1"

# Fault 2: Skip upload-sniff 262-byte header-magic check on legacy /assets
run_planted_fault \
  "2_skip_sniff_on_legacy_assets" \
  "$ASSETS_FILE" \
  "$SCRATCH/assets.rs.orig" \
  '    if upload_sniff::spoofed_header_refusal(&name, head).is_some() {' \
  '    if false && upload_sniff::spoofed_header_refusal(&name, head).is_some() {' \
  "cargo test -p noevia-server --test files_wall_e2e spoofed_archive_magic_is_refused_on_legacy_assets_and_upload_endpoints -- --test-threads=1"

echo "=== 3. VERIFY BYTE-IDENTICAL SHA-256 RESTORE ==="
restore_sources
RESTORED_EARLIER_SHA="$(sha_of "$EARLIER_FILE")"
RESTORED_ASSETS_SHA="$(sha_of "$ASSETS_FILE")"

test "$RESTORED_EARLIER_SHA" = "$ORIG_EARLIER_SHA"
test "$RESTORED_ASSETS_SHA" = "$ORIG_ASSETS_SHA"
echo "H08_NOEVIA_RESTORE_SHA256=EXACT_MATCH"

echo "=== 4. POST-REVERT CLEAN GREEN + CLIPPY ==="
run_targeted_green "POST"
(cd rs && cargo clippy -p upload-sniff --all-targets -- -D warnings)
(cd rs && cargo clippy -p server-projects --lib -- -D warnings)
(cd rs && cargo clippy -p noevia-server --lib --test files_wall_e2e -- -D warnings)
echo "H08_NOEVIA_CLIPPY=PASS"
echo "H08_NOEVIA_CLEAN_POST=PASS"

echo "H08_NOEVIA_ALL_CHECKS_PASS"
