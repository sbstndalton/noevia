#!/usr/bin/env bash
set -euo pipefail

# H83 (Goal Item 60: Reversible NOEVIA_DEFAULT_HARNESS switch defaulting to opencode with 1-step
# rollback to hermes + autorouter::harness_swap "opencode" normalization) verification runner.
# Remote Linux build host only — never run cargo/rustc on Darwin.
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

CONFIG_RS="rs/bins/noevia-server/src/config.rs"
SERVICE_RS="rs/crates/code-harness/src/service.rs"
CODE_ROUTES_RS="rs/bins/noevia-server/src/code_routes.rs"
CODE_HARNESS_ROUTES_RS="rs/bins/noevia-server/src/code_harness_routes.rs"
HARNESS_SWAP_RS="rs/crates/autorouter/src/harness_swap.rs"

echo "=== SHA-256 of changed and pinned files ==="
sha256sum "$CONFIG_RS" "$SERVICE_RS" "$CODE_ROUTES_RS" "$CODE_HARNESS_ROUTES_RS" "$HARNESS_SWAP_RS" "run-h83-noevia.sh" "rs/Cargo.toml" "rs/Cargo.lock"

TMPDIR_BAK="$(mktemp -d)"
MANIFEST="$TMPDIR_BAK/orig.sha256"
sha256sum "$CONFIG_RS" "$HARNESS_SWAP_RS" > "$MANIFEST"
cp -f "$CONFIG_RS" "$TMPDIR_BAK/config.rs"
cp -f "$HARNESS_SWAP_RS" "$TMPDIR_BAK/harness_swap.rs"

restore_all() {
  if [[ "$ACTUAL_HEAD" != "no-git" ]]; then
    git checkout -- "$CONFIG_RS" "$HARNESS_SWAP_RS"
  else
    cp -f "$TMPDIR_BAK/config.rs" "$CONFIG_RS"
    cp -f "$TMPDIR_BAK/harness_swap.rs" "$HARNESS_SWAP_RS"
  fi
}
trap 'restore_all; rm -rf "$TMPDIR_BAK"' EXIT

run_cargo_test_expect_pass() {
  local label="$1"
  shift
  local test_log="$TMPDIR_BAK/clean-${label}.log"
  set +e
  NOEVIA_RUST_CANON=0 cargo test "$@" 2>&1 | tee "$test_log"
  local rc="${PIPESTATUS[0]}"
  set -e
  if [[ "$rc" -ne 0 ]]; then
    echo "FAIL: baseline test $label exited $rc" >&2
    exit "$rc"
  fi
  python3 - "$label" "$test_log" <<'PY'
import re, sys
label, path = sys.argv[1], sys.argv[2]
text = open(path, "r", encoding="utf-8", errors="replace").read()
running = [int(m.group(1)) for m in re.finditer(r"^running\s+(\d+)\s+tests?\s*$", text, re.M)]
results = re.findall(r"^test result:\s+(ok|FAILED)\.\s+(\d+)\s+passed;\s+(\d+)\s+failed;", text, re.M)
total_ran = sum(running)
total_passed = sum(int(p) for _, p, _ in results)
total_failed = sum(int(f) for _, _, f in results)
print(f"TEST_SUMMARY[{label}]: ran={total_ran} passed={total_passed} failed={total_failed}")
if not running or not results or total_ran < 1 or total_passed < 1 or total_failed != 0:
    raise SystemExit(
        f"FAIL: baseline test {label} expected >=1 executed/passed and 0 failed "
        f"(ran={total_ran}, passed={total_passed}, failed={total_failed})"
    )
PY
}

