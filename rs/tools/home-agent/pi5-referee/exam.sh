#!/usr/bin/env bash
# Sit the exam from here, against the board, and keep the score here. The exam files never go to the board, and
# the board never sends anything: this Pi connects, asks, and reads the answers back itself.
set -euo pipefail
HERE=$(cd "$(dirname "$0")" && pwd)
set -a
. "${HA_REFEREE_CONF:-/etc/ha-referee.env}"
set +a
[ -n "${HA_AGENT:-}" ] || export HA_AGENT=ssh:ha-referee@${HA_BOARD_IP:-}
case ${HA_AGENT:-} in ssh:?*@?*) ;; *) echo "refused: HA_AGENT must be ssh:USER@BOARD" >&2; exit 1 ;; esac
export HA_CONTROL=${HA_REFEREE_STATE:-/var/lib/ha-referee} HA_RECEIPTS=${HA_REFEREE_STATE:-/var/lib/ha-referee}/receipts
mkdir -p "$HA_RECEIPTS"
out=$HA_RECEIPTS/score-$(date -u +%Y%m%dT%H%M%SZ).txt
python3 "$HERE/../loop/improve.py" score | tee "$out"
