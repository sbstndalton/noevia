#!/bin/bash
# backup-crypt-prerun.sh pre-run <planned set dir> : Appdata Backup "pre-run" hook (noevia#3586).
# 1. Records the planned set (the post-container hook encrypts into it).
# 2. Repeats every open alert: an ENCRYPT-FAILED, SECURITY-SCAN-FAILED or SWEEP-STOPPED marker; notices a sweep that
#    was stopped (kill -9, power loss) and never finished.
# 3. Checks the pinned age binary and recipients NOW, so a broken setup alerts before tonight's plaintext is written.
# 4. Catches up, within PRERUN_BUDGET seconds, small (<= SMALL_MAX) plaintext left in earlier sets made since the
#    cut-over (folders not on the baseline list); bigger leftovers are named in an alert and left to the post-run
#    wrapper, which finishes them. The run is never held up longer than the budget.
# Exit 0 always. Prints names and counts only.
set -uo pipefail; umask 077; trap '' HUP
HERE=$(cd -- "$(dirname -- "$0")" && pwd); . "$HERE/encrypt-lib.sh"; CRYPT_PROG=pre-run
crypt_load_conf || { echo "backup-crypt pre-run: configuration unusable ($CRYPT_WHY); nothing done"; exit 0; }
[ "${1:-}" = pre-run ] || { crypt_log "called as [${1:-}] (expected pre-run <dir>): nothing done"; exit 0; }
dest=${2:-}
printf '%s %s\n' "$(date +%s)" "$dest" >"$CRYPT_STATE/current-set"
crypt_log "run starts: planned set $(basename -- "$dest") delete=$CRYPT_DELETE"

for m in ENCRYPT-FAILED SECURITY-SCAN-FAILED SWEEP-STOPPED; do
  [ -e "$CRYPT_STATE/$m" ] && crypt_alert "Backup encryption: $m still open" "$(wc -l <"$CRYPT_STATE/$m") record(s) since $(head -c 20 "$CRYPT_STATE/$m"); see $CRYPT_STATE/$m"
done
if st=$(crypt_sweep_stale); then
  read -r _ s0 sdir <<<"$st"
  crypt_mark SWEEP-STOPPED "Backup encryption sweep was stopped" "a sweep of $(basename -- "$sdir") started $(date -u -d "@$s0" +%FT%TZ 2>/dev/null) never finished; finishing it now and in the post-run wrapper"
  crypt_sweep_end
fi
if ! crypt_preflight; then
  crypt_mark ENCRYPT-FAILED "Backup encryption NOT ready" "pre-run: $CRYPT_WHY; tonight's backup will stay plaintext until this is fixed"
  exit 0
fi

exec 9>>"$CRYPT_STATE/sweep.lock"
flock -w 60 9 || { crypt_alert "Backup encryption" "pre-run: sweep lock busy; catch-up skipped"; exit 0; }
deadline=$(( $(date +%s) + CRYPT_PRERUN_BUDGET )); big=; nenc=0; nfail=0
for d in $(ls -1d "$CRYPT_BACKUP_ROOT"/ab_[0-9]* 2>/dev/null | LC_ALL=C sort -r | head -n 14); do
  [ -d "$d" ] && [ ! -L "$d" ] && [ "$d" != "$dest" ] || continue
  crypt_baseline_has "$(basename -- "$d")" && continue
  crypt_sweep_begin "$d"
  crypt_sweep_dir "$d" "$CRYPT_SMALL_MAX" "$deadline"
  nenc=$((nenc + CRYPT_N_ENC)); nfail=$((nfail + CRYPT_N_FAIL))
  [ -z "$CRYPT_BIG_NAMES" ] || big="$big$(basename -- "$d"):[$CRYPT_BIG_NAMES] "
  [ "$CRYPT_N_FAIL" = 0 ] || crypt_mark ENCRYPT-FAILED "Backup NOT encrypted" "pre-run catch-up $(basename -- "$d"): $CRYPT_FAILED_NAMES"
  if [ "$CRYPT_N_ENC" -gt 0 ]; then crypt_plainsums "$d" checksums.plain.sha256; crypt_rewrite_checksums "$d"; fi
  crypt_lock_set "$d"
  crypt_sweep_end
done
[ -z "$big" ] || crypt_alert "Backup encryption: plaintext left in older sets" "pre-run left these for the post-run wrapper: $big"
crypt_log "pre-run done: catch-up encrypted=$nenc failed=$nfail"
exit 0
