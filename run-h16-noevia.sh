#!/usr/bin/env bash
# Linux build-host runner for Builder H16 (Task Handover + Two-Stage Autorouter + ACTION-MOVEMENT §5).
# Invoked ONLY on the Linux build host via the Harness single-queue runner (be-queue.sh h).
# NEVER run on macOS or the coordinator host.
set -euo pipefail

if [[ "$(uname -s)" == "Darwin" ]]; then
  echo "ERROR: refusing to run H16 Rust builds/tests on macOS. Run on the Linux build host via Harness queue." >&2
  exit 2
fi

ROOT="$(cd "$(dirname "$0")" && pwd)"
cd "$ROOT"

echo "=== H16 BUILD HOST & METADATA ==="
hostname
uname -a
date -u
echo "ROOT=$ROOT"
echo "H16_BRANCH=r1h/h16-handover-autorouter-events"

SCHEMA_FILE="rs/contracts/harness/v1/handover.schema.json"
HANDOVER_FILE="rs/crates/autorouter/src/handover.rs"
TWO_STAGE_FILE="rs/crates/autorouter/src/two_stage.rs"
ACTION_EVENTS_FILE="rs/crates/autorouter/src/action_events.rs"

SCRATCH="$(mktemp -d "${TMPDIR:-/tmp}/h16-run.XXXXXXXX")"
cp "$HANDOVER_FILE" "$SCRATCH/handover.rs.orig"
cp "$TWO_STAGE_FILE" "$SCRATCH/two_stage.rs.orig"
cp "$ACTION_EVENTS_FILE" "$SCRATCH/action_events.rs.orig"

restore_sources() {
  if [[ -f "$SCRATCH/handover.rs.orig" ]]; then
    cp "$SCRATCH/handover.rs.orig" "$HANDOVER_FILE"
    touch "$HANDOVER_FILE"
  fi
  if [[ -f "$SCRATCH/two_stage.rs.orig" ]]; then
    cp "$SCRATCH/two_stage.rs.orig" "$TWO_STAGE_FILE"
    touch "$TWO_STAGE_FILE"
  fi
  if [[ -f "$SCRATCH/action_events.rs.orig" ]]; then
    cp "$SCRATCH/action_events.rs.orig" "$ACTION_EVENTS_FILE"
    touch "$ACTION_EVENTS_FILE"
  fi
  rm -rf -- "$SCRATCH"
}
trap restore_sources EXIT INT TERM

sha_of() {
  sha256sum "$1" | awk '{print $1}'
}

ORIG_HANDOVER_SHA="$(sha_of "$HANDOVER_FILE")"
ORIG_TWO_STAGE_SHA="$(sha_of "$TWO_STAGE_FILE")"
ORIG_ACTION_EVENTS_SHA="$(sha_of "$ACTION_EVENTS_FILE")"

echo "ORIG_HANDOVER_SHA=$ORIG_HANDOVER_SHA"
echo "ORIG_TWO_STAGE_SHA=$ORIG_TWO_STAGE_SHA"
echo "ORIG_ACTION_EVENTS_SHA=$ORIG_ACTION_EVENTS_SHA"

run_clean_checks() {
  local phase="$1"
  echo "=== ${phase}: JSON schema parse & Draft 2020-12 sanity ==="
  python3 - "$SCHEMA_FILE" <<'PY'
import json, pathlib, sys
p = pathlib.Path(sys.argv[1])
doc = json.loads(p.read_text(encoding="utf-8"))
assert doc.get("$schema") == "https://json-schema.org/draft/2020-12/schema"
assert doc.get("$id") == "urn:noevia:harness:handover:v1"
defs = doc.get("$defs", {})
for name in ("HandoverRequest", "HandoverWriteUp", "HandoverSubmission", "HostPreserveVerdict"):
    assert name in defs, f"missing $defs.{name}"
    assert defs[name].get("additionalProperties") is False
print(f"SCHEMA_OK path={p} defs={len(defs)}")
PY

  echo "=== ${phase}: cargo test -p autorouter ==="
  (cd rs && cargo test -p autorouter)

  echo "=== ${phase}: cargo clippy -p autorouter --all-targets -- -D warnings ==="
  (cd rs && cargo clippy -p autorouter --all-targets -- -D warnings)
}

