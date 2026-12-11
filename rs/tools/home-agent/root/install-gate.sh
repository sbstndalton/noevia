#!/usr/bin/env bash
# On the ROUTER HOST (ms02): the model gate that a bare-metal agent board reaches through WireGuard. DRY by
# default. This changes the model host, so it needs the owner's OK; nothing here is applied by any other step.
#
#   sudo ./install-gate.sh [--apply] [--site FILE] --listen WG-ADDRESS:PORT --board BOARD-WG-ADDRESS install
#   sudo ./install-gate.sh [--apply] rollback        stop the tunnel, revoke the clients' keys, remove the gate
#
# The router's VLAN rules cannot see inside the tunnel, so this host must: from the WireGuard interface only the
# gate's port answers, and nothing is forwarded onwards. The owner writes /etc/wireguard/wg-ha.conf; this
# installer starts it, tied to the firewall: no table, no tunnel.
# Site values (HA_PAUSE_FLAGS_RELEASE and others) go in /etc/home-agent-edge/site.conf (or --site FILE).
set -euo pipefail
SRC=$(cd "$(dirname "$0")/.." && pwd)
. "$SRC/root/common.sh"
. "$SRC/conf/ms02.conf"
LIB=/usr/local/lib/home-agent-edge
ETC=/etc/home-agent-edge
VAR=/var/lib/home-agent-edge
WG_ETC=/etc/wireguard

APPLY=0 CMD= LISTEN= BOARD= WG=wg-ha SITE=$ETC/site.conf
while [ $# -gt 0 ]; do
  case $1 in
    --apply) APPLY=1 ;;
    --listen) LISTEN=${2:?}; shift ;;
    --board) BOARD=${2:?}; shift ;;
    --interface) WG=${2:?}; shift ;;
    --site) SITE=${2:?}; shift ;;
    install|rollback) CMD=$1 ;;
    *) echo "unknown argument $1" >&2; exit 2 ;;
  esac
  shift
done
[ -n "$CMD" ] || { sed -n '2,11p' "$0"; exit 2; }
[ "$APPLY" = 0 ] || [ "$(id -u)" = 0 ] || refuse "run with sudo"
[ ! -f "$SITE" ] || . "$SITE"
[[ $WG =~ ^[A-Za-z0-9_-]{1,15}$ ]] || refuse "bad --interface"

