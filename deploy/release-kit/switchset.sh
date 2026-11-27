#!/usr/bin/env bash
# switchset.sh [env-file]: print the live web switch set across compose render, .env, docker-compose.override.yml,
# and the running web container (noevia#3313: derives SWK dynamically from web-switches.txt + env-file via lib.sh
# kit_switch_swk so NOEVIA_RUST_ADMISSION_LATCH, NOEVIA_RUST_LOAD_REFUSAL, and future switches are never missed).
# The values are switch values (off/shadow/on, rust, native:<account id>), never secrets; callers still keep output
# 0600 and log only key names and sha256.
set -uo pipefail
KDIR=$(cd -- "$(dirname -- "$0")" && pwd)
# shellcheck source=lib.sh
. "$KDIR/lib.sh"
A=${SWITCHSET_APPDATA:-/mnt/docker/appdata/cowork}
C=${SWITCHSET_COMPOSE_DIR:-/boot/config/plugins/compose.manager/projects/Cowork}
WEB_CT=${SWITCHSET_WEB_CONTAINER:-cowork-web-1}
ENV=${1:-$A/config/.env}

SWK=$(kit_switch_swk "$KDIR/web-switches.txt" "$ENV") || { echo RENDER_FAILED; exit 1; }

{
  docker compose --env-file "$ENV" --project-directory "$C" -f "$C/docker-compose.yml" -f "$C/docker-compose.override.yml" \
    --profile code config --format json 2>/dev/null \
    | jq -r --arg re "^($SWK)$" '.services.web.environment|to_entries[]|select(.key|test($re))|select((.value//"")!="")|.key+"="+.value' \
    || echo RENDER_FAILED
  awk -F= -v re="^($SWK)$" '$1 ~ re {print "env:" $0}' "$ENV"
  grep -oE "^[[:space:]]+($SWK):" "$C/docker-compose.override.yml" | tr -d ' \t:' | sed 's/^/override:/'
  docker inspect -f '{{range .Config.Env}}{{println .}}{{end}}' "$WEB_CT" | grep -E "^($SWK)=" | sed 's/^/web:/'
} | LC_ALL=C sort
