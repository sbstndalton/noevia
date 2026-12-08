#!/usr/bin/env bash
# Bare-metal install, for the rock5b profile. DRY by default: prints what it would do and changes nothing.
#
#   sudo ./install.sh [--apply] --profile rock5b install      users, walls, proxy, sudo log, Hermes; leave it OFF
#   sudo ./install.sh [--apply] --profile rock5b switch-on    start the agent now and at boot (after the review)
#   sudo ./install-bare.sh [--apply] switch-off               stop the agent and take its sudo rule; the walls stay
#   sudo ./install-bare.sh [--apply] rollback [--purge-disk]  remove the agent (--purge-disk: its home too); the
#                                                             walls stay
# switch-on refuses unless the board is on the Agent network and host/net-isolation-test.sh passed there lately.
#
# What this board's walls are worth: the agent is a user with sudo, so it CAN remove everything installed here.
# They stop mistakes and a tricked agent that does not think of sudo. The locks it cannot remove are the
# router's VLAN rules (router-vlan-rules.md), the model gate on the router host and the referee (pi5-referee/).
set -euo pipefail
SRC=$(cd "$(dirname "$0")/.." && pwd)
. "$SRC/root/common.sh"
LIB=/usr/local/lib/home-agent
ETC=/etc/home-agent
VAR=/var/lib/home-agent

CMD= PROFILE= SITE=$ETC/site.conf PURGE=0
while [ $# -gt 0 ]; do
  case $1 in
    --apply) APPLY=1 ;;
    --profile) PROFILE=${2:?}; shift ;;
    --site) SITE=${2:?}; shift ;;
    --purge-disk) PURGE=1 ;;
    --import) refuse "--import is for the VM install" ;;
    install|switch-on|switch-off|rollback) CMD=$1 ;;
    *) echo "unknown argument $1" >&2; exit 2 ;;
  esac
  shift
done
[ -n "$CMD" ] || { sed -n '2,15p' "$0"; exit 2; }

