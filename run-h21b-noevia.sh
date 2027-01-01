#!/usr/bin/env bash
# Linux build-host runner for Builder H21b-core (Two-Layer Harness Picker & Zero-Reload Hot-Swap).
# Invoked ONLY on the Linux build host via the Harness single-queue runner (be-queue.sh h).
# NEVER run on macOS or the coordinator host.
set -euo pipefail

if [[ "$(uname -s)" == "Darwin" ]]; then
  echo "ERROR: refusing to run H21b Rust builds/tests on macOS. Run on the Linux build host via Harness queue." >&2
  exit 2
fi

ROOT="$(cd "$(dirname "$0")" && pwd)"
cd "$ROOT"

echo "=== H21B BUILD HOST & METADATA ==="
hostname
uname -a
date -u
echo "ROOT=$ROOT"
echo "H21B_BRANCH=r1h/h21b-harness-swap-router"

HARNESS_SWAP_FILE="rs/crates/autorouter/src/harness_swap.rs"

SCRATCH="$(mktemp -d "${TMPDIR:-/tmp}/h21b-run.XXXXXXXX")"
cp "$HARNESS_SWAP_FILE" "$SCRATCH/harness_swap.rs.orig"

restore_sources() {
  if [[ -f "$SCRATCH/harness_swap.rs.orig" ]]; then
    # Use plain `cp` (NOT `cp -p`) so Cargo sees a fresh mtime and ALWAYS recompiles!
    cp "$SCRATCH/harness_swap.rs.orig" "$HARNESS_SWAP_FILE"
  fi
  rm -rf -- "$SCRATCH"
}
trap restore_sources EXIT INT TERM

sha_of() {
  sha256sum "$1" | awk '{print $1}'
}

ORIG_HARNESS_SWAP_SHA="$(sha_of "$HARNESS_SWAP_FILE")"
echo "ORIG_HARNESS_SWAP_SHA=$ORIG_HARNESS_SWAP_SHA"

run_clean_checks() {
  local phase="$1"
  echo "=== ${phase}: cargo test -p autorouter --lib harness_swap ==="
  (cd rs && cargo test -p autorouter --lib harness_swap)

  echo "=== ${phase}: cargo test -p autorouter --test h21b_harness_swap ==="
  (cd rs && cargo test -p autorouter --test h21b_harness_swap)

  echo "=== ${phase}: cargo clippy -p autorouter --all-targets -- -D warnings ==="
  (cd rs && cargo clippy -p autorouter --all-targets -- -D warnings)
}

echo "=== 1. CLEAN PRE-FAULT GREEN ==="
run_clean_checks "PRE"
echo "H21B_CLEAN_PRE=PASS"

echo "=== 2. ISOLATED PLANTED-FAULT RED PROOFS (4 FAULTS) ==="
run_planted_fault() {
  local name="$1"
  local target_file="$2"
  local orig_copy="$3"
  local anchor="$4"
  local replacement="$5"
  local test_cmd="$6"

  # Plain `cp` (NOT `cp -p`) so Cargo always observes a fresh mtime.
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

  # Plain `cp` (NOT `cp -p`) so Cargo recompiles cleanly on restore.
  cp "$orig_copy" "$target_file"

  if [[ "$rc" -eq 0 ]]; then
    echo "ERROR: Planted fault '${name}' unexpectedly PASSED (rc=0)!" >&2
    exit 1
  fi
  echo "H21B_PLANTED_FAULT_RED name=${name} rc=${rc}"
}

# Fault (a): Allow Diary section harness swap
run_planted_fault \
  "a_allow_diary_swap" \
  "$HARNESS_SWAP_FILE" \
  "$SCRATCH/harness_swap.rs.orig" \
  $'const fn is_diary_swap_locked(section: HarnessSection) -> bool {\n    matches!(section, HarnessSection::Diary)\n}' \
  $'const fn is_diary_swap_locked(_section: HarnessSection) -> bool {\n    false\n}' \
  "cargo test -p autorouter --test h21b_harness_swap diary_section_hard_refuses_any_harness_swap -- --exact"

# Fault (b): Allow Novie section harness swap without novie_explicit_yes
run_planted_fault \
  "b_allow_novie_swap_without_yes" \
  "$HARNESS_SWAP_FILE" \
  "$SCRATCH/harness_swap.rs.orig" \
  $'const fn novie_swap_blocked_without_yes(\n    section: HarnessSection,\n    novie_explicit_yes: bool,\n) -> bool {\n    matches!(section, HarnessSection::Novie) && !novie_explicit_yes\n}' \
  $'const fn novie_swap_blocked_without_yes(\n    _section: HarnessSection,\n    _novie_explicit_yes: bool,\n) -> bool {\n    false\n}' \
  "cargo test -p autorouter --test h21b_harness_swap novie_section_refuses_swap_without_explicit_yes -- --exact"

# Fault (c): Allow tools in Chat section harness swap
run_planted_fault \
  "c_allow_tools_in_chat_swap" \
  "$HARNESS_SWAP_FILE" \
  "$SCRATCH/harness_swap.rs.orig" \
  $'const fn chat_swap_violates_tool_free_wall(section: HarnessSection, tools_allowed: bool) -> bool {\n    matches!(section, HarnessSection::Chat) && tools_allowed\n}' \
  $'const fn chat_swap_violates_tool_free_wall(_section: HarnessSection, _tools_allowed: bool) -> bool {\n    false\n}' \
  "cargo test -p autorouter --test h21b_harness_swap chat_section_hard_refuses_tool_bearing_harness_swap -- --exact"

# Fault (d): Set model_reloads = 1 (break single-number 0-reload invariant)
run_planted_fault \
  "d_set_model_reloads_one" \
  "$HARNESS_SWAP_FILE" \
  "$SCRATCH/harness_swap.rs.orig" \
  $'const fn resident_model_reload_count() -> u32 {\n    0\n}' \
  $'const fn resident_model_reload_count() -> u32 {\n    1_u32\n}' \
  "cargo test -p autorouter --test h21b_harness_swap code_and_tasks_swap_preserves_resident_model_with_zero_reloads -- --exact"

echo "=== 3. VERIFY BYTE-IDENTICAL SHA-256 RESTORE ==="
RESTORED_HARNESS_SWAP_SHA="$(sha_of "$HARNESS_SWAP_FILE")"
test "$RESTORED_HARNESS_SWAP_SHA" = "$ORIG_HARNESS_SWAP_SHA"
echo "H21B_RESTORE_SHA256=EXACT_MATCH"

echo "=== 4. POST-REVERT CLEAN GREEN ==="
run_clean_checks "POST"
echo "H21B_CLEAN_POST=PASS"

echo "H21B_ALL_CHECKS_PASS"
