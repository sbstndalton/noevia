#!/usr/bin/env bash
set -euo pipefail

# H55 Deterministic Usage + Burn-Rate Autorouter HTTP Endpoint verification runner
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

ROUTE_RS="rs/bins/noevia-server/src/usage_router_routes.rs"
LIB_RS="rs/bins/noevia-server/src/lib.rs"
CONFIG_RS="rs/bins/noevia-server/src/config.rs"

echo "=== SHA-256 of modified files ==="
sha256sum "$ROUTE_RS" "$LIB_RS" "$CONFIG_RS" "rs/Cargo.toml" "rs/Cargo.lock"

BACKUP="$(mktemp)"
restore_route() {
  if [[ "$ACTUAL_HEAD" != "no-git" ]]; then
    git checkout -- "$ROUTE_RS"
  else
    cp -f "$BACKUP" "$ROUTE_RS"
  fi
}
trap 'restore_route; rm -f "$BACKUP"' EXIT
cp -f "$ROUTE_RS" "$BACKUP"
ORIG_SHA="$(sha256sum "$ROUTE_RS" | awk '{print $1}')"

run_clean_suite() {
  local with_clippy="$1"
  echo "=== Running clean cargo suite (clippy=$with_clippy, NOEVIA_RUST_CANON=$NOEVIA_RUST_CANON) ==="
  (
    cd rs
    NOEVIA_RUST_CANON=0 cargo check -p noevia-server --tests
    NOEVIA_RUST_CANON=0 cargo test -p noevia-server --lib usage_router_routes
    NOEVIA_RUST_CANON=0 cargo test -p noevia-server --lib quota_hub_routes
    NOEVIA_RUST_CANON=0 cargo test -p noevia-server --lib bearer::tests
    NOEVIA_RUST_CANON=0 cargo test -p noevia-server --lib usage_router_api_switch_is_strict_and_off_by_default
    NOEVIA_RUST_CANON=0 cargo test -p noevia-server --test egress_chokepoint
    if [[ "$with_clippy" == "with-clippy" ]]; then
      echo "=== Running scoped Clippy check on H55 target files ==="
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
      if printf '%s\n' "$clippy_out" | grep -E '(usage_router_routes\.rs|src/lib\.rs|src/config\.rs)(:[0-9]+)*: (warning|error)(\[|:)'; then
        echo "FAIL: Clippy emitted warning/error in H55 target files" >&2
        exit 1
      fi
      echo "PASS: zero Clippy warnings/errors in H55 target files"
    fi
  )
}

plant_and_verify_red() {
  local label="$1"
  local needle="$2"
  local replacement="$3"
  echo "=== Planted fault: $label ==="
  restore_route
  python3 - "$ROUTE_RS" "$needle" "$replacement" <<'PY'
import sys
path, needle, replacement = sys.argv[1], sys.argv[2], sys.argv[3]
data = open(path, "r", encoding="utf-8").read()
count = data.count(needle)
print(f"ANCHOR_COUNT={count}")
if count != 1:
    raise SystemExit(f"Expected exactly 1 match for {needle!r}, found {count}")
open(path, "w", encoding="utf-8").write(data.replace(needle, replacement, 1))
PY
  touch "$ROUTE_RS"
  set +e
  (cd rs && NOEVIA_RUST_CANON=0 cargo test -p noevia-server --lib usage_router_routes)
  local rc=$?
  set -e
  restore_route
  touch "$ROUTE_RS"
  local restored_sha
  restored_sha="$(sha256sum "$ROUTE_RS" | awk '{print $1}')"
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
  "1_allow_non_admin_to_call_usage_router" \
  'fn is_admin_browser_session(id: &Identity) -> bool {
    matches!(id.credential, Credential::Session { .. })
        && id.user.role == Role::Admin
        && id.account_role == Role::Admin
        && !id.user.disabled
}' \
  'fn is_admin_browser_session(id: &Identity) -> bool {
    matches!(id.credential, Credential::Session { .. }) && !id.user.disabled
}'

plant_and_verify_red \
  "2_disable_privacy_private_local_only_wall" \
  '        requires_privacy_local_only: params.privacy_local_only,
        diary_tainted: false,
        allow_cloud: !params.privacy_local_only,' \
  '        requires_privacy_local_only: false,
        diary_tainted: false,
        allow_cloud: true,'

plant_and_verify_red \
  "3_allow_switch_zero_to_return_200" \
  'pub fn parse_switch(raw: Option<&str>) -> Result<bool, String> {
    crate::node_presence::parse_strict(SWITCH, raw)
}' \
  'pub fn parse_switch(raw: Option<&str>) -> Result<bool, String> {
    match raw {
        Some("0") => Ok(true),
        _ => crate::node_presence::parse_strict(SWITCH, raw),
    }
}'

echo "=== Final clean re-run after restoring byte-identical SHA-256 ==="
FINAL_SHA="$(sha256sum "$ROUTE_RS" | awk '{print $1}')"
if [[ "$FINAL_SHA" != "$ORIG_SHA" ]]; then
  echo "FAIL: Final SHA-256 mismatch ($FINAL_SHA != $ORIG_SHA)" >&2
  exit 1
fi
run_clean_suite "with-clippy"

echo "H55_ALL_CHECKS_PASS"
echo "H55_RC=0"
