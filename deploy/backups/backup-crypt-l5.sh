#!/bin/bash
# backup-crypt-l5.sh dry|apply|rollback [--age-tarball <age tarball> --recipients <public recipients file>]
# The one script Hosting (L5) runs as root on the backup host for noevia#3586. It only calls install-backup-crypt.sh (same
# folder) and prints names, paths, counts, hashes: no secret, no file content.
#   dry       changes nothing: install --dry-run, then verify (read-only)
#   apply     holds the plugin's run lock for the whole change: install (age binary under its own name, public recipients,
#             scripts, crypt.conf with DELETE=0, baseline list, monitor cron, self-test), verify, hooks-set (remembers the
#             plugin's current hook fields, sets the three), verify again. Any failing step stops and says which.
#   rollback  holds the lock: hooks-restore (the remembered fields, exactly), then uninstall (keeps every backup file and .age)
# Refuses 07:20-09:30Z (02:20-04:30 AM ET) and while a plugin backup, restore or check runs (the installer's guard + the lock).
set -euo pipefail
HERE=$(cd -- "$(dirname -- "$0")" && pwd); INST="$HERE/install-backup-crypt.sh"
LOCK=${CRYPT_INSTALL_LOCK:-/tmp/appdata.backup/lock}
mode=${1:-}; shift || true
case "$mode" in dry|apply|rollback) ;; *) echo "usage: backup-crypt-l5.sh dry|apply|rollback [--age-tarball F --recipients F]"; exit 64 ;; esac
[ "$(id -u)" = 0 ] || [ "${CRYPT_L5_ALLOW_NONROOT:-0}" = 1 ] || { echo "run as root"; exit 77; }
[ -f "$INST" ] || { echo "install script missing"; exit 66; }
step() { echo "== $*"; }
inst() { CRYPT_INSTALL_NO_LOCK=1 bash "$INST" "$@"; }
if [ "$mode" != dry ]; then
  mkdir -p "$(dirname -- "$LOCK")"; exec 9>>"$LOCK" || { echo "cannot open the plugin run lock"; exit 1; }
  flock -w "${CRYPT_INSTALL_LOCK_WAIT:-120}" 9 || { echo "the Appdata Backup run lock is held (a backup, restore or check is running): try later"; exit 1; }
fi
case "$mode" in
dry)      step "install (dry run)"; bash "$INST" install "$@" --dry-run; step "verify (read-only)"; bash "$INST" verify || echo "(verify fails before the install: expected in a dry run; read every line above)"
          step "plugin files that read backup.log (names only; the sealed log is replaced by a one-line marker)"
          grep -rl 'backup\.log' /usr/local/emhttp/plugins/appdata.backup 2>/dev/null | head -n 20 || true ;;
apply)    step "install"; inst install "$@"
          step "verify"; inst verify
          step "hooks-set"; inst hooks-set
          step "verify again"; inst verify
          echo; echo "APPLIED. The three plugin hook fields now name backup-crypt-*.sh; DELETE=0 (plaintext kept, root-only). Undo: backup-crypt-l5.sh rollback" ;;
rollback) step "hooks-restore"; inst hooks-restore; step "uninstall"; inst uninstall; echo "ROLLED BACK. Backup files and .age files untouched." ;;
esac
