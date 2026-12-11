#!/usr/bin/env bash
# On the router host: the tunnel is only as safe as table inet home_agent_edge. The router cannot see inside it,
# and "nft flush ruleset" (Debian's own /etc/nftables.conf starts with one) removes the table without any unit
# noticing. So look, again and again: if the table's drops are gone, load it again; if that does not work, take
# the tunnel down. Both are loud in the journal.
#   edge-guard.sh [--once]    HA_EDGE_WG (interface), HA_EDGE_RULES (the nft file), HA_EDGE_GUARD_SECONDS
set -uo pipefail
WG=${HA_EDGE_WG:?}
RULES=${HA_EDGE_RULES:?}

say() { echo "$(date -u +%FT%TZ) edge-guard: $*" >&2; }

# True only when every drop that keeps the tunnel shut is loaded, not merely a table of that name.
walls_up() {
  local table
  table=$(nft list table inet home_agent_edge 2>/dev/null) || return 1
  [ "$(grep -cE "iifname \"$WG\" counter( packets [0-9]+ bytes [0-9]+)? drop" <<<"$table")" -ge 2 ] &&
    grep -qE "oifname \"$WG\" counter( packets [0-9]+ bytes [0-9]+)? drop" <<<"$table"
}

check() {
  walls_up && return 0
  ip link show dev "$WG" >/dev/null 2>&1 || return 0 # no tunnel, nothing is exposed
  say "ALERT the tunnel's firewall is missing: loading it again"
  nft -f "$RULES" && walls_up && { say "ALERT the firewall is back"; return 0; }
  say "ALERT the firewall cannot be loaded: taking $WG down"
  ip link set dev "$WG" down || ip link del dev "$WG" || say "ALERT $WG could NOT be taken down"
  return 1
}

[ "${1:-}" = --once ] && { check; exit $?; }
while :; do check; sleep "${HA_EDGE_GUARD_SECONDS:-5}"; done
