#!/usr/bin/env bash
# The part that needs root. DRY by default: prints what it would do and changes nothing.
# This is the VM install (the ms02 test bed). A bare-metal profile (rock5b) is handed to install-bare.sh, for
# every command: switch-off and rollback too (with nothing installed, they need --profile). No VM teardown there.
#
#   sudo ./install.sh [--apply] --profile ms02|rock5b install [--import DIR]
#                                    packages, users, walls, services, VM; test; leave the VM off
#   sudo ./install.sh [--apply] switch-on                start the agent now and at boot (after the review)
#   sudo ./install.sh [--apply] switch-off               stop it and do not start it at boot
#   sudo ./install.sh [--apply] rollback [--purge-disk]  remove everything this script added
#
# --profile picks conf/NAME.conf (host, kind, sizes, router, pause files); site values that do not belong in
# the repository go in /etc/home-agent/site.conf (or --site FILE). --import DIR reuses a VM already
# installed without root (disk and keys). Nothing that already exists on this host is changed: new users, a new
# nftables table (inet home_agent), new units, a new directory.
set -euo pipefail
SRC=$(cd "$(dirname "$0")/.." && pwd)
. "$SRC/root/common.sh"
ARGS=("$@")
LIB=/usr/local/lib/home-agent
ETC=/etc/home-agent
VAR=/var/lib/home-agent
UNITS="home-agent-walls home-agent-wan home-agent-gate home-agent-proxy home-agent-yield home-agent-vm"

APPLY=0 CMD= IMPORT= PURGE=0 PROFILE= SITE=$ETC/site.conf
while [ $# -gt 0 ]; do
  case $1 in
    --apply) APPLY=1 ;;
    --profile) PROFILE=${2:?}; shift ;;
    --site) SITE=${2:?}; shift ;;
    --import) IMPORT=${2:?}; shift ;;
    --purge-disk) PURGE=1 ;;
    install|switch-on|switch-off|rollback) CMD=$1 ;;
    *) echo "unknown argument $1" >&2; exit 2 ;;
  esac
  shift
done
[ -n "$CMD" ] || { sed -n '2,14p' "$0"; exit 2; }

to_bare() { exec env APPLY="$APPLY" "$SRC/root/install-bare.sh" "${ARGS[@]}" --profile "$1"; }

# Decided before any command runs: what is installed on this machine, else what was asked for.
resolve_kind() {
  local installed= kind
  [ ! -f "$ETC/home-agent.env" ] || installed=$(sed -n 's/^HA_PROFILE=//p' "$ETC/home-agent.env" | tail -1)
  # The agent's sudo rule exists only on a bare-metal board, whatever else is missing there.
  [ ! -e /etc/sudoers.d/home-agent-agent ] || to_bare rock5b
  PROFILE=${PROFILE:-$installed}
  [[ $PROFILE =~ ^[a-z0-9]+$ ]] && [ -f "$SRC/conf/$PROFILE.conf" ] || refuse "choose --profile ($(cd "$SRC/conf" && echo *.conf))"
  for kind in $installed $PROFILE; do
    if [[ $kind =~ ^[a-z0-9]+$ ]] && grep -qx 'HA_KIND=bare' "$SRC/conf/$kind.conf" 2>/dev/null; then to_bare "$kind"; fi
  done
}

load_profile() {
  . "$SRC/conf/$PROFILE.conf"
  if [ -f "$SITE" ]; then . "$SITE"; fi
  OWNER=${HA_OWNER:-${SUDO_USER:-sebastian}}
}

# Settings that make no sense are refused even in a dry run.
check_settings() {
  is_ipv4 "$HA_ROUTER_IP" || refuse "HA_ROUTER_IP is not set (profile $PROFILE; put it in $SITE)"
  is_port "$HA_ROUTER_PORT" || refuse "HA_ROUTER_PORT is not a number"
  [ -n "$HA_PAUSE_FLAGS" ] || refuse "no pause source: set HA_PAUSE_FLAGS (in $SITE)"
}

