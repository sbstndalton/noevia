#!/usr/bin/env bash
# The Pi's USB-C port as a keyboard for the agent board, and NOTHING else: no storage, network or serial device
# the board could use. Unplugged ("detached") unless you attach it. DRY by default.
#   sudo hid-gadget.sh [--apply] setup | attach | detach | status | remove
# Needs dtoverlay=dwc2,dr_mode=peripheral in /boot/firmware/config.txt (install.sh adds it).
set -euo pipefail
APPLY=0 CMD=
while [ $# -gt 0 ]; do
  case $1 in
    --apply) APPLY=1 ;;
    setup|attach|detach|status|remove) CMD=$1 ;;
    *) sed -n '2,5p' "$0"; exit 2 ;;
  esac
  shift
done
[ -n "$CMD" ] || { sed -n '2,5p' "$0"; exit 2; }
CONFIGFS=${HA_CONFIGFS:-/sys/kernel/config}
UDCS=${HA_UDC_DIR:-/sys/class/udc}
G=$CONFIGFS/usb_gadget/ha-keyboard
run() { echo "+ $*"; [ "$APPLY" = 0 ] || "$@"; }
write() { echo "+ $2 <- $1"; [ "$APPLY" = 0 ] || printf '%s' "$1" > "$2"; }
# Boot-protocol keyboard report descriptor (63 bytes).
report() {
  printf '\x05\x01\x09\x06\xa1\x01\x05\x07\x19\xe0\x29\xe7\x15\x00\x25\x01\x75\x01\x95\x08\x81\x02\x95\x01\x75\x08'
  printf '\x81\x03\x95\x05\x75\x01\x05\x08\x19\x01\x29\x05\x91\x02\x95\x01\x75\x03\x91\x03\x95\x06\x75\x08\x15\x00'
  printf '\x25\x65\x05\x07\x19\x00\x29\x65\x81\x00\xc0'
}
attached() { [ -f "$G/UDC" ] && [ -n "$(tr -d '[:space:]' < "$G/UDC")" ]; }

# Any other gadget, or any function but the keyboard, is a second thing the board could talk to.
only_keyboard() {
  local other
  for other in "$CONFIGFS"/usb_gadget/*; do
    [ ! -e "$other" ] || [ "$other" = "$G" ] || { echo "refused: another USB gadget exists: $other" >&2; return 1; }
  done
  for other in "$G"/functions/*; do
    [ ! -e "$other" ] || [ "${other##*/}" = hid.usb0 ] || { echo "refused: not a keyboard: $other" >&2; return 1; }
  done
}

case $CMD in
  setup)
    only_keyboard
    [ "$APPLY" = 0 ] || [ -d "$CONFIGFS/usb_gadget" ] || modprobe libcomposite
    run mkdir -p "$G/strings/0x409" "$G/configs/c.1/strings/0x409" "$G/functions/hid.usb0"
    write 0x1d6b "$G/idVendor"
    write 0x0104 "$G/idProduct"
    write referee "$G/strings/0x409/manufacturer"
    write keyboard "$G/strings/0x409/product"
    write keyboard "$G/configs/c.1/strings/0x409/configuration"
    write 1 "$G/functions/hid.usb0/protocol"
    write 1 "$G/functions/hid.usb0/subclass"
    write 8 "$G/functions/hid.usb0/report_length"
    echo "+ keyboard report descriptor -> $G/functions/hid.usb0/report_desc"
    [ "$APPLY" = 0 ] || report > "$G/functions/hid.usb0/report_desc"
    [ -e "$G/configs/c.1/hid.usb0" ] || run ln -s "$G/functions/hid.usb0" "$G/configs/c.1/hid.usb0"
    echo "set up, detached" ;;
  attach)
    only_keyboard
    [ -d "$G" ] || { echo "refused: run setup first" >&2; exit 1; }
    udc=$(ls "$UDCS" 2>/dev/null | head -1)
    [ -n "$udc" ] || { echo "refused: no USB device controller (dtoverlay=dwc2,dr_mode=peripheral, then reboot)" >&2; exit 1; }
    write "$udc" "$G/UDC" ;;
  detach)
    if attached; then write "" "$G/UDC"; [ "$APPLY" = 0 ] || echo "" > "$G/UDC"; else echo "already detached"; fi ;;
  status)
    if [ ! -d "$G" ]; then echo "not set up"; elif attached; then echo "ATTACHED"; else echo "detached"; fi ;;
  remove)
    if attached; then write "" "$G/UDC"; [ "$APPLY" = 0 ] || echo "" > "$G/UDC"; fi
    run rm -f "$G/configs/c.1/hid.usb0"
    run rmdir "$G/configs/c.1/strings/0x409" "$G/configs/c.1" "$G/functions/hid.usb0" "$G/strings/0x409" "$G" ;;
esac
[ "$APPLY" = 1 ] || [ "$CMD" = status ] || echo "DRY run: nothing was changed. Add --apply."
