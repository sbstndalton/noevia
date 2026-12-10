#!/bin/bash
# encrypt-lib.sh: shared helpers for the backup encryption of noevia#3586. Sourced, never run.
#
# Every backup file the server writes is encrypted with age to the owner's PUBLIC post-quantum recipients
# (/boot/config/age/recipients.txt). The server never holds a private key, so reading the disk gives nothing.
# Used by the Appdata Backup hooks (backup-crypt-*.sh) and by the release kit (deploy/release-kit/seal-backup.sh).
#
# Rules for every caller: umask 077; never `set -x`; print and log only file names, sizes, counts and hashes, never
# file contents or environment values.
#
# Safe-delete rule (crypt_file): a plaintext file is removed only when CRYPT_DELETE=1 AND all of these hold:
#   every stage of the pipeline exited 0 (tee, age, tee, sha256sum, the plaintext hasher), the ciphertext was fsynced,
#   it starts with the line "age-encryption.org/v1" and has exactly one mlkem768x25519 stanza per recipient and a
#   MAC line, its size is exactly the size age gives that plaintext (header + 16-byte nonce + plaintext + 16 bytes per
#   64 KiB chunk, at least one chunk), the plaintext's size and mtime did not change while it was read, and the
#   ciphertext read back from disk (O_DIRECT where the filesystem allows it) hashes to the bytes age wrote.
# The plaintext hash, both sizes and the ciphertext hash are written (and fsynced) to the folder's encrypt log BEFORE
# the ciphertext gets its final name, and the ciphertext gets its final name BEFORE any plaintext is removed. Anything
# else keeps the plaintext, removes the partial ciphertext and returns 1 with CRYPT_WHY set (the caller alerts).
#
# Configuration: crypt.conf (CRYPT_CONF, default $CRYPT_HOME_DEFAULT/crypt.conf), KEY=VALUE lines, read and never
# sourced; an unknown or repeated key or a value outside [A-Za-z0-9_./:@+,=%-] is refused.

CRYPT_HOME_DEFAULT=/mnt/docker/appdata/media-stack-maintenance/backup-crypt
CRYPT_CHUNK=65536
CRYPT_KEYS='AGE AGE_SHA256 RECIPIENTS RECIPIENTS_SHA256 MIN_RECIPIENTS DELETE STATE BACKUP_ROOT SMALL_MAX BORG NOTIFY NTFY_URL KNOWN_MOUNTS READBACK PRERUN_BUDGET SWEEP_MAX_AGE'

# crypt_load_conf [file]: sets CRYPT_<KEY> from the file over the defaults. Returns 1 (CRYPT_WHY) on a bad file.
crypt_load_conf() {
  local f=${1:-${CRYPT_CONF:-$CRYPT_HOME_DEFAULT/crypt.conf}} line k v seen=' '
  CRYPT_AGE=/usr/local/bin/age-3586; CRYPT_AGE_SHA256=; CRYPT_RECIPIENTS=/boot/config/age/recipients.txt
  CRYPT_RECIPIENTS_SHA256=; CRYPT_MIN_RECIPIENTS=2; CRYPT_DELETE=0; CRYPT_STATE=$CRYPT_HOME_DEFAULT/state
  CRYPT_BACKUP_ROOT=/mnt/disk3/noevia-backups; CRYPT_SMALL_MAX=2147483648
  CRYPT_BORG=/mnt/docker/appdata/media-stack-maintenance/replicate-nextcloud-borg.sh
  CRYPT_NOTIFY=/usr/local/emhttp/webGui/scripts/notify; CRYPT_NTFY_URL=; CRYPT_KNOWN_MOUNTS=; CRYPT_READBACK=auto
  CRYPT_PRERUN_BUDGET=300; CRYPT_SWEEP_MAX_AGE=10800
  CRYPT_CONF_FILE=$f
  [ -f "$f" ] && [ -r "$f" ] || { CRYPT_WHY=conf_unreadable; return 1; }
  while IFS= read -r line || [ -n "$line" ]; do
    case "$line" in '' | '#'*) continue ;; esac
    [[ "$line" =~ ^([A-Z][A-Z0-9_]*)=([A-Za-z0-9_./:@+,=%-]*)$ ]] || { CRYPT_WHY=conf_bad_line; return 1; }
    k=${BASH_REMATCH[1]}; v=${BASH_REMATCH[2]}
    [[ " $CRYPT_KEYS " == *" $k "* ]] || { CRYPT_WHY=conf_unknown_key:$k; return 1; }
    [[ "$seen" != *" $k "* ]] || { CRYPT_WHY=conf_repeated_key:$k; return 1; }
    seen="$seen$k "; printf -v "CRYPT_$k" '%s' "$v"
  done <"$f"
  [[ "$CRYPT_DELETE" =~ ^[01]$ ]] || { CRYPT_WHY=conf_delete_not_0_or_1; return 1; }
  [[ "$CRYPT_SMALL_MAX" =~ ^[0-9]+$ && "$CRYPT_MIN_RECIPIENTS" =~ ^[1-9]$ && "$CRYPT_PRERUN_BUDGET" =~ ^[0-9]+$ && "$CRYPT_SWEEP_MAX_AGE" =~ ^[0-9]+$ ]] \
    || { CRYPT_WHY=conf_bad_number; return 1; }
  [[ "$CRYPT_READBACK" =~ ^(auto|direct|cached)$ ]] || { CRYPT_WHY=conf_bad_readback; return 1; }
  install -d -m 0700 "$CRYPT_STATE" 2>/dev/null || { CRYPT_WHY=state_dir_unusable; return 1; }
  return 0
}