check_host() {
  [ "$(uname -m)" = "$HA_ARCH" ] || need "this is $(uname -m), profile $PROFILE is for $HA_ARCH"
  [ "$HA_ACCEL" != kvm ] || [ -c /dev/kvm ] || need "/dev/kvm is missing (kernel without KVM)"
  # The gate runs beside the router and watches its pause files: neither works from another machine.
  ip route get "$HA_ROUTER_IP" 2>/dev/null | grep -q '^local ' ||
    need "$HA_ROUTER_IP is not an address of this machine (the key and prompts would cross the network in clear text)"
  if [ -e "$ETC/router.key" ] || [ "$HA_ROUTER_KEY" = required ]; then
    root_secret "$ETC/router.key" || need "the agent's own router key must be in $ETC/router.key (root, mode 600)"
  fi
}

preflight() {
  if [ "$APPLY" = 1 ] && [ "$(id -u)" != 0 ]; then refuse "run with sudo"; fi
  check_settings
  check_host
  local used; used=$(df --output=pcent /var/lib | tail -1 | tr -dc 0-9)
  [ "$used" -lt 87 ] || need "/ is ${used}% full"
  local f IFS=:
  for f in $HA_PAUSE_FLAGS ${HA_PAUSE_FLAGS_RELEASE:-}; do
    if [ -e "$f" ] && [ "$APPLY" = 1 ]; then refuse "an engine window or pause is open ($f)"; fi
  done
  unset IFS
  return 0
}

walls_nft() {
  local static_set= static_rule=
  if [ -n "$HA_DENY_EXTRA" ]; then
    static_set="  set home_static {
    type ipv4_addr
    flags interval
    elements = { $HA_DENY_EXTRA }
  }"
    static_rule='    meta skuid "ha-proxy" ip daddr @home_static counter reject'
  fi
cat <<NFT
# Walls for the home agent's three host processes. Separate table; touches no other rule.
table inet home_agent
delete table inet home_agent
table inet home_agent {
  set special4 {
    type ipv4_addr
    flags interval
    elements = { $SPECIAL4 }
  }
  # The home's current public address, and permission to use the web ports at all. Both are filled by
  # home-agent-wan; the permission expires, so no fresh WAN address means no way out.
  set home_wan {
    type ipv4_addr
  }
  set web_open {
    type inet_service
    flags timeout
  }
$static_set
  chain output {
    # Before docker's address rewriting (-100), so the router is matched by the address it was dialled on.
    type filter hook output priority -150; policy accept;
    # The VM process may answer the owner's connections and open none of its own.
    meta skuid "ha-vm" ct state established ct direction reply accept
    meta skuid "ha-vm" counter reject
    # The model gate reaches the model router only.
    meta skuid "ha-gate" ct state established,related accept
    meta skuid "ha-gate" ip daddr $HA_ROUTER_IP tcp dport $HA_ROUTER_PORT accept
    meta skuid "ha-gate" counter reject
    # The internet proxy reaches public IPv4 web ports only (second lock behind its own address check).
    meta skuid "ha-proxy" ct state established,related accept
    meta skuid "ha-proxy" ip daddr 127.0.0.53 udp dport 53 accept
    meta skuid "ha-proxy" ip daddr 127.0.0.53 tcp dport 53 accept
    meta skuid "ha-proxy" meta nfproto ipv6 counter reject
    meta skuid "ha-proxy" ip daddr @special4 counter reject
    meta skuid "ha-proxy" ip daddr @home_wan counter reject
$static_rule
    meta skuid "ha-proxy" fib daddr type local counter reject
    meta skuid "ha-proxy" tcp dport @web_open accept
    meta skuid "ha-proxy" counter reject
  }
}
NFT
}

# The router key reaches the gate as a systemd credential: never in the VM, the env file or the owner's home.
gate_secrets() {
  if [ -e "$ETC/router.key" ] || [ "$HA_ROUTER_KEY" = required ]; then
    echo "LoadCredential=router.key:$ETC/router.key"
    echo "Environment=GATE_UPSTREAM_KEY_FILE=%d/router.key"
  fi
}

deny_hosts() { echo "$HA_DENY_HOSTS${HA_DENY_BACKGROUND:+,$HA_DENY_BACKGROUND}"; }

