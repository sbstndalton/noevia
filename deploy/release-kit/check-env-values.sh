#!/bin/bash
# check-env-values.sh <env-file> : the strict switch reading of the release kit (#3208). Every web-switches.txt key the .env
# sets must hold a value its row allows (1, or the row's own shadow/on/native...), or be empty/absent; 0 (explicit off) is also accepted on a ^1$ row, except for a held key
# (held-switches.txt), which refuses any value. true, on, " 1" and
# a quoted "1" are refused: they are not "off", they are a typo the front would refuse to start on (noevia-rs#717).
# #3251: the Diary rows (diary-switches.txt, or KIT_DIARY_SWITCHES) are read the same way: a Diary switch value its row does not
# allow is refused (`keys=[...]` names web and Diary keys alike), and so is a Diary switch that is on without the one it needs
# (lib.sh diary_switch_requires: `dependencies=[...]`).
# Read only; prints key names, never a value. Exit 0 clean (`env_values=ok`), 1 refused (`env_values=REFUSED keys=[...]`),
# 64 unusable input (no or unreadable .env, or a missing or malformed web-switches.txt or diary-switches.txt: a check without its table refuses).
set -euo pipefail
HERE=$(cd -- "$(dirname -- "$0")" && pwd); . "$HERE/lib.sh"
E=${1:?env file}
kit_env_readable "$E" || { echo "env_values_error=env_unreadable"; exit 64; }
bad=$(kit_env_bad_values "$E" "${KIT_WEB_SWITCHES:-$HERE/web-switches.txt}") || { echo "env_values_error=table_or_env_unreadable"; exit 64; }
dbad=$(kit_env_bad_values "$E" "${KIT_DIARY_SWITCHES:-$HERE/diary-switches.txt}") || { echo "env_values_error=diary_table_or_env_unreadable"; exit 64; }
bad="$bad${bad:+${dbad:+ }}$dbad"
if [ -n "$bad" ]; then echo "env_values=REFUSED keys=[$bad] (a switch value other than the one its row allows or empty; remove the line with rollback-switch.sh or diary-rollback-switch.sh, or fix it by hand with the owner)"; exit 1; fi
# PB23: a switch that is ON needs the switch it depends on (lib.sh kit_switch_requires): names only.
dep=$(kit_env_dep_gaps "$E") || { echo "env_values_error=env_unreadable"; exit 64; }
ddep=$(diary_env_dep_gaps "$E") || { echo "env_values_error=env_unreadable"; exit 64; }
dep="$dep${dep:+${ddep:+ }}$ddep"
if [ -n "$dep" ]; then echo "env_values=REFUSED dependencies=[$dep] (the first key is on without the second one set to its required value; set the required switch first, or remove the dependent line with rollback-switch.sh or diary-rollback-switch.sh)"; exit 1; fi
echo "env_values=ok"
