#!/bin/bash
# backup-crypt-migrate.sh list|dry|run [--budget SECONDS] [--reserve-gib N] [--max-gib N] [entry ...] (noevia#3586, old plain copies)
# Makes an encrypted COPY (<file>.age beside it) of every file in the OLD plain entries of BACKUP_ROOT. It never deletes
# or changes an original: removal of the old plaintext needs the owner's explicit yes and is not done by any script here
# (the library's delete switch is forced off in this script whatever crypt.conf says).
#   list   names and sizes of the entries still holding files without a verified copy (read-only)
#   dry    what `run` would do (read-only)
#   run    encrypt copies, smallest entries first, at idle IO priority. A file that already has a .age is NOT trusted: it
#          is checked against its record: the CURRENT plaintext is hashed and must equal the recorded hash, and the ciphertext
#          is re-read (hash); a bad one is kept under another name and redone. A run holds the plugin run lock and the sweep lock. It stops at
#          --budget seconds (default 3600), at the 07:20-09:30Z window (each file runs under a time limit that ends 30 s
#          before it, a cut file's partial is removed), when the Appdata Backup plugin runs, or when free space on the
#          backup disk would fall below --reserve-gib (default 120: room for the next two nightly sets). A fully copied
#          entry is removed from the baseline list (the to-do list of old entries). Safe to run again (it resumes).
# Entries default to the baseline list written at install. Prints names, sizes, counts only.
set -uo pipefail; umask 077
HERE=$(cd -- "$(dirname -- "$0")" && pwd); . "$HERE/encrypt-lib.sh"; CRYPT_PROG=migrate
mode=${1:-}; shift || true
BUDGET=3600; MAXGIB=0; RESERVE=120; ENTRIES=()
while [ $# -gt 0 ]; do case "$1" in
  --budget) BUDGET=${2:?}; shift ;; --max-gib) MAXGIB=${2:?}; shift ;; --reserve-gib) RESERVE=${2:?}; shift ;;
  -*) echo "unknown option"; exit 64 ;; *) ENTRIES+=("$1") ;; esac; shift; done
case "$mode" in list|dry|run) ;; *) echo "usage: backup-crypt-migrate.sh list|dry|run [--budget S] [--reserve-gib N] [--max-gib N] [entry ...]"; exit 64 ;; esac
[[ "$BUDGET" =~ ^[0-9]+$ && "$MAXGIB" =~ ^[0-9]+$ && "$RESERVE" =~ ^[0-9]+$ ]] || { echo "bad number"; exit 64; }
crypt_load_conf || { echo "configuration unusable ($CRYPT_WHY)"; exit 1; }
CRYPT_DELETE=0   # forced: the migration never removes a plaintext
PLUGIN_LOCK=${CRYPT_INSTALL_LOCK:-/tmp/appdata.backup/lock}   # the plugin's run lock: a backup, restore or check holds it
ROOT=$CRYPT_BACKUP_ROOT
TODO=0
if [ ${#ENTRIES[@]} -eq 0 ]; then
  [ -f "$CRYPT_STATE/baseline.txt" ] || { echo "no baseline list: run the installer first"; exit 1; }
  TODO=1
  while IFS= read -r l; do case "$l" in ''|'#'*) ;; *) ENTRIES+=("$l") ;; esac; done <"$CRYPT_STATE/baseline.txt"
fi
plain_files() {  # <entry>: files that may need a copy (null separated); a .age beside one is checked later, never assumed
  local e=$1 f
  if [ -f "$ROOT/$e" ]; then f=$ROOT/$e; [[ "$f" == *.age || "$f" == *.age.part ]] || printf '%s\0' "$f"; return; fi
  [ -d "$ROOT/$e" ] || return 0
  find "$ROOT/$e" -type f ! -name '*.age' ! -name '*.age.part' ! -name 'encrypt.log' -print0 2>/dev/null
}
size_of() { local e=$1 f t=0 s; while IFS= read -r -d '' f; do s=$(stat -c %s -- "$f" 2>/dev/null || echo 0); t=$((t + s)); done < <(plain_files "$e"); echo "$t"; }
declare -a ORDER=(); declare -A SZ=()
for e in "${ENTRIES[@]}"; do [[ "$e" =~ ^[A-Za-z0-9_.-]+$ ]] || { echo "skip (odd name)"; continue; }
  [ -e "$ROOT/$e" ] || continue; s=$(size_of "$e"); [ "$s" -gt 0 ] && { SZ[$e]=$s; ORDER+=("$e"); }; done
mapfile -t ORDER < <(for e in "${ORDER[@]}"; do printf '%s %s\n' "${SZ[$e]}" "$e"; done | sort -n | cut -d' ' -f2-)
tot=0; for e in "${ORDER[@]}"; do tot=$((tot + SZ[$e])); done
if [ "$mode" != run ]; then
  for e in "${ORDER[@]}"; do printf '%s\t%s\n' "${SZ[$e]}" "$e"; done
  echo "entries with files to copy or check: ${#ORDER[@]}, bytes: $tot (mode $mode: nothing changed)"; exit 0
