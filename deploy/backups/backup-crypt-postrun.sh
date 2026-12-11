#!/bin/bash
# backup-crypt-postrun.sh post-run <set dir|false> <true|false> : Appdata Backup "post-run" wrapper (noevia#3586).
# Set it as the plugin's post-run script in place of the borg replica script; it ENDS by exec'ing that script
# (BORG in crypt.conf) with exactly the same arguments, whatever happened before (also with encryption broken).
# Before that it:
#  1. encrypts every file of this run's set (also a "-failed" set) that may not stay plain: Jellyfin and other big
#     archives, the flash zip, extra_files, my-*.xml, backup.debug.log; then any plaintext a stopped sweep left in
#     earlier sets made since the cut-over (the "next run finishes" rule);
#  2. writes checksums.plain.sha256 (plaintext hashes, for sha256sum -c after an owner-side decrypt) and rewrites the
#     plugin's checksums.sha256 for the changed names (the plugin's verify keeps working on the list);
#  3. runs the scanner over every folder made since the cut-over; a problem is loud (alert + SECURITY-SCAN-FAILED);
#  4. records the sweep in STATE/last-sweep (the monitor checks it).
# The plugin ignores hook exit codes, so every failure is an alert and a marker in STATE; the plaintext is kept.
# Its own output goes to STATE/postrun-<UTC>.log on the SSD (the plugin keeps post-run output in RAM only).
# Prints names and counts only.
set -uo pipefail; umask 077; trap '' HUP
HERE=$(cd -- "$(dirname -- "$0")" && pwd); . "$HERE/encrypt-lib.sh"; CRYPT_PROG=post-run
ARGS=("$@")
borg_exec() {
  [ -n "${CRYPT_BORG:-}" ] && [ -x "$CRYPT_BORG" ] || { crypt_alert "Backup post-run" "the borg replica script ${CRYPT_BORG:-?} is missing or not executable: replica NOT run"; exit 1; }
  exec "$CRYPT_BORG" "${ARGS[@]}"
}
if ! crypt_load_conf; then
  echo "backup-crypt post-run: configuration unusable ($CRYPT_WHY): nothing encrypted"
  /usr/local/emhttp/webGui/scripts/notify -e 'Backup encryption (#3586)' -s 'Backup NOT encrypted' -d "post-run: configuration unusable ($CRYPT_WHY)" -i alert >/dev/null 2>&1 || true
  CRYPT_BORG=/mnt/docker/appdata/media-stack-maintenance/replicate-nextcloud-borg.sh; borg_exec
fi

sweep() {
  local dest=${ARGS[1]:-false} ok=${ARGS[2]:-?} t0 d nenc=0 nfail=0 rc st list=()
  t0=$(date +%s)
  crypt_log "post-run starts: set=$(basename -- "$dest") plugin_ok=$ok delete=$CRYPT_DELETE"
  [ "${ARGS[0]:-}" = post-run ] || { crypt_log "called as [${ARGS[0]:-}] (expected post-run): nothing encrypted"; return 0; }
  if ! crypt_preflight; then
    crypt_mark ENCRYPT-FAILED "Backup NOT encrypted" "post-run: $CRYPT_WHY; set $(basename -- "$dest") stays plaintext"
    return 0
  fi
  exec 9>>"$CRYPT_STATE/sweep.lock"
  flock -w 900 9 || { crypt_mark ENCRYPT-FAILED "Backup NOT encrypted" "post-run: sweep lock busy 900 s; set $(basename -- "$dest") stays plaintext"; return 0; }
  # Hash temp files a killed sweep left in STATE (hashes only, never data); a day old means no live sweep owns them.
  find "$CRYPT_STATE" -maxdepth 1 \( -name '.hp.*' -o -name '.hc.*' -o -name '.fifo.*' \) -mmin +1440 -delete 2>/dev/null
  if st=$(crypt_sweep_stale); then crypt_mark SWEEP-STOPPED "Backup encryption sweep was stopped" "an earlier sweep of $(basename -- "$(awk '{print $3}' <<<"$st")") never finished; finishing now"; crypt_sweep_end; fi
  # This run's set first (the plugin passes the final name, "-failed" included), then older post-cut-over sets.
  if [ "$dest" != false ] && [ -d "$dest" ] && [ ! -L "$dest" ] && [ "$(dirname -- "$dest")" -ef "$CRYPT_BACKUP_ROOT" ]; then list+=("$dest")
  else crypt_alert "Backup post-run" "the plugin passed no usable set ($(basename -- "$dest")): sweeping the newest sets instead"; fi
  for d in $(ls -1d "$CRYPT_BACKUP_ROOT"/ab_[0-9]* 2>/dev/null | LC_ALL=C sort -r | head -n 14); do
    [ -d "$d" ] && [ ! -L "$d" ] || continue
    [ "${#list[@]}" -gt 0 ] && [ "$d" -ef "${list[0]}" ] && continue
    crypt_baseline_has "$(basename -- "$d")" || list+=("$d")
  done
  for d in "${list[@]}"; do
    crypt_sweep_begin "$d"
    crypt_sweep_dir "$d"
    nenc=$((nenc + CRYPT_N_ENC)); nfail=$((nfail + CRYPT_N_FAIL))
    [ "$CRYPT_N_FAIL" = 0 ] || crypt_mark ENCRYPT-FAILED "Backup NOT encrypted" "post-run $(basename -- "$d"): $CRYPT_FAILED_NAMES(plaintext kept)"
    if [ -f "$d/encrypt.log" ]; then crypt_plainsums "$d" checksums.plain.sha256; crypt_rewrite_checksums "$d"; fi
    crypt_lock_set "$d"
    crypt_sweep_end
  done
  crypt_log "post-run sweep done: encrypted=$nenc failed=$nfail sets=${#list[@]} took=$(( $(date +%s) - t0 ))s"
  bash "$HERE/backup-crypt-scan.sh" --loud >>"$CRYPT_STATE/crypt.log" 2>&1; rc=$?
  crypt_log "scan rc=$rc"
  # The monitor reads this record (STATE, not the set: every file of the set is in its checksums).
  printf '%s set=%s sweep=done encrypted=%s failed=%s scan_rc=%s took=%ss\n' "$(crypt_now)" "$(basename -- "${list[0]:-none}")" "$nenc" "$nfail" "$rc" "$(( $(date +%s) - t0 ))" >"$CRYPT_STATE/last-sweep"
  return 0
}
LOGF=$CRYPT_STATE/postrun-$(date -u +%Y%m%dT%H%M%SZ).log
# The sweep runs in a subshell: whatever it does (an error, a bug), the borg step below still runs.
( sweep ) >>"$LOGF" 2>&1
tail -n 3 "$LOGF" 2>/dev/null | cut -c1-300
borg_exec
