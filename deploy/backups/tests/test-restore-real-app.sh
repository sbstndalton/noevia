#!/usr/bin/env bash
# Tests deploy/backups/restore-real-app.sh against the REAL noevia-server binary on synthetic data:
#   - healthy run: all checks PASS (startup reconcile, workflow import, index search, permissions, health)
#   - fault 1 (corrupt): corrupted restored cowork.db + journal -> FAILS on perms.files, index.db_integrity, app.ready
#   - fault 2 (missing_key): missing restored secrets.key -> FAILS on perms.files, perms.unseal
#   - fault 3 (replay_external): simulated replayed external effect -> FAILS on reconcile.no_replay
#   - fault 4 (corrupt_journal): corrupted restored task journal -> FAILS on perms.files, reconcile.tasks.code (409)
# Synthetic data only; loopback ephemeral ports only. Exit 77 if required tools/binary are missing.
set -u
here="$(cd -- "$(dirname -- "$0")" && pwd)"
bk="$(dirname "$here")"
. "$here/crypt-fixture.sh"
crypt_fixture_tools || { echo "skip - age not found"; exit 77; }
if ! command -v zstd >/dev/null 2>&1    && ! python3 -c 'import compression.zstd' 2>/dev/null    && ! /usr/bin/python3 -c 'import compression.zstd' 2>/dev/null; then
  echo "skip - need zstd or Python 3.14+"
  exit 77
fi
repo_root="$(cd "$bk/../.." && pwd)"
bin_found="${NOEVIA_SERVER_BIN:-}"
if [ -z "$bin_found" ]; then
  for cand in "${CARGO_TARGET_DIR:-}/debug/noevia-server" "${CARGO_TARGET_DIR:-}/release/noevia-server"               "$repo_root/rs/target/debug/noevia-server" "$repo_root/rs/target/release/noevia-server"; do
    [ -n "$cand" ] && [ -x "$cand" ] && { bin_found="$cand"; break; }
  done
fi
[ -n "$bin_found" ] && [ -x "$bin_found" ] || { echo "skip - noevia-server binary not built (set NOEVIA_SERVER_BIN)"; exit 77; }

work="$(mktemp -d "${TMPDIR:-/tmp}/real-restore-test.XXXXXX")"
trap 'chmod -R u+rwX "${work:?}" 2>/dev/null; rm -rf -- "${work:?}"' EXIT

passes=0
fails=0
check() {
  if eval "$2"; then
    passes=$((passes + 1))
    echo "ok - $1"
  else
    fails=$((fails + 1))
    echo "FAIL - $1"
    printf '%s\n' "${out:-}" | tail -20 | sed 's/^/    | /'
  fi
}

run_drill() {
  local name=$1; shift
  out="$(env "$@" bash "$bk/restore-real-app.sh" --blob-mb 1 --workdir "$work/w-$name" --report "$work/r-$name" 2>&1)"
  rc=$?
}
status_of() { awk -F'\t' -v id="$2" '$1 == id {print $2}' "$work/r-$1/results.tsv"; }

# 1. Healthy run
run_drill base REAL_FAULT=none
check "healthy real-app restore passes every check" '[ $rc = 0 ] && ! grep -q "^FAIL " <<<"$out" && grep -q "^real-app-restore PASS" <<<"$out"'
for id in backup.encrypt restore.decrypt key.recovery.second key.wrong_age \
          perms.files index.db_integrity app.ready app.setup_status app.health \
          reconcile.agents.runs reconcile.agents.audit reconcile.tasks.code reconcile.tasks.browser reconcile.no_replay \
          workflow.n8n_import workflow.app_import index.workspace index.project_search index.chat_search \
          perms.unseal perms.rbac; do
  check "check $id present and PASS" '[ "$(status_of base "$id")" = PASS ]'
done
check "report records measured synthetic RTO without extrapolation" 'grep -q "RTO_ready" "$work/r-base/report.md" && grep -q "NOT extrapolated" "$work/r-base/report.md"'
check "report contains no key or token material" '! grep -rqE "AGE-SECRET-KEY|age1pq1|sk-synth-6a-|qa-real-restore-|qa-real-pass-" "$work/r-base"'
check "workdir cleaned up after run" '[ ! -e "$work/w-base" ]'

# 2. Fault 1: corrupted restored file (cowork.db + journal)
run_drill corrupt REAL_FAULT=corrupt
check "fault corrupt: drill FAILS on file manifest, DB integrity and server /api/ready" \
  '[ $rc != 0 ] && [ "$(status_of corrupt perms.files)" = FAIL ] && [ "$(status_of corrupt index.db_integrity)" = FAIL ] && [ "$(status_of corrupt app.ready)" = FAIL ]'

# 3. Fault 2: missing secrets.key
run_drill missing_key REAL_FAULT=missing_key
check "fault missing_key: drill FAILS on perms.files and perms.unseal (provider key unreadable)" \
  '[ $rc != 0 ] && [ "$(status_of missing_key perms.files)" = FAIL ] && [ "$(status_of missing_key perms.unseal)" = FAIL ] && [ "$(status_of missing_key app.ready)" = PASS ]'

# 4. Fault 3: replayed external effect
run_drill replay REAL_FAULT=replay_external
check "fault replay_external: drill FAILS on reconcile.no_replay while reconcile holds tasks" \
  '[ $rc != 0 ] && [ "$(status_of replay reconcile.no_replay)" = FAIL ] && [ "$(status_of replay reconcile.agents.runs)" = PASS ]'

# 5. Fault 4: corrupted restored task journal (409 unreadable)
run_drill cjournal REAL_FAULT=corrupt_journal
check "fault corrupt_journal: drill FAILS on perms.files and reconcile.tasks.code (409 unreadable journal)" \
  '[ $rc != 0 ] && [ "$(status_of cjournal perms.files)" = FAIL ] && [ "$(status_of cjournal reconcile.tasks.code)" = FAIL ] && [ "$(status_of cjournal app.ready)" = PASS ]'

echo "restore-real-app tests: $passes passed, $fails failed"
[ "$fails" = 0 ]
