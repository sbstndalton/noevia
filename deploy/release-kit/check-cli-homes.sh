#!/usr/bin/env bash
# The CLI homes are never touched by a release (contract §13). The kit, the cutover and the rollback scripts must never
# delete, recreate, re-format, move or chown the encrypted homes (its image, its mount point, its key), and never remove
# Compose volumes. This check REFUSES a run that would.
#
#   check-cli-homes.sh scan <script>...       exit 1 naming file:line when a script would (comments are skipped)
#   check-cli-homes.sh snapshot <state-file>  record the image, mount point and key (device:inode, owner, mode)
#   check-cli-homes.sh verify <state-file>    exit 1 when any of them is gone, replaced, re-owned or re-moded since
#
# lib.sh kit_conf runs `scan` over the kit's own scripts before any kit step; cutover-run.sh runs `scan` on itself and
# `snapshot` before / `verify` after its recreate. Paths: CLI_HOMES_IMG, CLI_HOMES_MNT, CLI_HOMES_KEY (as
# deploy/cli-runner/cli-homes.sh); a missing path is recorded as missing (the profile may be off), and must stay so.
# Exit: 0 ok, 1 refused, 64 usage.
set -uo pipefail
IMG=${CLI_HOMES_IMG:-/mnt/docker/appdata/cowork/cli-homes.img}
MNT=${CLI_HOMES_MNT:-/mnt/docker/appdata/cowork/cli-homes}
KEY=${CLI_HOMES_KEY:-/boot/config/noevia/cli-homes.key}
# A line that names the homes, its image or its key, or the variables that hold them.
NAMES='cli-homes|CLI_HOMES|noevia-cli-homes'
# What such a line must never do to them.
VERBS='(^|[^A-Za-z0-9_.-])(rm|rmdir|unlink|mv|shred|truncate|dd|chown|chgrp|chmod|setfacl|chattr|install|mkdir|cp|rsync|tar|mkfs(\.[a-z0-9]+)?|wipefs|luksFormat|luksErase|erase|create)([^A-Za-z0-9_-]|$)|--delete|-delete|>[^&]'
# Anywhere: removing Compose or Docker volumes.
VOLUMES='compose[^#]*[[:space:]]down([[:space:]][^#]*)?[[:space:]](-v|--volumes)([[:space:]]|$)|docker[[:space:]]+volume[[:space:]]+(rm|prune)|docker[[:space:]]+system[[:space:]]+prune|docker[[:space:]]+(container[[:space:]]+)?rm[[:space:]][^#]*(-v|--volumes)'

scan() {
  local f n line code bad=0
  for f in "$@"; do
    [ -f "$f" ] || { echo "check-cli-homes: no script $f" >&2; return 64; }
    n=0
    while IFS= read -r line || [ -n "$line" ]; do
      n=$((n + 1))
      # A kit-internal line may carry `# cli-homes: allow -- <reason>` (the reason is required): QA sandbox teardown of its own
      # throw-away Compose project. The marker never applies to a line that names the homes, their image or their key.
      if [[ "$line" =~ \#[[:space:]]*cli-homes:[[:space:]]*allow[[:space:]]+--[[:space:]]+[^[:space:]] ]] && ! [[ "${line%%#*}" =~ $NAMES ]]; then continue; fi
      code=${line%%#*}
      [[ "$code" =~ ^[[:space:]]*$ ]] && continue
      if [[ "$code" =~ $NAMES ]] && [[ "$code" =~ $VERBS ]]; then
        echo "cli_homes_unsafe=$f:$n (touches the CLI homes, image or key)"; bad=1
      elif [[ "$code" =~ $VOLUMES ]]; then
        echo "cli_homes_unsafe=$f:$n (removes volumes)"; bad=1
      fi
    done <"$f"
  done
  return $bad
}

ident() { # one line per path: <name> <dev:ino> <uid:gid> <mode> or <name> missing
  local name path
  for name in image mount key; do
    case $name in image) path=$IMG ;; mount) path=$MNT ;; key) path=$KEY ;; esac
    if [ -e "$path" ] || [ -L "$path" ]; then
      echo "$name $(stat -c '%d:%i %u:%g %a %F' "$path" 2>/dev/null || echo unreadable)"
    else
      echo "$name missing"
    fi
  done
}

case "${1:-}" in
  scan) shift; [ $# -gt 0 ] || { echo "usage: check-cli-homes.sh scan <script>..." >&2; exit 64; }
    scan "$@"; rc=$?; [ $rc -eq 0 ] && echo "cli_homes_scan=ok files=$#"; exit $rc ;;
  snapshot) [ -n "${2:-}" ] || { echo "usage: check-cli-homes.sh snapshot <state-file>" >&2; exit 64; }
    ident > "$2" && echo "cli_homes_snapshot=$2"; exit 0 ;;
  verify) [ -f "${2:-}" ] || { echo "usage: check-cli-homes.sh verify <state-file>" >&2; exit 64; }
    now=$(ident)
    if [ "$now" = "$(cat "$2")" ]; then echo "cli_homes_verify=ok"; exit 0; fi
    echo "cli_homes_changed=REFUSED"; diff <(cat "$2") <(echo "$now") | sed -n 's/^[<>] /  /p'; exit 1 ;;
  *) echo "usage: check-cli-homes.sh scan <script>... | snapshot <file> | verify <file>" >&2; exit 64 ;;
esac
