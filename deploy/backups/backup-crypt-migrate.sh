#!/bin/bash
# backup-crypt-migrate.sh list|dry|run [--budget SECONDS] [--max-gib N] [entry ...] (noevia#3586, step: old plain copies)
# Makes an encrypted COPY (<file>.age beside it) of every file in the OLD plain entries of BACKUP_ROOT. It never deletes
# or changes an original: removal of the old plaintext needs the owner's explicit yes and is not done by any script here
# (the library's delete switch is forced off in this script whatever crypt.conf says).
#   list   names and sizes of the entries still holding plain files (read-only)
#   dry    what `run` would do (read-only)
#   run    encrypt copies, smallest entries first, at idle IO priority; stops at --budget seconds (default 3600) or when
#          the 07:20-09:30Z window starts or the Appdata Backup plugin starts; safe to run again (it resumes)
# Entries default to the baseline list written at install. Prints names, sizes, counts only.
set -uo pipefail; umask 077
HERE=$(cd -- "$(dirname -- "$0")" && pwd); . "$HERE/encrypt-lib.sh"; CRYPT_PROG=migrate
mode=${1:-}; shift || true
BUDGET=3600; MAXGIB=0; ENTRIES=()
while [ $# -gt 0 ]; do case "$1" in
  --budget) BUDGET=${2:?}; shift ;; --max-gib) MAXGIB=${2:?}; shift ;;
  -*) echo "unknown option"; exit 64 ;; *) ENTRIES+=("$1") ;; esac; shift; done
case "$mode" in list|dry|run) ;; *) echo "usage: backup-crypt-migrate.sh list|dry|run [--budget S] [--max-gib N] [entry ...]"; exit 64 ;; esac
[[ "$BUDGET" =~ ^[0-9]+$ && "$MAXGIB" =~ ^[0-9]+$ ]] || { echo "bad number"; exit 64; }
crypt_load_conf || { echo "configuration unusable ($CRYPT_WHY)"; exit 1; }
CRYPT_DELETE=0   # forced: the migration never removes a plaintext
ROOT=$CRYPT_BACKUP_ROOT
if [ ${#ENTRIES[@]} -eq 0 ]; then
  [ -f "$CRYPT_STATE/baseline.txt" ] || { echo "no baseline list: run the installer first"; exit 1; }
  while IFS= read -r l; do case "$l" in ''|'#'*) ;; *) ENTRIES+=("$l") ;; esac; done <"$CRYPT_STATE/baseline.txt"
fi
plain_files() {  # <entry>: regular files with no .age beside them (null separated)
  local e=$1 f
  if [ -f "$ROOT/$e" ]; then f=$ROOT/$e; [[ "$f" == *.age ]] || [ -e "$f.age" ] || printf '%s\0' "$f"; return; fi
  [ -d "$ROOT/$e" ] || return 0
  find "$ROOT/$e" -type f ! -name '*.age' ! -name '*.age.part' ! -name 'encrypt.log' ! -name 'checksums*.sha256' -print0 2>/dev/null |
    while IFS= read -r -d '' f; do [ -e "$f.age" ] || printf '%s\0' "$f"; done
}
size_of() { local e=$1 f t=0 s; while IFS= read -r -d '' f; do s=$(stat -c %s -- "$f" 2>/dev/null || echo 0); t=$((t + s)); done < <(plain_files "$e"); echo "$t"; }
declare -a ORDER=(); declare -A SZ=()
for e in "${ENTRIES[@]}"; do [[ "$e" =~ ^[A-Za-z0-9_.-]+$ ]] || { echo "skip (odd name)"; continue; }
  [ -e "$ROOT/$e" ] || continue; s=$(size_of "$e"); [ "$s" -gt 0 ] && { SZ[$e]=$s; ORDER+=("$e"); }; done
mapfile -t ORDER < <(for e in "${ORDER[@]}"; do printf '%s %s\n' "${SZ[$e]}" "$e"; done | sort -n | cut -d' ' -f2-)
tot=0; for e in "${ORDER[@]}"; do tot=$((tot + SZ[$e])); done
if [ "$mode" != run ]; then
  for e in "${ORDER[@]}"; do printf '%s\t%s\n' "${SZ[$e]}" "$e"; done
  echo "entries with plain files: ${#ORDER[@]}, bytes: $tot (mode $mode: nothing changed)"; exit 0
fi
hm() { date -u +%H%M; }
in_window() { local h; h=$(hm); ((10#$h >= 720 && 10#$h < 930)); }
t0=$(date +%s); done_n=0; fail_n=0; done_b=0
for e in "${ORDER[@]}"; do
  while IFS= read -r -d '' f; do
    in_window && { echo "stopped: 07:20-09:30Z window"; break 2; }
    pgrep -f 'appdata.backup/scripts/(backup|restore|verify)\.php' >/dev/null 2>&1 && { echo "stopped: Appdata Backup running"; break 2; }
    [ $(( $(date +%s) - t0 )) -lt "$BUDGET" ] || { echo "stopped: budget ${BUDGET}s"; break 2; }
    s=$(stat -c %s -- "$f" 2>/dev/null || echo 0)
    [ "$MAXGIB" = 0 ] || [ $((done_b + s)) -le $((MAXGIB * 1073741824)) ] || { echo "stopped: --max-gib"; break 2; }
    if nice -n 19 ionice -c3 bash -c '. "$1"; crypt_load_conf && CRYPT_DELETE=0 && crypt_preflight && crypt_file "$2" "$3"' _ "$HERE/encrypt-lib.sh" "$f" "$(dirname -- "$f")/encrypt.log" >/dev/null 2>&1; then
      done_n=$((done_n + 1)); done_b=$((done_b + s))
    else fail_n=$((fail_n + 1)); echo "FAILED: ${f#$ROOT/}"; fi
  done < <(plain_files "$e")
  echo "entry done: $e"
done
echo "migrated copies: $done_n files, $done_b bytes; failed: $fail_n; originals untouched"
[ "$fail_n" = 0 ]
