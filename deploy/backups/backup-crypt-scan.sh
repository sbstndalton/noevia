#!/bin/bash
# backup-crypt-scan.sh [--loud] [--all] [--skip-busy] [ENTRY...] : the #3586 tripwire. Read-only.
# Every entry of BACKUP_ROOT made since the cut-over (not on STATE/baseline.txt, the dated list the installer wrote of
# what existed before) must hold only:
#   *.age files with a valid age header (first line age-encryption.org/v1, a post-quantum stanza, the MAC line), or
#   the plain names its kind allows (encrypt-lib.sh crypt_plain_ok: logs of names, hash lists, id/count records), or
#   (only while DELETE=0) a plaintext whose recorded, present ciphertext twin is in the folder's encrypt log.
# Anything else is a problem: a plain file, a subdirectory, a symlink, a partial ciphertext, a bad header, a file or
# folder others can read, a loose plain file in BACKUP_ROOT. Archive contents are never read (compression hides text,
# and the sets are ~49 GB): only names, sizes and the first 64 KiB of each .age file.
# --loud: a problem raises the alert and the SECURITY-SCAN-FAILED marker. --all: baseline entries are scanned too
# (counted, never loud: they are the migration's to-do list). --skip-busy: leave out a set the plugin or a sweep is
# still writing and kit folders changed in the last 60 minutes (the monitor uses it).
# Output: "problem <folder>/<name> <reason>" lines, then one summary line. Exit 0 clean, 1 problems, 2 unusable setup.
set -uo pipefail; umask 077
HERE=$(cd -- "$(dirname -- "$0")" && pwd); . "$HERE/encrypt-lib.sh"; CRYPT_PROG=scan
LOUD=0; ALL=0; BUSY=0; dirs=()
while [ $# -gt 0 ]; do case "$1" in --loud) LOUD=1 ;; --all) ALL=1 ;; --skip-busy) BUSY=1 ;; --*) echo "scan_error=unknown_option"; exit 2 ;; *) dirs+=("$1") ;; esac; shift; done
crypt_load_conf || { echo "scan_error=$CRYPT_WHY"; exit 2; }
[ -d "$CRYPT_BACKUP_ROOT" ] || { echo "scan_error=backup_root_missing"; exit 2; }
SCANTMP=$(mktemp "$CRYPT_STATE/.scan.XXXXXX") || { echo "scan_error=state_dir_unusable"; exit 2; }; trap 'rm -f -- "$SCANTMP"' EXIT

nf=0; nfiles=0; nage=0; npend=0; nprob=0; nbase=0; nbusy=0; baseprob=0; probs=()
sweep_alive=0; [ -f "$CRYPT_STATE/sweep.running" ] && ! crypt_sweep_stale >/dev/null && sweep_alive=1
mode=$(stat -c %a "$CRYPT_BACKUP_ROOT"); [ $((8#$mode & 8#007)) = 0 ] || { probs+=("problem ./ backup_root_readable_by_others"); nprob=$((nprob + 1)); }
if [ ${#dirs[@]} = 0 ]; then
  for e in "$CRYPT_BACKUP_ROOT"/* "$CRYPT_BACKUP_ROOT"/.[!.]*; do [ -e "$e" ] || [ -L "$e" ] || continue; dirs+=("$e"); done
fi
for e in "${dirs[@]}"; do
  b=$(basename -- "$e"); base=0
  if crypt_baseline_has "$b"; then [ "$ALL" = 1 ] || { nbase=$((nbase + 1)); continue; }; base=1; fi
  if [ "$BUSY" = 1 ] && [ -d "$e" ] && [ ! -L "$e" ]; then
    if [ "$(crypt_kind "$b")" = set ] && { { [ ! -e "$e/backup.log" ] && [ ! -e "$e/backup.log.age" ]; } || [ "$sweep_alive" = 1 ]; }; then nbusy=$((nbusy + 1)); continue; fi
    if [ "$(crypt_kind "$b")" != set ] && [ -n "$(find "$e" -maxdepth 1 -newermt '-60 minutes' -print -quit 2>/dev/null)" ]; then nbusy=$((nbusy + 1)); continue; fi
  fi
  if [ ! -d "$e" ] || [ -L "$e" ]; then
    case "$b" in
      *.age) if [ ! -L "$e" ] && crypt_hdr_ok "$e"; then nage=$((nage + 1)); else probs+=("problem $b not_a_valid_age_file"); nprob=$((nprob + 1)); fi ;;
      *) if [ "$base" = 1 ]; then baseprob=$((baseprob + 1)); else probs+=("problem $b loose_file_in_backup_root"); nprob=$((nprob + 1)); fi ;;
    esac
    continue
  fi
  nf=$((nf + 1))
  crypt_scan_dir "$e" >"$SCANTMP"
  nfiles=$((nfiles + CRYPT_S_FILES)); nage=$((nage + CRYPT_S_AGE)); npend=$((npend + CRYPT_S_PENDING))
  if [ "$CRYPT_S_PROBLEMS" -gt 0 ]; then
    if [ "$base" = 1 ]; then baseprob=$((baseprob + CRYPT_S_PROBLEMS)); else
      nprob=$((nprob + CRYPT_S_PROBLEMS)); while IFS= read -r l; do probs+=("$l"); done <"$SCANTMP"; fi
  fi
done
# A temporary file of this code outside the state directory would be a leak path: there must be none.
for t in /dev/shm "${TMPDIR:-/tmp}"; do
  for x in "$t"/.hp.* "$t"/.hc.* "$t"/.fifo.* "$t"/backup-crypt*; do [ -e "$x" ] && { probs+=("problem $x temp_file_outside_state"); nprob=$((nprob + 1)); }; done
done
for l in "${probs[@]}"; do printf '%s\n' "$l"; done | head -n 200
summary="folders=$nf files=$nfiles age=$nage pending_plaintext=$npend problems=$nprob baseline_skipped=$nbase busy_skipped=$nbusy delete=$CRYPT_DELETE"
[ "$ALL" = 0 ] || summary="$summary baseline_problems=$baseprob"
if [ "$nprob" -gt 0 ]; then
  echo "scan=FAILED $summary"
  if [ "$LOUD" = 1 ]; then
    names=$(printf '%s\n' "${probs[@]}" | head -n 20 | cut -d' ' -f2- | tr '\n' ';')
    crypt_mark SECURITY-SCAN-FAILED "SECURITY: backup scan FAILED" "$nprob problem(s): $names"
  fi
  exit 1
fi
echo "scan=ok $summary"
exit 0
