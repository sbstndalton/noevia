#!/usr/bin/env bash
set -euo pipefail

# H95 (Direct Model-Wire Contract Alignment) remote Linux build host verification runner
# (remote Linux build host only — never run cargo/rustc on Darwin).
if [[ "$(uname -s)" == "Darwin" ]]; then
  echo "FAIL: refusing to run cargo/rustc on Darwin; run on the remote Linux build host" >&2
  exit 1
fi

EXPECTED_HEAD="${EXPECTED_HEAD:-}"
SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
ROOT_DIR="$(cd "$SCRIPT_DIR/../../.." && pwd)"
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

TARGET_RS="rs/bins/noevia-server/src/gateway_chat.rs"
RUNNER_SH="rs/bins/noevia-server/run-h95-noevia.sh"

echo "=== SHA-256 of changed and pinned files ==="
sha256sum "$TARGET_RS" "$RUNNER_SH" "rs/bins/noevia-server/src/t3_model_wire.rs" "rs/Cargo.toml" "rs/Cargo.lock"

TMPDIR_BAK="$(mktemp -d)"
MANIFEST="$TMPDIR_BAK/orig.sha256"
sha256sum "$TARGET_RS" > "$MANIFEST"
cp -f "$TARGET_RS" "$TMPDIR_BAK/gateway_chat.rs"

restore_all() {
  cp -f "$TMPDIR_BAK/gateway_chat.rs" "$TARGET_RS"
}
trap 'restore_all; rm -rf "$TMPDIR_BAK"' EXIT

echo "=== Running clean H95 cargo tests and clippy ==="
(
  cd rs
  NOEVIA_RUST_CANON=0 cargo test -p noevia-server --lib gateway_chat
  NOEVIA_RUST_CANON=0 cargo test -p noevia-server --lib t3_model_wire
  NOEVIA_RUST_CANON=0 cargo clippy -p noevia-server --all-targets -- -D warnings
)

plant_and_verify_red() {
  local label="$1"
  local test_filter="$2"
  local needle="$3"
  local replacement="$4"
  echo "=== Planted fault: $label ==="
  restore_all
  python3 - "$TARGET_RS" "$needle" "$replacement" <<'PY'
import sys
path, needle, replacement = sys.argv[1], sys.argv[2], sys.argv[3]
data = open(path, "r", encoding="utf-8").read()
count = data.count(needle)
print(f"ANCHOR_COUNT={count}")
if count != 1:
    raise SystemExit(f"Expected exactly 1 match for {needle!r}, found {count}")
open(path, "w", encoding="utf-8").write(data.replace(needle, replacement, 1))
PY
  touch "$TARGET_RS"
  set +e
  (cd rs && NOEVIA_RUST_CANON=0 cargo test -p noevia-server --lib "$test_filter")
  local rc=$?
  set -e
  if [[ "$rc" -eq 0 ]]; then
    echo "FAIL: planted fault '$label' stayed GREEN" >&2
    restore_all
    exit 1
  fi
  echo "PASS: planted fault '$label' caught RED (exit=$rc)"
}

plant_and_verify_red \
  "fault1_diary_role_accepted" \
  "gateway_chat::tests::noevia_role_field_normalizes_and_rejects_invalid_or_diary_values" \
  '"code" | "noevia/code" => Some("code"),' \
  '"code" | "noevia/code" | "diary" => Some("code"),'

plant_and_verify_red \
  "fault2_thinking_off_inverted" \
  "gateway_chat::tests::top_level_wire_kwargs_map_without_overriding_explicit_kwargs" \
  'clean.insert("enable_thinking".into(), Value::Bool(false));' \
  'clean.insert("enable_thinking".into(), Value::Bool(true));'

restore_all
echo "=== Verifying restored SHA-256 ==="
sha256sum -c "$MANIFEST"
echo "PASS: H95 runner complete (clean tests + clippy + 2 RED faults + restored SHA-256)"
