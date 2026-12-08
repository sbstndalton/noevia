#!/usr/bin/env bash
# INSIDE a throwaway arm64 machine, as root: rock5b/disk.sh for real on a spare disk, copying the root filesystem
# of the pinned Armbian image (attached read-only) and writing that image's own bootloader. ERASES THE SPARE DISK.
# It cannot show that the board boots: that needs the board.
#   tests/guest-disk.sh ARMBIAN-ROOT-DEVICE SPARE-DISK
set -uo pipefail
SRC=$(cd "$(dirname "$0")/.." && pwd)
IMG=${1:?device holding the Armbian root filesystem} DEV=${2:?spare disk, will be erased}
fails=0
check() { local what=$1; shift; if "$@" >/dev/null 2>&1; then echo "PASS  $what"; else echo "FAIL  $what"; fails=$((fails + 1)); fi; }
running=/dev/$(lsblk -no PKNAME "$(findmnt -no SOURCE /)" | head -1)
mkdir -p /mnt/armbian /mnt/look
mountpoint -q /mnt/armbian || mount -o ro,noload "$IMG" /mnt/armbian || exit 1
ln -sfn /mnt/armbian/usr/lib/linux-u-boot-vendor-rock-5b /usr/lib/linux-u-boot-vendor-rock-5b
export HA_DISK_SOURCE=/mnt/armbian HA_UBOOT_INSTALL=/mnt/armbian/usr/lib/u-boot/platform_install.sh
disk() { "$SRC/rock5b/disk.sh" "$@"; }

check "refuses the disk the system is running from" bash -c "! $SRC/rock5b/disk.sh --device $running"
check "refuses to erase without --erase" bash -c "! $SRC/rock5b/disk.sh --apply --device $DEV"
before=$(sha256sum <(head -c 64M "$DEV") | awk '{print $1}')
check "the dry run succeeds" disk --device "$DEV"
check "the dry run writes nothing" test "$before" = "$(sha256sum <(head -c 64M "$DEV") | awk '{print $1}')"
disk --apply --device "$DEV" --erase "$DEV" > /root/disk.log 2>&1
rc=$?
check "disk.sh --apply finished" test "$rc" = 0
[ "$rc" = 0 ] || { tail -20 /root/disk.log; echo "DISK RESULT FAIL"; exit 1; }
check "nothing is left mounted" bash -c "! grep -q /mnt/ha-new /proc/mounts"
p=$DEV; case $DEV in *[0-9]) p=${DEV}p ;; esac
check "the boot partition starts after the bootloader's room" test "$(cat "/sys/class/block/${p#/dev/}1/start")" = 32768
check "boot is ext4" test "$(blkid -s TYPE -o value "${p}1")" = ext4
check "root is Btrfs" test "$(blkid -s TYPE -o value "${p}2")" = btrfs
dir=/mnt/armbian/usr/lib/linux-u-boot-vendor-rock-5b
at() { cmp -s "$1" <(dd if="$DEV" bs=512 skip="$2" count=$(( ($(stat -c %s "$1") + 511) / 512 )) status=none | head -c "$(stat -c %s "$1")"); }
check "idbloader.img is at sector 64" at "$dir/idbloader.img" 64
check "u-boot.itb is at sector 16384" at "$dir/u-boot.itb" 16384

mount -o subvolid=5 "${p}2" /mnt/look
for v in @root @home @var-log @root-golden; do check "subvolume $v" btrfs subvolume show "/mnt/look/$v"; done
check "the golden snapshot is read-only" bash -c '[ "$(btrfs property get -ts /mnt/look/@root-golden ro)" = ro=true ]'
check "and cannot be written even by root" bash -c '! touch /mnt/look/@root-golden/etc/nope'
check "the golden snapshot is the image's system" cmp /mnt/look/@root-golden/etc/os-release /mnt/armbian/etc/os-release
check "no service of ours is in it" bash -c '! ls /mnt/look/@root-golden/etc/systemd/system | grep -q "^ha-\|home-agent"'
check "logs go to disk, not Armbian's RAM log" grep -qx ENABLED=false /mnt/look/@root/etc/default/armbian-ramlog
root_uuid=$(blkid -s UUID -o value "${p}2") boot_uuid=$(blkid -s UUID -o value "${p}1")
check "fstab: / is @root" grep -q "^UUID=$root_uuid / .*subvol=@root," /mnt/look/@root/etc/fstab
check "fstab: /boot is the ext4 partition" grep -q "^UUID=$boot_uuid /boot " /mnt/look/@root/etc/fstab
check "every fstab line is understood" findmnt --verify --tab-file /mnt/look/@root/etc/fstab
umount /mnt/look
mount -o ro "${p}1" /mnt/look
check "boot.scr is at the top of the boot partition" test -s /mnt/look/boot.scr
for f in Image uInitrd dtb/rockchip/rk3588-rock-5b.dtb armbianEnv.txt; do check "the boot script finds $f" test -s "/mnt/look/$f"; done
check "armbianEnv: root is the new filesystem" grep -qx "rootdev=UUID=$root_uuid" /mnt/look/armbianEnv.txt
check "armbianEnv: Btrfs, subvolume @root" bash -c 'grep -qx rootfstype=btrfs /mnt/look/armbianEnv.txt && grep -q "^extraargs=.*rootflags=subvol=@root" /mnt/look/armbianEnv.txt'
check "armbianEnv keeps the image's other settings" grep -q '^extraargs=cma=256M ' /mnt/look/armbianEnv.txt
umount /mnt/look
echo "DISK RESULT $([ "$fails" = 0 ] && echo PASS || echo "FAIL ($fails)")"
[ "$fails" = 0 ]