crypt_now() { date -u +%Y-%m-%dT%H:%M:%SZ; }

# crypt_log <message>: one line to stdout and to $CRYPT_STATE/crypt.log (SSD; the plugin keeps hook output in RAM only).
crypt_log() { local l; l="$(crypt_now) ${CRYPT_PROG:-crypt} $*"; printf '%s\n' "$l"; printf '%s\n' "$l" >>"$CRYPT_STATE/crypt.log" 2>/dev/null || true; }

# crypt_alert <subject> <message>: loud. Unraid notification at alert level (the Unraid agents forward it) and, when
# NTFY_URL is set, a high-priority ntfy message. Names and counts only. Never fails the caller.
crypt_alert() {
  local s=$1 m=$2
  crypt_log "ALERT $s: $m"
  printf '%s %s: %s\n' "$(crypt_now)" "$s" "$m" >>"$CRYPT_STATE/alerts.log" 2>/dev/null || true
  if [ -n "$CRYPT_NOTIFY" ] && [ -x "$CRYPT_NOTIFY" ]; then
    timeout 30 "$CRYPT_NOTIFY" -e 'Backup encryption (#3586)' -s "$s" -d "$m" -i alert >/dev/null 2>&1 || crypt_log "notify_failed"
  fi
  if [ -n "$CRYPT_NTFY_URL" ]; then
    timeout 30 curl -fsS -o /dev/null -H "Title: $s" -H 'Priority: high' -H 'Tags: rotating_light' --data-binary "$m" "$CRYPT_NTFY_URL" >/dev/null 2>&1 \
      || crypt_log "ntfy_failed"
  fi
  return 0
}

# crypt_mark <MARKER> <subject> <message>: a marker file in $CRYPT_STATE that stays until a person removes it (the
# monitor and every pre-run repeat the alert while it exists), then the alert.
crypt_mark() { printf '%s %s\n' "$(crypt_now)" "$3" >>"$CRYPT_STATE/$1" 2>/dev/null || true; crypt_alert "$2" "$3"; }

crypt_sha() { sha256sum <"$1" | cut -c1-64; }

# crypt_recipient_count: valid recipient lines (comments and empty lines ignored).
crypt_recipient_count() { grep -cE '^age1pq1[02-9ac-hj-np-z]+$' "$CRYPT_RECIPIENTS" 2>/dev/null || true; }

# crypt_preflight: the pinned age binary and the pinned public recipients, or CRYPT_WHY and 1.
crypt_preflight() {
  CRYPT_WHY=
  [ -f "$CRYPT_AGE" ] && [ -x "$CRYPT_AGE" ] || { CRYPT_WHY=age_binary_missing; return 1; }
  [[ "$CRYPT_AGE_SHA256" =~ ^[0-9a-f]{64}$ ]] || { CRYPT_WHY=age_pin_unset; return 1; }
  [ "$(crypt_sha "$CRYPT_AGE")" = "$CRYPT_AGE_SHA256" ] || { CRYPT_WHY=age_binary_hash_changed; return 1; }
  [ -f "$CRYPT_RECIPIENTS" ] && [ -s "$CRYPT_RECIPIENTS" ] || { CRYPT_WHY=recipients_missing_or_empty; return 1; }
  [[ "$CRYPT_RECIPIENTS_SHA256" =~ ^[0-9a-f]{64}$ ]] || { CRYPT_WHY=recipients_pin_unset; return 1; }
  [ "$(crypt_sha "$CRYPT_RECIPIENTS")" = "$CRYPT_RECIPIENTS_SHA256" ] || { CRYPT_WHY=recipients_hash_changed; return 1; }
  # A private key must never sit next to the public lines: refuse the file outright (and say so loudly).
  ! grep -qi 'AGE-SECRET-KEY' "$CRYPT_RECIPIENTS" || { CRYPT_WHY=recipients_file_holds_a_private_key; return 1; }
  # Only post-quantum recipients (age refuses to mix them with classic ones anyway).
  [ -z "$(grep -vE '^(#.*|age1pq1[02-9ac-hj-np-z]+|)$' "$CRYPT_RECIPIENTS")" ] || { CRYPT_WHY=recipients_file_has_a_line_that_is_not_age1pq1; return 1; }
  [ "$(crypt_recipient_count)" -ge "$CRYPT_MIN_RECIPIENTS" ] || { CRYPT_WHY=too_few_recipients; return 1; }
  return 0
}

