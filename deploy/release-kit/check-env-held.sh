#!/bin/bash
# check-env-held.sh <env-file> : refuses a .env that carries a held switch (held-switches.txt, #3200: NOEVIA_RUST_SUPERVISOR,
# NOEVIA_RUST_SUPERVISOR_ACK, NOEVIA_RUST_SUPERVISOR_NODE until their flip is approved). For a cutover, a host check or an
# assembly step that holds the .env it is about to deploy: call it first and stop on a non-zero exit. Read only. Prints key
# names, never a value. Exit 0 clean (`env_held=ok`), 1 carried (`env_held=REFUSED keys=[...]`), 64 unusable input
# (a missing .env, or a missing or malformed held-switches.txt: a guard without its table refuses).
set -euo pipefail
HERE=$(cd -- "$(dirname -- "$0")" && pwd); . "$HERE/lib.sh"
E=${1:?env file}
[ -f "$E" ] || { echo "env_held_error=env_unreadable"; exit 64; }
kit_held_keys >/dev/null || { echo "env_held_error=held_table_unreadable"; exit 64; }
held=$(kit_env_held "$E") || { echo "env_held_error=env_unreadable"; exit 64; }
if [ -n "$held" ]; then echo "env_held=REFUSED keys=[${held% }] (set in the live .env before its flip was approved; remove the line, or release the hold in held-switches.txt in the approving PR)"; exit 1; fi
echo "env_held=ok"
