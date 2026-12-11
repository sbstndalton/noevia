#!/bin/bash
# check-system-role.sh <models.roles.json> : read-only. Which sections of the roles file are the system model? (owner order 2026-12-01:
# a model is the system model by its ROLE alone, "system-routing" or the persisted legacy value "laya"; no model name or path decides it.)
# It reads the file as the runtime readers do (core model-system.cjs sectionRolesOf, the front's roles_beside): a JSON object; a section counts
# when its value is a string that, trimmed and lower-cased, is a system role; the defaults row "*" never counts; a key with leading or
# trailing blanks never matches a model id, so it does not count either.
# Prints section names only, never anything else from the file.
#   exit 0  system_role=present sections=[a,b]   or   system_role=none   (a host that runs no system-one model needs no entry)
#   exit 3  system_role=unknown reason=<invalid_json|not_an_object|unreadable|no_jq>   (the runtime would see no roles; do not read this as "none")
#   exit 64 system_role_error=usage | roles_file_missing
# Needs jq (present on MS-02 and DaServer).
set -uo pipefail
[ $# -ge 1 ] || { echo system_role_error=usage; exit 64; }
F=$1
[ -e "$F" ] || { echo system_role_error=roles_file_missing; exit 64; }
[ -r "$F" ] && [ -f "$F" ] || { echo "system_role=unknown reason=unreadable"; exit 3; }
command -v jq >/dev/null 2>&1 || { echo "system_role=unknown reason=no_jq"; exit 3; }
kind=$(jq -r 'type' "$F" 2>/dev/null) || { echo "system_role=unknown reason=invalid_json"; exit 3; }
[ "$kind" = object ] || { echo "system_role=unknown reason=not_an_object"; exit 3; }
names=$(jq -r 'to_entries[]
  | select(.key != "*" and .key == (.key | gsub("^\\s+|\\s+$"; "")) and .key != "")
  | select(.value | type == "string")
  | select((.value | gsub("^\\s+|\\s+$"; "") | ascii_downcase) as $r | $r == "system-routing" or $r == "laya")
  | .key' "$F" 2>/dev/null) || { echo "system_role=unknown reason=unreadable"; exit 3; }
if [ -n "$names" ]; then echo "system_role=present sections=[$(printf '%s' "$names" | paste -sd, -)]"; else echo "system_role=none"; fi
