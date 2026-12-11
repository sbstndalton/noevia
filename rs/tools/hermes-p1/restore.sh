#!/usr/bin/env bash
# Restore a backup into an EMPTY root. DRY unless --apply. Keys are not in the archive: afterwards run
# provision.sh once per account with a fresh bundle from DaServer; that rewrites every .env and keeps the data.
#   restore.sh [--apply] ARCHIVE NEW_ROOT
. "$(dirname "$0")/lib.sh"
APPLY=0; [ "${1:-}" != --apply ] || { APPLY=1; shift; }
ARCHIVE=${1:?archive} DEST=${2:?new root}
[ -f "$ARCHIVE" ] || die "no such archive"
[ ! -e "$DEST" ] || [ -z "$(ls -A "$DEST")" ] || die "$DEST is not empty"
if [ "$APPLY" != 1 ]; then say "DRY: would restore $ARCHIVE into $DEST"; exit 0; fi
mkdir -p "$DEST"; chmod 700 "$DEST"
if [[ "$ARCHIVE" == *.gpg ]]; then
  KEYFILE=${NOEVIA_HERMES_BACKUP_KEY_FILE:?set NOEVIA_HERMES_BACKUP_KEY_FILE}
  gpg --batch --pinentry-mode loopback --passphrase-file "$KEYFILE" -d "$ARCHIVE" | tar -xzf - -C "$DEST"
else
  tar -xzf "$ARCHIVE" -C "$DEST"
fi
# instance.vars names the old root: remove it so nothing can start until provision.sh has rewritten it.
rm -f "$DEST"/instances/*/instance.vars
say "restored into $DEST. Now: NOEVIA_HERMES_ROOT=$DEST provision.sh --apply --bundle <fresh bundle>, per account."