fi
# A run takes BOTH locks, so it never writes beside a plugin run or a sweep (post-run, post-container): the plugin's run
# lock and the sweep lock. Either one held = stop, nothing is done (the next run resumes).
if [ "$mode" = run ]; then
  mkdir -p "$(dirname -- "$PLUGIN_LOCK")" 2>/dev/null || true
  exec 8>>"$PLUGIN_LOCK" || { echo "cannot open the plugin run lock"; exit 1; }
  flock -n 8 || { echo "stopped: the Appdata Backup run lock is held (a backup, restore or check is running)"; exit 0; }
  exec 7>>"$CRYPT_STATE/sweep.lock" || { echo "cannot open the sweep lock"; exit 1; }
  flock -n 7 || { echo "stopped: a sweep holds the sweep lock"; exit 0; }
fi
# CRYPT_FAKE_NOW=<epoch> pins the clock (tests only: honoured only with CRYPT_TEST=1, prints FAKE CLOCK to stderr), so the 07:20-09:30Z window check is testable at any hour.
FAKE_OK=0; if [ -n "${CRYPT_FAKE_NOW:-}" ] && [ "${CRYPT_TEST:-}" = 1 ]; then FAKE_OK=1; echo "FAKE CLOCK" >&2; fi
now_s() { if [ "$FAKE_OK" = 1 ]; then echo "$CRYPT_FAKE_NOW"; else date -u +%s; fi; }
secs_to_window() {  # seconds until the next 07:20Z
  local n t; n=$(now_s); t=$(date -u -d "$(date -u -d "@$n" +%F) 07:20" +%s); [ "$t" -gt "$n" ] || t=$((t + 86400)); echo $((t - n))
}
in_window() { local h; h=$(date -u -d "@$(now_s)" +%H%M); ((10#$h >= 720 && 10#$h < 930)); }
avail_b() { df -B1 --output=avail "$ROOT" 2>/dev/null | tail -n 1 | tr -dc 0-9; }
t0=$(now_s); done_n=0; same_n=0; fail_n=0; done_b=0; stopped=
for e in "${ORDER[@]}"; do
  entry_ok=1
  while IFS= read -r -d '' f; do
    in_window && { stopped="07:20-09:30Z window"; break 2; }
    pgrep -f 'appdata.backup/scripts/(backup|restore|verify)\.php' >/dev/null 2>&1 && { stopped="Appdata Backup running"; break 2; }
    left=$((BUDGET - ($(now_s) - t0))); w=$(( $(secs_to_window) - 30 ))
    lim=$(( left < w ? left : w ))
    [ "$lim" -ge 60 ] || { stopped="budget or window cutoff (${lim}s left)"; break 2; }
    s=$(stat -c %s -- "$f" 2>/dev/null || echo 0)
    [ "$MAXGIB" = 0 ] || [ $((done_b + s)) -le $((MAXGIB * 1073741824)) ] || { stopped="--max-gib"; break 2; }
    av=$(avail_b); [ -n "$av" ] && [ $((av - s)) -ge $((RESERVE * 1073741824)) ] || { stopped="free space would fall below ${RESERVE} GiB"; break 2; }
    d=$(dirname -- "$f"); n=$(basename -- "$f")
    res=$(timeout --kill-after=15 "$lim" nice -n 19 ionice -c3 bash -c '. "$1"; crypt_load_conf && CRYPT_DELETE=0 && crypt_preflight && crypt_file "$2" "$3" && echo "$CRYPT_DONE"' _ "$HERE/encrypt-lib.sh" "$f" "$d/encrypt.log" 2>/dev/null)
    rc=$?
    rm -f -- "$d"/."$n".??????.age.part 2>/dev/null   # a cut or failed write leaves no partial behind (partials are unique per writer)
    if [ $rc = 124 ] || [ $rc = 137 ]; then stopped="time limit reached while copying (partial removed)"; entry_ok=0; break 2; fi
    if [ $rc = 0 ]; then
      if [ "$res" = verified_existing ]; then same_n=$((same_n + 1)); else done_n=$((done_n + 1)); done_b=$((done_b + s)); fi
    else fail_n=$((fail_n + 1)); entry_ok=0; echo "FAILED: ${f#$ROOT/}"; fi
  done < <(plain_files "$e")
  echo "entry done: $e"
  if [ "$entry_ok" = 1 ] && [ "$TODO" = 1 ]; then   # every file has a verified copy: off the to-do list
    t=$(mktemp "$CRYPT_STATE/.baseline.XXXXXX") && grep -vxF -- "$e" "$CRYPT_STATE/baseline.txt" >"$t"; mv -T -- "$t" "$CRYPT_STATE/baseline.txt"
  fi
done
[ -z "$stopped" ] || echo "stopped: $stopped"
echo "migrated copies: $done_n files, $done_b bytes; already verified: $same_n; failed: $fail_n; originals untouched"
[ "$fail_n" = 0 ]
