#!/bin/bash
# backup-crypt-monitor.sh : the #3586 checks the cron runs every 15 minutes (install-backup-crypt.sh adds the line).
# Read-only except its own state and log. Alerts (Unraid notification + ntfy high) on:
#  - pins: the age binary (both copies), recipients.txt, the hook scripts and crypt.conf against pins.sha256;
#  - setup: crypt_preflight (binary and recipient pins, only post-quantum public lines, no private key);
#  - mounts: a running container that mounts /, /boot, /mnt, /mnt/user, /mnt/user0, /mnt/cache, /mnt/disk<N>,
#    /mnt/disks, a noevia-backups folder (any path to it) or the Docker socket, unless crypt.conf KNOWN_MOUNTS names
#    that exact <container>:<source> pair;
#  - open markers (ENCRYPT-FAILED, SECURITY-SCAN-FAILED, SWEEP-STOPPED);
#  - the newest finished set: its post-run sweep must be recorded done (STATE/last-sweep, 10 min grace); a sweep
#    still running is fine up to SWEEP_MAX_AGE seconds (3 h); a sweep whose process is gone is an alert;
#  - the scanner (--skip-busy: it leaves out what the plugin or a sweep is still writing).
# The same alert text is repeated at most every 6 hours. Prints names and counts only.
set -uo pipefail; umask 077
HERE=$(cd -- "$(dirname -- "$0")" && pwd); . "$HERE/encrypt-lib.sh"; CRYPT_PROG=monitor
if ! crypt_load_conf; then
  /usr/local/emhttp/webGui/scripts/notify -e 'Backup encryption (#3586)' -s 'Backup encryption monitor broken' -d "configuration unusable ($CRYPT_WHY)" -i alert >/dev/null 2>&1 || true
  echo "monitor_error=$CRYPT_WHY"; exit 2
fi
issues=()
add() { issues+=("$*"); }

# 1. pins
pins=${CRYPT_PINS:-$HERE/pins.sha256}
if [ -f "$pins" ]; then
  bad=$(cd / && sha256sum -c "$pins" 2>/dev/null | grep -v ': OK$' | sed -E 's/: .*$//' | tr '\n' ' ')
  [ -z "$bad" ] || add "pinned file changed or missing: $bad"
else add "pins file missing"; fi
# 2. setup
crypt_preflight || add "setup: $CRYPT_WHY"
# 3. mounts
if command -v docker >/dev/null 2>&1; then
  ids=$(timeout 30 docker ps -q 2>/dev/null) || ids=
  if [ -n "$ids" ]; then
    while IFS='|' read -r cname srcs; do
      cname=${cname#/}
      for s in ${srcs//,/ }; do
        [ "$s" = / ] || s=${s%/}
        case "$s" in
          / | /boot | /mnt | /mnt/user | /mnt/user0 | /mnt/cache | /mnt/disks | /mnt/disk[0-9] | /mnt/disk[0-9][0-9] | /var/run/docker.sock | /run/docker.sock) hit=1 ;;
          */noevia-backups | */noevia-backups/*) hit=1 ;;
          *) hit=0 ;;
        esac
        [ "$hit" = 1 ] || continue
        [[ ",$CRYPT_KNOWN_MOUNTS," == *",$cname:$s,"* ]] && continue
        add "container $cname mounts $s"
      done
    done < <(timeout 60 docker inspect --format '{{.Name}}|{{range .Mounts}}{{.Source}},{{end}}' $ids 2>/dev/null)
  fi
fi
# 4. markers
for m in ENCRYPT-FAILED SECURITY-SCAN-FAILED SWEEP-STOPPED; do [ -e "$CRYPT_STATE/$m" ] && add "marker $m open ($(wc -l <"$CRYPT_STATE/$m") record(s))"; done
# 5. the newest finished set and its sweep
newest=$(ls -1d "$CRYPT_BACKUP_ROOT"/ab_[0-9]* 2>/dev/null | LC_ALL=C sort -r | while read -r d; do crypt_baseline_has "$(basename -- "$d")" || { echo "$d"; break; }; done)
if st=$(crypt_sweep_stale); then add "a sweep stopped without finishing ($(basename -- "$(awk '{print $3}' <<<"$st")"))"
elif [ -f "$CRYPT_STATE/sweep.running" ]; then
  read -r _ s0 _ <"$CRYPT_STATE/sweep.running"
  [ $(( $(date +%s) - s0 )) -le "$CRYPT_SWEEP_MAX_AGE" ] || add "a sweep has run longer than $CRYPT_SWEEP_MAX_AGE s"
elif [ -n "$newest" ] && { [ -e "$newest/backup.log" ] || [ -e "$newest/backup.log.age" ]; }; then
  # The plugin's log is sealed after the sweep (backup.log.age + a one-line marker with the original mtime): either form counts as finished.
  fin=$newest/backup.log; [ -e "$fin" ] || fin=$newest/backup.log.age
  if ! grep -q " set=$(basename -- "$newest") sweep=done" "$CRYPT_STATE/last-sweep" 2>/dev/null && [ $(( $(date +%s) - $(stat -c %Y "$fin") )) -gt 600 ]; then
    add "set $(basename -- "$newest") finished but its encryption sweep is not recorded (post-run wrapper not set or not run)"
  fi
fi
# 6. scanner
sout=$(bash "$HERE/backup-crypt-scan.sh" --skip-busy 2>&1); src=$?
if [ "$src" != 0 ]; then
  add "scan rc=$src: $(grep -c '^problem ' <<<"$sout") problem(s): $(grep '^problem ' <<<"$sout" | head -n 10 | cut -d' ' -f2- | tr '\n' ';')"
  grep -q '^problem ' <<<"$sout" && printf '%s monitor: %s problem(s)\n' "$(crypt_now)" "$(grep -c '^problem ' <<<"$sout")" >>"$CRYPT_STATE/SECURITY-SCAN-FAILED"
fi

if [ ${#issues[@]} = 0 ]; then
  printf '%s ok %s\n' "$(crypt_now)" "$(tail -n 1 <<<"$sout")" >>"$CRYPT_STATE/monitor.log"; echo "monitor=ok"; exit 0
fi
text=$(printf '%s; ' "${issues[@]}"); h=$(printf '%s' "$text" | sha256sum | cut -c1-16)
last=$(cat "$CRYPT_STATE/monitor.last" 2>/dev/null || true); lt=${last%% *}; lh=${last#* }
[[ "$lt" =~ ^[0-9]+$ ]] || lt=0
if [ "$lh" != "$h" ] || [ $(( $(date +%s) - lt )) -ge 21600 ]; then
  crypt_alert "Backup encryption check FAILED" "$text"
  printf '%s %s\n' "$(date +%s)" "$h" >"$CRYPT_STATE/monitor.last"
fi
printf '%s FAILED %s\n' "$(crypt_now)" "$text" >>"$CRYPT_STATE/monitor.log"
echo "monitor=FAILED ${#issues[@]} issue(s)"
exit 1
