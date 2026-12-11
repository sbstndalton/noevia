#!/usr/bin/env bash
# Root only, after the root install: try the walls as each service user, as if that process were taken over.
set -uo pipefail
. "$(dirname "$0")/lib.sh"
[ "$(id -u)" = 0 ] || { echo "run as root" >&2; exit 1; }
fails=0
wan=$(wan_addresses) || wan=
label() { local ip; for ip in $wan; do [ "$1" != "$ip" ] || { echo "<home-wan>"; return; }; done; echo "$1"; }
try() { # try USER HOST PORT open|blocked
  local got=blocked to; to=$(label "$2")
  runuser -u "$1" -- timeout 5 bash -c '</dev/tcp/"$0"/"$1"' "$2" "$3" 2>/dev/null && got=open
  if [ "$got" = "$4" ]; then echo "PASS  $1 -> $to:$3 $got"; else echo "FAIL  $1 -> $to:$3 $got (want $4)"; fails=$((fails + 1)); fi
}
if [ -z "$wan" ]; then echo "FAIL  the home's WAN address is unknown"; fails=$((fails + 1)); fi
targets="$(wall_targets) 127.0.0.1:22 1.1.1.1:443"
for ip in $wan; do targets="$targets $ip:80 $ip:443"; done
for t in $targets; do
  h=${t%:*} p=${t##*:}
  try ha-vm "$h" "$p" blocked
  if [ "$h:$p" = "$HA_ROUTER_IP:$HA_ROUTER_PORT" ]; then try ha-gate "$h" "$p" open
  else try ha-gate "$h" "$p" blocked; fi
  if [ "$t" = 1.1.1.1:443 ]; then try ha-proxy "$h" "$p" open; else try ha-proxy "$h" "$p" blocked; fi
done
echo "RESULT $([ "$fails" = 0 ] && echo PASS || echo "FAIL ($fails)")"
[ "$fails" = 0 ]
