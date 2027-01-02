#!/usr/bin/env bash
set -euo pipefail

# H72 (OBS-2 + OBS-3 pre-enablement hardening on H68 Slice A, NOEVIA_TRUSTED_DEVICE=0 OFF by default)
# verification runner (remote Linux build host only — never run cargo/rustc on Darwin).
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

ACCT_ROUTES_RS="rs/bins/noevia-server/src/account_routes.rs"
OPEN_RS="rs/crates/server-account/src/open.rs"
TD_RS="rs/crates/server-account/src/trusted_devices.rs"

echo "=== SHA-256 of changed and pinned files ==="
sha256sum "$ACCT_ROUTES_RS" "$OPEN_RS" "$TD_RS" "run-h72-noevia.sh" "rs/Cargo.toml" "rs/Cargo.lock"

TMPDIR_BAK="$(mktemp -d)"
MANIFEST="$TMPDIR_BAK/orig.sha256"
sha256sum "$ACCT_ROUTES_RS" "$OPEN_RS" > "$MANIFEST"
cp -f "$ACCT_ROUTES_RS" "$TMPDIR_BAK/account_routes.rs"
cp -f "$OPEN_RS" "$TMPDIR_BAK/open.rs"

restore_all() {
  if [[ "$ACTUAL_HEAD" != "no-git" ]]; then
    git checkout -- "$ACCT_ROUTES_RS" "$OPEN_RS"
  else
    cp -f "$TMPDIR_BAK/account_routes.rs" "$ACCT_ROUTES_RS"
    cp -f "$TMPDIR_BAK/open.rs" "$OPEN_RS"
  fi
}
trap 'restore_all; rm -rf "$TMPDIR_BAK"' EXIT

run_clean_suite() {
  local with_clippy="$1"
  echo "=== Running clean cargo suite (clippy=$with_clippy, NOEVIA_RUST_CANON=$NOEVIA_RUST_CANON) ==="
  (
    cd rs
    NOEVIA_RUST_CANON=0 cargo check -p server-account -p noevia-server --tests
    NOEVIA_RUST_CANON=0 cargo test -p server-account --lib trusted_devices::tests
    NOEVIA_RUST_CANON=0 cargo test -p server-account --lib open::tests
    NOEVIA_RUST_CANON=0 cargo test -p noevia-server --lib account_routes::tests
    NOEVIA_RUST_CANON=0 cargo test -p noevia-server --lib bearer::tests
    NOEVIA_RUST_CANON=0 cargo test -p noevia-server --test egress_chokepoint
    if [[ "$with_clippy" == "with-clippy" ]]; then
      echo "=== Running scoped Clippy check on H72 target files ==="
      local clippy_out
      set +e
      clippy_out="$(NOEVIA_RUST_CANON=0 cargo clippy -p server-account -p noevia-server --lib --test egress_chokepoint --message-format=short -- -A clippy::result_unit_err -A clippy::mem_replace_option_with_some -A clippy::useless_conversion 2>&1)"
      local clippy_rc=$?
      set -e
      if [[ "$clippy_rc" -ne 0 ]]; then
        printf '%s\n' "$clippy_out" | tail -n 80
        echo "FAIL: Clippy failed with exit=$clippy_rc" >&2
        exit 1
      fi
      if printf '%s\n' "$clippy_out" | grep -E '(server-account/src/(open|trusted_devices)|noevia-server/src/account_routes)\.rs(:[0-9]+)*: (warning|error)(\[|:)'; then
        echo "FAIL: Clippy emitted warning/error in H72 changed files" >&2
        exit 1
      fi
      echo "PASS: zero Clippy warnings/errors in H72 changed files"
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
  set +e
  (cd rs && NOEVIA_RUST_CANON=0 cargo test -p "$pkg" --lib "$test_filter")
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
  "FAULT1_RED_obs2_drop_refresh_401_sweep" \
  "noevia-server" \
  "$ACCT_ROUTES_RS" \
  "account_routes::tests::trusted_device_refresh_401_triggers_session_ended_sweep_predicates" \
  $'fn is_trusted_device_refresh_request(trusted_device: bool, method: &str, path: &str) -> bool {\n    trusted_device' \
  $'fn is_trusted_device_refresh_request(trusted_device: bool, method: &str, path: &str) -> bool {\n    false && trusted_device'

plant_and_verify_red \
  "FAULT2_RED_obs3_validate_trust_device_before_password_check" \
  "server-account" \
  "$OPEN_RS" \
  "open::tests::password_login_validates_trust_device_after_password_check" \
  $'    let signed_in = match (ok, usable) {\n        (true, Some((id, _, _, epoch))) => {\n            let trust_device = if acct.trusted_device {' \
  $'    if acct.trusted_device {\n        let _ = crate::trusted_devices::parse_trust_device_opt_in(body)?;\n    }\n    let signed_in = match (ok, usable) {\n        (true, Some((id, _, _, epoch))) => {\n            let trust_device = if acct.trusted_device {'

echo "=== Final clean re-run after restoring byte-identical SHA-256 ==="
sha256sum -c "$MANIFEST"
run_clean_suite "with-clippy"

echo "H72_ALL_CHECKS_PASS"
echo "H72_RC=0"
