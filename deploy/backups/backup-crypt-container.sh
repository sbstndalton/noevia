#!/bin/bash
# backup-crypt-container.sh post-container <container name> : Appdata Backup "post-container" hook (noevia#3586).
# The plugin calls it after it wrote AND verified (tar --diff) <set>/<container>.tar[.zst|.gz], before it starts the
# container again, with nothing but the container name. It encrypts that archive to the owner's public recipients
# when it is at most SMALL_MAX bytes (2 GiB; Jellyfin waits for the post-run wrapper), so a plain archive of a small
# container never sits on disk past its own container step. The plugin writes checksums.sha256 later over every file
# in the set, so the .age files are covered.
# The set: the one pre-run recorded (backup-crypt-prerun.sh), when it exists and has no backup.log yet; else the
# newest ab_<Ymd_His> in BACKUP_ROOT without backup.log, modified within 12 h. None found: nothing is done here (the
# post-run wrapper still encrypts everything).
# Exit 0 always (the plugin reads 2 as "skip"); a failure is an alert + ENCRYPT-FAILED marker, the plaintext is kept.
# Prints names and counts only.
set -uo pipefail; umask 077; trap '' HUP
HERE=$(cd -- "$(dirname -- "$0")" && pwd); . "$HERE/encrypt-lib.sh"; CRYPT_PROG=post-container
crypt_load_conf || { echo "backup-crypt post-container: configuration unusable ($CRYPT_WHY); nothing done"; exit 0; }
[ "${1:-}" = post-container ] && [ -n "${2:-}" ] || { crypt_log "called as [${1:-}] (expected post-container <name>): nothing done"; exit 0; }
name=$2
[[ "$name" =~ ^[A-Za-z0-9][A-Za-z0-9_.-]*$ ]] || { crypt_log "container name not usable: nothing done"; exit 0; }

set_ok() { [ -d "$1" ] && [ ! -L "$1" ] && [[ "$(basename -- "$1")" =~ ^ab_[0-9]{8}_[0-9]{6}$ ]] && [ ! -e "$1/backup.log" ] && [ ! -e "$1/backup.log.age" ] && [ "$(dirname -- "$1")" -ef "$CRYPT_BACKUP_ROOT" ]; }
set=
if [ -f "$CRYPT_STATE/current-set" ]; then read -r _ cand <"$CRYPT_STATE/current-set" || cand=; set_ok "${cand:-/nonexistent}" && set=$cand; fi
if [ -z "$set" ]; then
  now=$(date +%s)
  for cand in $(ls -1d "$CRYPT_BACKUP_ROOT"/ab_[0-9]*_[0-9]* 2>/dev/null | LC_ALL=C sort -r); do
    set_ok "$cand" && [ $((now - $(stat -c %Y "$cand"))) -lt 43200 ] && { set=$cand; break; }
  done
fi
[ -n "$set" ] || { crypt_log "$name: no running set found; the post-run wrapper encrypts it"; exit 0; }

arch=
for x in tar.zst tar.gz tar; do [ -f "$set/$name.$x" ] && { arch=$set/$name.$x; break; }; done
[ -n "$arch" ] || { crypt_log "$name: no archive in $(basename -- "$set") (skipped or failed container); nothing done"; exit 0; }
sz=$(stat -c %s "$arch")
if [ "$sz" -gt "$CRYPT_SMALL_MAX" ]; then crypt_log "$name: $(basename -- "$arch") is $sz bytes (> $CRYPT_SMALL_MAX): left for the post-run wrapper"; exit 0; fi

if ! crypt_preflight; then
  crypt_mark ENCRYPT-FAILED "Backup NOT encrypted" "post-container $name: $CRYPT_WHY; plaintext kept in $(basename -- "$set")"
  exit 0
fi
exec 9>>"$CRYPT_STATE/sweep.lock"
flock -w 600 9 || { crypt_mark ENCRYPT-FAILED "Backup NOT encrypted" "post-container $name: sweep lock busy 600 s; plaintext kept"; exit 0; }
crypt_sweep_begin "$set"
t0=$(date +%s)
if crypt_file "$arch" "$set/encrypt.log"; then
  crypt_log "$name: $(basename -- "$arch") bytes=$sz encrypted in $(( $(date +%s) - t0 )) s (deleted=$CRYPT_DELETED)"
else
  crypt_mark ENCRYPT-FAILED "Backup NOT encrypted" "post-container $name: $(basename -- "$arch") $CRYPT_WHY; plaintext kept in $(basename -- "$set")"
fi
for lf in "$arch" "$arch.age"; do [ -f "$lf" ] && { chown root:root -- "$lf" 2>/dev/null || true; chmod 0600 -- "$lf"; }; done
crypt_sweep_end
exit 0
