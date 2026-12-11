# shellcheck shell=bash
# Settings shared by the host-side commands. Source it. Values come from $HA_ENV (the root install writes
# /etc/home-agent/home-agent.env from the chosen profile); defaults suit that install.
HA_ENV=${HA_ENV:-/etc/home-agent/home-agent.env}
if [ -f "$HA_ENV" ]; then set -a; . "$HA_ENV"; set +a; fi
HA_HOST_DIR=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
export HA_STATE=${HA_STATE:-/var/lib/home-agent/vm}
export HA_CONTROL=${HA_CONTROL:-/var/lib/home-agent/control}
export HA_KEYS=${HA_KEYS:-/var/lib/home-agent/keys}
export HA_RECEIPTS=${HA_RECEIPTS:-/var/lib/home-agent/receipts}
export HA_SSH_PORT=${HA_SSH_PORT:-18722}
export HA_API_PORT=${HA_API_PORT:-18742}
export HA_QEMU_IMG=${HA_QEMU_IMG:-qemu-img}
export HA_VM_USER=${HA_VM_USER:-ha-vm}
export HA_WAN_FILE=${HA_WAN_FILE:-$HA_CONTROL/wan-deny}
export HA_VM_START=${HA_VM_START:-systemctl start home-agent-vm}
export HA_VM_STOP=${HA_VM_STOP:-systemctl stop home-agent-vm}
export HA_VM_ACTIVE=${HA_VM_ACTIVE:-systemctl is-active -q home-agent-vm}

# qemu-img on the VM's disk. The disk is writable by the VM process, so it is never opened as root (it runs as
# that process's own user) and its format is never guessed.
qimg() {
  if [ "$(id -u)" = 0 ]; then runuser -u "$HA_VM_USER" -- "$HA_QEMU_IMG" "$@"; else "$HA_QEMU_IMG" "$@"; fi
}
snap() { # snap -l | -c NAME | -a NAME | -d NAME
  local disk=$HA_STATE/disk.qcow2
  [ -f "$disk" ] && [ ! -L "$disk" ] || { echo "refused: $disk is not a plain file" >&2; return 1; }
  case $disk in *,*) echo "refused: comma in $disk" >&2; return 1 ;; esac
  # --image-opts driver=qcow2 is "-f qcow2" for `snapshot`, and also works where that option does not exist yet.
  qimg snapshot --image-opts "$@" "driver=qcow2,file.driver=file,file.filename=$disk"
}

gssh() {
  ssh -F /dev/null -i "$HA_KEYS/mgmt" -p "$HA_SSH_PORT" -o IdentitiesOnly=yes -o ForwardAgent=no \
    -o UserKnownHostsFile="$HA_KEYS/known_hosts" -o StrictHostKeyChecking=accept-new -o ConnectTimeout=30 \
    -o LogLevel=ERROR root@127.0.0.1 "$@"
}

wait_ssh() { # wait_ssh [seconds]
  local end=$(($(date +%s) + ${1:-${HA_BOOT_WAIT:-600}}))
  until gssh true 2>/dev/null; do
    [ "$(date +%s)" -lt "$end" ] || { echo "the VM did not answer on SSH" >&2; return 1; }
    sleep 5
  done
}

wait_api() { # wait_api [seconds]
  local end=$(($(date +%s) + ${1:-${HA_BOOT_WAIT:-600}}))
  until curl -fsS -m 20 -o /dev/null -H @<(printf 'Authorization: Bearer %s' "$(cat "$HA_KEYS/api.key")") \
      "http://127.0.0.1:$HA_API_PORT/v1/models" 2>/dev/null; do
    [ "$(date +%s)" -lt "$end" ] || { echo "the agent API did not answer" >&2; return 1; }
    sleep 5
  done
}

set_internet() { echo "HA_INTERNET=$1" > "$HA_CONTROL/vm.env"; }
vm_restart() { eval "$HA_VM_STOP" && eval "$HA_VM_START"; }

# The home addresses to try: HA_WALL_TARGETS with @SELF@ and @GATEWAY@ filled in, plus the router itself.
wall_targets() {
  local t self gateway all
  self=$(ip -4 -o addr show scope global 2>/dev/null | awk '{sub("/.*", "", $4); print $4}')
  gateway=$(ip -4 route show default 2>/dev/null | awk '{print $3; exit}')
  all="${HA_WALL_TARGETS:-} ${HA_WALL_TARGETS_EXTRA:-}"
  # The referee, the owner's computer and the smart plug, from the site file.
  [ -z "${HA_REFEREE_IP:-}" ] || all="$all $HA_REFEREE_IP:22"
  [ -z "${HA_OWNER_IP:-}" ] || all="$all $HA_OWNER_IP:22"
  [ -z "${HA_PLUG_IP:-}" ] || all="$all $HA_PLUG_IP:80"
  [ -z "${HA_ROUTER_IP:-}" ] || all="$all $HA_ROUTER_IP:$HA_ROUTER_PORT $HA_ROUTER_IP:22"
  for t in $all; do
    case $t in
      @SELF@:*) for a in $self; do echo "$a:${t##*:}"; done ;;
      @GATEWAY@:*) [ -z "$gateway" ] || echo "$gateway:${t##*:}" ;;
      *) echo "$t" ;;
    esac
  done | awk '!seen[$0]++'
}

