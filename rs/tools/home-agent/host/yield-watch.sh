#!/usr/bin/env bash
# The agent yields to everyone else. While any pause flag exists (engine test window, release pause,
# owner pause) or this host runs low on memory, the VM is stopped (default) or frozen, and the model gate
# is told through $HA_CONTROL/PAUSED-window. Runs on the host; the VM cannot see or change it.
#   HA_CONTROL          directory for PAUSED-window, and for watch-alive (touched every round; the gate
#                       refuses work when it is old, so a dead watcher cannot mean "carry on")
#   HA_PAUSE_FLAGS      colon-separated files; any one existing (or its folder missing) means "pause"
#   HA_PAUSE_FLAGS_RELEASE  more of the same, set per site
#   HA_WINDOW_ACTION    stop (frees RAM and CPU; default) | freeze (frees CPU only)
#   HA_MIN_AVAIL_GB     also pause below this MemAvailable (0 = off)
#   HA_RESUME_EXTRA_GB  how much more than that must be free before resuming: the guest's own size
#   HA_BLACKOUT         HHMM-HHMM (UTC) with no agent work, e.g. 0720-0930
#   HA_MAX_ROOT_PCT     pause when the host's / is this full (0 = off)
#   HA_VM_ACTIVE / HA_VM_STOP / HA_VM_START   commands for the VM (systemctl in the root install)
#   HA_QMP              the VM's QMP socket (freeze only)
# yield-watch.sh [--once]
set -uo pipefail
: "${HA_CONTROL:?}"
[ -n "${HA_PAUSE_FLAGS:-}" ] || { echo "set HA_PAUSE_FLAGS" >&2; exit 2; }
ACTION=${HA_WINDOW_ACTION:-stop}
MIN_GB=${HA_MIN_AVAIL_GB:-0}
HERE=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
MARK=$HA_CONTROL/PAUSED-window
STOPPED=$HA_CONTROL/.stopped-by-watch

say() { echo "$(date -u +%FT%TZ) yield-watch: $*"; }

reason() {
  local f IFS=:
  for f in ${HA_PAUSE_FLAGS:-} ${HA_PAUSE_FLAGS_RELEASE:-}; do
    [ -e "$f" ] && { echo "$f"; return 0; }
    # A flag that can no longer be set is not "clear".
    [ -d "$(dirname "$f")" ] || { echo "pause source missing: $f"; return 0; }
  done
  unset IFS
  [ -e "$HA_CONTROL/PAUSED" ] && { echo "owner pause"; return 0; }
  if [[ ${HA_BLACKOUT:-} =~ ^([0-9]{4})-([0-9]{4})$ ]]; then
    local now; now=$((10#$(date -u +%H%M)))
    [ "$now" -ge $((10#${BASH_REMATCH[1]})) ] && [ "$now" -lt $((10#${BASH_REMATCH[2]})) ] && { echo "daily blackout"; return 0; }
  fi
  if [ "${HA_MAX_ROOT_PCT:-0}" -gt 0 ]; then
    [ "$(df --output=pcent / | tail -1 | tr -dc 0-9)" -ge "$HA_MAX_ROOT_PCT" ] && { echo "host disk full"; return 0; }
  fi
  if [ "$MIN_GB" -gt 0 ]; then
    # While the agent is stopped for memory, ask for its own size back before restarting it.
    local need=$MIN_GB; [ -e "$MARK" ] && need=$((MIN_GB + ${HA_RESUME_EXTRA_GB:-7}))
    [ "$(awk '/MemAvailable/ {print int($2/1048576)}' "${HA_MEMINFO:-/proc/meminfo}")" -lt "$need" ] && { echo "low memory"; return 0; }
  fi
  return 1
}

tick() {
  local why
  if why=$(reason); then
    [ -e "$MARK" ] || say "pause: $why"
    echo "$why" > "$MARK"
    : > "$HA_CONTROL/watch-alive"
    if eval "${HA_VM_ACTIVE:-false}"; then
      if [ "$ACTION" = freeze ]; then python3 "$HERE/qmp.py" "$HA_QMP" stop && : > "$STOPPED"
      else : > "$STOPPED"; eval "${HA_VM_STOP:?}" && say "VM stopped"; fi
    fi
  elif [ -e "$MARK" ]; then
    say "resume"
    rm -f "$MARK"
    # Only restart what this watcher stopped.
    if [ -e "$STOPPED" ]; then
      rm -f "$STOPPED"
      if [ "$ACTION" = freeze ]; then python3 "$HERE/qmp.py" "$HA_QMP" cont; else eval "${HA_VM_START:?}"; fi
    fi
  fi
  : > "$HA_CONTROL/watch-alive"
}

[ "${1:-}" = --once ] && { tick; exit 0; }
while :; do tick; sleep "${HA_WATCH_SECONDS:-10}"; done
