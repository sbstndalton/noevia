#!/bin/bash
# backup-crypt-l5.sh dry|apply|rollback --age-tarball <age tarball> --recipients <public recipients file>
# The one script Hosting (L5) runs as root on the backup host for noevia#3586. It only calls install-backup-crypt.sh (same folder)
# and prints names, paths, counts, hashes: no secret, no file content.
#   dry       changes nothing: install --dry-run, then verify (read-only)
#   apply     install (age binary, public recipients, scripts, crypt.conf with DELETE=0, baseline list, monitor cron,
#             self-test), then verify, then prints the three plugin settings to set by hand on the Appdata Backup page
#   rollback  refuses while a plugin hook still names backup-crypt; otherwise uninstall (keeps every backup file and .age)
# Refuses 07:20-09:30Z (02:20-04:30 AM ET) and while the plugin runs (the installer's own guard).
set -euo pipefail
HERE=$(cd -- "$(dirname -- "$0")" && pwd); INST="$HERE/install-backup-crypt.sh"
HOMED=${CRYPT_INSTALL_HOME:-/mnt/docker/appdata/media-stack-maintenance/backup-crypt}
mode=${1:-}; shift || true
case "$mode" in dry|apply|rollback) ;; *) echo "usage: backup-crypt-l5.sh dry|apply|rollback [--age-tarball F --recipients F]"; exit 64 ;; esac
[ "$(id -u)" = 0 ] || [ "${CRYPT_L5_ALLOW_NONROOT:-0}" = 1 ] || { echo "run as root"; exit 77; }
[ -x "$INST" ] || [ -f "$INST" ] || { echo "install script missing"; exit 66; }
case "$mode" in
dry)      bash "$INST" install "$@" --dry-run; bash "$INST" verify || true ;;
apply)    bash "$INST" install "$@"; bash "$INST" verify
          cat <<MSG

NEXT (by hand, Unraid > Settings > Appdata Backup > Advanced, then Apply; not before verify above says OK):
  Pre-run script               : $HOMED/backup-crypt-prerun.sh
  Post-container backup script : $HOMED/backup-crypt-container.sh
  Post-run script              : $HOMED/backup-crypt-postrun.sh      (it execs the borg replica script itself)
To undo: put the Post-run script back to /mnt/docker/appdata/media-stack-maintenance/replicate-nextcloud-borg.sh, clear the other two,
then run: backup-crypt-l5.sh rollback
MSG
          ;;
rollback) bash "$INST" uninstall "$@" ;;
esac