load_profile() {
  if [ -z "$PROFILE" ] && [ -f "$ETC/home-agent.env" ]; then
    PROFILE=$(sed -n 's/^HA_PROFILE=//p' "$ETC/home-agent.env" | tail -1)
  fi
  PROFILE=${PROFILE:-rock5b}
  [[ $PROFILE =~ ^[a-z0-9]+$ ]] && [ -f "$SRC/conf/$PROFILE.conf" ] || refuse "no profile $PROFILE"
  . "$SRC/conf/$PROFILE.conf"
  [ "${HA_KIND:-vm}" = bare ] || refuse "profile $PROFILE is not a bare-metal profile"
  if [ -f "$SITE" ]; then . "$SITE"; fi
  AGENT=$HA_AGENT_USER
  HA_EMBED_PORT=${HA_EMBED_PORT:-18082}
  PROXY=http://127.0.0.1:$HA_PROXY_PORT
  GATE=http://$HA_GATE_IP:$HA_GATE_PORT
  WG_IP=${HA_WG_ENDPOINT%:*} WG_PORT=${HA_WG_ENDPOINT##*:}
}

# Settings that make no sense are refused even in a dry run.
check_settings() {
  [[ $AGENT =~ ^[a-z][a-z0-9_-]{0,30}$ ]] && [ "$AGENT" != root ] || refuse "HA_AGENT_USER must be an ordinary user"
  is_ipv4 "$HA_GATE_IP" && is_port "$HA_GATE_PORT" || refuse "HA_GATE_IP and HA_GATE_PORT are not set (put them in $SITE)"
  [ -n "$HA_WG_INTERFACE" ] && [[ $HA_WG_INTERFACE =~ ^[A-Za-z0-9_-]{1,15}$ ]] || refuse "HA_WG_INTERFACE is not set"
  is_ipv4 "$WG_IP" && is_port "$WG_PORT" || refuse "HA_WG_ENDPOINT must be ADDRESS:PORT (put it in $SITE)"
  is_port "$HA_PROXY_PORT" && is_port "$HA_API_PORT" || refuse "HA_PROXY_PORT or HA_API_PORT is not a port"
  [[ $HA_SERIAL_LOG =~ ^/dev/[A-Za-z0-9]+$ ]] || refuse "HA_SERIAL_LOG must be a serial device"
  [[ $HA_RESOLVER =~ ^[0-9.]+#[A-Za-z0-9.-]+$ ]] || refuse "HA_RESOLVER must be ADDRESS#NAME"
  is_port "$HA_EMBED_PORT" || refuse "HA_EMBED_PORT is not a port"
  case $HA_SYSTEM_DISK in emmc|any) ;; *) refuse "HA_SYSTEM_DISK must be emmc (any is for the throwaway test VM)" ;; esac
}

check_host() {
  [ "$(uname -m)" = "$HA_ARCH" ] || need "this is $(uname -m), profile $PROFILE is for $HA_ARCH"
  local dev
  dev=$(ip route get "$HA_GATE_IP" 2>/dev/null | sed -n 's/.* dev \([^ ]*\).*/\1/p' | head -1) || dev=
  [ "$dev" = "$HA_WG_INTERFACE" ] && ip -d link show "$HA_WG_INTERFACE" 2>/dev/null | grep -q wireguard ||
    need "the route to the model gate is not the WireGuard interface $HA_WG_INTERFACE"
  [ -c "$HA_SERIAL_LOG" ] || need "$HA_SERIAL_LOG is not a serial device: sudo could not be logged to the referee"
  check_system_disk
  [ ! -e "$ETC/router.key" ] || refuse "the router's key must not be on this board: only the gate holds it"
  root_secret "$ETC/gate.key" || need "this board's key for the model gate must be in $ETC/gate.key (root, mode 600)"
}

# Every disk but the system disk (and the SPI flash): whatever is written there survives the referee's restore.
other_disks() { # other_disks SYSFS-BLOCK-DIR SYSTEM-DISK
  local d name
  for d in "$1"/*; do
    [ -e "$d" ] || continue
    name=${d##*/}
    case $name in "$2" | "$2"boot[01] | mtdblock* | loop* | ram* | zram* | dm-* | md*) ;; *) echo "$name" ;; esac
  done
}

# Rockchip's recovery mode writes eMMC, SD and SPI flash, never NVMe; the referee restores eMMC and SPI only.
check_system_disk() {
  [ "$HA_SYSTEM_DISK" != any ] || return 0
  local part disk extra
  part=$(findmnt -no SOURCE / 2>/dev/null | sed 's/\[.*//') || part=
  disk=$(lsblk -no PKNAME "$part" 2>/dev/null | head -1) || disk=
  [ "$(cat "/sys/block/$disk/device/type" 2>/dev/null)" = MMC ] ||
    need "the system is not on the eMMC module: the referee could not wipe and restore it"
  extra=$(other_disks /sys/block "$disk" | tr '\n' ' ')
  [ -z "$extra" ] || need "remove these disks (NVMe, USB drive, SD card): ${extra% }. A restore would leave them as the agent left them"
}

preflight() {
  if [ "$APPLY" = 1 ] && [ "$(id -u)" != 0 ]; then refuse "run with sudo"; fi
  check_settings
  [ ! -e "$SRC/loop" ] || need "the exam must not be on this board: copy the folder without loop/ and tests/"
  check_host
  local used; used=$(df --output=pcent /var/lib | tail -1 | tr -dc 0-9)
  [ "$used" -lt 87 ] || need "/ is ${used}% full"
}

