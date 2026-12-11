#!/usr/bin/env bash
# Start/stop the agent's VM. The network walls are part of this command line, which lives outside the VM:
#   restrict=on  -> the guest can reach NOTHING on its own: no host, no LAN, no internet, no DNS
#   guestfwd     -> exactly two doors, both unix sockets on this side: the model gate (10.0.2.100:8000)
#                   and, only with HA_INTERNET=on, the public-internet proxy (10.0.2.100:3128)
#   hostfwd      -> the agent API and management SSH, on this host's 127.0.0.1 only
# vm.sh run (foreground) | start (daemon) | stop | status | cmdline
set -euo pipefail
: "${HA_STATE:?set HA_STATE to the VM state directory}"
HA_RUN=${HA_RUN:-$HA_STATE/run}
HA_GATE_SOCKET=${HA_GATE_SOCKET:-$HA_RUN/gate.sock}
HA_PROXY_SOCKET=${HA_PROXY_SOCKET:-$HA_RUN/proxy.sock}
HA_QEMU=${HA_QEMU:-qemu-system-x86_64}
HA_CPUS=${HA_CPUS:-4}
HA_MEM=${HA_MEM:-6G}
HA_ACCEL=${HA_ACCEL:-auto}
HA_SSH_PORT=${HA_SSH_PORT:-18722}
HA_API_PORT=${HA_API_PORT:-18742}
# Internet stays off until the walls test passes; the choice is kept outside the VM, in $HA_CONTROL/vm.env.
if [ -z "${HA_INTERNET:-}" ] && [ -f "${HA_CONTROL:-$HA_RUN}/vm.env" ]; then
  HA_INTERNET=$(sed -n 's/^HA_INTERNET=//p' "${HA_CONTROL:-$HA_RUN}/vm.env")
fi
HA_INTERNET=${HA_INTERNET:-off}
HERE=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)

for v in "$HA_STATE" "$HA_GATE_SOCKET" "$HA_PROXY_SOCKET"; do
  case $v in *[,\ ]*) echo "refused: no spaces or commas in $v" >&2; exit 1 ;; esac
done
for v in "$HA_SSH_PORT" "$HA_API_PORT" "$HA_CPUS"; do
  [[ $v =~ ^[0-9]+$ ]] || { echo "refused: not a number: $v" >&2; exit 1; }
done

accel() {
  case $HA_ACCEL in
    auto) if [ -r /dev/kvm ] && [ -w /dev/kvm ]; then echo kvm; else echo tcg; fi ;;
    kvm|tcg) echo "$HA_ACCEL" ;;
    *) echo "refused: HA_ACCEL must be auto, kvm or tcg" >&2; exit 1 ;;
  esac
}

build_cmd() {
  local net="user,id=n0,restrict=on,ipv6=off,net=10.0.2.0/24"
  net+=",guestfwd=tcp:10.0.2.100:8000-cmd:/usr/bin/nc -U $HA_GATE_SOCKET"
  case $HA_INTERNET in
    on) net+=",guestfwd=tcp:10.0.2.100:3128-cmd:/usr/bin/nc -U $HA_PROXY_SOCKET" ;;
    off) ;;
    *) echo "refused: HA_INTERNET must be on or off" >&2; exit 1 ;;
  esac
  net+=",hostfwd=tcp:127.0.0.1:$HA_SSH_PORT-:22,hostfwd=tcp:127.0.0.1:$HA_API_PORT-:8642"
  local a machine=q35 cpu; a=$(accel)
  if [ "$a" = kvm ]; then cpu=host; machine+=",accel=kvm"
  else cpu=max; machine+=",smm=off"; fi
  CMD=("$HA_QEMU" -name home-agent -no-user-config -nodefaults
    -machine "$machine" -cpu "$cpu" -smp "$HA_CPUS" -m "$HA_MEM"
    -drive "file=$HA_STATE/disk.qcow2,if=none,id=root,format=qcow2,discard=unmap"
    -device virtio-blk-pci,drive=root,bootindex=0
    -blockdev "driver=vvfat,node-name=seed,dir=$HA_STATE/seed,label=CIDATA,read-only=on"
    -device virtio-blk-pci,drive=seed
    # romfile= : no network-boot ROM (the guest never netboots).
    -netdev "$net" -device "virtio-net-pci,netdev=n0,romfile="
    -device virtio-rng-pci
    # No elevateprivileges filter ("deny" and "children" alike kill the setsid() of the relay that serves each
    # door connection); the service unit sets NoNewPrivileges instead.
    -sandbox on,obsolete=deny,resourcecontrol=deny
    -display none -monitor none -serial "file:$HA_RUN/console.log"
    -qmp "unix:$HA_RUN/qmp.sock,server=on,wait=off" -pidfile "$HA_RUN/qemu.pid")
  [ "$a" = tcg ] && CMD+=(-accel "tcg,thread=multi,tb-size=512")
  [ -n "${HA_QEMU_DATA:-}" ] && for d in $HA_QEMU_DATA; do CMD+=(-L "$d"); done
  return 0
}

pid() { [ -f "$HA_RUN/qemu.pid" ] && p=$(cat "$HA_RUN/qemu.pid") && kill -0 "$p" 2>/dev/null && echo "$p"; }

case ${1:-} in
  run) mkdir -p "$HA_RUN"; build_cmd; exec "${CMD[@]}" ;;
  start) mkdir -p "$HA_RUN"; pid >/dev/null && { echo "already running"; exit 0; }
    build_cmd; rm -f "$HA_RUN/qemu.pid"
    # Detached with setsid instead of -daemonize, so the pidfile and errors stay in $HA_RUN.
    setsid nohup "${CMD[@]}" >"$HA_RUN/qemu.log" 2>&1 </dev/null &
    for _ in $(seq 1 20); do pid >/dev/null && break; sleep 0.5; done
    pid >/dev/null || { echo "failed to start:" >&2; cat "$HA_RUN/qemu.log" >&2; exit 1; }
    echo "started pid $(pid) accel $(accel) internet $HA_INTERNET" ;;
  stop)
    p=$(pid) || { echo "not running"; exit 0; }
    kill -CONT "$p" 2>/dev/null || true
    python3 "$HERE/qmp.py" "$HA_RUN/qmp.sock" system_powerdown || true
    for _ in $(seq 1 "${HA_STOP_WAIT:-90}"); do pid >/dev/null || { echo stopped; exit 0; }; sleep 1; done
    kill "$p"; echo "powerdown timed out: killed" ;;
  status) if p=$(pid); then echo "running pid $p"; else echo "not running"; fi ;;
  cmdline) build_cmd; printf '%q ' "${CMD[@]}"; echo ;;
  *) echo "usage: vm.sh run|start|stop|status|cmdline" >&2; exit 2 ;;
esac