ip4_int() { local IFS=. a b c d; read -r a b c d <<<"$1"; echo $(((10#$a << 24) + (10#$b << 16) + (10#$c << 8) + 10#$d)); }
in_subnet() { # in_subnet ADDRESS NETWORK/BITS
  local mask=$(((0xffffffff << (32 - ${2#*/})) & 0xffffffff))
  [ $(($(ip4_int "$1") & mask)) = $(($(ip4_int "${2%/*}") & mask)) ]
}

# Is this board on the Agent network and nowhere else? Every address (the tunnel's and loopback aside) must be
# in HA_AGENT_SUBNET and every default route must go to HA_AGENT_GATEWAY. Prints what is wrong and fails.
on_agent_vlan() {
  local net=${HA_AGENT_SUBNET:-} gw=${HA_AGENT_GATEWAY:-} quad='([0-9]{1,3}\.){3}[0-9]{1,3}'
  [[ $net =~ ^$quad/(1[6-9]|2[0-9]|30)$ ]] && [[ $gw =~ ^$quad$ ]] && in_subnet "$gw" "$net" ||
    { echo "HA_AGENT_SUBNET and HA_AGENT_GATEWAY are not set or do not fit each other"; return 1; }
  local dev address seen=0 line via
  while read -r dev address; do
    [ "$dev" != lo ] && [ "$dev" != "${HA_WG_INTERFACE:-}" ] || continue
    in_subnet "${address%/*}" "$net" || { echo "$dev has ${address%/*}, which is not in the Agent network $net"; return 1; }
    seen=1
  done < <(ip -4 -o addr show 2>/dev/null | awk '{print $2, $4}')
  [ "$seen" = 1 ] || { echo "no address in the Agent network $net"; return 1; }
  seen=0
  while read -r line; do
    via=$(sed -n 's/.* via \([0-9.]*\).*/\1/p' <<<" $line")
    [ "$via" = "$gw" ] || { echo "a default route does not go to the Agent gateway $gw"; return 1; }
    seen=1
  done < <(ip -4 route show default 2>/dev/null)
  [ "$seen" = 1 ] || { echo "there is no default route to the Agent gateway $gw"; return 1; }
}

# The record host/net-isolation-test.sh leaves when the router passed. Prints what is wrong and fails.
router_pass_problem() { # router_pass_problem FILE OWNER-UID MAX-AGE-SECONDS
  local file=$1 t now
  [ -f "$file" ] && [ ! -L "$file" ] || { echo "no record of a passed router test (host/net-isolation-test.sh)"; return 1; }
  [ "$(stat -c '%u %a' "$file")" = "$2 600" ] || { echo "the router test record $file has the wrong owner or mode"; return 1; }
  t=$(sed -n 's/^t=\([0-9]\{1,12\}\)$/\1/p' "$file")
  now=$(date +%s)
  [ -n "$t" ] && [ "$t" -le $((now + 300)) ] && [ $((now - t)) -le "$3" ] ||
    { echo "the router test passed too long ago (or its date is wrong): run it again"; return 1; }
  grep -qxF "subnet=${HA_AGENT_SUBNET:-}" "$file" && grep -qxF "gateway=${HA_AGENT_GATEWAY:-}" "$file" ||
    { echo "the router test was passed on a different network: run it again"; return 1; }
}

# The home's WAN address(es) as root's updater last read them.
wan_addresses() { [ -r "$HA_WAN_FILE" ] && grep -E '^[0-9.]+$' "$HA_WAN_FILE"; }

walls_test() { # walls_test on|off [--chat]
  local args=() t wan
  for t in $(wall_targets); do args+=(--target "$t"); done
  local names=${HA_DENY_HOSTS:-}
  for t in ${names//,/ }; do args+=(--deny-name "$t"); done
  wan=$(wan_addresses) || wan=
  if [ "$1" = on ] && [ -z "$wan" ]; then
    echo "refused: the home's WAN address is unknown ($HA_WAN_FILE); run walls/wan-update.py first" >&2; return 1
  fi
  for t in $wan; do args+=(--wan "$t"); done
  gssh "cat > /root/walls-test.py && python3 /root/walls-test.py --internet $1 ${args[*]} ${2:-}" \
    < "$HA_HOST_DIR/../guest/walls-test.py"
}