walls_nft() {
  local agents="{ \"$AGENT\", \"browser\" }" gate="oifname \"$HA_WG_INTERFACE\" ip daddr $HA_GATE_IP tcp dport $HA_GATE_PORT"
  local static_set= static_proxy= static_all=
  if [ -n "$HA_DENY_EXTRA" ]; then
    static_set="  set home_static {
    type ipv4_addr
    flags interval
    elements = { $HA_DENY_EXTRA }
  }"
    static_proxy='    meta skuid "ha-proxy" ip daddr @home_static counter reject'
    static_all='    ip daddr @home_static counter reject'
  fi
cat <<NFT
# Walls on the agent's own board. The agent has sudo and can remove them; the router's rules are the lock.
table inet home_agent
delete table inet home_agent
table inet home_agent {
  set special4 {
    type ipv4_addr
    flags interval
    elements = { $SPECIAL4 }
  }
  set home_wan {
    type ipv4_addr
  }
  set web_open {
    type inet_service
    flags timeout
  }
$static_set
  chain output {
    type filter hook output priority -150; policy accept;
    # Answers to connections others opened.
    ct state established ct direction reply accept
    # The owner's ssh session that is open while this table is loaded for the first time: tracking starts in the
    # middle of it, so its answers do not look like answers, and the install would freeze half way. Only sshd
    # sends from port 22 (the agent cannot take that port without sudo).
    tcp sport 22 accept
    # WireGuard's outer packets keep the user id of whoever's packet is inside, so this comes before the user
    # rules. Without it the agent's own requests to the gate are dropped.
    ip daddr $WG_IP udp dport $WG_PORT accept
    # The agent and its browser: the loopback doors and, for the agent, the model gate. No name lookups:
    # the proxy does those.
    meta skuid $agents oifname "lo" meta l4proto { tcp, udp } th dport 53 counter reject
    meta skuid $agents oifname "lo" accept
    meta skuid "$AGENT" $gate accept
    meta skuid $agents counter reject
    # The Diary embedder opens nothing at all: it only answers (the reply rule above).
    meta skuid "ha-embed" counter reject
    # The internet proxy: public IPv4 web ports only.
    meta skuid "ha-proxy" ct state established,related accept
    meta skuid "ha-proxy" ip daddr 127.0.0.53 meta l4proto { tcp, udp } th dport 53 accept
    meta skuid "ha-proxy" meta nfproto ipv6 counter reject
    meta skuid "ha-proxy" ip daddr @special4 counter reject
    meta skuid "ha-proxy" ip daddr @home_wan counter reject
$static_proxy
    meta skuid "ha-proxy" fib daddr type local counter reject
    meta skuid "ha-proxy" tcp dport @web_open accept
    meta skuid "ha-proxy" counter reject
    # Everyone else, root included: no home addresses. The tunnel to the router host and the gate are let by.
    oifname "lo" accept
    meta nfproto ipv6 counter reject
    $gate accept
    udp sport 68 udp dport 67 accept
    ip daddr @special4 counter reject
    ip daddr @home_wan counter reject
$static_all
  }
  chain input {
    type filter hook input priority -150; policy accept;
    # The embedder answers the router host through the tunnel, and nothing else from outside.
    iifname "lo" accept
    iifname "$HA_WG_INTERFACE" ip saddr $HA_GATE_IP tcp dport $HA_EMBED_PORT accept
    tcp dport $HA_EMBED_PORT counter drop
  }
}
NFT
}

agent_sudoers() {
cat <<S
# The agent may use sudo (owner's decision). Each command, and each command a root shell then starts, is written
# to the serial line before it runs; if it cannot be written, it does not run.
Defaults:$AGENT logfile="$HA_SERIAL_LOG", !ignore_logfile_errors, loglinelen=0, log_subcmds, syslog=authpriv
$AGENT ALL=(ALL:ALL) NOPASSWD:NOSETENV: ALL
S
}

