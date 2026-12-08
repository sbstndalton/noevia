# shellcheck shell=bash
# Shared settings and helpers for the Hermes Phase 1 scripts. Source it; do not run it.
set -euo pipefail
umask 077
shopt -u patsub_replacement 2>/dev/null || true

HERE=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
if [ -n "${NOEVIA_HERMES_CONF:-}" ]; then
  # shellcheck disable=SC1090
  . "$NOEVIA_HERMES_CONF"
fi

ROOT=${NOEVIA_HERMES_ROOT:-$HOME/noevia-hermes-staging}
BIND_IP=${NOEVIA_HERMES_BIND_IP:-10.70.0.2}
PEER_IP=${NOEVIA_HERMES_PEER_IP:-10.70.0.1}
LINK_IF=${NOEVIA_HERMES_LINK_IF:-thunderbolt0}
PORT_BASE=18800
MAX_SLOTS=64
SUPERNET=10.251.0.0/16
PROJECT_PREFIX=${NOEVIA_HERMES_PROJECT_PREFIX:-nv-hermes}

# Pinned upstream: NousResearch/hermes-agent v0.23.6, the commit measured in P0b. Never edited.
HERMES_COMMIT=a6d60eda2aa6d0bf59189a79647ca8e35600a141
HERMES_IMAGE=python@sha256:191083cdf6c7bda8c76158983163ead5d5cf7b77cf3033e805bb0f5296f51b4b
SRC=${NOEVIA_HERMES_SRC:-$HOME/noevia-worktrees/hermes-p0}
PYTHON_DIR=${NOEVIA_HERMES_PYTHON_DIR:-$HOME/noevia-worktrees/hermes-p0-data/.local/share/uv/python}
VENV_VOLUME=${NOEVIA_HERMES_VENV_VOLUME:-hermes-p0-venv}
RG_VOLUME=${NOEVIA_HERMES_RG_VOLUME:-hermes-p0-rg}
PAUSE_FILE=${NOEVIA_PAUSE_FILE:-$HOME/noevia-work/handoff-local/flips/qwen4-main-20261204/runs/PAUSED}

die() { echo "refused: $*" >&2; exit 1; }
say() { echo "$*"; }

is_profile() { [[ "$1" =~ ^nv-[0-9a-f]{24}$ ]]; }

paused() { [ -e "$PAUSE_FILE" ]; }
# 07:20-09:30 UTC: no work on the inference host.
blackout() { local t; t=$(date -u +%H%M); [ $((10#$t)) -ge 720 ] && [ $((10#$t)) -lt 930 ]; }

# Registry lines: "<profile> <slot>". Slot n -> port PORT_BASE+n, subnet 10.251.n.0/28.
profiles() { [ -f "$ROOT/registry.tsv" ] && awk '{print $1}' "$ROOT/registry.tsv" || true; }
slot_of() { awk -v p="$1" '$1==p {print $2}' "$ROOT/registry.tsv" 2>/dev/null || true; }

compose() { # compose <profile> <args...>
  local p=$1; shift
  docker compose -p "$PROJECT_PREFIX-$p" --env-file "$ROOT/instances/$p/instance.vars" \
    -f "$HERE/templates/compose.instance.yaml" ${NOEVIA_HERMES_COMPOSE_OVERRIDE:+-f "$NOEVIA_HERMES_COMPOSE_OVERRIDE"} "$@"
}

running() { [ -n "$(docker ps -q --filter "label=com.docker.compose.project=$PROJECT_PREFIX-$1")" ]; }

# The profile's API key, from its .env. Callers must keep it off argv and out of logs.
profile_key() { sed -n 's/^API_SERVER_KEY=//p' "$ROOT/instances/$1/policy/profile/.env"; }
