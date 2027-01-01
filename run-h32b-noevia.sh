#!/usr/bin/env bash
set -euo pipefail

# H32b (ONE-APP Step 4) verification runner — remote build host only.
EXPECTED_HEAD="${EXPECTED_HEAD:-}"
ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
cd "$ROOT_DIR"

echo "HOST=$(hostname)"
ACTUAL_HEAD="$(git rev-parse HEAD 2>/dev/null || echo 'staged-no-git')"
echo "ACTUAL_HEAD=$ACTUAL_HEAD"
if [[ -n "$EXPECTED_HEAD" ]]; then
  echo "EXPECTED_HEAD=$EXPECTED_HEAD"
  if git rev-parse --is-inside-work-tree >/dev/null 2>&1; then
    if [[ "$ACTUAL_HEAD" != "$EXPECTED_HEAD" ]]; then
      echo "FAIL: HEAD mismatch ($ACTUAL_HEAD != $EXPECTED_HEAD)" >&2
      exit 1
    fi
  else
    echo "INFO: No .git worktree present (staged); relying on strict SHA-256 verification of target files."
  fi
fi

TARGET_FILES=(
  "rs/crates/autorouter/src/video_split.rs"
  "rs/crates/autorouter/src/lib.rs"
  "run-h32b-noevia.sh"
)

echo "=== SHA-256 of modified files ==="
sha256sum "${TARGET_FILES[@]}"

VIDEO_RS="rs/crates/autorouter/src/video_split.rs"
BACKUP="$(mktemp)"
trap 'cp -f "$BACKUP" "$VIDEO_RS"; rm -f "$BACKUP"' EXIT
cp -f "$VIDEO_RS" "$BACKUP"
ORIG_SHA="$(sha256sum "$VIDEO_RS" | awk '{print $1}')"

run_clean_suite() {
  echo "=== Running clean cargo test & clippy suite ==="
  (
    cd rs
    cargo test -p autorouter --lib video_split::tests -- --nocapture
    cargo clippy -p autorouter --lib -- -D warnings
  )
}

plant_and_verify_red() {
  local label="$1"
  local needle="$2"
  local replacement="$3"
  echo "=== Planted fault: $label ==="
  cp -f "$BACKUP" "$VIDEO_RS"
  python3 - "$VIDEO_RS" "$needle" "$replacement" <<'PY'
import sys
path, needle, replacement = sys.argv[1], sys.argv[2], sys.argv[3]
data = open(path, "r", encoding="utf-8").read()
count = data.count(needle)
if count != 1:
    raise SystemExit(f"Expected exactly 1 match for {needle!r}, found {count}")
open(path, "w", encoding="utf-8").write(data.replace(needle, replacement, 1))
PY
  set +e
  (cd rs && cargo test -p autorouter --lib video_split::tests)
  local rc=$?
  set -e
  cp -f "$BACKUP" "$VIDEO_RS"
  local restored_sha
  restored_sha="$(sha256sum "$VIDEO_RS" | awk '{print $1}')"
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

run_clean_suite

plant_and_verify_red \
  "1_allow_excess_frames" \
  "if frame_cap == 0 || frame_cap > MAX_VIDEO_FRAMES {" \
  "if false && (frame_cap == 0 || frame_cap > MAX_VIDEO_FRAMES) {"

plant_and_verify_red \
  "2_allow_watcher_reply_to_owner" \
  $'        NovieAvailability::Busy => (\n            WatchTarget::SpecializedWatcher {\n                may_reply_to_owner: false,' \
  $'        NovieAvailability::Busy => (\n            WatchTarget::SpecializedWatcher {\n                may_reply_to_owner: true,'

plant_and_verify_red \
  "3_allow_remote_egress" \
  "if let Some(scheme) = detect_remote_scheme(trimmed) {" \
  "if let Some(scheme) = Option::<String>::None {"

echo "=== Final clean re-run after restoring byte-identical SHA-256 ==="
FINAL_SHA="$(sha256sum "$VIDEO_RS" | awk '{print $1}')"
echo "ORIG_SHA=$ORIG_SHA"
echo "FINAL_SHA=$FINAL_SHA"
if [[ "$FINAL_SHA" != "$ORIG_SHA" ]]; then
  echo "FAIL: Final SHA-256 mismatch ($FINAL_SHA != $ORIG_SHA)" >&2
  exit 1
fi
run_clean_suite

echo "H32B_ALL_CHECKS_PASS"