write_units() {
  write_wan_units "$LIB" "$ETC" "$VAR"
  put /etc/systemd/system/home-agent-proxy.service 644 <<U
[Unit]
Description=Home agent internet proxy (public addresses only)
Requires=home-agent-walls.service
After=home-agent-walls.service
[Service]
User=ha-proxy
Environment=PROXY_LISTEN=127.0.0.1:$HA_PROXY_PORT
Environment="PROXY_DENY_HOSTS=$HA_DENY_HOSTS${HA_DENY_BACKGROUND:+,$HA_DENY_BACKGROUND}"
Environment="PROXY_DENY_EXTRA=$HA_DENY_EXTRA"
Environment=PROXY_WAN_FILE=$VAR/control/wan-deny
ExecStart=/usr/bin/python3 -I $LIB/walls/egress-proxy.py
Restart=always
PrivateDevices=yes
RestrictAddressFamilies=AF_UNIX AF_INET
IPAddressDeny=10.0.0.0/8 172.16.0.0/12 192.168.0.0/16 100.64.0.0/10 169.254.0.0/16 127.0.0.0/8 224.0.0.0/4 ::/0
IPAddressAllow=127.0.0.1/32 127.0.0.53/32
MemoryMax=256M
TasksMax=64
$(hardening)
[Install]
WantedBy=multi-user.target
U
}

write_sudoers() {
  say "sudo for the agent, logged to the serial line"
  put /etc/sudoers.d/home-agent-agent 440 <<S
$(agent_sudoers)
S
  run visudo -cf /etc/sudoers.d/home-agent-agent
}

# The agent's user, for the commands that do not load a profile. Never root, whatever the settings say.
agent_name() {
  local name
  name=$(sed -n 's/^HA_AGENT_USER=//p' "$ETC/home-agent.env" 2>/dev/null | tail -1) || name=
  [[ $name =~ ^[a-z][a-z0-9_-]{0,30}$ ]] && [ "$name" != root ] || name=hermes
  echo "$name"
}

# The router is the lock a sudo agent cannot remove: no proof of it, no agent.
router_lock() {
  local why
  why=$(HA_ENV=/dev/null; . "$SRC/host/lib.sh"; on_agent_vlan) || need "not confirmed on the Agent network: $why"
  why=$(HA_ENV=/dev/null; . "$SRC/host/lib.sh"
        router_pass_problem "$VAR/control/router-pass" 0 "${HA_ROUTER_PASS_MAX_AGE:-86400}") || need "$why"
}

# The referee's key may run host/referee-door.sh and nothing else.
referee_door() {
  say "referee door"
  if [ ! -f "$HA_REFEREE_PUBKEY" ]; then
    say "no referee key at $HA_REFEREE_PUBKEY: door not made; run install again when it is there"; return 0
  fi
  id ha-referee >/dev/null 2>&1 || run useradd --system --user-group --create-home --home-dir "$VAR/referee" --shell /bin/sh ha-referee
  run install -d -m 755 -o root -g root "$VAR/referee" "$VAR/referee/.ssh"
  put "$VAR/referee/.ssh/authorized_keys" 644 <<K
restrict,command="sudo -n $LIB/host/referee-door.sh \"\$SSH_ORIGINAL_COMMAND\"" $(head -n1 "$HA_REFEREE_PUBKEY")
K
  put /etc/sudoers.d/home-agent-referee 440 <<S
ha-referee ALL=(root) NOPASSWD: $LIB/host/referee-door.sh *
S
  run visudo -cf /etc/sudoers.d/home-agent-referee
}

make_api_key() { (umask 077; openssl rand -hex 32 > "$VAR/keys/api.key"); }

# Keys go in on stdin. The proxy is already up, so everything fetched here passes the same checks.
provision() {
  printf '%s\n' "$(cat "$VAR/keys/api.key")" "$(cat "$ETC/gate.key")" |
    env HA_AGENT_USER="$AGENT" HA_PROXY_URL="$PROXY" HA_GATE_URL="$GATE" HA_API_BIND=127.0.0.1 \
      HA_API_PORT="$HA_API_PORT" HA_AGENT_MEM_MAX="$HA_AGENT_MEM_MAX" HA_BROWSER_MEM_MAX="$HA_BROWSER_MEM_MAX" \
      bash "$LIB/guest/provision.sh"
}

