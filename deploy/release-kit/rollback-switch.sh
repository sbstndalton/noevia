#!/bin/bash
# rollback-switch.sh KEY [KEY2 ...] : rolls one web switch (or a paired set of switches) back from its live value to
# absent (both files back to their pre-flip bytes) in ONE web recreate. To step back to an earlier value instead, run
# switch.sh forward with its DRY. Replaces the hand-made per-release rollback-<KEY>.sh files: the live value is read from
# .env at run time, so the same command works after any later flip and after a web image rollback. See switch.sh.
# Capability check: rollback-switch.sh --supports-pair (read-only, prints pair_mode=supported and exits 0).
set -euo pipefail
if [ "${1:-}" = --supports-pair ]; then echo pair_mode=supported; exit 0; fi
HERE=$(cd -- "$(dirname -- "$0")" && pwd); . "$HERE/lib.sh"
[ $# -ge 1 ] || { echo "switch_error=key_missing"; exit 64; }
for a in "$@"; do
  case "$a" in
    -*) echo "switch_error=rollback_only_removes (step back to a value with a forward switch.sh run and its DRY)"; exit 64 ;;
    *[!A-Z0-9_]*) echo "switch_error=rollback_only_removes (step back to a value with a forward switch.sh run and its DRY)"; exit 64 ;;
  esac
done
seen_k=" "
for k in "$@"; do
  case "$seen_k" in *" $k "*) echo switch_error=duplicate_key_refused; exit 64 ;; esac
  seen_k="$seen_k$k "
done
kit_conf "${KIT_CONF:-$HERE/kit.conf}" || exit 1
A=${CONF_APPDATA:-/mnt/docker/appdata/cowork}; C=${CONF_COMPOSE_DIR:-/boot/config/plugins/compose.manager/projects/Cowork}
ENV=$A/config/.env; OVR=$C/docker-compose.override.yml
# Single-key: exact legacy behavior.
if [ $# = 1 ]; then
  KEY=$1
  # #3213: the line may be in any form the loader reads (KEY="1", KEY= 1, CRLF, KEY=, export KEY=, indented): switch.sh removes it.
  cur=$(env_roll_old "$ENV" "$KEY") || { echo "switch_error=${KEY}_not_set (nothing to roll back)"; exit 64; }
  ROLLBACK=1 exec bash "$HERE/switch.sh" "$KEY" - "$cur"
fi
# Multi-key (paired): collect every key present in .env OR web override so partial/port-only/override-only states also roll back in ONE recreate.
args=()
for k in "$@"; do
  cur=$(env_roll_old "$ENV" "$k" || true)
  oc=0
  [ -r "$OVR" ] && oc=$(ovr_block "$OVR" web | grep -cxF -- "$(ovr_line "$k")" || true)
  if [ -n "$cur" ]; then
    if [ ${#args[@]} = 0 ]; then args+=("$k" - "$cur"); else args+=(--pair "$k" - "$cur"); fi
  elif [ "$oc" -gt 0 ]; then
    if [ ${#args[@]} = 0 ]; then args+=("$k" - "<override-only>"); else args+=(--pair "$k" - "<override-only>"); fi
  fi
done
if [ ${#args[@]} = 0 ]; then
  echo "switch_error=${1}_not_set (nothing to roll back; absent: $*)"
  exit 64
fi
ROLLBACK=1 exec bash "$HERE/switch.sh" "${args[@]}"
