#!/usr/bin/env bash
set -euo pipefail

# H68 Slice A (Trusted-Device Stay-Signed-In 90d, strictly OFF by default) verification runner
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

TD_RS="rs/crates/server-account/src/trusted_devices.rs"
CHANGED_FILES=(
  "rs/crates/boot-schema/src/sql.rs"
  "rs/crates/boot-schema/src/lib.rs"
  "rs/crates/server-store/src/lib.rs"
  "rs/crates/server-account/src/trusted_devices.rs"
  "rs/crates/server-account/src/lib.rs"
  "rs/crates/server-account/src/users.rs"
  "rs/crates/server-account/src/open.rs"
  "rs/crates/server-account/src/account.rs"
  "rs/bins/noevia-server/src/config.rs"
  "rs/bins/noevia-server/src/lib.rs"
  "rs/bins/noevia-server/src/account_routes.rs"
  "rs/bins/noevia-server/src/main.rs"
  "run-h68-noevia.sh"
)

echo "=== SHA-256 of changed and pinned files ==="
sha256sum "${CHANGED_FILES[@]}" "rs/Cargo.toml" "rs/Cargo.lock"

TMPDIR_BAK="$(mktemp -d)"
MANIFEST="$TMPDIR_BAK/orig.sha256"
sha256sum "$TD_RS" > "$MANIFEST"
cp -f "$TD_RS" "$TMPDIR_BAK/trusted_devices.rs"

restore_all() {
  if [[ "$ACTUAL_HEAD" != "no-git" ]]; then
    git checkout -- "$TD_RS"
  else
    cp -f "$TMPDIR_BAK/trusted_devices.rs" "$TD_RS"
  fi
}
trap 'restore_all; rm -rf "$TMPDIR_BAK"' EXIT

run_clean_suite() {
  local with_clippy="$1"
  echo "=== Running clean cargo suite (clippy=$with_clippy, NOEVIA_RUST_CANON=$NOEVIA_RUST_CANON) ==="
  (
    cd rs
    NOEVIA_RUST_CANON=0 cargo check -p boot-schema -p server-store -p server-account -p noevia-server --tests
    NOEVIA_RUST_CANON=0 cargo test -p boot-schema
    NOEVIA_RUST_CANON=0 cargo test -p server-store
    NOEVIA_RUST_CANON=0 cargo test -p server-account --lib trusted_devices::tests
    NOEVIA_RUST_CANON=0 cargo test -p server-account --tests
    NOEVIA_RUST_CANON=0 cargo test -p noevia-server --lib config::export_tests::trusted_device_switch_is_strict_and_off_by_default
    NOEVIA_RUST_CANON=0 cargo test -p noevia-server --lib account_routes::tests
    NOEVIA_RUST_CANON=0 cargo test -p noevia-server --lib bearer::tests
    NOEVIA_RUST_CANON=0 cargo test -p noevia-server --test egress_chokepoint
    if [[ "$with_clippy" == "with-clippy" ]]; then
      echo "=== Running scoped Clippy check on H68 target files ==="
      local clippy_out
      set +e
      clippy_out="$(NOEVIA_RUST_CANON=0 cargo clippy -p boot-schema -p server-store -p server-account -p noevia-server --lib --test egress_chokepoint --message-format=short -- -A clippy::result_unit_err -A clippy::mem_replace_option_with_some -A clippy::useless_conversion 2>&1)"
      local clippy_rc=$?
      set -e
      if [[ "$clippy_rc" -ne 0 ]]; then
        printf '%s\n' "$clippy_out" | tail -n 80
        echo "FAIL: Clippy failed with exit=$clippy_rc" >&2
        exit 1
      fi
      if printf '%s\n' "$clippy_out" | grep -E '(boot-schema/src/(lib|sql)|server-store/src/lib|server-account/src/(trusted_devices|lib|users|open|account)|noevia-server/src/(config|lib|account_routes|main))\.rs(:[0-9]+)*: (warning|error)(\[|:)'; then
        echo "FAIL: Clippy emitted warning/error in H68 changed files" >&2
        exit 1
      fi
      echo "PASS: zero Clippy warnings/errors in H68 changed files"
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
  (cd rs && NOEVIA_RUST_CANON=0 cargo test -p server-account --lib "$test_filter")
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
  "FAULT1_RED_drop_replay_detection" \
  "$TD_RS" \
  "trusted_devices::tests::invariant_3_and_4_replay_revokes_and_silent_session_lacks_step_up" \
  'if row.prev_token_hash.as_deref() == Some(presented_hash.as_str()) {' \
  'if false && row.prev_token_hash.as_deref() == Some(presented_hash.as_str()) {'

plant_and_verify_red \
  "FAULT2_RED_drop_step_up_gate_on_revoke" \
  "$TD_RS" \
  "trusted_devices::tests::invariant_3_and_4_replay_revokes_and_silent_session_lacks_step_up" \
  $'        if !has_fresh_step_up(&tx.reader(), authn, now)? {\n            return Ok(Err(()));' \
  $'        if false && !has_fresh_step_up(&tx.reader(), authn, now)? {\n            return Ok(Err(()));'

echo "=== Final clean re-run after restoring byte-identical SHA-256 ==="
sha256sum -c "$MANIFEST"
run_clean_suite "with-clippy"

echo "H68_ALL_CHECKS_PASS"
echo "H68_RC=0"
