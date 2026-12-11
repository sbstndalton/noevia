#!/usr/bin/env bash
# Back up instance data without keys or tokens. Instances must be stopped (consistent SQLite). DRY unless --apply.
#   backup.sh [--apply] [--plain-synthetic] OUT.tar.gz
# Transcripts and memory are user content, so the archive is encrypted with the passphrase file in
# NOEVIA_HERMES_BACKUP_KEY_FILE (OUT.tar.gz.gpg; keep that file off the backup disk). --plain-synthetic writes it
# unencrypted and is for synthetic staging data only. Secret files are excluded in both cases and the result is
# scanned for every current key value before it is kept.
. "$(dirname "$0")/lib.sh"
APPLY=0 PLAIN=0 OUT=
for a in "$@"; do
  case $a in --apply) APPLY=1 ;; --plain-synthetic) PLAIN=1 ;; -*) die "unknown option $a" ;; *) OUT=$a ;; esac
done
[ -n "$OUT" ] || die "give the output path"
[ ! -e "$OUT" ] && [ ! -e "$OUT.gpg" ] || die "$OUT already exists"
KEYFILE=${NOEVIA_HERMES_BACKUP_KEY_FILE:-}
[ "$PLAIN" = 1 ] || [ -s "$KEYFILE" ] || die "set NOEVIA_HERMES_BACKUP_KEY_FILE (or --plain-synthetic)"
for p in $(profiles); do ! running "$p" || die "$p is running; stop it first"; done
EXCLUDES=(--exclude=.env --exclude='*.env' --exclude=auth.json --exclude=auth.lock --exclude=pairing
  --exclude=.api_key --exclude='*.key' --exclude=cache --exclude=logs)
if [ "$APPLY" != 1 ]; then say "DRY: would write $OUT from $ROOT/instances (excluding ${EXCLUDES[*]})"; exit 0; fi
mapfile -t secrets < <(find "$ROOT/instances" -name .env -type f)
[ ${#secrets[@]} -gt 0 ] || die "no .env files found; nothing to verify against"
trap 'rm -f "$OUT"' EXIT
tar -czf "$OUT" -C "$ROOT" "${EXCLUDES[@]}" instances registry.tsv
"$HERE/check-backup-secrets.sh" "$OUT" "${secrets[@]}"
if [ "$PLAIN" = 1 ]; then
  trap - EXIT; say "wrote $OUT (PLAIN, synthetic data only)"
else
  gpg --batch --yes --pinentry-mode loopback --passphrase-file "$KEYFILE" --symmetric --cipher-algo AES256 -o "$OUT.gpg" "$OUT"
  say "wrote $OUT.gpg"
fi