# crypt_hdr_len <file>: the byte length of the age header (through the MAC line), or 1. Checks the first line, a MAC
# line of the right length and at least one mlkem768x25519 stanza; strict (CRYPT_HDR_STRICT=1, the default: a file
# this run wrote) also exactly one stanza per configured recipient. The scanner is not strict, so a later change of
# recipients does not turn every older file into an alarm.
crypt_hdr_len() {
  local f=$1 off mac st
  [ "$(head -c 22 "$f" 2>/dev/null | od -An -c | tr -d ' \n')" = 'age-encryption.org/v1\n' ] || return 1
  off=$(head -c 65536 "$f" | LC_ALL=C grep -a -b -m1 '^--- ' | cut -d: -f1)
  [[ "$off" =~ ^[0-9]+$ ]] || return 1
  # The MAC line is the first '--- ' line, the same line the offset above came from: count its bytes (and its newline)
  # straight from grep. No `tail -c +N`: the backup host's tail rejected it reading a pipe (2026-12-10 apply stopped).
  mac=$(head -c 65536 "$f" | LC_ALL=C grep -a -m1 '^--- ' | wc -c)
  [ "$mac" = 48 ] || return 1
  st=$(head -c "$off" "$f" | LC_ALL=C grep -a -c '^-> mlkem768x25519 ' || true)
  [ "${st:-0}" -ge 1 ] || return 1
  if [ "${CRYPT_HDR_STRICT:-1}" = 1 ]; then [ "$st" = "$(crypt_recipient_count)" ] || return 1; fi
  echo $((off + mac))
}

# crypt_hdr_ok <file>: header shape only (the scanner; no plaintext size known).
crypt_hdr_ok() { local h; h=$(CRYPT_HDR_STRICT=0 crypt_hdr_len "$1") || return 1; [ "$(stat -c %s "$1")" -ge $((h + 32)) ]; }

# crypt_expected_size <plaintext bytes> <header bytes>
crypt_expected_size() { local n=$1 c; c=$(( n == 0 ? 1 : (n + CRYPT_CHUNK - 1) / CRYPT_CHUNK )); echo $(( $2 + 16 + n + 16 * c )); }

# crypt_readback_mode <file>: direct (O_DIRECT: skips the page cache) where the filesystem allows it, else cached.
crypt_readback_mode() {
  local m=$CRYPT_READBACK
  if [ "$m" = auto ]; then
    if dd if="$1" iflag=direct bs=4096 count=1 of=/dev/null status=none 2>/dev/null; then m=direct; else m=cached; fi
  fi
  echo "$m"
}
# crypt_readback <file> [mode]: sha256 of the file read again from disk. Returns 1 if the read fails.
crypt_readback() {
  local f=$1 m=${2:-} h
  [ -n "$m" ] || m=$(crypt_readback_mode "$f")
  if [ "$m" = direct ]; then
    h=$( (set -o pipefail; dd if="$f" iflag=direct bs=4M status=none | sha256sum | cut -c1-64) ) || return 1
  else
    h=$( (set -o pipefail; sha256sum <"$f" | cut -c1-64) ) || return 1
  fi
  echo "$h"
}

# crypt_okline <log> <name>: the last "ok <name> ..." record of an encrypt log.
crypt_okline() { [ -f "$1" ] && LC_ALL=C awk -v n="$2" '$2 == "ok" && $3 == n' "$1" | tail -n 1; }
crypt_field() { sed -n "s/.* $2=\([^ ]*\).*/\1/p" <<<"$1"; }

# crypt_verify_age <file.age> <plaintext size> <age sha256>: an existing final ciphertext against its record.
crypt_verify_age() {
  local h; h=$(crypt_hdr_len "$1") || { CRYPT_WHY=bad_header; return 1; }
  [ "$(stat -c %s "$1")" = "$(crypt_expected_size "$2" "$h")" ] || { CRYPT_WHY=size_mismatch; return 1; }
  [ "$(crypt_readback "$1")" = "$3" ] || { CRYPT_WHY=readback_mismatch; return 1; }
}

# crypt_sync <path...>: fsync each named file or folder on its own (coreutils `sync -- PATH` opens the path and calls
# fsync, so a write-back error is reported); non-zero when ANY fails. There is NO fallback to a global `sync` (it cannot
# report write-back errors). crypt_fsync_dir is the same for one folder. Every caller that is about to unlink a
# plaintext checks the return code: a failed sync keeps the plaintext.
crypt_sync() { local f; for f in "$@"; do sync -- "$f" 2>/dev/null || return 1; done; }
crypt_fsync_dir() { crypt_sync "$1"; }

# crypt_rec <log> <line...>: add one record to an encrypt log WITHOUT appending to the log by path (a symlink swapped in
# between a check and an open would be followed). The old log is read through a descriptor opened once and checked to be
# the very file the path names (a symlink fails that check); the old lines plus the new one go to a fresh private
# temporary file in the same folder, which is fsynced and renamed over the log: rename() replaces a symlink, it never
# follows it. Callers hold the sweep lock, so there is one writer per folder.
crypt_rec() {
  local log=$1 d t fd a b rc=0; shift
  d=$(dirname -- "$log")
  [ ! -L "$log" ] || return 1
  t=$(mktemp "$d/.encrypt-rec.XXXXXX") || return 1
  if [ -e "$log" ]; then
    exec {fd}<"$log" || { rm -f -- "$t"; return 1; }
    a=$(stat -L -c %d:%i "/proc/$BASHPID/fd/$fd" 2>/dev/null); b=$(stat -c %d:%i -- "$log" 2>/dev/null)
    if [ -n "$a" ] && [ "$a" = "$b" ] && [ -f "/proc/$BASHPID/fd/$fd" ] && [ ! -L "$log" ]; then cat <&"$fd" >"$t" || rc=1; else rc=1; fi
    exec {fd}<&-
  fi
  [ "$rc" = 0 ] && printf '%s\n' "$*" >>"$t" && crypt_sync "$t" && mv -T -- "$t" "$log" || rc=1
  [ "$rc" = 0 ] || rm -f -- "$t"
  return "$rc"
}
crypt_log_usable() { [ ! -L "$1" ] && { [ ! -e "$1" ] || [ -f "$1" ]; }; }