write_units() {
  write_wan_units "$LIB" "$ETC" "$VAR"
  put /etc/systemd/system/home-agent-gate.service 644 <<U
[Unit]
Description=Home agent model gate
Requires=home-agent-walls.service
After=home-agent-walls.service
[Service]
User=ha-gate
Group=ha-door
RuntimeDirectory=home-agent-gate
RuntimeDirectoryMode=0750
Environment=GATE_SOCKET=/run/home-agent-gate/gate.sock
Environment=GATE_UPSTREAM=http://$HA_ROUTER_IP:$HA_ROUTER_PORT
Environment=GATE_PAUSE_FILES=$VAR/control/PAUSED:$VAR/control/PAUSED-window
Environment=GATE_HEARTBEAT_FILE=$VAR/control/watch-alive
$(gate_secrets)
ExecStart=/usr/bin/python3 -I $LIB/walls/model-gate.py
Restart=always
PrivateDevices=yes
RestrictAddressFamilies=AF_UNIX AF_INET
MemoryMax=256M
TasksMax=64
$(hardening)
[Install]
WantedBy=multi-user.target
U
  put /etc/systemd/system/home-agent-proxy.service 644 <<U
[Unit]
Description=Home agent internet proxy (public addresses only)
Requires=home-agent-walls.service
After=home-agent-walls.service
[Service]
User=ha-proxy
Group=ha-door
RuntimeDirectory=home-agent-proxy
RuntimeDirectoryMode=0750
Environment=PROXY_SOCKET=/run/home-agent-proxy/proxy.sock
Environment="PROXY_DENY_HOSTS=$(deny_hosts)"
Environment="PROXY_DENY_EXTRA=$HA_DENY_EXTRA"
Environment=PROXY_WAN_FILE=$VAR/control/wan-deny
ExecStart=/usr/bin/python3 -I $LIB/walls/egress-proxy.py
Restart=always
PrivateDevices=yes
RestrictAddressFamilies=AF_UNIX AF_INET
IPAddressDeny=10.0.0.0/8 172.16.0.0/12 192.168.0.0/16 100.64.0.0/10 169.254.0.0/16 127.0.0.0/8 224.0.0.0/4 ::/0
IPAddressAllow=127.0.0.53/32
MemoryMax=256M
TasksMax=64
$(hardening)
[Install]
WantedBy=multi-user.target
U
  put /etc/systemd/system/home-agent-vm.service 644 <<U
[Unit]
Description=Home agent virtual machine
Requires=home-agent-walls.service home-agent-gate.service home-agent-proxy.service
After=home-agent-walls.service home-agent-gate.service home-agent-proxy.service
RequiresMountsFor=$VAR/vm
[Service]
User=ha-vm
Group=ha-vm
SupplementaryGroups=kvm ha-door
Environment=HA_STATE=$VAR/vm HA_RUN=$VAR/vm/run HA_CONTROL=$VAR/control
Environment=HA_QEMU=$HA_QEMU HA_ACCEL=$HA_ACCEL HA_CPUS=$HA_CPUS HA_MEM=$HA_MEM
Environment=HA_GATE_SOCKET=/run/home-agent-gate/gate.sock HA_PROXY_SOCKET=/run/home-agent-proxy/proxy.sock
# Refuse to boot if the walls are not loaded.
ExecStartPre=+/usr/sbin/nft list table inet home_agent
ExecStartPre=+/bin/sh -c '! [ -e $VAR/control/PAUSED-window ]'
ExecStart=$LIB/host/vm.sh run
ExecStop=$LIB/host/vm.sh stop
TimeoutStopSec=150
Restart=on-failure
RestartSec=30
# Yields to production: its own cores, low weight, hard memory and CPU caps.
AllowedCPUs=$HA_ALLOWED_CPUS
CPUQuota=$HA_CPU_QUOTA
CPUWeight=20
IOWeight=20
Nice=10
MemoryMax=$HA_MEM_MAX
TasksMax=256
OOMScoreAdjust=500
DevicePolicy=closed
DeviceAllow=/dev/kvm rw
ReadWritePaths=$VAR/vm
RestrictAddressFamilies=AF_UNIX AF_INET
IPAddressDeny=any
IPAddressAllow=127.0.0.1/32
$(hardening)
[Install]
WantedBy=multi-user.target
U
  put /etc/systemd/system/home-agent-yield.service 644 <<U
[Unit]
Description=Home agent yields to engine windows, release pauses and low memory
[Service]
EnvironmentFile=$ETC/home-agent.env
Environment=HA_WINDOW_ACTION=stop
Environment="HA_VM_ACTIVE=systemctl is-active -q home-agent-vm" "HA_VM_STOP=systemctl stop home-agent-vm" "HA_VM_START=systemctl start home-agent-vm"
ExecStart=$LIB/host/yield-watch.sh
Restart=always
[Install]
WantedBy=multi-user.target
U
  put /etc/systemd/system/home-agent-improve.service 644 <<U
[Unit]
Description=Home agent self-improvement cycle (only when switched on; test profile)
ConditionPathExists=$VAR/control/IMPROVE-ON
Requires=home-agent-vm.service
After=home-agent-vm.service
[Service]
Type=oneshot
EnvironmentFile=$ETC/home-agent.env
ExecStart=/usr/bin/python3 -I $LIB/loop/improve.py cycle
TimeoutStartSec=12h
Nice=10
# Root only to start and stop the VM; the disk is opened as ha-vm (CAP_SETUID/SETGID are for that step).
ReadWritePaths=$VAR
RestrictAddressFamilies=AF_UNIX AF_INET
$(hardening "CAP_SETUID CAP_SETGID")
U
  put /etc/systemd/system/home-agent-improve.timer 644 <<U
[Unit]
Description=Daily self-improvement cycle (installed disabled)
[Timer]
OnCalendar=*-*-* 10:30:00 UTC
Persistent=false
[Install]
WantedBy=timers.target
U
}