echo "=== 1. CLEAN PRE-FAULT GREEN ==="
touch "$HANDOVER_FILE" "$TWO_STAGE_FILE" "$ACTION_EVENTS_FILE"
run_clean_checks "PRE"
echo "H16_CLEAN_PRE=PASS"

echo "=== 2. ISOLATED PLANTED-FAULT RED PROOFS (4 FAULTS) ==="
run_planted_fault() {
  local name="$1"
  local target_file="$2"
  local orig_copy="$3"
  local anchor="$4"
  local replacement="$5"
  local test_cmd="$6"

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
  cp "$orig_copy" "$target_file"
  touch "$target_file"

  if [[ "$rc" -eq 0 ]]; then
    echo "ERROR: Planted fault '${name}' unexpectedly PASSED (rc=0)!" >&2
    exit 1
  fi
  echo "H16_PLANTED_FAULT_RED name=${name} rc=${rc}"
}

# Fault (a): Allow helper self-grade kept
run_planted_fault \
  "a_allow_helper_self_grade_kept" \
  "$HANDOVER_FILE" \
  "$SCRATCH/handover.rs.orig" \
  $'const fn is_authorized_preserve_grader(actor: VerdictActor) -> bool {\n    matches!(actor, VerdictActor::Host | VerdictActor::Novie)\n}' \
  $'const fn is_authorized_preserve_grader(_actor: VerdictActor) -> bool {\n    true\n}' \
  "cargo test -p autorouter --test h16_handover_autorouter_events handover_rejects_helper_self_grading_kept -- --exact"

# Fault (b): Leak private note into split_moe
run_planted_fault \
  "b_leak_private_note_into_split_moe" \
  "$TWO_STAGE_FILE" \
  "$SCRATCH/two_stage.rs.orig" \
  $'const fn split_moe_has_private_notes(border: &SplitMoeContextBorder) -> bool {\n    border.contains_his_private_notes || border.contains_her_private_notes\n}' \
  $'const fn split_moe_has_private_notes(_border: &SplitMoeContextBorder) -> bool {\n    false\n}' \
  "cargo test -p autorouter --test h16_handover_autorouter_events split_moe_border_rejects_diary_and_private_notes -- --exact"

# Fault (c): Emit dot event during novie_private_time
run_planted_fault \
  "c_emit_dot_event_during_novie_private_time" \
  "$ACTION_EVENTS_FILE" \
  "$SCRATCH/action_events.rs.orig" \
  $'    pub const fn is_private_time_silent(self) -> bool {\n        self.novie_private_time\n    }' \
  $'    pub const fn is_private_time_silent(self) -> bool {\n        let _ = self;\n        false\n    }' \
  "cargo test -p autorouter --test h16_handover_autorouter_events action_events_silent_during_novie_private_time -- --exact"

# Fault (d): Emit dot event during novie_sleep_hour
run_planted_fault \
  "d_emit_dot_event_during_novie_sleep_hour" \
  "$ACTION_EVENTS_FILE" \
  "$SCRATCH/action_events.rs.orig" \
  $'    pub const fn is_sleep_hour_silent(self) -> bool {\n        self.novie_sleep_hour\n    }' \
  $'    pub const fn is_sleep_hour_silent(self) -> bool {\n        let _ = self;\n        false\n    }' \
  "cargo test -p autorouter --test h16_handover_autorouter_events action_events_silent_during_novie_sleep_hour -- --exact"

echo "=== 3. VERIFY BYTE-IDENTICAL SHA-256 RESTORE ==="
RESTORED_HANDOVER_SHA="$(sha_of "$HANDOVER_FILE")"
RESTORED_TWO_STAGE_SHA="$(sha_of "$TWO_STAGE_FILE")"
RESTORED_ACTION_EVENTS_SHA="$(sha_of "$ACTION_EVENTS_FILE")"

test "$RESTORED_HANDOVER_SHA" = "$ORIG_HANDOVER_SHA"
test "$RESTORED_TWO_STAGE_SHA" = "$ORIG_TWO_STAGE_SHA"
test "$RESTORED_ACTION_EVENTS_SHA" = "$ORIG_ACTION_EVENTS_SHA"
echo "H16_RESTORE_SHA256=EXACT_MATCH"

echo "=== 4. POST-REVERT CLEAN GREEN ==="
run_clean_checks "POST"
echo "H16_CLEAN_POST=PASS"

echo "H16_ALL_CHECKS_PASS"
