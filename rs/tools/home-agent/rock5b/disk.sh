#!/usr/bin/env bash
# Put the system on its disk with Btrfs and a read-only golden snapshot. Run on the board, booted from microSD.
# DRY by default: prints what it would do and changes nothing. IT ERASES THE TARGET DISK.
#
#   sudo ./disk.sh --device /dev/mmcblk0                                  show the plan (eMMC module)
#   sudo ./disk.sh --apply --device /dev/mmcblk0 --erase /dev/mmcblk0     do it (--erase repeats the device)
#   sudo ./disk.sh --apply --seal                                         later: read-only snapshot of the set-up system
#
# Layout (GPT): 16 MiB kept for the bootloader; "ha-boot" ext4 1 GiB (the vendor U-Boot reads ext4, not Btrfs);
# "ha-root" Btrfs with @root, @home, @var-log, and @root-golden (read-only, taken before any service exists).
# For an NVMe target add --spi: the bootloader then goes to the board's SPI flash.
set -euo pipefail
SRC=$(cd "$(dirname "$0")/.." && pwd)
. "$SRC/root/common.sh"
. "$SRC/rock5b/pins.conf"
DEVICE= ERASE= SPI=0 BOOTLOADER=1 SEAL=0
SOURCE=${HA_DISK_SOURCE:-/}                       # what is copied: the running system
UBOOT=${HA_UBOOT_INSTALL:-/usr/lib/u-boot/platform_install.sh}
NEW=${HA_DISK_MNT:-/mnt/ha-new}
while [ $# -gt 0 ]; do
  case $1 in
    --apply) APPLY=1 ;;
    --dry-run) APPLY=0 ;;
    --device) DEVICE=${2:?}; shift ;;
    --erase) ERASE=${2:?}; shift ;;
    --spi) SPI=1 ;;
    --no-bootloader) BOOTLOADER=0 ;;
    --seal) SEAL=1 ;;
    *) sed -n '2,12p' "$0"; exit 2 ;;
  esac
  shift
done
[ "$APPLY" = 0 ] || [ "$(id -u)" = 0 ] || refuse "run with sudo"
part() { case $DEVICE in *[0-9]) echo "${DEVICE}p$1" ;; *) echo "$DEVICE$1" ;; esac; }

cleanup() {
  local m
  for m in "$NEW/sys/boot" "$NEW/sys/home" "$NEW/sys/var/log" "$NEW/sys" "$NEW/top"; do
    if mountpoint -q "$m" 2>/dev/null; then umount "$m" || true; fi
  done
}

seal() {
  say "read-only snapshot of the system as it is now"
  local root name
  root=$(findmnt -no SOURCE / 2>/dev/null | sed 's/\[.*//') || root=
  [ "$(findmnt -no FSTYPE / 2>/dev/null)" = btrfs ] || need "/ is not Btrfs"
  name=@root-sealed-$(date -u +%Y%m%dT%H%M%SZ)
  trap cleanup EXIT
  run mkdir -p "$NEW/top"
  run mount -o subvolid=5 "$root" "$NEW/top"
  run btrfs subvolume snapshot -r "$NEW/top/@root" "$NEW/top/$name"
}

check_target() {
  [[ $DEVICE =~ ^/dev/(mmcblk[0-9]+|nvme[0-9]+n[0-9]+|sd[a-z]|vd[a-z])$ ]] ||
    refuse "--device must be a whole disk such as /dev/mmcblk0 or /dev/nvme0n1"
  [ -b "$DEVICE" ] || need "$DEVICE is not here"
  local running
  running=$(lsblk -no PKNAME "$(findmnt -no SOURCE / 2>/dev/null | sed 's/\[.*//')" 2>/dev/null | head -1) || running=
  [ "/dev/$running" != "$DEVICE" ] || refuse "$DEVICE holds the running system; boot from microSD first"
  if lsblk -nro MOUNTPOINTS "$DEVICE" 2>/dev/null | grep -q .; then refuse "$DEVICE has mounted partitions"; fi
  [ "$APPLY" = 0 ] || [ "$ERASE" = "$DEVICE" ] || refuse "to erase $DEVICE add: --erase $DEVICE"
  local tool
  for tool in parted mkfs.ext4 mkfs.btrfs btrfs rsync blkid; do
    command -v "$tool" >/dev/null 2>&1 || need "$tool is not installed (apt-get install parted e2fsprogs btrfs-progs rsync)"
  done
  case $DEVICE in /dev/nvme*) [ "$SPI" = 1 ] || [ "$BOOTLOADER" = 0 ] || refuse "an NVMe system needs --spi (the ROM cannot boot NVMe by itself)"
    say "note: the referee can restore the bootloader of an NVMe system, not the system (see HARDWARE-CHECKLIST.md)" ;;
  esac
}

# armbianEnv.txt of the new system: root is the Btrfs subvolume.
set_boot_env() { # set_boot_env FILE UUID
  local extra
  extra=$(sed -n 's/^extraargs=//p' "$1" | tail -1 | sed -E 's/ *rootflags=[^ ]*//g')
  sed -i -E '/^(rootdev|rootfstype|extraargs)=/d' "$1"
  printf 'rootdev=UUID=%s\nrootfstype=btrfs\nextraargs=%s\n' "$2" "${extra:+$extra }rootflags=subvol=@root" >> "$1"
}