mount_unit() { systemd-escape -p --suffix=mount "$VAR/vm"; }

do_install() {
  preflight
  # A failed install must not leave anything that starts the VM later (the yield watcher restarts what it stopped).
  trap 'rc=$?; [ "$rc" = 0 ] || [ "$APPLY" = 0 ] || systemctl stop home-agent-yield home-agent-vm || true' EXIT
  say "packages"
  run apt-get install -y --no-install-recommends $HA_PACKAGES
  say "users (no login) and groups"
  getent group ha-door >/dev/null || run groupadd --system ha-door
  local u
  for u in ha-vm ha-gate ha-proxy; do
    id "$u" >/dev/null 2>&1 || run useradd --system --user-group --no-create-home --shell /usr/sbin/nologin "$u"
    run usermod -aG ha-door "$u"
  done
  run usermod -aG kvm ha-vm
  say "code (root-owned, so the agent and ordinary users cannot change the walls)"
  run install -d -m 755 "$LIB" "$ETC" "$VAR" "$VAR/control" "$VAR/receipts" "$VAR/vm"
  run install -d -m 700 "$VAR/keys"
  local d
  for d in walls host guest loop; do run cp -r "$SRC/$d" "$LIB/"; done
  run chown -R root:root "$LIB"
  run chmod -R go-w "$LIB"
  say "disk: its own 30 GB sparse filesystem, so disk plus snapshots can never take more than that from /"
  if [ ! -e "$VAR/vm.img" ]; then
    run truncate -s 30G "$VAR/vm.img"
    run mkfs.ext4 -q -F -m 0 "$VAR/vm.img"
  fi
  put "/etc/systemd/system/$(mount_unit)" 644 <<U
[Unit]
Description=Home agent VM disk
[Mount]
What=$VAR/vm.img
Where=$VAR/vm
Type=ext4
Options=loop,nodev,nosuid,noexec,discard
[Install]
WantedBy=multi-user.target
U
  run systemctl daemon-reload
  run systemctl enable --now "$(mount_unit)"
  say "settings (profile $PROFILE)"
  put "$ETC/home-agent.env" 644 <<ENV
$(grep -hv '^#' "$SRC/conf/$PROFILE.conf" $([ ! -f "$SITE" ] || echo "$SITE") | grep -v '^$')
HA_STATE=$VAR/vm
HA_RUN=$VAR/vm/run
HA_CONTROL=$VAR/control
HA_KEYS=$VAR/keys
HA_RECEIPTS=$VAR/receipts
HA_WAN_FILE=$VAR/control/wan-deny
HA_VM_USER=ha-vm
ENV
  put "$ETC/walls.nft" 644 <<NFT
$(walls_nft)
NFT
  [ -e "$VAR/control/vm.env" ] || put "$VAR/control/vm.env" 644 <<<'HA_INTERNET=off'
  say "VM disk and keys"
  if [ ! -e "$VAR/vm/disk.qcow2" ]; then
    if [ -n "$IMPORT" ]; then
      run cp --sparse=always "$IMPORT/disk.qcow2" "$VAR/vm/disk.qcow2"
      run cp -r "$IMPORT/seed" "$VAR/vm/seed"
      run install -m 600 "$IMPORT/keys/mgmt" "$IMPORT/keys/api.key" "$VAR/keys/"
      run install -m 644 "$IMPORT/keys/mgmt.pub" "$VAR/keys/"
    else
      run env HA_STATE="$VAR/vm" HA_IMAGE_URL="$HA_IMAGE_URL" "$LIB/host/mkvm.sh"
      run mv "$VAR/vm/keys/mgmt" "$VAR/vm/keys/mgmt.pub" "$VAR/vm/keys/api.key" "$VAR/keys/"
      run rm -rf "$VAR/vm/image" "$VAR/vm/keys"
    fi
  fi
  run install -d -m 750 -o ha-vm -g ha-vm "$VAR/vm/run"
  # A symlink planted by the VM process must not redirect the owner and mode changes below.
  [ ! -L "$VAR/vm/disk.qcow2" ] && [ ! -L "$VAR/vm/seed" ] && [ ! -L "$VAR/vm/run" ] || refuse "symlink in $VAR/vm"
  run chown -R -h ha-vm:ha-vm "$VAR/vm/disk.qcow2" "$VAR/vm/seed" "$VAR/vm/run"
  run chmod 600 "$VAR/vm/disk.qcow2"
  say "owner's copy of the API key"
  local home; home=$(getent passwd "$OWNER" | cut -d: -f6)
  run install -d -m 700 -o "$OWNER" -g "$OWNER" "$home/.config/home-agent"
  run install -m 600 -o "$OWNER" -g "$OWNER" "$VAR/keys/api.key" "$home/.config/home-agent/api.key"
  say "services"
  write_units
  run systemctl daemon-reload
  run systemctl start home-agent-walls
  run systemctl start home-agent-wan.service home-agent-wan.timer
  run systemctl start home-agent-gate home-agent-proxy home-agent-yield
  say "walls, tested from the host as each service user"
  run env HA_ENV="$ETC/home-agent.env" "$LIB/host/walls-host-test.sh"
  say "install inside the VM (closed door -> wall test -> proxy door -> wall test -> install)"
  run env HA_ENV="$ETC/home-agent.env" "$LIB/host/provision.sh"
  run systemctl stop home-agent-yield home-agent-vm
  say "done. The agent is installed and OFF. After the security review: sudo $0 --apply switch-on"
}

