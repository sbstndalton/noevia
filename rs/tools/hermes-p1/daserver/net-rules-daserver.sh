#!/bin/bash
# DaServer firewall for Hermes Phase 1. print (default) shows the rules; apply/remove need root. Not kept over a reboot.
#   GATEWAY_SUBNET=<docker subnet of the gateway container | host> [APP_BIND_IP=<tailscale ip>] [APP_PORT=8643] \
#     net-rules-daserver.sh [print|apply|remove]
# 1. Hermes ports are reached over the Thunderbolt link or not at all. With the link down, 10.70.0.2 would follow the
#    default route onto the LAN and carry the instance key in plain text.
# 2. Only the gateway's Docker network may reach them (not the code sandbox or others). GATEWAY_SUBNET=host (gateway
#    on the host network, needed for NOEVIA_HERMES_UPSTREAM_SOURCE) refuses every container behind a bridge.
# 3. Only with a phone-app listener (not built yet): its published port is reachable through Tailscale only.
set -euo pipefail
GATEWAY_SUBNET=${GATEWAY_SUBNET:?docker subnet of the gateway container (docker network inspect), or host}
[[ "$GATEWAY_SUBNET" == host || "$GATEWAY_SUBNET" =~ ^[0-9.]+/[0-9]+$ ]] || { echo "bad GATEWAY_SUBNET" >&2; exit 1; }
LINK_IF=${LINK_IF:-thunderbolt0}
HERMES_IP=${HERMES_IP:-10.70.0.2}
HERMES_PORTS=${HERMES_PORTS:-18800:18863}
APP_PORT=${APP_PORT:-8643}
APP_BIND_IP=${APP_BIND_IP:-}
[[ -z "$APP_BIND_IP" || "$APP_BIND_IP" =~ ^[0-9.]+$ ]] || { echo "bad APP_BIND_IP" >&2; exit 1; }
TAILSCALE_IF=${TAILSCALE_IF:-tailscale1}
CHAIN=NOEVIA-HERMES-GW
link_guard="-d $HERMES_IP -p tcp -m tcp --dport $HERMES_PORTS ! -o $LINK_IF -j DROP"
rules() {
  local from=""
  [ "$GATEWAY_SUBNET" = host ] || from="! -s $GATEWAY_SUBNET "
  echo "$link_guard"
  echo "-d $HERMES_IP -p tcp -m tcp --dport $HERMES_PORTS ${from}-j DROP"
  [ -z "$APP_BIND_IP" ] || echo "-p tcp -m conntrack --ctorigdst $APP_BIND_IP --ctorigdstport $APP_PORT --ctdir ORIGINAL ! -i $TAILSCALE_IF -j DROP"
}
restore_file() { echo '*filter'; echo ":$CHAIN - [0:0]"; rules | sed "s/^/-A $CHAIN /"; echo COMMIT; }
case ${1:-print} in
  print) restore_file; echo "# plus: -I DOCKER-USER 1 -j $CHAIN"; echo "# plus (the host's own processes): -I OUTPUT 1 $link_guard" ;;
  apply)
    restore_file | iptables-restore --noflush
    iptables -C DOCKER-USER -j $CHAIN 2>/dev/null || iptables -I DOCKER-USER 1 -j $CHAIN
    # shellcheck disable=SC2086  # the rule is a list of words
    iptables -C OUTPUT $link_guard 2>/dev/null || iptables -I OUTPUT 1 $link_guard
    echo applied ;;
  remove)
    iptables -D DOCKER-USER -j $CHAIN 2>/dev/null || true
    iptables -F $CHAIN 2>/dev/null || true; iptables -X $CHAIN 2>/dev/null || true
    # shellcheck disable=SC2086
    iptables -D OUTPUT $link_guard 2>/dev/null || true
    echo removed ;;
  *) echo "usage: $0 [print|apply|remove]" >&2; exit 2 ;;
esac
