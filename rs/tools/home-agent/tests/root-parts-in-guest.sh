#!/usr/bin/env bash
# What can be checked of the root install without root on the host: write the files install.sh would write (from
# its dry run) and try them as root inside the agent's own VM. Needs the VM running with the proxy door on (for
# the nftables and qemu-utils packages). It changes the VM: roll it back afterwards (host/ha rollback <name>).
#   HA_ENV=<env file> tests/root-parts-in-guest.sh
set -euo pipefail
SRC=$(cd "$(dirname "$0")/.." && pwd)
. "$SRC/host/lib.sh"
tmp=$(mktemp -d "$HA_STATE/parts.XXXXXX")
trap 'rm -rf -- "$tmp"' EXIT

# Fakes for the test: a WAN source on a fake public address, short expiry, no memory or night pauses, a router key.
cat > "$tmp/site.conf" <<'SITE'
HA_WAN_SOURCES=http://9.9.9.9/trace
HA_WAN_TTL=90
HA_MIN_AVAIL_GB=0
HA_BLACKOUT=
HA_ROUTER_KEY=required
SITE
generate() { # generate DIR PROFILE SITE
  mkdir -p "$1"
  HA_SHOW_FILES=1 SUDO_USER=${USER:-sebastian} "$SRC/root/install.sh" --profile "$2" --site "$3" install |
    awk -v d="$1" '/^\+ write /{n=split($3,a,"/"); out=d"/"a[n]; printf "" > out; next}
      /^    \| /{if (out) print substr($0,7) >> out; next} {out=""}'
}
generate "$tmp/units" ms02 "$tmp/site.conf"
cp -r "$SRC/walls" "$SRC/host" "$SRC/loop" "$SRC/tests/guest-root-parts.sh" "$tmp/"
tar -C "$tmp" -cf - . | gssh 'mkdir -p /root/rootparts && tar -C /root/rootparts -xf -'
gssh 'bash /root/rootparts/guest-root-parts.sh'