# The plugin counts a finished set by its plaintext backup.log (keep-minimum and GFS retention, its own log view). The
# raw log is metadata (container environments, paths), so it is sealed as backup.log.age and a one-line marker with the
# original's mtime stays in its place. crypt_marker_ok <file>: that exact marker (nothing else may stay under that name).
CRYPT_MARKER_HEAD='noevia-backup-crypt marker (noevia#3586): the plugin log of this set is sealed in backup.log.age; nothing else is kept in plain.'
crypt_marker_ok() {
  local f=${1:-}
  [ -n "$f" ] && [ -f "$f" ] && [ ! -L "$f" ] && [ "$(stat -c %s "$f")" -le 400 ] && [ "$(wc -l <"$f")" = 1 ] && [ "$(head -n 1 "$f")" = "$CRYPT_MARKER_HEAD" ]
}
# crypt_write_marker <set dir> <mtime epoch>: the marker as backup.log, same mtime, in ONE atomic step: written to a
# temporary file in the same folder, fsynced, renamed over backup.log (the raw log, if still there, is replaced by
# rename: there is no moment without a backup.log), then the folder is fsynced. Only ever called after backup.log.age is
# durable. Returns 1 if any step fails (the raw log, if it was there, is then still there).
crypt_write_marker() {
  local d=$1 m=$2 t
  [[ "$m" =~ ^[0-9]+$ ]] || return 1
  t=$(mktemp "$d/.backup.log.XXXXXX") || return 1
  printf '%s\n' "$CRYPT_MARKER_HEAD" >"$t" && chmod 0600 "$t" && touch -d "@$m" "$t" && crypt_sync "$t" && mv -T -- "$t" "$d/backup.log" \
    && crypt_fsync_dir "$d" || { rm -f -- "$t"; return 1; }
}

