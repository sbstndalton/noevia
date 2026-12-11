# shellcheck shell=bash
# Shared by the root installers. They are DRY unless APPLY=1: every change goes through run or put.
APPLY=${APPLY:-0}

say() { echo "== $*"; }
run() { echo "+ $*"; [ "$APPLY" = 0 ] || "$@"; }
put() { # put DEST MODE  (content on stdin)
  local text; text=$(cat)
  echo "+ write $1 ($2)"
  if [ "$APPLY" = 1 ]; then install -m "$2" /dev/null "$1"; printf '%s\n' "$text" > "$1"
  elif [ "${HA_SHOW_FILES:-0}" = 1 ]; then printf '%s\n' "$text" | sed 's/^/    | /'; fi
}
refuse() { echo "refused: $*" >&2; exit 1; }
# A check of the real host: stops an --apply, only warns in a dry run.
need() { if [ "$APPLY" = 1 ]; then refuse "$*"; else echo "!! would refuse: $*"; fi; }

is_ipv4() { [[ $1 =~ ^[0-9]+\.[0-9]+\.[0-9]+\.[0-9]+$ ]]; }
is_port() { [[ $1 =~ ^[0-9]{1,5}$ ]] && [ "$1" -gt 0 ] && [ "$1" -lt 65536 ]; }

# A secret on this host: a plain file, root's, mode 600.
root_secret() { [ -f "$1" ] && [ ! -L "$1" ] && [ "$(stat -c '%U %a' "$1")" = "root 600" ]; }

# Addresses that are never the public internet.
SPECIAL4="0.0.0.0/8, 10.0.0.0/8, 100.64.0.0/10, 127.0.0.0/8, 169.254.0.0/16, 172.16.0.0/12, 192.0.0.0/24,
                 192.0.2.0/24, 192.88.99.0/24, 192.168.0.0/16, 198.18.0.0/15, 198.51.100.0/24, 203.0.113.0/24,
                 224.0.0.0/4, 240.0.0.0/4"

hardening() { # hardening [capabilities]
cat <<H
NoNewPrivileges=yes
ProtectSystem=strict
ProtectHome=yes
PrivateTmp=yes
CapabilityBoundingSet=${1:-}
ProtectKernelTunables=yes
ProtectKernelModules=yes
ProtectControlGroups=yes
RestrictSUIDSGID=yes
LockPersonality=yes
H
}

# The WAN updater and the firewall unit are the same on every host.
write_wan_units() { # write_wan_units LIB ETC VAR
  put /etc/systemd/system/home-agent-walls.service 644 <<U
[Unit]
Description=Home agent walls (nftables table inet home_agent)
After=nftables.service docker.service
[Service]
Type=oneshot
RemainAfterExit=yes
ExecStart=/usr/sbin/nft -f $2/walls.nft
# A reload empties the WAN lists: fill them again at once.
ExecStartPost=-/usr/bin/systemctl start --no-block home-agent-wan.service
ExecStop=/usr/sbin/nft delete table inet home_agent
[Install]
WantedBy=multi-user.target
U
  put /etc/systemd/system/home-agent-wan.service 644 <<U
[Unit]
Description=Home agent: read the home's WAN address and block it
Requires=home-agent-walls.service
After=home-agent-walls.service network-online.target
Wants=network-online.target
[Service]
Type=oneshot
EnvironmentFile=$2/home-agent.env
ExecStart=/usr/bin/python3 -I $1/walls/wan-update.py
TimeoutStartSec=90
ReadWritePaths=$3/control
RestrictAddressFamilies=AF_UNIX AF_INET AF_NETLINK
$(hardening CAP_NET_ADMIN)
U
  put /etc/systemd/system/home-agent-wan.timer 644 <<U
[Unit]
Description=Re-read the home's WAN address every 5 minutes
[Timer]
OnBootSec=15s
OnUnitActiveSec=5min
AccuracySec=10s
[Install]
WantedBy=timers.target
U
}
