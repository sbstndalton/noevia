#!/bin/bash
# seal-backup.sh <backup dir> <stage> [file] : the release kit's side of noevia#3586 (encrypted release backups).
# Runs ON THE SERVER as root from the kit directory. Encryption is encrypt-lib.sh's (age to the owner's PUBLIC
# post-quantum recipients, the safe-delete rule, DELETE from crypt.conf); no key is ever on the server, and nothing a
# rollback reads is encrypted: rollback-web.sh reads the SSD .env.bak.before-<id> (checked against env.sha256),
# key-before.sha256 and SHA256SUMS; rollback-diary.sh and manifest-compare.sh read the SSD copy (ssd-copy.path).
#
#   env <live .env>   : instead of a copy of the .env: env.sha256 (sha256 of its bytes) and release-keys.env (only the
#                       RELEASE_KEYS lines of kit.conf, e.g. COWORK_VERSION=<sha>: refused unless the name is on the fixed
#                       allow list (COWORK_VERSION, DIARY_VERSION) and the value is a version or a git id). Nothing is encrypted at this stage.
#   envcheck <file>   : exit 0 when <file> hashes to env.sha256 (the .env did not change since the backup started).
#   preflight         : exit 0 when crypt.conf, the pinned age binary and the pinned public recipients are in place
#                       (run it before a step stops anything; <backup dir> may be any existing directory).
#   backup            : every file of the folder that may not stay plain (encrypt-lib.sh crypt_plain_ok) -> <name>.age,
#                       records in encrypt.log, plaintext hashes in SHA256SUMS.plain. The caller then writes SHA256SUMS
#                       over the folder (the ciphertext). Exit 1 on any failure: the caller must stop (no plaintext
#                       release backup is ever left as "done").
#   final             : the same for files written after SHA256SUMS (up-web.out, *-failed.log, ...), recorded in
#                       encrypt-final.log; never changes SHA256SUMS, encrypt.log or SHA256SUMS.plain, so SHA256SUMS stays valid.
# CRYPT_CONF (crypt.conf of the backup hooks) must exist: before the server install a release cannot make a backup.
# Prints names and counts only. Never `set -x`.
set -uo pipefail; umask 077; trap '' HUP PIPE
HERE=$(cd -- "$(dirname -- "$0")" && pwd)
LIB=$HERE/encrypt-lib.sh; [ -f "$LIB" ] || LIB=$HERE/../backups/encrypt-lib.sh
[ -f "$LIB" ] || { echo "seal_error=encrypt_lib_missing"; exit 1; }
. "$LIB"; . "$HERE/lib.sh"; CRYPT_PROG=seal
B=${1:-}; STAGE=${2:-}
[ -n "$B" ] && [ -d "$B" ] && [ ! -L "$B" ] || { echo "seal_error=backup_dir_missing"; exit 64; }
die() { echo "seal_error=$1"; exit 1; }
# Only these exact variable names may be copied out of the .env, and only with a value that is a version or a git id.
# Anything else (a new name, a secret-looking value) is refused: no name blacklist, no guessing.
RELEASE_KEY_ALLOW=" COWORK_VERSION DIARY_VERSION "
RELEASE_VALUE_RE='^([0-9a-f]{7,64}|v?[0-9]+(\.[0-9]+){1,3}([-+][0-9A-Za-z.]{1,32})?)$'
key_allowed() { [[ "$RELEASE_KEY_ALLOW" == *" $1 "* ]]; }

case "$STAGE" in
env)
  E=${3:-}; [ -f "$E" ] && [ -r "$E" ] || die env_unreadable
  kit_conf "${KIT_CONF:-$HERE/kit.conf}" || die kit_conf
  RK=${CONF_RELEASE_KEYS:-COWORK_VERSION}
  t=$(mktemp "$B/.rk.XXXXXX") || die backup_dir_unwritable
  for k in ${RK//,/ }; do
    [[ "$k" =~ ^[A-Z][A-Z0-9_]*$ ]] || { rm -f "$t"; die release_key_name_unreadable; }
    key_allowed "$k" || { rm -f "$t"; die "release_key_not_on_the_allow_list:$k"; }
    v=$(env_get "$E" "$k")
    [[ "$v" =~ $RELEASE_VALUE_RE ]] || { rm -f "$t"; die "release_key_value_not_a_version_or_git_id:$k"; }
    printf '%s=%s\n' "$k" "$v" >>"$t"
  done
  chmod 0600 "$t"; mv -T "$t" "$B/release-keys.env"
  sha256sum <"$E" | cut -c1-64 >"$B/env.sha256"
  echo "seal env: env.sha256 + release-keys.env ($(wc -l <"$B/release-keys.env") key(s)); no .env copy in $(basename -- "$B")"
  ;;
preflight)
  crypt_load_conf || die "crypt_conf:$CRYPT_WHY"
  crypt_preflight || die "crypt_setup:$CRYPT_WHY"
  echo "seal preflight: ok delete=$CRYPT_DELETE recipients=$(crypt_recipient_count)"
  ;;
envcheck)
  E=${3:-}; [ -f "$E" ] && [ -f "$B/env.sha256" ] || die envcheck_input_missing
  [ "$(sha256sum <"$E" | cut -c1-64)" = "$(cut -c1-64 "$B/env.sha256")" ] || die env_differs_from_env.sha256
  echo "seal envcheck: ok"
  ;;
backup | final)
  crypt_load_conf || die "crypt_conf:$CRYPT_WHY"
  crypt_preflight || die "crypt_setup:$CRYPT_WHY"
  [ "$STAGE" = backup ] && CRYPT_LOGNAME=encrypt.log || CRYPT_LOGNAME=encrypt-final.log
  export CRYPT_LOGNAME
  crypt_sweep_dir "$B"
  [ "$CRYPT_N_FAIL" = 0 ] || { crypt_alert "Release backup NOT encrypted" "$(basename -- "$B") $STAGE: $CRYPT_FAILED_NAMES(plaintext kept)"; die "encrypt_failed:$CRYPT_N_FAIL"; }
  [ "$STAGE" = final ] || crypt_plainsums "$B" SHA256SUMS.plain
  # Every file of the folder is now ciphertext or on the plain list (a pending twin only while DELETE=0).
  left=
  for f in "$B"/* "$B"/.[!.]*; do
    [ -f "$f" ] || continue; n=$(basename -- "$f")
    case "$n" in *.age) continue ;; esac
    crypt_plain_ok "$(crypt_kind "$(basename -- "$B")")" "$n" || crypt_pending "$B" "$B/$CRYPT_LOGNAME" "$n" || left="$left$n "
  done
  [ -z "$left" ] || die "plaintext_left:[$left]"
  crypt_lock_set "$B"   # root-only folder and files; the kit's own later reads run as root
  echo "seal $STAGE: $(basename -- "$B") encrypted=$CRYPT_N_ENC delete=$CRYPT_DELETE"
  ;;
*) echo "usage: seal-backup.sh <backup dir> env <.env>|envcheck <file>|preflight|backup|final"; exit 64 ;;
esac