# crypt_file <plaintext> <encrypt-log>: <plaintext>.age per the safe-delete rule above. 0 = done (CRYPT_DONE says
# encrypted|verified_existing, CRYPT_DELETED 0/1), 1 = failed (CRYPT_WHY; the plaintext is kept).
crypt_file() {
  local p=$1 log=$2 d n out old tmp pn pm pn2 pm2 hp hc fifo hpid hrc hdr sz exp hp_v hc_v rb rbm ok rcs good why
  CRYPT_WHY=; CRYPT_DONE=; CRYPT_DELETED=0
  d=$(dirname -- "$p"); n=$(basename -- "$p"); out=$p.age
  [ -f "$p" ] && [ ! -L "$p" ] && [ -r "$p" ] || { CRYPT_WHY=not_a_readable_plain_file; return 1; }
  case "$n" in *.age | *.age.part) CRYPT_WHY=already_ciphertext; return 1 ;; esac
  [[ "$n" != *[[:space:]]* ]] || { CRYPT_WHY=name_has_whitespace; return 1; }
  crypt_log_usable "$log" || { CRYPT_WHY=encrypt_log_not_a_regular_file; return 1; }
  pn=$(stat -c %s "$p"); pm=$(stat -c %Y "$p")
  if [ -e "$out" ]; then
    # The final name exists: an earlier run passed every check, logged and renamed (and was stopped before the delete),
    # or deletion is off. Trust nothing but the bytes: the record must exist, the CURRENT plaintext must hash to the
    # record (size and mtime prove nothing), and the ciphertext must read back to its recorded hash.
    ok=$(crypt_okline "$log" "$n"); good=0; why=no_matching_record
    if [ -n "$ok" ] && [ "$(crypt_field "$ok" plain_size)" = "$pn" ]; then
      if [ "$(crypt_sha "$p")" != "$(crypt_field "$ok" plain_sha)" ]; then why=plaintext_differs_from_record
      elif crypt_verify_age "$out" "$pn" "$(crypt_field "$ok" age_sha)"; then good=1
      else why=${CRYPT_WHY:-ciphertext_does_not_match_record}; fi
    fi
    if [ "$good" = 1 ]; then
      CRYPT_DONE=verified_existing; CRYPT_WHY=
      if [ "$CRYPT_DELETE" = 1 ]; then
        # Every final sync must succeed BEFORE the unlink; one failure keeps the plaintext.
        if ! { crypt_sync "$out" "$log" && crypt_fsync_dir "$d"; }; then CRYPT_WHY=fsync_failed_plaintext_kept; CRYPT_DONE=; crypt_rec "$log" "$(crypt_now) FAIL $n reason=fsync_failed" 2>/dev/null; return 1; fi
        pn2=$(stat -c %s "$p" 2>/dev/null); pm2=$(stat -c %Y "$p" 2>/dev/null)
        [ "$pn2" = "$pn" ] && [ "$pm2" = "$pm" ] || { CRYPT_WHY=plaintext_changed_before_delete; CRYPT_DONE=; return 1; }
        rm -f -- "$p"; crypt_fsync_dir "$d" || crypt_log "WARN folder sync failed after removing $n"
        CRYPT_DELETED=1; crypt_rec "$log" "$(crypt_now) deleted $n" || crypt_log "WARN could not record the removal of $n"
      fi
      return 0
    fi
    # No matching record (or it fails): never trust it, but never destroy it either (it may be the only older
    # ciphertext). It is kept under a new name and the fresh one is published without overwriting anything.
    old=$d/$n.old.$(date +%s).$$.age
    mv -T -- "$out" "$old" || { CRYPT_WHY=cannot_keep_existing_ciphertext; return 1; }
    crypt_rec "$log" "$(crypt_now) redo $n reason=$why kept_old=$(basename -- "$old")" || { CRYPT_WHY=encrypt_log_not_writable; return 1; }
    CRYPT_WHY=
  fi
  # A unique partial per writer (mktemp: another writer, or a planted name, can never be reused or followed).
  tmp=$(mktemp "$d/.$n.XXXXXX.age.part") || { CRYPT_WHY=cannot_create_partial; return 1; }
  hp=$(mktemp "$CRYPT_STATE/.hp.XXXXXX") && hc=$(mktemp "$CRYPT_STATE/.hc.XXXXXX") && fifo=$(mktemp -u "$CRYPT_STATE/.fifo.XXXXXX") \
    && mkfifo -m 600 "$fifo" || { rm -f -- "${hp:-}" "${hc:-}" "$tmp"; CRYPT_WHY=state_dir_unusable; return 1; }
  sha256sum <"$fifo" >"$hp" & hpid=$!
  tee -- "$fifo" <"$p" | "$CRYPT_AGE" -e -R "$CRYPT_RECIPIENTS" | tee -- "$tmp" | sha256sum >"$hc"
  rcs="${PIPESTATUS[*]}"
  # If tee never opened the fifo, unblock its reader (bounded: never hang here).
  kill -0 "$hpid" 2>/dev/null && timeout 5 bash -c ': >"$1"' _ "$fifo" 2>/dev/null
  wait "$hpid"; hrc=$?; rm -f -- "$fifo"
  hp_v=$(cut -c1-64 "$hp"); hc_v=$(cut -c1-64 "$hc"); rm -f -- "$hp" "$hc"
  _crypt_fail() { rm -f -- "$tmp"; CRYPT_WHY=$1; crypt_rec "$log" "$(crypt_now) FAIL $n reason=$1" 2>/dev/null; return 1; }
  [ "$rcs" = '0 0 0 0' ] && [ "$hrc" = 0 ] || { _crypt_fail "pipeline_exit_$(tr ' ' _ <<<"$rcs")_$hrc"; return 1; }
  [[ "$hp_v" =~ ^[0-9a-f]{64}$ && "$hc_v" =~ ^[0-9a-f]{64}$ ]] || { _crypt_fail hash_unreadable; return 1; }
  crypt_sync "$tmp" || { _crypt_fail fsync_failed; return 1; }
  hdr=$(crypt_hdr_len "$tmp") || { _crypt_fail bad_header; return 1; }
  sz=$(stat -c %s "$tmp"); exp=$(crypt_expected_size "$pn" "$hdr")
  [ "$sz" = "$exp" ] || { _crypt_fail "size_mismatch_${sz}_expected_$exp"; return 1; }
  pn2=$(stat -c %s "$p"); pm2=$(stat -c %Y "$p")
  [ "$pn2" = "$pn" ] && [ "$pm2" = "$pm" ] || { _crypt_fail plaintext_changed_while_read; return 1; }
  rbm=$(crypt_readback_mode "$tmp"); rb=$(crypt_readback "$tmp" "$rbm") || { _crypt_fail readback_failed; return 1; }
  [ "$rb" = "$hc_v" ] || { _crypt_fail readback_mismatch; return 1; }
  crypt_rec "$log" "$(crypt_now) ok $n plain_size=$pn plain_mtime=$pm plain_sha=$hp_v age_size=$sz age_sha=$hc_v readback=$rbm" || { _crypt_fail log_write_failed; return 1; }
  crypt_sync "$log" || { _crypt_fail fsync_failed_log; return 1; }
  # Publish by hard link: it fails when the final name exists, so nothing is ever overwritten.
  ln -T -- "$tmp" "$out" || { _crypt_fail publish_failed_name_exists; return 1; }
  rm -f -- "$tmp"
  CRYPT_DONE=encrypted
  # The ciphertext and the folder entry must be on disk before any plaintext goes; if not, keep the plaintext and say so.
  if ! { crypt_sync "$out" && crypt_fsync_dir "$d"; }; then CRYPT_WHY=fsync_failed_plaintext_kept; return 1; fi
  if [ "$CRYPT_DELETE" = 1 ]; then
    [ "$(crypt_sha "$p")" = "$hp_v" ] || { CRYPT_WHY=plaintext_changed_before_delete; crypt_rec "$log" "$(crypt_now) FAIL $n reason=plaintext_changed_before_delete" 2>/dev/null; return 1; }
    crypt_sync "$log" "$out" && crypt_fsync_dir "$d" || { CRYPT_WHY=fsync_failed_plaintext_kept; return 1; }
    rm -f -- "$p"; crypt_fsync_dir "$d" || crypt_log "WARN folder sync failed after removing $n"
    CRYPT_DELETED=1; crypt_rec "$log" "$(crypt_now) deleted $n" || crypt_log "WARN could not record the removal of $n"
  fi
  return 0
}