do_switch_on() {
  preflight
  local u="home-agent-walls home-agent-wan.timer home-agent-gate home-agent-proxy home-agent-yield home-agent-vm"
  run systemctl enable $u
  run systemctl start home-agent-walls
  run systemctl start home-agent-wan.service
  run systemctl start $u
  say "on. Self-improvement stays off (see README)"
}

do_switch_off() {
  run systemctl disable --now home-agent-improve.timer || true
  run rm -f "$VAR/control/IMPROVE-ON"
  local u
  for u in home-agent-yield home-agent-vm home-agent-proxy home-agent-gate home-agent-wan.timer home-agent-walls; do
    run systemctl disable --now "$u"
  done
}

do_rollback() {
  [ "$APPLY" = 0 ] || [ "$(id -u)" = 0 ] || refuse "run with sudo"
  do_switch_off || true
  local u
  for u in $UNITS home-agent-improve; do run rm -f "/etc/systemd/system/$u.service"; done
  run rm -f /etc/systemd/system/home-agent-improve.timer /etc/systemd/system/home-agent-wan.timer
  run systemctl disable --now "$(mount_unit)" || true
  run rm -f "/etc/systemd/system/$(mount_unit)"
  run systemctl daemon-reload
  run nft delete table inet home_agent || true
  for u in ha-vm ha-gate ha-proxy; do run userdel "$u" || true; done
  run groupdel ha-door || true
  run rm -rf "$LIB"
  if [ "$PURGE" = 1 ]; then
    run rm -rf "$VAR" "$ETC"
    local home; home=$(getent passwd "${HA_OWNER:-${SUDO_USER:-sebastian}}" | cut -d: -f6)
    run rm -f "$home/.config/home-agent/api.key"
  else say "kept $VAR (VM disk, keys, receipts) and $ETC (site settings, router key); --purge-disk removes them"; fi
  say "packages were left installed"
}

resolve_kind
case $CMD in
  install) load_profile; do_install ;;
  switch-on) load_profile; do_switch_on ;;
  switch-off) do_switch_off ;;
  rollback) do_rollback ;;
esac
[ "$APPLY" = 1 ] || say "DRY run: nothing was changed. Add --apply."
