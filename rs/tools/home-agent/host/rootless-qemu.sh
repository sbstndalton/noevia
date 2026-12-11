#!/usr/bin/env bash
# Unpack QEMU from the Ubuntu archive into a user directory (no root, nothing installed system-wide).
# For proving the VM and walls before the root install; without /dev/kvm access it runs in software
# emulation (slow).
# usage: rootless-qemu.sh DIR   then:  . DIR/env.sh
set -euo pipefail
DIR=${1:?directory}
want="qemu-system-x86 qemu-utils"
mkdir -p "$DIR/debs" "$DIR/root"
pkgs=$(apt-get -s install --no-install-recommends $want | awk '/^Inst/ {print $2}' | grep -v '^ubuntu-')
(cd "$DIR/debs" && apt-get download $pkgs)
for f in "$DIR"/debs/*.deb; do dpkg -x "$f" "$DIR/root"; done
P=$DIR/root/usr
HOSTLIB=$P/lib/x86_64-linux-gnu
cat > "$DIR/env.sh" <<ENV
export LD_LIBRARY_PATH=$HOSTLIB
export QEMU_MODULE_DIR=$HOSTLIB/qemu
export HA_QEMU=$P/bin/qemu-system-x86_64
export HA_QEMU_IMG=$P/bin/qemu-img
export HA_QEMU_DATA="$P/share/qemu $P/share/seabios $DIR/root/usr/lib/ipxe/qemu"
ENV
. "$DIR/env.sh"
"$HA_QEMU" --version | head -1