run_clean_suite() {
  local with_clippy="$1"
  echo "=== Running clean cargo suite (clippy=$with_clippy, NOEVIA_RUST_CANON=$NOEVIA_RUST_CANON) ==="
  (
    cd rs
    NOEVIA_RUST_CANON=0 cargo check -p autorouter -p code-harness -p noevia-server --tests
    run_cargo_test_expect_pass "autorouter_harness_swap" -p autorouter --lib harness_swap
    run_cargo_test_expect_pass "code_harness_lib" -p code-harness --lib
    run_cargo_test_expect_pass "noevia_server_config_tests" -p noevia-server --lib config::tests
    run_cargo_test_expect_pass "noevia_server_config_default_harness" -p noevia-server --lib config::export_tests::default_harness
    run_cargo_test_expect_pass "noevia_server_code_routes" -p noevia-server --lib code_routes
    run_cargo_test_expect_pass "noevia_server_bearer_tests" -p noevia-server --lib bearer::tests
    run_cargo_test_expect_pass "noevia_server_egress_chokepoint" -p noevia-server --test egress_chokepoint
    if [[ "$with_clippy" == "with-clippy" ]]; then
      echo "=== Running scoped Clippy check on H83 target files ==="
      local clippy_out
      set +e
      clippy_out="$(NOEVIA_RUST_CANON=0 cargo clippy -p autorouter -p code-harness -p noevia-server --lib --test egress_chokepoint --message-format=short -- -A clippy::result_unit_err -A clippy::mem_replace_option_with_some -A clippy::useless_conversion 2>&1)"
      local clippy_rc=$?
      set -e
      if [[ "$clippy_rc" -ne 0 ]]; then
        printf '%s\n' "$clippy_out" | tail -n 80
        echo "FAIL: Clippy failed with exit=$clippy_rc" >&2
        exit 1
      fi
      if printf '%s\n' "$clippy_out" | grep -E '(autorouter/src/harness_swap|code-harness/src/service|noevia-server/src/(config|code_routes|code_harness_routes))\.rs(:[0-9]+)*: (warning|error)(\[|:)'; then
        echo "FAIL: Clippy emitted warning/error in H83 changed files" >&2
        exit 1
      fi
      echo "PASS: zero Clippy warnings/errors in H83 changed files"
    fi
  )
}

plant_and_verify_red() {
  local label="$1"
  local pkg="$2"
  local target_file="$3"
  local test_filter="$4"
  local needle="$5"
  local replacement="$6"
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
  local fault_log="$TMPDIR_BAK/fault-${label}.log"
  set +e
  (cd rs && NOEVIA_RUST_CANON=0 cargo test -p "$pkg" --lib "$test_filter" -- --exact) 2>&1 | tee "$fault_log"
  local rc="${PIPESTATUS[0]}"
  set -e
  restore_all
  touch "$target_file"
  sha256sum -c "$MANIFEST"
  python3 - "$label" "$fault_log" <<'PY'
import re, sys
label, path = sys.argv[1], sys.argv[2]
text = open(path, "r", encoding="utf-8", errors="replace").read()
running = [int(m.group(1)) for m in re.finditer(r"^running\s+(\d+)\s+tests?\s*$", text, re.M)]
results = re.findall(r"^test result:\s+(ok|FAILED)\.\s+(\d+)\s+passed;\s+(\d+)\s+failed;", text, re.M)
total_ran = sum(running)
total_failed = sum(int(f) for _, _, f in results)
print(f"FAULT_SUMMARY[{label}]: ran={total_ran} failed={total_failed}")
if not running or not results or total_ran < 1 or total_failed < 1:
    raise SystemExit(
        f"FAIL: Planted fault {label} did not execute >=1 test with >=1 failure "
        f"(ran={total_ran}, failed={total_failed})"
    )
PY
  if [[ "$rc" -eq 0 ]]; then
    echo "FAIL: Planted fault $label unexpectedly PASSED (expected RED)" >&2
    exit 1
  fi
  echo "PASS (RED confirmed + restored byte-identical): $label (exit=$rc)"
}

run_clean_suite "no-clippy"

plant_and_verify_red \
  "FAULT1_RED_break_hermes_rollback_in_config" \
  "noevia-server" \
  "$CONFIG_RS" \
  "config::export_tests::default_harness_defaults_to_opencode_and_allows_hermes_rollback" \
  $'Some("hermes") => Ok(DefaultHarness::Hermes),' \
  $'Some("hermes") => Ok(DefaultHarness::OpenCode),'

plant_and_verify_red \
  "FAULT2_RED_break_opencode_canonical_normalization" \
  "autorouter" \
  "$HARNESS_SWAP_RS" \
  "harness_swap::tests::opencode_canonical_id_and_alias_normalization" \
  $'Self::OpenCode => "opencode".to_owned(),' \
  $'Self::OpenCode => "open_code".to_owned(),'

echo "=== Final clean re-run after restoring byte-identical SHA-256 ==="
sha256sum -c "$MANIFEST"
run_clean_suite "with-clippy"

echo "H83_ALL_CHECKS_PASS"
echo "H83_RC=0"
