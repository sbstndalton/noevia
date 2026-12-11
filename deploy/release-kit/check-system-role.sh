#!/bin/bash
# check-system-role.sh <models.roles.json> : read-only. Which sections of the roles file are the system model? (owner order 2026-12-01:
# a model is the system model by its ROLE alone, "system-routing" or the persisted legacy value "laya"; no model name or path decides it.)
# Prints section names only, never anything else from the file. Exit 0 always for a readable file (`system_role=present sections=[...]` or
# `system_role=none`: a host that runs no system-one model needs no entry); exit 64 for no or unreadable file argument
# (`system_role_error=roles_file_missing`: the file is absent; a host that wants a system model must create it beside models.ini).
# Needs only grep and sed (no python on the hosts).
set -euo pipefail
F=${1:?roles file}
[ -r "$F" ] || { echo "system_role_error=roles_file_missing"; exit 64; }
names=$(tr -d '\n\r' <"$F" | grep -oE '"[^"]+"[[:space:]]*:[[:space:]]*"[[:space:]]*(system-routing|laya)[[:space:]]*"' -i | sed -E 's/^"([^"]+)".*/\1/' | grep -vx '\*' | paste -sd, - || true)
if [ -n "$names" ]; then echo "system_role=present sections=[$names]"; else echo "system_role=none"; fi
