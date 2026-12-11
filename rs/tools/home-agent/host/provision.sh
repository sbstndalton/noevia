#!/usr/bin/env bash
# Install the agent into a freshly made VM, in the order the walls require:
#   1 boot with NO internet door, test the walls from inside
#   2 only if that passes, open the proxy door and test again
#   3 only if that passes, install; then reboot and test once more
# Any wall failure closes the internet door and stops.
set -euo pipefail
. "$(dirname "$0")/lib.sh"
fail() { set_internet off; vm_restart || true; echo "STOPPED: $*" >&2; exit 1; }

echo "== 1. no internet door"
set_internet off; vm_restart; wait_ssh
walls_test off --chat || fail "walls test failed with the door closed"
echo "== 2. proxy door"
set_internet on; vm_restart; wait_ssh
walls_test on || fail "walls test failed with the proxy door"
echo "== 3. install"
tar -C "$HA_HOST_DIR/../guest" -cf - . | gssh 'rm -rf /root/install && mkdir /root/install && tar -C /root/install -xf -'
gssh 'bash /root/install/provision.sh' < "$HA_KEYS/api.key"
echo "== reboot: services must come back by themselves"
vm_restart; wait_ssh; wait_api
walls_test on || fail "walls test failed after install"
gssh 'systemctl is-active ha-browser ha-hermes && df -h / | tail -1'
code=$(curl -s -m 30 -o /dev/null -w '%{http_code}' "http://127.0.0.1:$HA_API_PORT/v1/models")
[ "$code" = 401 ] || fail "API answered $code without a key (want 401)"
echo "API without key: 401. Install done."
