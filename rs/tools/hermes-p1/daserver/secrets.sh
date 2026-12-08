#!/bin/bash
# DaServer: create the gateway's three secrets once. DRY unless --apply. Never overwrites, never prints a value.
#   secrets.sh [--apply] DIR
# DIR is $COWORK_STATE_DIR/web/hermes-gateway. Add it to the Appdata Backup exclusions BEFORE running with
# --apply (appdata-backup-excludes.txt). Set the owner to the web container's uid afterwards.
set -euo pipefail
umask 077
APPLY=0; [ "${1:-}" != --apply ] || { APPLY=1; shift; }
DIR=${1:?directory}
for name in scope.key upstream.key app-key-pepper; do
  if [ -e "$DIR/$name" ]; then echo "keep   $DIR/$name"; continue; fi
  if [ "$APPLY" != 1 ]; then echo "DRY: would create $DIR/$name (0600)"; continue; fi
  mkdir -p "$DIR"; chmod 700 "$DIR"
  openssl rand -hex 32 > "$DIR/$name"
  echo "made   $DIR/$name"
done
echo "scope.key names every profile: keep one encrypted copy off this server."
