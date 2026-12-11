#!/usr/bin/env bash
# The CLI runner's encrypted homes volume on the host (contract §13; plan §D "Encrypted at rest").
# Run as root on the host (the production host), never in a container.
#
#   cli-homes.sh create   once: key (if none), a LUKS2 image, ext4 in it, the marker; leaves it open
#   cli-homes.sh open     unlock and mount (idempotent): the release start, and the array-start hook
#   cli-homes.sh close    unmount and lock (idempotent): the release stop; refuses while cli-runner runs
#   cli-homes.sh status   one line: image, key, open, mounted, marker
#
# Paths (environment, defaults for the production host's appdata root):
#   CLI_HOMES_IMG    /mnt/docker/appdata/cowork/cli-homes.img   the LUKS2 image (the only thing backed up)
#   CLI_HOMES_MNT    /mnt/docker/appdata/cowork/cli-homes       its mount point = compose.cli-runner.yaml's bind
#   CLI_HOMES_KEY    /boot/config/noevia/cli-homes.key          the key: on the flash, outside the appdata share,
#                                                                never in an image, a compose file or the kit
#   CLI_HOMES_NAME   noevia-cli-homes                           the device-mapper name
#   CLI_HOMES_SIZE   4G                                         create only
#
# What it never does: delete, overwrite, re-format or chown an existing image, key or home. `create` refuses
# when the image or the key already exists. No other command writes to the image except by mounting it.
set -euo pipefail
IMG=${CLI_HOMES_IMG:-/mnt/docker/appdata/cowork/cli-homes.img}
MNT=${CLI_HOMES_MNT:-/mnt/docker/appdata/cowork/cli-homes}
KEY=${CLI_HOMES_KEY:-/boot/config/noevia/cli-homes.key}
NAME=${CLI_HOMES_NAME:-noevia-cli-homes}
SIZE=${CLI_HOMES_SIZE:-4G}
MARKER=.noevia-cli-homes
DEV=/dev/mapper/$NAME
# Test hooks only (deploy/release-kit/tests): replace the privileged tools.
CRYPTSETUP=${CLI_HOMES_CRYPTSETUP:-cryptsetup}
MOUNT=${CLI_HOMES_MOUNT:-mount}
UMOUNT=${CLI_HOMES_UMOUNT:-umount}
MKFS=${CLI_HOMES_MKFS:-mkfs.ext4}
MOUNTPOINT=${CLI_HOMES_MOUNTPOINT:-mountpoint}
DOCKER=${CLI_HOMES_DOCKER:-docker}

die() { echo "cli-homes: $*" >&2; exit 1; }
is_open() { [ -e "$DEV" ] || "$CRYPTSETUP" status "$NAME" >/dev/null 2>&1; }
is_mounted() { "$MOUNTPOINT" -q "$MNT"; }

case "${1:-}" in
  create)
    [ ! -e "$IMG" ] || die "refused: $IMG exists (create never re-formats; use open)"
    [ ! -e "$KEY" ] || die "refused: $KEY exists without an image (restore the image from its backup instead)"
    mkdir -p "$(dirname "$KEY")" "$MNT"
    ( umask 077; head -c 64 /dev/urandom > "$KEY" )
    chmod 0400 "$KEY"
    ( umask 077; truncate -s "$SIZE" "$IMG" )
    "$CRYPTSETUP" luksFormat --type luks2 --batch-mode --key-file "$KEY" "$IMG"
    "$CRYPTSETUP" open --type luks2 --key-file "$KEY" "$IMG" "$NAME"
    "$MKFS" -q -L noevia-cli-homes "$DEV"
    "$MOUNT" -o nodev,nosuid "$DEV" "$MNT"
    : > "$MNT/$MARKER"; chmod 0644 "$MNT/$MARKER"; chmod 0711 "$MNT"
    echo "cli-homes: created and open at $MNT"
    ;;
  open)
    [ -f "$IMG" ] || die "no image at $IMG (run create once)"
    [ -r "$KEY" ] || die "no key at $KEY: the homes stay locked (a person restores the key; see README)"
    is_open || "$CRYPTSETUP" open --type luks2 --key-file "$KEY" "$IMG" "$NAME"
    [ -d "$MNT" ] || die "no mount point $MNT (it is never made here: a missing one means the wrong path)"
    is_mounted || "$MOUNT" -o nodev,nosuid "$DEV" "$MNT"
    [ -f "$MNT/$MARKER" ] || die "mounted, but $MNT has no $MARKER: not the homes volume"
    echo "cli-homes: open at $MNT"
    ;;
  close)
    if "$DOCKER" ps --format '{{.Names}}' 2>/dev/null | grep -q 'cli-runner'; then
      die "refused: a cli-runner container is running (stop it first)"
    fi
    if is_mounted; then "$UMOUNT" "$MNT"; fi
    if is_open; then "$CRYPTSETUP" close "$NAME"; fi
    echo "cli-homes: closed"
    ;;
  status)
    printf 'cli-homes: image=%s key=%s open=%s mounted=%s marker=%s\n' \
      "$([ -f "$IMG" ] && echo yes || echo no)" "$([ -r "$KEY" ] && echo yes || echo no)" \
      "$(is_open && echo yes || echo no)" "$(is_mounted && echo yes || echo no)" \
      "$([ -f "$MNT/$MARKER" ] && echo yes || echo no)"
    ;;
  *) echo "usage: cli-homes.sh create|open|close|status" >&2; exit 2 ;;
esac