# ---- which plain files a folder may hold ----
# crypt_kind <folder name>: set (Appdata Backup), release (release kit web cutover), diary (backup-diary.sh), other.
crypt_kind() {
  case "$1" in
    ab_[0-9]*) echo set ;;
    release_*) echo release ;;
    diary-backup_*) echo diary ;;
    *) echo other ;;
  esac
}
# crypt_plain_ok <kind> <file name> [path]: 0 when the name may stay plain. Every entry is a name list, a hash list, a
# record of names/modes/ids/counts. The plugin's own backup.log, config.json, my-*.xml and debug log are raw metadata
# (container environments, paths): they are sealed like every archive, never allow-listed by name.
# Rollbacks and post.sh read the release records; none of them holds a value of the .env or a key.
crypt_plain_ok() {
  case "$1:$2" in
    set:backup.log) crypt_marker_ok "${3:-}"; return ;;   # only the marker; the raw log is sealed
    set:checksums.sha256 | set:checksums.plain.sha256 | set:encrypt.log | set:.flash-only) return 0 ;;
    release:SHA256SUMS | release:SHA256SUMS.plain | release:env.sha256 | release:release-keys.env | release:encrypt.log | release:encrypt-final.log) return 0 ;;
    release:key-before.sha256 | release:keydir-before.sha256 | release:keydir-before.stat | release:keydir-after.stat | release:keydir-failed.stat) return 0 ;;
    release:identity-before.txt | release:identity-after.txt | release:identity-failed.txt | release:identity-post.txt) return 0 ;;
    release:owners.txt | release:current.txt | release:old-web.summary.txt | release:old-web-assets.sha256 | release:before-web.counts | release:before-web.schema) return 0 ;;
    diary:SHA256SUMS | diary:SHA256SUMS.plain | diary:encrypt.log | diary:encrypt-final.log | diary:identity-before.json | diary:ssd-copy.path) return 0 ;;
    other:SHA256SUMS | other:SHA256SUMS.plain | other:encrypt.log | other:encrypt-final.log) return 0 ;;
  esac
  return 1
}

# crypt_pending <dir> <unused> <name>: a plaintext kept on purpose (CRYPT_DELETE=0) with a recorded, present
# ciphertext twin (the record is in the folder's encrypt.log or encrypt-final.log).
crypt_pending() {
  local ok
  [ "$CRYPT_DELETE" = 0 ] && [ -f "$1/$3.age" ] || return 1
  ok=$(crypt_okline "$1/encrypt-final.log" "$3"); [ -n "$ok" ] || ok=$(crypt_okline "$1/encrypt.log" "$3"); [ -n "$ok" ] || return 1
  [ "$(crypt_field "$ok" plain_size)" = "$(stat -c %s "$1/$3")" ] && [ "$(crypt_field "$ok" age_size)" = "$(stat -c %s "$1/$3.age")" ]
}

# crypt_log_name: the encrypt log a sweep writes (encrypt.log; the release kit's final stage: encrypt-final.log).
crypt_log_name() { echo "${CRYPT_LOGNAME:-encrypt.log}"; }