do_install() {
  preflight
  trap 'rc=$?; [ "$rc" = 0 ] || [ "$APPLY" = 0 ] || do_switch_off >/dev/null 2>&1 || true' EXIT
  say "packages"
  run apt-get install -y --no-install-recommends $HA_PACKAGES
  say "users: the agent (ordinary, password locked), its browser, the proxy, the embedder"
  id "$AGENT" >/dev/null 2>&1 || run useradd --create-home --user-group --shell /bin/bash "$AGENT"
  id browser >/dev/null 2>&1 || run useradd --system --user-group --create-home --shell /usr/sbin/nologin browser
  local u
  for u in ha-proxy ha-embed; do
    id "$u" >/dev/null 2>&1 || run useradd --system --user-group --no-create-home --shell /usr/sbin/nologin "$u"
  done
  say "code (root-owned; the exam is NOT copied: it stays on the referee)"
  run install -d -m 755 "$LIB" "$ETC" "$VAR" "$VAR/control"
  run install -d -m 700 "$VAR/keys"
  local d
  for d in walls host guest rock5b; do run cp -r "$SRC/$d" "$LIB/"; done
  run chown -R root:root "$LIB"
  run chmod -R go-w "$LIB"
  [ -e "$VAR/keys/api.key" ] || run make_api_key
  say "settings (profile $PROFILE)"
  put "$ETC/home-agent.env" 644 <<ENV
$(grep -hv '^#' "$SRC/conf/$PROFILE.conf" $([ ! -f "$SITE" ] || echo "$SITE") | grep -v '^$')
HA_CONTROL=$VAR/control
HA_KEYS=$VAR/keys
HA_WAN_FILE=$VAR/control/wan-deny
ENV
  put "$ETC/walls.nft" 644 <<NFT
$(walls_nft)
NFT
  say "no IPv6, and one resolver, over TLS"
  put /etc/sysctl.d/90-home-agent.conf 644 <<S
net.ipv6.conf.all.disable_ipv6 = 1
net.ipv6.conf.default.disable_ipv6 = 1
S
  run sysctl -q -p /etc/sysctl.d/90-home-agent.conf
  run install -d -m 755 /etc/systemd/resolved.conf.d
  put /etc/systemd/resolved.conf.d/home-agent.conf 644 <<R
[Resolve]
DNS=$HA_RESOLVER
FallbackDNS=
DNSOverTLS=yes
Domains=~.
LLMNR=no
MulticastDNS=no
R
  run systemctl enable --now systemd-resolved
  run systemctl restart systemd-resolved
  grep -q '^nameserver 127\.0\.0\.53' /etc/resolv.conf 2>/dev/null || need "/etc/resolv.conf does not point at systemd-resolved"
  run rm -f "$VAR/control/router-pass" # new code and settings: the router test is run again
  say "services"
  write_units
  referee_door
  run systemctl daemon-reload
  run systemctl enable home-agent-walls home-agent-wan.timer home-agent-proxy
  run systemctl start home-agent-walls
  run systemctl start home-agent-wan.service home-agent-wan.timer
  run systemctl start home-agent-proxy
  write_sudoers
  say "walls, tried as each user"
  run env HA_ENV="$ETC/home-agent.env" "$LIB/rock5b/walls-test.sh"
  # Provisioning starts Hermes, and the board may still be on the home network: without sudo until switch-on.
  run rm -f /etc/sudoers.d/home-agent-agent
  say "Hermes, as $AGENT"
  run provision
  do_switch_off
  say "done. The agent is installed and OFF. After the router rules pass host/net-isolation-test.sh and the review:"
  say "  sudo $SRC/root/install.sh --apply --profile $PROFILE switch-on"
}