write_fstab() { # write_fstab FILE BOOT-UUID ROOT-UUID
  cat > "$1" <<F
UUID=$3 /        btrfs subvol=@root,noatime,compress=zstd:1 0 0
UUID=$3 /home    btrfs subvol=@home,noatime,compress=zstd:1 0 0
UUID=$3 /var/log btrfs subvol=@var-log,noatime,compress=zstd:1 0 0
UUID=$2 /boot    ext4  defaults,noatime,errors=remount-ro 0 2
tmpfs /tmp tmpfs defaults,nosuid,nodev 0 0
F
}

keep_logs_on_disk() { [ ! -f "$1" ] || sed -i 's/^ENABLED=.*/ENABLED=false/' "$1"; }

add_btrfs_to_initramfs() { grep -qx btrfs /etc/initramfs-tools/modules || echo btrfs >> /etc/initramfs-tools/modules; update-initramfs -u; }

bootloader() {
  [ "$BOOTLOADER" = 1 ] || { say "bootloader not written (--no-bootloader)"; return 0; }
  [ -f "$UBOOT" ] || { need "no $UBOOT: this is not the board's image"; return 0; }
  # shellcheck disable=SC1090
  . "$UBOOT"
  if [ "$SPI" = 1 ]; then
    say "SPI flash: the bootloader from the pinned image"
    [ "$(sha256sum "$SPI_IMAGE" 2>/dev/null | awk '{print $1}')" = "$SPI_SHA256" ] || need "$SPI_IMAGE is not the pinned bootloader"
    run dd if="$SPI_IMAGE" of=/dev/mtdblock0 bs=64k conv=fsync
  else
    run write_uboot_platform "$DIR" "$DEVICE"
  fi
}

make_disk() {
  check_target
  trap cleanup EXIT
  say "initramfs must be able to mount Btrfs"
  if command -v update-initramfs >/dev/null 2>&1; then run add_btrfs_to_initramfs
  else need "update-initramfs is not here"; fi
  say "partitions on $DEVICE (everything on it is erased)"
  run parted -s "$DEVICE" mklabel gpt mkpart ha-boot ext4 32768s 1074MiB mkpart ha-root btrfs 1074MiB 100% set 1 legacy_boot on
  run partprobe "$DEVICE"
  run udevadm settle
  run mkfs.ext4 -F -q -L ha-boot "$(part 1)"
  run mkfs.btrfs -f -q -L ha-root "$(part 2)"
  say "subvolumes"
  run mkdir -p "$NEW/top" "$NEW/sys"
  run mount "$(part 2)" "$NEW/top"
  local v
  for v in @root @home @var-log; do run btrfs subvolume create "$NEW/top/$v"; done
  run mount -o subvol=@root,compress=zstd:1 "$(part 2)" "$NEW/sys"
  run mkdir -p "$NEW/sys/home" "$NEW/sys/var/log" "$NEW/sys/boot"
  run mount -o subvol=@home "$(part 2)" "$NEW/sys/home"
  run mount -o subvol=@var-log "$(part 2)" "$NEW/sys/var/log"
  run mount "$(part 1)" "$NEW/sys/boot"
  say "copy of the running system"
  # -x stays on one filesystem, so /proc, /sys, /dev, /run and other disks are left out; their folders are made.
  run rsync -aHAXx --numeric-ids --exclude=/mnt/* --exclude=/media/* --exclude=/tmp/* "$SOURCE/" "$NEW/sys/"
  # Armbian keeps /var/log in RAM, a filesystem of its own that -x would leave behind.
  run rsync -aHAXx --numeric-ids "$SOURCE/var/log/" "$NEW/sys/var/log/"
  run mkdir -p "$NEW/sys/proc" "$NEW/sys/sys" "$NEW/sys/dev" "$NEW/sys/run" "$NEW/sys/tmp" "$NEW/sys/mnt"
  run chmod 1777 "$NEW/sys/tmp"
  say "boot settings and fstab"
  local boot_uuid root_uuid
  boot_uuid=BOOT-UUID root_uuid=ROOT-UUID
  [ "$APPLY" = 0 ] || { boot_uuid=$(blkid -s UUID -o value "$(part 1)"); root_uuid=$(blkid -s UUID -o value "$(part 2)"); }
  run write_fstab "$NEW/sys/etc/fstab" "$boot_uuid" "$root_uuid"
  if [ "$APPLY" = 1 ] && [ ! -f "$NEW/sys/boot/armbianEnv.txt" ]; then refuse "no armbianEnv.txt in the copy: not the board's image"; fi
  run set_boot_env "$NEW/sys/boot/armbianEnv.txt" "$root_uuid"
  say "logs stay in their own subvolume instead of Armbian's RAM log"
  run keep_logs_on_disk "$NEW/sys/etc/default/armbian-ramlog"
  bootloader
  say "golden snapshot, read-only, before any service is installed"
  run sync
  run btrfs subvolume snapshot -r "$NEW/top/@root" "$NEW/top/@root-golden"
  say "done: power off, take the microSD card out, and start from $DEVICE"
}

if [ "$SEAL" = 1 ]; then seal; else make_disk; fi
[ "$APPLY" = 1 ] || say "DRY run: nothing was changed. Add --apply."
