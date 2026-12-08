#!/usr/bin/env bash
# Make the VM disk (30 GB thin, hard cap) and first-boot seed in $HA_STATE. No root needed.
# The base image is the official Debian 13 cloud image (HA_IMAGE_URL), checked against its published SHA-512.
set -euo pipefail
: "${HA_STATE:?}"
HA_QEMU_IMG=${HA_QEMU_IMG:-qemu-img}
HA_DISK_SIZE=${HA_DISK_SIZE:-30G}
URL=${HA_IMAGE_URL:-https://cloud.debian.org/images/cloud/trixie/latest/debian-13-genericcloud-amd64.qcow2}
NAME=${URL##*/}
[ -e "$HA_STATE/disk.qcow2" ] && { echo "refused: $HA_STATE/disk.qcow2 exists" >&2; exit 1; }
mkdir -p "$HA_STATE"
used=$(df --output=pcent "$HA_STATE" | tail -1 | tr -dc 0-9)
[ "$used" -lt 88 ] || { echo "refused: filesystem ${used}% full" >&2; exit 1; }

mkdir -p "$HA_STATE/image" "$HA_STATE/seed" "$HA_STATE/keys" "$HA_STATE/run"
chmod 700 "$HA_STATE/keys"
if [ ! -f "$HA_STATE/image/$NAME" ]; then
  curl -fsSL -o "$HA_STATE/image/$NAME.part" "$URL"
  curl -fsSL -o "$HA_STATE/image/SHA512SUMS" "${URL%/*}/SHA512SUMS"
  want=$(awk -v n="$NAME" '$2==n {print $1}' "$HA_STATE/image/SHA512SUMS")
  got=$(sha512sum "$HA_STATE/image/$NAME.part" | awk '{print $1}')
  [ -n "$want" ] && [ "$want" = "$got" ] || { echo "refused: image checksum mismatch" >&2; exit 1; }
  mv "$HA_STATE/image/$NAME.part" "$HA_STATE/image/$NAME"
fi
"$HA_QEMU_IMG" convert -f qcow2 -O qcow2 "$HA_STATE/image/$NAME" "$HA_STATE/disk.qcow2"
"$HA_QEMU_IMG" resize -f qcow2 "$HA_STATE/disk.qcow2" "$HA_DISK_SIZE"

[ -f "$HA_STATE/keys/mgmt" ] || ssh-keygen -q -t ed25519 -N '' -C home-agent-mgmt -f "$HA_STATE/keys/mgmt"
[ -f "$HA_STATE/keys/api.key" ] || (umask 077; openssl rand -hex 32 > "$HA_STATE/keys/api.key")
printf 'instance-id: home-agent-%s\nlocal-hostname: home-agent\n' "$(date -u +%Y%m%d%H%M%S)" > "$HA_STATE/seed/meta-data"
cat > "$HA_STATE/seed/user-data" <<SEED
#cloud-config
disable_root: false
ssh_pwauth: false
users:
  - name: root
    lock_passwd: true
    ssh_authorized_keys: ["$(cat "$HA_STATE/keys/mgmt.pub")"]
package_update: false
package_upgrade: false
SEED
echo "disk and seed ready in $HA_STATE"
