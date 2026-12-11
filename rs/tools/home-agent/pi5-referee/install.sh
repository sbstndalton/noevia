#!/usr/bin/env bash
# Set up the Raspberry Pi 5 as the referee. DRY by default: prints what it would do and changes nothing.
#   sudo ./install.sh [--apply] [--conf FILE] install | rollback
#   sudo ./install.sh [--apply] --fingerprint SHA256:... enrol     record the board's ssh host key
# Edit /etc/ha-referee.env first (copied from pi5-referee.conf on the first run). Safe to run again.
# The fingerprint is read ON THE BOARD: ssh-keygen -lf /etc/ssh/ssh_host_ed25519_key.pub
set -euo pipefail
SRC=$(cd "$(dirname "$0")/.." && pwd)
. "$SRC/root/common.sh"
LIB=/usr/local/lib/ha-referee
ETC=/etc/ha-referee
VAR=/var/lib/ha-referee
CONF=/etc/ha-referee.env
FIRMWARE=${HA_FIRMWARE_DIR:-/boot/firmware}
APPLY=0 CMD= FINGERPRINT=
while [ $# -gt 0 ]; do
  case $1 in
    --apply) APPLY=1 ;;
    --dry-run) APPLY=0 ;;
    --conf) CONF=${2:?}; shift ;;
    --fingerprint) FINGERPRINT=${2:?}; shift ;;
    install|rollback|enrol) CMD=$1 ;;
    *) echo "unknown argument $1" >&2; exit 2 ;;
  esac
  shift
done
[ -n "$CMD" ] || { sed -n '2,6p' "$0"; exit 2; }
[ "$APPLY" = 0 ] || [ "$(id -u)" = 0 ] || refuse "run with sudo"
SERVICES="ha-referee-walls ha-referee-serial ha-referee-watchdog ha-referee-upload ha-referee-exam ha-referee-gadget"

value() { sed -n "s/^$1=//p" "$SETTINGS" | tail -1 | tr -d '"'; }

walls_nft() {
cat <<NFT
# The board gets answers from this Pi and nothing else: it can start no connection to it or through it.
table inet ha_referee
delete table inet ha_referee
table inet ha_referee {
  chain input {
    type filter hook input priority -10; policy accept;
    ct state established,related accept
    ip saddr $BOARD counter drop
  }
  chain forward {
    type filter hook forward priority -10; policy accept;
    ip saddr $BOARD counter drop
    ip daddr $BOARD counter drop
  }
}
NFT
}

unit() { # unit NAME DESCRIPTION  (the [Service] lines on stdin)
  put "/etc/systemd/system/$1.service" 644 <<U
[Unit]
Description=$2
After=network-online.target ha-referee-walls.service
Wants=network-online.target
[Service]
$(cat)
[Install]
WantedBy=multi-user.target
U
}

# Nothing the board shows on its USB cable is let in; reflash.py opens that one port while the board is in
# recovery mode. Everything else plugged into the Pi works as before.
usb_block() {
  local port; port=$(value HA_BOARD_USB_PORT)
  if ! [[ $port =~ ^[0-9]+-[0-9]+(\.[0-9]+)*$ ]]; then
    say "USB: HA_BOARD_USB_PORT is not set. DO NOT leave the board's USB cable plugged in until it is."
    return 0
  fi
  say "USB: block the board's port ($port)"
  put /etc/udev/rules.d/00-ha-referee-usb.rules 644 <<R
ACTION=="add", SUBSYSTEM=="usb", ENV{DEVTYPE}=="usb_device", KERNEL!="$port", KERNEL!="$port.*", ATTR{authorized}="1"
R
  [ -f "$FIRMWARE/cmdline.txt" ] || { need "no $FIRMWARE/cmdline.txt"; return 0; }
  grep -qw 'usbcore.authorized_default=0' "$FIRMWARE/cmdline.txt" ||
    run sed -i '1s/$/ usbcore.authorized_default=0/' "$FIRMWARE/cmdline.txt"
}

