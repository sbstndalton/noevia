#!/usr/bin/env bash
# Linux build-host runner for Builder H11b (noevia Rust server).
# Invoked ONLY on the Linux build host via the Harness single-queue runner.
# NEVER run on macOS or the coordinator host.
set -euo pipefail

if [[ "$(uname -s)" == "Darwin" ]]; then
  echo "ERROR: refusing to run H11b Rust builds/tests on macOS. Run on the Linux build host via Harness queue." >&2
  exit 2
fi

ROOT="$(cd "$(dirname "$0")" && pwd)"
cd "$ROOT"

echo "=== H11B BUILD HOST & METADATA ==="
hostname
uname -a
date -u
echo "ROOT=$ROOT"
echo "H11B_BRANCH=r1h/h11b-fault2-noevia"

LIB_FILE="rs/bins/noevia-server/src/lib.rs"
LEGACY_FILE="rs/bins/noevia-server/src/legacy_proxy.rs"
MODES_FILE="rs/crates/chat-prepare/src/modes.rs"
PROVIDER_FILE="rs/bins/noevia-server/src/chat_provider.rs"

SCRATCH="$(mktemp -d "${TMPDIR:-/tmp}/h11b-run.XXXXXXXX")"
cp "$LIB_FILE" "$SCRATCH/lib.rs.orig"
cp "$LEGACY_FILE" "$SCRATCH/legacy_proxy.rs.orig"
cp "$MODES_FILE" "$SCRATCH/modes.rs.orig"
cp "$PROVIDER_FILE" "$SCRATCH/chat_provider.rs.orig"

restore_sources() {
  if [[ -f "$SCRATCH/lib.rs.orig" ]]; then
    cp "$SCRATCH/lib.rs.orig" "$LIB_FILE"
    touch "$LIB_FILE"
  fi
  if [[ -f "$SCRATCH/legacy_proxy.rs.orig" ]]; then
    cp "$SCRATCH/legacy_proxy.rs.orig" "$LEGACY_FILE"
    touch "$LEGACY_FILE"
  fi
  if [[ -f "$SCRATCH/modes.rs.orig" ]]; then
    cp "$SCRATCH/modes.rs.orig" "$MODES_FILE"
    touch "$MODES_FILE"
  fi
  if [[ -f "$SCRATCH/chat_provider.rs.orig" ]]; then
    cp "$SCRATCH/chat_provider.rs.orig" "$PROVIDER_FILE"
    touch "$PROVIDER_FILE"
  fi
  rm -rf -- "$SCRATCH"
}
trap restore_sources EXIT INT TERM

sha_of() {
  sha256sum "$1" | awk '{print $1}'
}

ORIG_LIB_SHA="$(sha_of "$LIB_FILE")"
ORIG_LEGACY_SHA="$(sha_of "$LEGACY_FILE")"
ORIG_MODES_SHA="$(sha_of "$MODES_FILE")"
ORIG_PROVIDER_SHA="$(sha_of "$PROVIDER_FILE")"

echo "ORIG_LIB_SHA=$ORIG_LIB_SHA"
echo "ORIG_LEGACY_SHA=$ORIG_LEGACY_SHA"
echo "ORIG_MODES_SHA=$ORIG_MODES_SHA"
echo "ORIG_PROVIDER_SHA=$ORIG_PROVIDER_SHA"

run_targeted_green() {
  local phase="$1"
  echo "=== ${phase}: chat-prepare node_modes ==="
  (cd rs && cargo test -p chat-prepare --test suite node_modes -- --test-threads=2)
  echo "=== ${phase}: noevia-server lib (legacy_proxy + chat_provider) ==="
  (cd rs && cargo test -p noevia-server --lib legacy_proxy:: -- --test-threads=2)
  (cd rs && cargo test -p noevia-server --lib chat_provider:: -- --test-threads=2)
  echo "=== ${phase}: noevia-server h11b_fault2_wall ==="
  (cd rs && cargo test -p noevia-server --test h11b_fault2_wall -- --test-threads=2)
  echo "=== ${phase}: noevia-server regression (fork_door + r10 diary) ==="
  (cd rs && cargo test -p noevia-server --test suite_2 fork_door:: -- --test-threads=2)
  (cd rs && cargo test -p noevia-server --test hermes_diary_bridge r10_diary_remote_storage_refused_and_v2_ui_recovery -- --test-threads=1)
}

