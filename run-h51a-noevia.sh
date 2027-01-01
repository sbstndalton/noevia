#!/usr/bin/env bash
set -euo pipefail

# H51a Option C Cross-Origin Frame Handover + Admin allowlist bypass fix verification runner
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
LIB_RS="rs/bins/noevia-server/src/lib.rs"

echo "=== SHA-256 of modified files ==="
sha256sum "$BRIDGE_RS" "$LIB_RS" "rs/Cargo.toml" "rs/Cargo.lock"

BACKUP="$(mktemp)"
restore_bridge() {
  if [[ "$ACTUAL_HEAD" != "no-git" ]]; then
    git checkout -- "$BRIDGE_RS"
  else
    cp -f "$BACKUP" "$BRIDGE_RS"
  fi
}
trap 'restore_bridge; rm -f "$BACKUP"' EXIT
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
      echo "=== Running scoped Clippy check on H51a target files ==="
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
      if printf '%s\n' "$clippy_out" | grep -E '(t3_bridge\.rs|src/lib\.rs)(:[0-9]+)*: (warning|error)(\[|:)'; then
        echo "FAIL: Clippy emitted warning/error in H51a target files" >&2
        exit 1
      fi
      echo "PASS: zero Clippy warnings/errors in H51a target files"
    fi
  )
}

plant_and_verify_red() {
  local label="$1"
  local needle="$2"
  local replacement="$3"
  echo "=== Planted fault: $label ==="
  restore_bridge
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
  restore_bridge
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
  "1_readd_role_admin_bypass_in_account_allowed" \
  'fn account_allowed(id: &server_auth::Identity, allowed_accounts: &[String]) -> bool {
    !allowed_accounts.is_empty() && allowed_accounts.iter().any(|a| a == &id.user.id)
}' \
  'fn account_allowed(id: &server_auth::Identity, allowed_accounts: &[String]) -> bool {
    if id.user.role == server_auth::Role::Admin {
        return true;
    }
    !allowed_accounts.is_empty() && allowed_accounts.iter().any(|a| a == &id.user.id)
}'

plant_and_verify_red \
  "2_skip_single_use_ticket_removal_in_handover_exchange" \
  '        let Some(t) = reg.handover_tickets.remove(&ticket_hash) else {' \
  '        let Some(t) = reg.handover_tickets.get(&ticket_hash).cloned() else {'

plant_and_verify_red \
  "3_allow_non_t3_path_on_frame_host" \
  '    let path_ok = whatwg.as_deref() == Some(raw)
        && (raw == BASE_PATH || raw.starts_with(PREFIX))
        && !raw.contains("..")
        && !raw.contains("//")
        && !raw.bytes().any(|b| b < 0x20 || b == 0x7f || b == b'\''\\'\'');' \
  '    let path_ok = true;'

echo "=== Final clean re-run after restoring byte-identical SHA-256 ==="
FINAL_SHA="$(sha256sum "$BRIDGE_RS" | awk '{print $1}')"
if [[ "$FINAL_SHA" != "$ORIG_SHA" ]]; then
  echo "FAIL: Final SHA-256 mismatch ($FINAL_SHA != $ORIG_SHA)" >&2
  exit 1
fi
run_clean_suite "with-clippy"

echo "H51A_ALL_CHECKS_PASS"
echo "H51A_RC=0"