do_install() {
  grep -aq 'Raspberry Pi' /proc/device-tree/model 2>/dev/null || need "this is not a Raspberry Pi"
  SETTINGS=$CONF
  if [ ! -f "$CONF" ]; then
    run install -m 644 "$SRC/pi5-referee/pi5-referee.conf" "$CONF"
    SETTINGS=$SRC/pi5-referee/pi5-referee.conf
  fi
  BOARD=$(value HA_BOARD_IP)
  if ! is_ipv4 "$BOARD"; then
    [ "$APPLY" = 0 ] || refuse "HA_BOARD_IP is not set: edit $CONF, then run this again"
    say "!! HA_BOARD_IP is not set in $CONF; BOARD-ADDRESS stands in below"; BOARD=BOARD-ADDRESS
  fi
  local agent; agent=$(value HA_AGENT)
  [ -z "$agent" ] || [ "${agent##*@}" = "$BOARD" ] || need "HA_AGENT ($agent) is not the board at HA_BOARD_IP ($BOARD); leave it empty"
  say "packages"
  run apt-get install -y --no-install-recommends python3 openssh-client nftables curl rkdeveloptool raspi-utils
  if command -v rkdeveloptool >/dev/null 2>&1; then
    rkdeveloptool -h 2>&1 | grep -q 'cs \[storage' || need "this rkdeveloptool cannot choose the storage (cs)"
  fi
  say "user, folders, code (root-owned, with the exam)"
  id ha-referee >/dev/null 2>&1 || run useradd --system --user-group --create-home --home-dir "$VAR" --shell /usr/sbin/nologin ha-referee
  run usermod -aG dialout ha-referee
  run install -d -m 750 -o ha-referee -g ha-referee "$VAR" "$VAR/serial" "$VAR/receipts"
  run install -d -m 700 "$VAR/golden"
  run install -d -m 750 -o root -g ha-referee "$ETC"
  run install -d -m 755 "$LIB"
  run cp -r "$SRC/pi5-referee" "$SRC/loop" "$LIB/"
  run chown -R root:root "$LIB"
  run chmod -R go-w "$LIB"
  say "the key the board's door accepts (put the .pub on the board as /etc/home-agent/referee.pub)"
  [ -f "$VAR/id_ed25519" ] || run runuser -u ha-referee -- ssh-keygen -q -t ed25519 -N '' -C ha-referee -f "$VAR/id_ed25519"
  say "firewall: the board starts nothing here"
  put "$ETC/walls.nft" 644 <<NFT
$(walls_nft)
NFT
  usb_block
  say "no network card that appears on a USB port is ever configured"
  run install -d -m 755 /etc/NetworkManager/conf.d
  put /etc/NetworkManager/conf.d/ha-referee.conf 644 <<N
[keyfile]
unmanaged-devices=driver:cdc_ether;driver:rndis_host;driver:cdc_ncm;driver:cdc_eem
N
  say "USB-C as a keyboard only (detached until you attach it)"
  put /etc/modprobe.d/ha-referee.conf 644 <<M
install g_ether /bin/false
install g_serial /bin/false
install g_mass_storage /bin/false
install g_multi /bin/false
install g_cdc /bin/false
M
  if [ -f "$FIRMWARE/config.txt" ]; then
    grep -q '^dtoverlay=dwc2,dr_mode=peripheral' "$FIRMWARE/config.txt" ||
      run sed -i '$a\[all]\ndtoverlay=dwc2,dr_mode=peripheral' "$FIRMWARE/config.txt"
  else need "no $FIRMWARE/config.txt"; fi
  say "services"
  put /etc/systemd/system/ha-referee-walls.service 644 <<U
[Unit]
Description=Referee firewall (the board starts nothing here)
After=nftables.service
[Service]
Type=oneshot
RemainAfterExit=yes
ExecStart=/usr/sbin/nft -f $ETC/walls.nft
ExecStop=/usr/sbin/nft delete table inet ha_referee
[Install]
WantedBy=multi-user.target
U
  run install -m 644 "$SRC/pi5-referee/ha-referee-serial.service" /etc/systemd/system/
  local common="User=ha-referee
EnvironmentFile=$CONF
Restart=always
RestartSec=10
$(hardening)
ReadWritePaths=$VAR"
  unit ha-referee-watchdog "Referee: reset the board when it stops answering (at most 2 a day)" <<S
$common
RuntimeDirectory=ha-referee
RuntimeDirectoryPreserve=yes
ExecStart=/usr/bin/python3 -I $LIB/pi5-referee/watchdog.py
S
  unit ha-referee-upload "Referee: alarm when the board uploads a lot" <<S
$common
ExecStart=/usr/bin/python3 -I $LIB/pi5-referee/upload-alarm.py
S
  put /etc/systemd/system/ha-referee-exam.service 644 <<U
[Unit]
Description=Referee: sit the exam against the board
[Service]
Type=oneshot
User=ha-referee
ExecStart=$LIB/pi5-referee/exam.sh
U
  put /etc/systemd/system/ha-referee-gadget.service 644 <<U
[Unit]
Description=Referee: USB keyboard gadget (set up, not attached)
[Service]
Type=oneshot
RemainAfterExit=yes
ExecStart=$LIB/pi5-referee/hid-gadget.sh --apply setup
[Install]
WantedBy=multi-user.target
U
  run systemctl daemon-reload
  run systemctl enable --now ha-referee-walls ha-referee-serial
  say "once the board is on the Agent network, record its host key: install.sh --apply --fingerprint SHA256:... enrol"
  say "done. Reboot once (USB changes). OFF until you enable them: ha-referee-watchdog, ha-referee-upload,"
  say "ha-referee-gadget. The exam runs when you start ha-referee-exam."
}

