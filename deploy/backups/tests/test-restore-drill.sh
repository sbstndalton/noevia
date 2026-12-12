#!/usr/bin/env bash
# Tests deploy/backups/restore-drill.sh (noevia#3586 restore drill): the drill must PASS on a healthy synthetic backup and
# must FAIL, on the right check, for each injected fault: a bit-flipped ciphertext, a tampered restored file, and a
# restore that would replay a pending external action. Synthetic data only. Needs age (AGE_BIN_DIR or PATH), python3,
# and zstd or Python 3.14+. Exit 77 (skip) when a tool is missing.
set -u
here="$(cd -- "$(dirname -- "$0")" && pwd)"; bk="$(dirname "$here")"
. "$here/crypt-fixture.sh"
crypt_fixture_tools || { echo "skip - age not found"; exit 77; }
command -v zstd >/dev/null 2>&1 || python3 -c 'import compression.zstd' 2>/dev/null || { echo "skip - need zstd or Python 3.14+"; exit 77; }
work=$(mktemp -d "${TMPDIR:-/tmp}/drill-test.XXXXXX"); trap 'chmod -R u+rwX "${work:?}" 2>/dev/null; rm -rf -- "${work:?}"' EXIT
fails=0; passes=0
check() { if eval "$2"; then passes=$((passes+1)); echo "ok - $1"; else fails=$((fails+1)); echo "FAIL - $1"; printf '%s\n' "${out:-}" | tail -15 | sed 's/^/    | /'; fi; }
drill() { local name=$1; shift; out=$(env "$@" bash "$bk/restore-drill.sh" --blob-mb 2 --workdir "$work/w-$name" --report "$work/r-$name" 2>&1); rc=$?; }
status_of() { awk -F'\t' -v id="$2" '$1 == id {print $2}' "$work/r-$1/results.tsv"; }

drill base DRILL_FAULT=none
check "healthy drill passes every check" '[ $rc = 0 ] && ! grep -q "^FAIL" <<<"$out" && grep -q "^drill PASS" <<<"$out"'
for id in backup.encrypt restore.key1 restore.isolated key.recovery.both key.wrong key.tamper verify.files verify.perms verify.owner \
          verify.db.integrity verify.index verify.workflow verify.tasks verify.evidence rpo.loss replay.held replay.none; do
  check "check $id present and PASS" '[ "$(status_of base $id)" = PASS ]'
done
check "report written with RTO and RPO" 'grep -q "RTO (drill)" "$work/r-base/report.md" && grep -q "RPO (drill)" "$work/r-base/report.md"'
check "report holds no key material" '! grep -rqE "AGE-SECRET-KEY|age1pq1|SYNTHETIC-KEY" "$work/r-base"'
check "workdir removed after the run" '[ ! -e "$work/w-base" ]'

drill bitflip DRILL_FAULT=bitflip
check "bit-flipped ciphertext: drill FAILS at restore" '[ $rc != 0 ] && [ "$(status_of bitflip restore.key1)" = FAIL ] && [ "$(status_of bitflip verify.files)" = FAIL ]'
drill tamper DRILL_FAULT=tamper
check "tampered restored file: drill FAILS on files, others stay PASS" '[ $rc != 0 ] && [ "$(status_of tamper verify.files)" = FAIL ] && [ "$(status_of tamper restore.key1)" = PASS ]'
drill replay DRILL_FAULT=replay
check "replayed external action: drill FAILS on the replay checks" '[ $rc != 0 ] && [ "$(status_of replay replay.held)" = FAIL ] && [ "$(status_of replay replay.none)" = FAIL ]'

mkdir -p "$work/notempty" && : >"$work/notempty/x"
out=$(bash "$bk/restore-drill.sh" --workdir "$work/notempty" 2>&1); rc=$?
check "a non-empty workdir is refused" '[ $rc = 2 ]'

echo "restore-drill tests: $passes passed, $fails failed"
[ "$fails" = 0 ]
