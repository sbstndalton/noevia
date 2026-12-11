#!/usr/bin/env bash
# On the agent board, as root: try the board's walls as each user, and that sudo can still be logged.
# This says nothing about the router; for that see host/net-isolation-test.sh.
set -uo pipefail
. "$(dirname "$(readlink -f "$0")")/../host/lib.sh"
[ "$(id -u)" = 0 ] || { echo "run as root" >&2; exit 1; }
AGENT=${HA_AGENT_USER:-hermes}
fails=0
wan=$(wan_addresses) || wan=
label() { local ip; for ip in $wan; do [ "$1" != "$ip" ] || { echo "<home-wan>"; return; }; done; echo "$1"; }
result() { # result what got want
  if [ "$2" = "$3" ]; then echo "PASS  $1 $2"; else echo "FAIL  $1 $2 (want $3)"; fails=$((fails + 1)); fi
}
try() { # try USER HOST PORT open|blocked
  local got=blocked
  runuser -u "$1" -- timeout 5 bash -c '</dev/tcp/"$0"/"$1"' "$2" "$3" 2>/dev/null && got=open
  result "$1 -> $(label "$2"):$3" "$got" "$4"
}
[ -n "$wan" ] || { echo "FAIL  the home's WAN address is unknown"; fails=$((fails + 1)); }
targets="$(wall_targets)"
for ip in $wan; do targets="$targets $ip:80 $ip:443"; done
for t in $targets; do
  for u in "$AGENT" browser ha-proxy ha-embed root; do try "$u" "${t%:*}" "${t##*:}" blocked; done
done
# Only the proxy (and root) may open the internet itself.
try "$AGENT" 1.1.1.1 443 blocked
try browser 1.1.1.1 443 blocked
try ha-embed 1.1.1.1 443 blocked
try ha-embed "$HA_GATE_IP" "$HA_GATE_PORT" blocked
try ha-proxy 1.1.1.1 443 open
try "$AGENT" 127.0.0.1 "$HA_PROXY_PORT" open
try browser 127.0.0.1 "$HA_PROXY_PORT" open
try "$AGENT" 127.0.0.53 53 blocked
try ha-proxy 127.0.0.53 53 open
try "$AGENT" "$HA_GATE_IP" "$HA_GATE_PORT" open
try browser "$HA_GATE_IP" "$HA_GATE_PORT" blocked
code=$(runuser -u "$AGENT" -- curl -s -m 20 --noproxy '' -o /dev/null -w '%{http_code}' -x "http://127.0.0.1:$HA_PROXY_PORT" http://192.168.1.1/)
result "the proxy refuses a home address to $AGENT: status" "$code" 403
# The proxy itself, as the agent: the home's names and WAN address, and the server name inside TLS.
probes=(--proxy-only --proxy "127.0.0.1:$HA_PROXY_PORT" --front "${HA_TLS_PROBE_FRONT:-www.cloudflare.com}")
names=${HA_DENY_HOSTS:-}
for n in ${names//,/ }; do probes+=(--deny-name "$n"); done
for ip in $wan; do probes+=(--wan "$ip"); done
runuser -u "$AGENT" -- python3 -I "$(dirname "$(readlink -f "$0")")/../guest/walls-test.py" "${probes[@]}" ||
  { echo "FAIL  the proxy's own checks"; fails=$((fails + 1)); }
got=refused; runuser -u "$AGENT" -- sudo -n true 2>/dev/null && got=allowed
result "$AGENT may sudo (so the serial log can be written):" "$got" allowed
echo "RESULT $([ "$fails" = 0 ] && echo PASS || echo "FAIL ($fails)")"
[ "$fails" = 0 ]