echo "=== 1. CLEAN PRE-FAULT GREEN ==="
touch "$LIB_FILE" "$LEGACY_FILE" "$MODES_FILE" "$PROVIDER_FILE"
run_targeted_green "PRE"
echo "H11B_CLEAN_PRE=PASS"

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
  echo "H11B_PLANTED_FAULT_RED name=${name} rc=${rc}"
}

# Fault 1: Bypass pre-fork_door principal + Diary-taint gate in lib.rs
run_planted_fault \
  "1_bypass_pre_fork_door_taint_gate" \
  "$LIB_FILE" \
  "$SCRATCH/lib.rs.orig" \
  $'                if let Some(refused) =\n                    enforce_fork_door_taint_gate(&app, &gate_method, &gate_headers, &ctx_check)\n                        .await\n                {\n                    return refused;\n                }' \
  $'                if false {\n                    let _ = enforce_fork_door_taint_gate(&app, &gate_method, &gate_headers, &ctx_check).await;\n                }' \
  "cargo test -p noevia-server --test h11b_fault2_wall pre_fork_door_taint_gate_blocks_before_serve_door -- --test-threads=1"

# Fault 2: Re-introduce /api/diary/ wildcard allowing unknown /api/diary/foo in legacy_proxy.rs
run_planted_fault \
  "2_allow_unknown_diary_foo_wildcard" \
  "$LEGACY_FILE" \
  "$SCRATCH/legacy_proxy.rs.orig" \
  $'    DIARY_ROUTE_TAINT_TABLE.iter().any(|entry| {\n        entry.policy == DiaryTaintPolicy::ConditionalLocalDiaryCtx\n            && entry.uses_diary_ctx\n            && entry.path == norm\n    })' \
  $'    norm.starts_with("/api/diary/")' \
  "cargo test -p noevia-server --test h11b_fault2_wall explicit_diary_route_table_parity_and_rejects_unknown_foo -- --test-threads=1"

# Fault 3: Clear sticky used_diary taint in chat-prepare modes.rs
run_planted_fault \
  "3_clear_sticky_used_diary_in_modes" \
  "$MODES_FILE" \
  "$SCRATCH/modes.rs.orig" \
  $'    fn sticky_diary_taint(&self) -> bool {\n        self.t.used_diary || self.chat_used_diary\n    }' \
  $'    fn sticky_diary_taint(&self) -> bool {\n        let _ = (self.t.used_diary, self.chat_used_diary);\n        false\n    }' \
  "cargo test -p chat-prepare --test suite node_modes::sticky_used_diary_survives_mode_switch_resume_and_allow_cloud_flags -- --test-threads=1"

# Fault 4: Ignore sticky used_diary taint in chat_provider.rs
run_planted_fault \
  "4_ignore_sticky_used_diary_in_chat_provider" \
  "$PROVIDER_FILE" \
  "$SCRATCH/chat_provider.rs.orig" \
  $'    if f.used_diary\n        || p.diary_journal.is_some()\n        || crate::chat_graph::diary_frame(p)\n        || p.messages.iter().any(crate::chat_graph::diary_tool_in)' \
  $'    if crate::chat_graph::diary_frame(p)' \
  "cargo test -p noevia-server --test h11b_fault2_wall sticky_used_diary_propagates_across_modes_and_chat_provider -- --test-threads=1"

echo "=== 3. VERIFY BYTE-IDENTICAL SHA-256 RESTORE ==="
RESTORED_LIB_SHA="$(sha_of "$LIB_FILE")"
RESTORED_LEGACY_SHA="$(sha_of "$LEGACY_FILE")"
RESTORED_MODES_SHA="$(sha_of "$MODES_FILE")"
RESTORED_PROVIDER_SHA="$(sha_of "$PROVIDER_FILE")"

test "$RESTORED_LIB_SHA" = "$ORIG_LIB_SHA"
test "$RESTORED_LEGACY_SHA" = "$ORIG_LEGACY_SHA"
test "$RESTORED_MODES_SHA" = "$ORIG_MODES_SHA"
test "$RESTORED_PROVIDER_SHA" = "$ORIG_PROVIDER_SHA"
echo "H11B_RESTORE_SHA256=EXACT_MATCH"

echo "=== 4. POST-REVERT CLEAN GREEN + CLIPPY ==="
run_targeted_green "POST"
(cd rs && cargo clippy -p chat-prepare --lib --test suite -- -D warnings)
(cd rs && cargo clippy -p noevia-server --lib --test h11b_fault2_wall -- -D warnings)
echo "H11B_CLIPPY=PASS"
echo "H11B_CLEAN_POST=PASS"

echo "H11B_ALL_CHECKS_PASS"
