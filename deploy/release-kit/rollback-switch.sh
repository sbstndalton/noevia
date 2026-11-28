#!/bin/bash
# rollback-switch.sh KEY [KEY2 ...] : rolls one web switch (or a paired set of switches) back from its live value to
# absent (both files back to their pre-flip bytes) in ONE web recreate. To step back to an earlier value instead, run
# switch.sh forward with its DRY. Replaces the hand-made per-release rollback-<KEY>.sh files: the live value is read from
# .env at run time, so the same command works after any later flip and after a web image rollback. See switch.sh.
# #3333: rolling back either key of a registered coupled pair (lib.sh kit_rollback_pairs, e.g. NOEVIA_RUST_CODE_RELAY +
# CODE_ENGINE_RELAY_PORT) automatically includes the partner if present in .env or web override so port-only Node relay
# is never left active. Both single-key and multi-key forms also remove stranded <override-only> lines.
# A requested key that is absent while its partner is present still removes the partner (the safe direction, #3364).
# Capability check: rollback-switch.sh --supports-pair (read-only, prints pair_mode=supported and exits 0).
# Exit codes (switch.sh's, #3364): 0 switch=verified; 3 switch=verified_with_warnings: the keys ARE removed and web is verified, but a WARN line
# needs reading (another container changed, or `WARN remaining_dependency_gap:<dependent>><required>`: a key that needs the removed one is still
# set: roll it back too); 1 a failed check or step (rollback=committed / rollback=incomplete say what is on disk); 64 refused, nothing changed.
# #3230: if refused with switch_error=key_in_base_compose (exit 1, nothing changed), back up $COMPOSE_DIR/docker-compose.yml, check exact
# matches (the guard is a substring grep, so comments or longer keys can false-positive), remove only the exact key line, and re-run
# rollback-switch.sh <KEY> (do not use rollback-web.sh, which reverts image version only; see deploy/release-kit/README.md).
# Callers must treat 3 as "removed, read the WARN lines", never as "nothing changed" and never as a reason to retry the same rollback.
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
req_keys=()
for k in "$@"; do
  case "$seen_k" in *" $k "*) echo switch_error=duplicate_key_refused; exit 64 ;; esac
  seen_k="$seen_k$k "
  req_keys+=("$k")
done
kit_conf "${KIT_CONF:-$HERE/kit.conf}" || exit 1
A=${CONF_APPDATA:-/mnt/docker/appdata/cowork}; C=${CONF_COMPOSE_DIR:-/boot/config/plugins/compose.manager/projects/Cowork}
ENV=$A/config/.env; OVR=$C/docker-compose.override.yml
# #3231: an unreadable .env must never be reported as KEY_not_set (never echo contents).
kit_env_readable "$ENV" || { echo "switch_error=env_unreadable (the live .env cannot be read; nothing rolled back)"; exit 64; }

key_present() {
  local k=$1 cur oc=0
  cur=$(env_roll_old "$ENV" "$k" || true)
  [ -n "$cur" ] && return 0
  [ -r "$OVR" ] && oc=$(ovr_block "$OVR" web | grep -cxF -- "$(ovr_line "$k")" || true)
  [ "$oc" -gt 0 ]
}

# #3333: auto-include coupled pair partner when present in .env or web override so rolling back one half
# never leaves a dangerous half-state (e.g. CODE_ENGINE_RELAY_PORT without NOEVIA_RUST_CODE_RELAY).
all_keys=("${req_keys[@]}")
for k in "${req_keys[@]}"; do
  while read -r p1 p2; do
    [ -n "$p1" ] || continue
    partner=""
    if [ "$k" = "$p1" ]; then partner=$p2; elif [ "$k" = "$p2" ]; then partner=$p1; fi
    [ -n "$partner" ] || continue
    case "$seen_k" in *" $partner "*) continue ;; esac
    if key_present "$partner"; then
      echo "NOTE paired_rollback_adds=$partner (coupled pair with $k: removing both in one recreate, #3333)"
      seen_k="$seen_k$partner "
      all_keys+=("$partner")
    fi
  done < <(kit_rollback_pairs)
done

# Collect every requested (or paired) key present in .env OR web override so single-key and multi-key forms
# handle partial, port-only, and <override-only> states identically in ONE recreate.
args=()
for k in "${all_keys[@]}"; do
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
  if [ $# = 1 ]; then
    echo "switch_error=${1}_not_set (nothing to roll back)"
  else
    echo "switch_error=${1}_not_set (nothing to roll back; absent: $*)"
  fi
  exit 64
fi
ROLLBACK=1 exec bash "$HERE/switch.sh" "${args[@]}"
