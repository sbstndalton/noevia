#!/usr/bin/env bash
set -euo pipefail

# H53 Sanitized QuotaHub -> usage-snapshot.jsonl Atomic Feed verification runner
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

FEED_RS="rs/bins/noevia-server/src/t3_usage_feed.rs"
HUB_RS="rs/bins/noevia-server/src/quota_hub_routes.rs"
CONFIG_RS="rs/bins/noevia-server/src/config.rs"
LIB_RS="rs/bins/noevia-server/src/lib.rs"

echo "=== SHA-256 of modified files ==="
sha256sum "$FEED_RS" "$HUB_RS" "$CONFIG_RS" "$LIB_RS" "rs/Cargo.toml" "rs/Cargo.lock"

BACKUP="$(mktemp)"
restore_feed() {
  if [[ "$ACTUAL_HEAD" != "no-git" ]]; then
    git checkout -- "$FEED_RS"
  else
    cp -f "$BACKUP" "$FEED_RS"
  fi
}
trap 'restore_feed; rm -f "$BACKUP"' EXIT
cp -f "$FEED_RS" "$BACKUP"
ORIG_SHA="$(sha256sum "$FEED_RS" | awk '{print $1}')"

run_clean_suite() {
  local with_clippy="$1"
  echo "=== Running clean cargo suite (clippy=$with_clippy, NOEVIA_RUST_CANON=$NOEVIA_RUST_CANON) ==="
  (
    cd rs
    NOEVIA_RUST_CANON=0 cargo check -p noevia-server --tests
    NOEVIA_RUST_CANON=0 cargo test -p noevia-server --lib t3_usage_feed
    NOEVIA_RUST_CANON=0 cargo test -p noevia-server --lib quota_hub_routes
    NOEVIA_RUST_CANON=0 cargo test -p noevia-server --lib bearer::tests
    NOEVIA_RUST_CANON=0 cargo test -p noevia-server --test egress_chokepoint
    if [[ "$with_clippy" == "with-clippy" ]]; then
      echo "=== Running scoped Clippy check on H53 target files ==="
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
      if printf '%s\n' "$clippy_out" | grep -E '(t3_usage_feed\.rs|quota_hub_routes\.rs|src/config\.rs|src/lib\.rs)(:[0-9]+)*: (warning|error)(\[|:)'; then
        echo "FAIL: Clippy emitted warning/error in H53 target files" >&2
        exit 1
      fi
      echo "PASS: zero Clippy warnings/errors in H53 target files"
    fi
  )
}

plant_and_verify_red() {
  local label="$1"
  local needle="$2"
  local replacement="$3"
  echo "=== Planted fault: $label ==="
  restore_feed
  python3 - "$FEED_RS" "$needle" "$replacement" <<'PY'
import sys
path, needle, replacement = sys.argv[1], sys.argv[2], sys.argv[3]
data = open(path, "r", encoding="utf-8").read()
count = data.count(needle)
print(f"ANCHOR_COUNT={count}")
if count != 1:
    raise SystemExit(f"Expected exactly 1 match for {needle!r}, found {count}")
open(path, "w", encoding="utf-8").write(data.replace(needle, replacement, 1))
PY
  touch "$FEED_RS"
  set +e
  (cd rs && NOEVIA_RUST_CANON=0 cargo test -p noevia-server --lib t3_usage_feed)
  local rc=$?
  set -e
  restore_feed
  touch "$FEED_RS"
  local restored_sha
  restored_sha="$(sha256sum "$FEED_RS" | awk '{print $1}')"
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
  "1_allow_diary_novie_path_in_validate_snapshot_path" \
  '    if FORBIDDEN_PATH_NEEDLES.iter().any(|needle| lower.contains(needle)) {
        return Err(format!(
            "{SNAPSHOT_PATH_ENV}: forbidden private or secret path segment"
        ));
    }' \
  '    let _ = &lower;'

plant_and_verify_red \
  "2_emit_zero_when_used_pct_is_null" \
  'fn normalize_used_pct(raw: Option<&Value>) -> Option<f64> {
    let pct = raw.and_then(Value::as_f64)?;' \
  'fn normalize_used_pct(raw: Option<&Value>) -> Option<f64> {
    let pct = raw.and_then(Value::as_f64).unwrap_or(0.0);'

plant_and_verify_red \
  "3_skip_symlink_refusal_check_in_write_snapshot_atomic" \
  '    let parent_meta = fs::symlink_metadata(parent)
        .map_err(|_| "snapshot parent directory is unavailable".to_owned())?;
    if parent_meta.file_type().is_symlink() || !parent_meta.file_type().is_dir() {
        return Err("snapshot parent directory must be a real directory, not a symlink".to_owned());
    }
    match fs::symlink_metadata(path) {
        Ok(target_meta) => {
            if target_meta.file_type().is_symlink() {
                return Err("snapshot target must not be a symlink".to_owned());
            }
            if !target_meta.file_type().is_file() {
                return Err("snapshot target must be a regular file".to_owned());
            }
        }
        Err(err) if err.kind() == io::ErrorKind::NotFound => {}
        Err(_) => return Err("snapshot target metadata check failed".to_owned()),
    }' \
  '    let _ = fs::metadata(parent);'

echo "=== Final clean re-run after restoring byte-identical SHA-256 ==="
FINAL_SHA="$(sha256sum "$FEED_RS" | awk '{print $1}')"
if [[ "$FINAL_SHA" != "$ORIG_SHA" ]]; then
  echo "FAIL: Final SHA-256 mismatch ($FINAL_SHA != $ORIG_SHA)" >&2
  exit 1
fi
run_clean_suite "with-clippy"

echo "H53_ALL_CHECKS_PASS"
echo "H53_RC=0"