# Without this the watchdog and the exam do not talk to the board at all.
do_enrol() {
  SETTINGS=$CONF
  [ -f "$SETTINGS" ] || refuse "no $CONF: run install first"
  BOARD=$(value HA_BOARD_IP)
  is_ipv4 "$BOARD" || refuse "HA_BOARD_IP is not set in $CONF"
  [[ $FINGERPRINT =~ ^SHA256:[A-Za-z0-9+/]{43}$ ]] ||
    refuse "--fingerprint SHA256:... is needed: on the board run ssh-keygen -lf /etc/ssh/ssh_host_ed25519_key.pub"
  local line seen known
  known=$(value HA_BOARD_KNOWN_HOSTS); known=${known:-$ETC/board.known_hosts}
  line=$(ssh-keyscan -T 20 -t ed25519 "$BOARD" 2>/dev/null | grep -v '^#') || line=
  [ -n "$line" ] && [ "$(wc -l <<<"$line")" = 1 ] || refuse "the board at $BOARD did not offer one ed25519 host key"
  seen=$(ssh-keygen -lf - <<<"$line" | awk '{print $2}') || seen=
  [ "$seen" = "$FINGERPRINT" ] ||
    refuse "the key offered at $BOARD is ${seen:-unreadable}, not the one you read on the board: nothing was recorded"
  say "the board's host key matches"
  put "$known" 640 <<K
$line
K
  run chgrp ha-referee "$known"
  run rm -f "$VAR/probe-ok" # the watchdog resets nothing until it has had an answer with this key
}

do_rollback() {
  local s
  for s in $SERVICES; do run systemctl disable --now "$s" 2>/dev/null || true; run rm -f "/etc/systemd/system/$s.service"; done
  run rm -f /etc/udev/rules.d/00-ha-referee-usb.rules /etc/modprobe.d/ha-referee.conf /etc/NetworkManager/conf.d/ha-referee.conf
  [ ! -f "$FIRMWARE/config.txt" ] || run sed -i '/^dtoverlay=dwc2,dr_mode=peripheral$/d' "$FIRMWARE/config.txt"
  say "unplug the board's USB cable before the reboot that finishes this: its port is no longer blocked"
  [ ! -f "$FIRMWARE/cmdline.txt" ] || run sed -i 's/ usbcore.authorized_default=0//' "$FIRMWARE/cmdline.txt"
  run nft delete table inet ha_referee || true
  run systemctl daemon-reload
  run rm -rf "$LIB"
  say "kept $VAR (records, golden image), $ETC (passwords) and $CONF"
}

case $CMD in
  install) do_install ;;
  rollback) do_rollback ;;
  enrol) do_enrol ;;
esac
[ "$APPLY" = 1 ] || say "DRY run: nothing was changed. Add --apply."
