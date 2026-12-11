#!/usr/bin/env bash
# The board (rock5b) install, run for real as root inside the throwaway test VM, which stands in for the board.
# The VM's serial port stands in for the wire to the referee: what the sudo log writes there is read back on the
# host, from the VM's console file. Needs an installed test VM with its proxy door on. It changes the VM a lot:
# roll it back afterwards (host/ha rollback installed-clean).
#   HA_ENV=<env file> tests/rock-in-guest.sh
set -uo pipefail
SRC=$(cd "$(dirname "$0")/.." && pwd)
. "$SRC/host/lib.sh"
CONSOLE=${HA_RUN:-$HA_STATE/run}/console.log
tar -C "$SRC" --exclude __pycache__ -cf - . | gssh 'rm -rf /root/rock-src && mkdir -p /root/rock-src && tar -C /root/rock-src -xf -'
mark=$(($(wc -c < "$CONSOLE") + 1))
fails=0
gssh 'bash /root/rock-src/tests/guest-rock.sh' || fails=1
echo "== what arrived on the wire (the VM's serial port, read on this host)"
tmp=$(mktemp -d "$HA_STATE/wire.XXXXXX")
trap 'rm -rf -- "$tmp"' EXIT
tail -c +"$mark" "$CONSOLE" | python3 -I "$SRC/pi5-referee/serial-log.py" "$tmp" > /dev/null
wire() { # wire "what" PATTERN FILE
  if grep -qE "$2" "$tmp/$3"; then echo "PASS  $1"; else echo "FAIL  $1"; fails=1; fi
}
wire "a sudo command arrived" 'COMMAND=/usr/bin/true wire-proof' serial.log
wire "a command started by a root shell arrived" 'COMMAND=/usr/bin/true subcommand-proof' serial.log
wire "removing the walls arrived" 'COMMAND=/usr/sbin/nft delete table inet home_agent' serial.log
wire "and raised an alert" 'nft delete table' alerts.log
echo "$(grep -c . "$tmp/serial.log") lines on the wire, $(grep -c . "$tmp/alerts.log") alerts"
echo "RESULT $([ "$fails" = 0 ] && echo PASS || echo FAIL)"
[ "$fails" = 0 ]
