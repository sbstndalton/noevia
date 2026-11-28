#!/bin/bash
# check-env-held.sh <env-file> [compose-file ...] : refuses a .env that carries a held switch (held-switches.txt, #3200: NOEVIA_RUST_SUPERVISOR,
# NOEVIA_RUST_SUPERVISOR_ACK, NOEVIA_RUST_SUPERVISOR_NODE until their flip is approved). For a cutover, a host check or an
# assembly step that holds the .env it is about to deploy: call it first and stop on a non-zero exit. Read only. Prints key
# names, never a value. Exit 0 clean (`env_held=ok`), 1 carried (`env_held=REFUSED keys=[...] where=[KEY@source ...]`), 64 unusable input
# (a missing .env, or a missing or malformed held-switches.txt: a guard without its table refuses).
# #3214: a held key is also carried when the .env sets it in the `KEY: value` form (Compose reads it), when it is exported in the
# shell this runs in (Compose's ${KEY:-} prefers it over the .env: run the check in the shell that runs Compose), or when
# docker-compose.yml / docker-compose.override.yml give it a value. The Compose files are the ones named after the .env, or those
# of KIT_COMPOSE_DIR, kit.conf's COMPOSE_DIR beside this script, or the live project (lib.sh kit_compose_files); a guard that cannot
# name or read them refuses (exit 64, env_held_error=compose_unknown / compose_unreadable).
set -euo pipefail
HERE=$(cd -- "$(dirname -- "$0")" && pwd); . "$HERE/lib.sh"
E=${1:?env file}; shift
[ -f "$E" ] || { echo "env_held_error=env_unreadable"; exit 64; }
kit_held_keys >/dev/null || { echo "env_held_error=held_table_unreadable"; exit 64; }
cf=$(kit_compose_files "$HERE" "$@") || { echo "env_held_error=$cf"; exit 64; }
mapfile -t CF <<<"$cf"
held=$(kit_env_held "$E" "" "${CF[@]}") || { echo "env_held_error=env_or_compose_unreadable"; exit 64; }
if [ -n "$held" ]; then
  where=$(kit_env_held_where "$E" "" "${CF[@]}") || where=
  echo "env_held=REFUSED keys=[${held% }] where=[$where] (set before its flip was approved: remove the line, unset the shell export, or release the hold in held-switches.txt in the approving PR)"; exit 1
fi
echo "env_held=ok"