# crypt_sweep_dir <dir> [max-bytes] [deadline-epoch]: encrypts every file of a folder that may not stay plain.
# Sets CRYPT_N_ENC, CRYPT_N_FAIL, CRYPT_N_SKIPPED_BIG, CRYPT_FAILED_NAMES, CRYPT_BIG_NAMES. Never descends.
crypt_sweep_dir() {
  local dir=$1 max=${2:-} dl=${3:-} kind log f n sz bm wasdel crc ok
  kind=$(crypt_kind "$(basename -- "$dir")"); log=$dir/$(crypt_log_name)
  CRYPT_N_ENC=0; CRYPT_N_FAIL=0; CRYPT_N_SKIPPED_BIG=0; CRYPT_FAILED_NAMES=; CRYPT_BIG_NAMES=
  # A partial ciphertext left by a stopped run holds nothing readable; it is removed and that file is done again.
  for f in "$dir"/.encrypt-rec.* "$dir"/.backup.log.??????; do [ -f "$f" ] && rm -f -- "$f"; done   # temporaries of a stopped run (this sweep holds the lock)
  # Catch-up: backup.log.age is there and backup.log is gone (a run stopped between the steps): the marker comes back.
  if [ "$kind" = set ] && [ -f "$dir/backup.log.age" ] && [ ! -e "$dir/backup.log" ] && [ ! -L "$dir/backup.log" ]; then
    crypt_write_marker "$dir" "$(stat -c %Y -- "$dir/backup.log.age")" && crypt_log "marker restored for $(basename -- "$dir")" \
      || { CRYPT_N_FAIL=$((CRYPT_N_FAIL + 1)); CRYPT_FAILED_NAMES="$CRYPT_FAILED_NAMES"'backup.log:marker_not_restored '; }
  fi
  for f in "$dir"/.*.age.part; do [ -f "$f" ] && { rm -f -- "$f"; crypt_rec "$log" "$(crypt_now) removed_partial $(basename -- "$f")" 2>/dev/null; }; done
  for f in "$dir"/* "$dir"/.[!.]*; do
    [ -f "$f" ] && [ ! -L "$f" ] || continue
    n=$(basename -- "$f")
    case "$n" in *.age | *.age.part) continue ;; esac
    crypt_plain_ok "$kind" "$n" "$f" && continue
    if [ "$CRYPT_DELETE" = 0 ] && crypt_pending "$dir" - "$n"; then continue; fi
    sz=$(stat -c %s "$f")
    if [ -n "$max" ] && [ "$sz" -gt "$max" ]; then CRYPT_N_SKIPPED_BIG=$((CRYPT_N_SKIPPED_BIG + 1)); CRYPT_BIG_NAMES="$CRYPT_BIG_NAMES$n "; continue; fi
    if [ -n "$dl" ] && [ "$(date +%s)" -ge "$dl" ]; then CRYPT_N_SKIPPED_BIG=$((CRYPT_N_SKIPPED_BIG + 1)); CRYPT_BIG_NAMES="$CRYPT_BIG_NAMES$n(time) "; continue; fi
    # backup.log: the plaintext is never unlinked here. crypt_file runs with DELETE off (it makes and verifies the .age and
    # syncs it); only then the marker is renamed over backup.log, after the raw log is checked against the record again.
    bm=; wasdel=$CRYPT_DELETE
    if [ "$kind:$n" = set:backup.log ]; then bm=$(stat -c %Y -- "$f"); CRYPT_DELETE=0; fi
    crypt_file "$f" "$log"; crc=$?; CRYPT_DELETE=$wasdel
    if [ "$crc" = 0 ] && [ -n "$bm" ] && [ "$wasdel" = 1 ]; then
      ok=$(crypt_okline "$log" "$n")
      if [ "$(crypt_sha "$f")" = "$(crypt_field "$ok" plain_sha)" ] && crypt_write_marker "$dir" "$bm"; then CRYPT_DELETED=1
      else crc=1; CRYPT_WHY=marker_not_written_raw_log_kept; fi
    fi
    if [ "$crc" = 0 ]; then
      CRYPT_N_ENC=$((CRYPT_N_ENC + 1)); crypt_log "encrypted $(basename -- "$dir")/$n bytes=$sz ($CRYPT_DONE, deleted=$CRYPT_DELETED)"
    else
      CRYPT_N_FAIL=$((CRYPT_N_FAIL + 1)); CRYPT_FAILED_NAMES="$CRYPT_FAILED_NAMES$n:$CRYPT_WHY "; crypt_log "FAILED $(basename -- "$dir")/$n reason=$CRYPT_WHY (plaintext kept)"
    fi
  done
  return 0
}

# crypt_plainsums <dir> <out name>: the plaintext hashes from the encrypt log ("<sha>  <name>", one per name, last
# record wins), written atomically. sha256sum -c of it runs after an owner-side decrypt.
crypt_plainsums() {
  local dir=$1 out=$2 log=$1/encrypt.log t
  [ -f "$log" ] || return 0
  t=$(mktemp "$dir/.$out.XXXXXX") || return 1
  LC_ALL=C awk '$2 == "ok" { for (i = 4; i <= NF; i++) if ($i ~ /^plain_sha=/) h[$3] = substr($i, 11) } END { for (n in h) print h[n] "  " n }' "$log" | LC_ALL=C sort -k2 >"$t"
  chmod 0600 "$t"; mv -T -- "$t" "$dir/$out"; sync -- "$dir/$out" 2>/dev/null || true
}

# crypt_rewrite_checksums <set dir>: the plugin's checksums.sha256 (sha256sum -c format, plain names) after the
# sweep: a line whose file became <name>.age names <name>.age with its recorded hash; plaintext still present keeps
# its line; every other .age, the encrypt log and the plain-hash list are added. Only when the plugin wrote one (a
# failed set has none; none is invented). The hashes of new .age files come from the verified records (no re-read).
crypt_rewrite_checksums() {
  local dir=$1 cs=$1/checksums.sha256 log=$1/encrypt.log t line h n ok f
  [ -f "$cs" ] || return 0
  t=$(mktemp "$dir/.checksums.XXXXXX") || return 1
  declare -A seen=()
  while IFS= read -r line || [ -n "$line" ]; do
    [[ "$line" =~ ^([0-9a-f]{64})\ [\ *]([^/]+)$ ]] || continue
    h=${BASH_REMATCH[1]}; n=${BASH_REMATCH[2]}
    case "$n" in encrypt.log | checksums.plain.sha256) continue ;; esac
    if [ -f "$dir/$n" ]; then
      [ "$n" = backup.log ] && crypt_marker_ok "$dir/$n" && h=$(crypt_sha "$dir/$n")   # the marker replaced the raw log
      printf '%s  %s\n' "$h" "$n"; seen[$n]=1
    fi
  done <"$cs" >"$t"
  for f in "$dir"/*.age; do
    [ -f "$f" ] || continue; n=$(basename -- "$f"); [ -z "${seen[$n]:-}" ] || continue
    ok=$(crypt_okline "$log" "${n%.age}"); h=$(crypt_field "$ok" age_sha)
    [[ "$h" =~ ^[0-9a-f]{64}$ ]] && [ "$(crypt_field "$ok" age_size)" = "$(stat -c %s "$f")" ] || h=$(crypt_sha "$f")
    printf '%s  %s\n' "$h" "$n" >>"$t"; seen[$n]=1
  done
  for n in checksums.plain.sha256 encrypt.log; do [ -f "$dir/$n" ] && printf '%s  %s\n' "$(crypt_sha "$dir/$n")" "$n" >>"$t"; done
  chmod --reference="$cs" "$t" 2>/dev/null || chmod 0640 "$t"; chown --reference="$cs" "$t" 2>/dev/null || true
  mv -T -- "$t" "$cs"; sync -- "$cs" 2>/dev/null || true
}

# crypt_lock_set <dir>: the folder and every file in it root:root, 0700 / 0600. The plugin makes a set nobody:users with
# group read; a kept plaintext (DELETE=0) or a ciphertext does not need that, and the backup root is root-only anyway.
crypt_lock_set() {
  local d=$1 f
  [ -d "$d" ] && [ ! -L "$d" ] || return 1
  for f in "$d"/* "$d"/.[!.]*; do
    [ -f "$f" ] && [ ! -L "$f" ] || continue
    chown root:root -- "$f" 2>/dev/null || true; chmod 0600 -- "$f"
  done
  chown root:root -- "$d" 2>/dev/null || true; chmod 0700 -- "$d"
}

# ---- scanning (read-only; never reads archive contents) ----
# crypt_scan_dir <dir>: prints "problem <folder>/<name> <reason>" lines; sets CRYPT_S_FILES CRYPT_S_AGE
# CRYPT_S_PENDING CRYPT_S_PROBLEMS.
crypt_scan_dir() {
  local dir=$1 base kind f n mode
  base=$(basename -- "$dir"); kind=$(crypt_kind "$base")
  CRYPT_S_FILES=0; CRYPT_S_AGE=0; CRYPT_S_PENDING=0; CRYPT_S_PROBLEMS=0
  _crypt_p() { echo "problem $base/$1 $2"; CRYPT_S_PROBLEMS=$((CRYPT_S_PROBLEMS + 1)); }
  [ -d "$dir" ] && [ ! -L "$dir" ] || { _crypt_p . not_a_directory; return 0; }
  mode=$(stat -c %a "$dir"); [ $((8#$mode & 8#077)) = 0 ] || _crypt_p . group_or_others_can_access_the_folder
  for f in "$dir"/* "$dir"/.[!.]*; do
    [ -e "$f" ] || [ -L "$f" ] || continue
    n=$(basename -- "$f"); CRYPT_S_FILES=$((CRYPT_S_FILES + 1))
    if [ -L "$f" ]; then _crypt_p "$n" symlink; continue; fi
    if [ -d "$f" ]; then _crypt_p "$n" subdirectory; continue; fi
    [ -f "$f" ] || { _crypt_p "$n" not_a_regular_file; continue; }
    case "$n" in
      *.age.part) _crypt_p "$n" partial_ciphertext_left_by_a_stopped_run ;;
      *.age) if crypt_hdr_ok "$f"; then CRYPT_S_AGE=$((CRYPT_S_AGE + 1)); else _crypt_p "$n" not_a_valid_age_file; fi ;;
      *) if crypt_plain_ok "$kind" "$n" "$f"; then :
         elif crypt_pending "$dir" - "$n"; then CRYPT_S_PENDING=$((CRYPT_S_PENDING + 1))
         else _crypt_p "$n" plaintext; fi ;;
    esac
    mode=$(stat -c %a "$f"); [ $((8#$mode & 8#077)) = 0 ] || _crypt_p "$n" group_or_others_can_access_the_file
  done
  return 0
}

# crypt_baseline_has <name>: on the dated list of entries BACKUP_ROOT held (plain) before the cut-over.
crypt_baseline_has() { [ -f "$CRYPT_STATE/baseline.txt" ] && LC_ALL=C grep -qxF -- "$1" "$CRYPT_STATE/baseline.txt"; }

# Sweep bookkeeping, so a run stopped by kill -9 is noticed and finished by the next one.
crypt_sweep_begin() { printf '%s %s %s\n' "${BASHPID:-$$}" "$(date +%s)" "$1" >"$CRYPT_STATE/sweep.running"; }
crypt_sweep_end() { rm -f -- "$CRYPT_STATE/sweep.running"; }
# crypt_sweep_stale: prints "<pid> <start> <dir>" of a recorded sweep whose process is gone.
crypt_sweep_stale() {
  local pid st dir
  [ -f "$CRYPT_STATE/sweep.running" ] || return 1
  read -r pid st dir <"$CRYPT_STATE/sweep.running" || return 1
  if [[ "$pid" =~ ^[0-9]+$ ]] && kill -0 "$pid" 2>/dev/null; then return 1; fi
  echo "$pid $st $dir"
}