walls_nft() {
  local ip=${LISTEN%:*} port=${LISTEN##*:}
cat <<NFT
# The board's tunnel reaches the gate and nothing else on this host; the gate reaches the router and nothing else.
table inet home_agent_edge
delete table inet home_agent_edge
table inet home_agent_edge {
  chain input {
    type filter hook input priority -10; policy accept;
    # Answers to what this host asks the board (the Diary embedder).
    iifname "$WG" ct state established ct direction reply accept
    iifname "$WG" ip saddr $BOARD ip daddr $ip tcp dport $port accept
    iifname "$WG" counter drop
    iifname != "lo" tcp dport $port counter drop
  }
  chain forward {
    type filter hook forward priority -10; policy accept;
    iifname "$WG" counter drop
    oifname "$WG" counter drop
  }
  chain output {
    type filter hook output priority -150; policy accept;
    meta skuid "ha-edge-gate" ct state established,related accept
    meta skuid "ha-edge-gate" ip daddr $HA_ROUTER_IP tcp dport $HA_ROUTER_PORT accept
    meta skuid "ha-edge-gate" counter reject
  }
}
NFT
}

do_install() {
  is_ipv4 "${LISTEN%:*}" && is_port "${LISTEN##*:}" && [ "${LISTEN%:*}" != 0.0.0.0 ] ||
    refuse "--listen must be the WireGuard ADDRESS:PORT of this host"
  is_ipv4 "$BOARD" || refuse "--board must be the board's WireGuard address"
  if ip -d link show "$WG" 2>/dev/null | grep -q wireguard; then
    ip -4 -o addr show dev "$WG" 2>/dev/null | grep -qw "${LISTEN%:*}" || need "${LISTEN%:*} is not the address of $WG"
  else
    [ -f "$WG_ETC/$WG.conf" ] || need "there is no WireGuard interface $WG and no $WG_ETC/$WG.conf"
  fi
  # A release pause the gate does not hear is a release the board's requests run into.
  [ -n "${HA_PAUSE_FLAGS_RELEASE:-}" ] || need "HA_PAUSE_FLAGS_RELEASE is not set in $SITE (the release's runs/PAUSED file)"
  local f IFS=:
  for f in $HA_PAUSE_FLAGS ${HA_PAUSE_FLAGS_RELEASE:-}; do
    [ -d "$(dirname "$f")" ] || need "the folder of the pause flag $f does not exist"
  done
  unset IFS
  root_secret "$ETC/client.key" || need "the board's key must be in $ETC/client.key (root, mode 600), one \"name key\" line per client"

  say "user and code"
  id ha-edge-gate >/dev/null 2>&1 || run useradd --system --user-group --no-create-home --shell /usr/sbin/nologin ha-edge-gate
  run install -d -m 755 "$LIB" "$ETC" "$VAR"
  run cp -r "$SRC/walls" "$SRC/host" "$LIB/"
  run chown -R root:root "$LIB"
  run chmod -R go-w "$LIB"
  say "settings"
  put "$ETC/gate.env" 644 <<ENV
HA_CONTROL=$VAR
HA_PAUSE_FLAGS=$HA_PAUSE_FLAGS
HA_PAUSE_FLAGS_RELEASE=${HA_PAUSE_FLAGS_RELEASE:-}
HA_BLACKOUT=$HA_BLACKOUT
HA_WINDOW_ACTION=stop
HA_VM_ACTIVE=false
ENV
  put "$ETC/walls.nft" 644 <<NFT
$(walls_nft)
NFT
  say "services"
  put /etc/systemd/system/home-agent-edge-walls.service 644 <<U
[Unit]
Description=Walls around the agent board's model gate
After=nftables.service docker.service
# "systemctl restart" or "reload" of nftables empties the ruleset: load this table again each time.
PartOf=nftables.service
ReloadPropagatedFrom=nftables.service
[Service]
Type=oneshot
RemainAfterExit=yes
ExecStart=/usr/sbin/nft -f $ETC/walls.nft
ExecReload=/usr/sbin/nft -f $ETC/walls.nft
ExecStop=-/usr/sbin/nft delete table inet home_agent_edge
[Install]
WantedBy=multi-user.target
U
  put /etc/systemd/system/home-agent-edge-guard.service 644 <<U
[Unit]
Description=Takes the board's tunnel down if its firewall is gone
After=home-agent-edge-walls.service
StartLimitIntervalSec=0
[Service]
Environment=HA_EDGE_WG=$WG HA_EDGE_RULES=$ETC/walls.nft
ExecStart=$LIB/host/edge-guard.sh
Restart=always
RestartSec=2
NoNewPrivileges=yes
ProtectSystem=strict
ProtectHome=yes
CapabilityBoundingSet=CAP_NET_ADMIN
[Install]
WantedBy=multi-user.target
U
  # The tunnel does not exist without its walls: started after them, stopped with them.
  run install -d -m 755 "/etc/systemd/system/wg-quick@$WG.service.d"
  put "/etc/systemd/system/wg-quick@$WG.service.d/home-agent-edge.conf" 644 <<U
[Unit]
Requires=home-agent-edge-walls.service
BindsTo=home-agent-edge-walls.service
Wants=home-agent-edge-guard.service
After=home-agent-edge-walls.service
[Service]
ExecStartPre=/usr/sbin/nft list table inet home_agent_edge
U
  put /etc/systemd/system/home-agent-edge-yield.service 644 <<U
[Unit]
Description=Tells the board's model gate about engine windows and release pauses
[Service]
EnvironmentFile=$ETC/gate.env
ExecStart=$LIB/host/yield-watch.sh
Restart=always
[Install]
WantedBy=multi-user.target
U
  local secrets="LoadCredential=client.key:$ETC/client.key
Environment=GATE_CLIENT_KEY_FILE=%d/client.key"
  if [ -e "$ETC/router.key" ]; then secrets="$secrets
LoadCredential=router.key:$ETC/router.key
Environment=GATE_UPSTREAM_KEY_FILE=%d/router.key"; fi
  put /etc/systemd/system/home-agent-edge-gate.service 644 <<U
[Unit]
Description=Model gate for the agent board (through WireGuard)
Requires=home-agent-edge-walls.service
After=home-agent-edge-walls.service network-online.target
Wants=network-online.target home-agent-edge-yield.service
[Service]
User=ha-edge-gate
Environment=GATE_LISTEN=$LISTEN
Environment=GATE_UPSTREAM=http://$HA_ROUTER_IP:$HA_ROUTER_PORT
Environment=GATE_PAUSE_FILES=$VAR/PAUSED:$VAR/PAUSED-window
Environment=GATE_HEARTBEAT_FILE=$VAR/watch-alive
$secrets
ExecStart=/usr/bin/python3 -I $LIB/walls/model-gate.py
Restart=always
RestartSec=10
PrivateDevices=yes
RestrictAddressFamilies=AF_UNIX AF_INET
MemoryMax=256M
TasksMax=64
$(hardening)
[Install]
WantedBy=multi-user.target
U
  run systemctl daemon-reload
  run systemctl enable home-agent-edge-walls home-agent-edge-guard home-agent-edge-yield home-agent-edge-gate "wg-quick@$WG"
  # restart, not "enable --now": a second install must apply new rules, keys and code.
  run systemctl restart home-agent-edge-walls home-agent-edge-guard
  run systemctl restart "wg-quick@$WG"
  run systemctl restart home-agent-edge-yield home-agent-edge-gate
  say "done"
}

do_rollback() {
  local u
  # The tunnel goes first, and the walls only once it is down: never a tunnel without them.
  run systemctl disable --now "wg-quick@$WG" || true
  if ip link show dev "$WG" >/dev/null 2>&1; then
    run ip link del dev "$WG" || true
    if [ "$APPLY" = 1 ] && ip link show dev "$WG" >/dev/null 2>&1; then
      refuse "$WG is still there: take the tunnel down, then run rollback again (the walls were left in place)"
    fi
  fi
  for u in home-agent-edge-gate home-agent-edge-yield home-agent-edge-guard home-agent-edge-walls; do
    run systemctl disable --now "$u" || true
    run rm -f "/etc/systemd/system/$u.service"
  done
  run rm -rf "/etc/systemd/system/wg-quick@$WG.service.d"
  run systemctl daemon-reload
  run nft delete table inet home_agent_edge || true
  run userdel ha-edge-gate || true
  run rm -rf "$LIB" "$VAR"
  run rm -f "$ETC/client.key"
  say "revoked the clients' keys ($ETC/client.key). Remove $WG_ETC/$WG.conf yourself: it holds the board's public key."
}

case $CMD in
  install) do_install ;;
  rollback) do_rollback ;;
esac
[ "$APPLY" = 1 ] || say "DRY run: nothing was changed. Add --apply."