do_switch_on() {
  [ "$APPLY" = 0 ] || [ "$(id -u)" = 0 ] || refuse "run with sudo"
  check_settings
  router_lock
  preflight
  trap 'rc=$?; [ "$rc" = 0 ] || [ "$APPLY" = 0 ] || do_switch_off >/dev/null 2>&1 || true' EXIT
  run systemctl enable --now home-agent-walls home-agent-wan.timer home-agent-proxy
  run systemctl start home-agent-wan.service
  write_sudoers
  run env HA_ENV="$ETC/home-agent.env" "$LIB/rock5b/walls-test.sh"
  run systemctl enable --now ha-browser ha-hermes
  say "on. Self-improvement is not available on bare metal (see README)"
}

do_switch_off() {
  [ "$APPLY" = 0 ] || [ "$(id -u)" = 0 ] || refuse "run with sudo"
  local name failed=0
  name=$(agent_name)
  # The sudo rule first: even if stopping fails, nothing the agent starts from now on is root's.
  run rm -f /etc/sudoers.d/home-agent-agent
  run systemctl disable --now ha-hermes ha-browser || failed=1
  # What it left running outside its service (cron, at, nohup).
  run pkill -KILL -u "$name" || true
  run pkill -KILL -u browser || true
  [ "$failed" = 0 ] || { echo "ha-hermes or ha-browser could not be stopped: see systemctl status" >&2; return 1; }
}

# The firewall stays, with the users its rules name: a board that ran a sudo agent is not let back onto the home
# network by taking the agent off it.
do_rollback() {
  [ "$APPLY" = 0 ] || [ "$(id -u)" = 0 ] || refuse "run with sudo"
  local u name home
  name=$(agent_name)
  do_switch_off || true
  run systemctl disable --now ha-embed 2>/dev/null || true
  run systemctl disable --now home-agent-proxy || true
  for u in home-agent-proxy.service ha-hermes.service ha-browser.service ha-embed.service; do
    run rm -f "/etc/systemd/system/$u"
  done
  run rm -rf /etc/systemd/system/ha-browser.service.d
  run rm -f /etc/sudoers.d/home-agent-referee /etc/apt/apt.conf.d/90home-agent-proxy
  # The proxy settings the provisioning step wrote would otherwise leave the board without package downloads.
  run sed -i -E '/^(HTTPS?_PROXY|https?_proxy|NO_PROXY|no_proxy)=/d' /etc/environment
  run systemctl daemon-reload
  run userdel ha-referee || true
  run rm -rf /usr/local/lib/home-agent-embed /var/lib/home-agent-embed
  if [ "$PURGE" = 1 ]; then
    run usermod --lock --shell /usr/sbin/nologin "$name" || true
    for u in "$name" browser; do
      home=$(getent passwd "$u" 2>/dev/null | cut -d: -f6) || home=
      home=${home:-/home/$u}
      case $home in /home/?*) run find "$home" -mindepth 1 -delete || true ;; esac
    done
    run rm -rf "$VAR/keys" "$VAR/referee" /opt/hermes /opt/python
    run rm -f "$ETC/gate.key" "$ETC/embed.key" "$ETC/referee.pub"
  else say "kept the agent's home, /opt/hermes, $VAR and $ETC (keys, site settings); --purge-disk removes them"; fi
  say "the board's firewall (home-agent-walls, its WAN timer, $LIB and the locked service users) stays."
  say "To remove it as well, only on a board that is wiped or never ran the agent:"
  say "  sudo systemctl disable --now home-agent-wan.timer home-agent-walls"
}

case $CMD in
  install) load_profile; do_install ;;
  switch-on) load_profile; do_switch_on ;;
  switch-off) do_switch_off ;;
  rollback) do_rollback ;;
esac
[ "$APPLY" = 1 ] || say "DRY run: nothing was changed. Add --apply."
