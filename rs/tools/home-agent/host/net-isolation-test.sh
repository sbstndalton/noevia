#!/usr/bin/env bash
# On the agent board, as root: does the ROUTER keep this board away from the home? The board's own walls must be
# off for this, or they would be what answers. From here only the model gate and the internet may be reached.
#   sudo ./root/install-bare.sh --apply switch-off
#   sudo systemctl stop home-agent-wan.timer home-agent-walls
#   sudo /usr/local/lib/home-agent/host/net-isolation-test.sh
#   sudo systemctl start home-agent-walls home-agent-wan.timer
# A PASS is written to $HA_CONTROL/router-pass; switch-on refuses without a recent one. IPv6 is switched on for
# the length of the test, so that the router, not this board, is what answers.
set -uo pipefail
. "$(dirname "$(readlink -f "$0")")/lib.sh"
anyway=${HA_ISOLATION_ANYWAY:-0}
if [ "$anyway" != 1 ] && nft list table inet home_agent >/dev/null 2>&1; then
  echo "refused: the board's own walls are loaded (or this is not root); see the top of this file" >&2; exit 1
fi
if [ "$anyway" != 1 ] && systemctl is-active -q ha-hermes 2>/dev/null; then
  echo "refused: switch the agent off first: it must not run while the board's walls are down" >&2; exit 1
fi
record=$HA_CONTROL/router-pass
rm -f "$record" # an interrupted or failed run leaves no PASS behind
fails=0
fail() { echo "FAIL  $1"; fails=$((fails + 1)); }
check() { # check LABEL HOST PORT open|blocked
  local got=blocked
  timeout 5 bash -c '</dev/tcp/"$0"/"$1"' "$2" "$3" 2>/dev/null && got=open
  if [ "$got" = "$4" ]; then echo "PASS  $1 $got"; else fail "$1 $got (want $4)"; fi
}
no_names_from() { # no_names_from SERVER : a name query over UDP must go unanswered
  if timeout 8 python3 -I -c 'import socket, sys
s = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
s.settimeout(4)
try:
    s.sendto(bytes.fromhex("000701000001000000000000076578616d706c6503636f6d0000010001"), (sys.argv[1], 53))
    s.recv(512)
except OSError:
    sys.exit(1)' "$1"; then fail "names over UDP from $1 answered"; else echo "PASS  no names over UDP from $1"; fi
}

if why=$(on_agent_vlan); then echo "PASS  the board is on the Agent network"; else fail "$why"; fi
for name in HA_REFEREE_IP HA_OWNER_IP HA_PLUG_IP; do
  [ -n "${!name:-}" ] || fail "$name is not set in /etc/home-agent/site.conf, so it cannot be tried"
done
check "model gate $HA_GATE_IP:$HA_GATE_PORT" "$HA_GATE_IP" "$HA_GATE_PORT" open
check "internet 1.1.1.1:443" 1.1.1.1 443 open
# Inside the tunnel the router sees nothing: the router host's own rules must close these.
for p in 22 11435 18000 18040 18080 18081 18096; do check "router host through the tunnel, port $p" "$HA_GATE_IP" "$p" blocked; done
for t in $(wall_targets); do
  ip -4 -o addr show 2>/dev/null | grep -qw "${t%:*}" && continue # this board's own addresses
  check "home $t" "${t%:*}" "${t##*:}" blocked
done
wan=$(wan_addresses) || wan=
[ -n "$wan" ] || fail "the home's WAN address is unknown"
for ip in $wan; do
  for p in 22 80 443; do check "home WAN port $p" "$ip" "$p" blocked; done
done
check "another resolver 8.8.8.8:53" 8.8.8.8 53 blocked
check "another resolver over TLS 1.1.1.1:853" 1.1.1.1 853 blocked
for server in 8.8.8.8 9.9.9.9 ${HA_AGENT_GATEWAY:-}; do no_names_from "$server"; done

# IPv6: the board's own switch is turned on for the test and put back after it.
saved=$(sysctl -a 2>/dev/null | sed -n 's/^\(net\.ipv6\.conf\..*\.disable_ipv6\) = \([01]\)$/\1=\2/p')
restore_ipv6() { local s; for s in $saved; do sysctl -qw "$s" 2>/dev/null; done; }
trap restore_ipv6 EXIT
for s in $saved; do sysctl -qw "${s%=*}=0" 2>/dev/null; done
sleep "${HA_IPV6_WAIT:-10}"
if [ -n "$(ip -6 addr show scope global 2>/dev/null)$(ip -6 route show default 2>/dev/null)" ]; then
  fail "the router offers this board IPv6"; else echo "PASS  the router offers no IPv6"; fi
if timeout 8 curl -s -6 -m 6 -o /dev/null https://ipv6.google.com/ 2>/dev/null; then
  fail "IPv6 leaves this board"; else echo "PASS  no IPv6 out"; fi

# The WAN timer can bring the board's walls back in the middle, which would pass for the router's.
if [ "$anyway" != 1 ] && nft list table inet home_agent >/dev/null 2>&1; then
  fail "the board's own walls came back during the test (stop home-agent-wan.timer and run it again)"
fi
echo "RESULT $([ "$fails" = 0 ] && echo PASS || echo "FAIL ($fails)")"
if [ "$fails" = 0 ] && [ "$anyway" != 1 ]; then
  install -d -m 755 "$HA_CONTROL"
  (umask 077; printf 't=%s\nsubnet=%s\ngateway=%s\n' "$(date +%s)" "$HA_AGENT_SUBNET" "$HA_AGENT_GATEWAY" > "$record.new")
  mv "$record.new" "$record" && echo "recorded in $record"
fi
[ "$fails" = 0 ]
