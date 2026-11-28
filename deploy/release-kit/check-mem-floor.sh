#!/bin/bash
# check-mem-floor.sh [--stage <stage>] [--conf <kit.conf>] [--meminfo <path>] (#3078):
# Checks that host MemAvailable meets the single release-kit floor (MIN_AVAILABLE_MEM_KIB in kit.conf,
# default KIT_MIN_MEM_AVAILABLE_KIB=10485760 = 10 GiB). Used by both release readiness (gate.sh) and cutover
# checks (before backup and again immediately before commit).
# Exit 0 at/above floor, 2 below floor, 3 unreadable meminfo or invalid floor, 64 usage. Never prints secrets.
set -euo pipefail
HERE=$(cd -- "$(dirname -- "$0")" && pwd)
. "$HERE/lib.sh"
stage=readiness; conf=; mi=/proc/meminfo
while [ $# -gt 0 ]; do
  case "$1" in
    --stage) [ $# -ge 2 ] || { echo "mem_floor_error=usage" >&2; exit 64; }; stage=$2; shift 2 ;;
    --conf) [ $# -ge 2 ] || { echo "mem_floor_error=usage" >&2; exit 64; }; conf=$2; shift 2 ;;
    --meminfo) [ $# -ge 2 ] || { echo "mem_floor_error=usage" >&2; exit 64; }; mi=$2; shift 2 ;;
    *) echo "mem_floor_error=usage" >&2; exit 64 ;;
  esac
done
if [ -z "$conf" ]; then
  if [ -n "${KIT_CONF:-}" ]; then conf=$KIT_CONF
  elif [ -f "$HERE/kit.conf" ]; then conf=$HERE/kit.conf; fi
fi
kit_check_mem_floor "$stage" "$conf" "$mi"
