#!/bin/bash
# env-retire-mcp.sh ID [apply|rollback] : retires one MCP server from the live .env: drops the entry named ID from MCP_SERVERS
# and, for ID=nextcloud, also the MCP_SERVER_URL and MCP_NEXTCLOUD_ORIGINS lines (the Nextcloud connector retirement).
# No arguments beyond ID = DRY: prints what would change by KEY and ENTRY NAME only (never a value, a URL or a token).
#   apply     writes $A/config/.env.bak.mcp-retire-<ID> (0600, first apply only), then the new .env. Web must be recreated afterwards
#             (the release's normal recreate); this script never touches Docker.
#   rollback  puts the backed-up lines of the same keys back and leaves every other line (later flips) as it is.
# Env file: $CONF_APPDATA/config/.env from kit.conf, or ENV_FILE=<path> (tests). The live value is never echoed.
# Exit 0 done / dry shown, 64 refused (nothing changed), 1 a failed step.
set -euo pipefail
HERE=$(cd -- "$(dirname -- "$0")" && pwd)
ID=${1:-}; MODE=${2:-dry}
case "$ID" in ''|*[!a-z0-9_-]*) echo "retire_error=bad_server_id"; exit 64 ;; esac
case "$MODE" in dry|apply|rollback) ;; *) echo "retire_error=mode_must_be_dry_apply_or_rollback"; exit 64 ;; esac
if [ -z "${ENV_FILE:-}" ]; then
  . "$HERE/lib.sh"
  kit_conf "${KIT_CONF:-$HERE/kit.conf}" || exit 1
  ENV_FILE=${CONF_APPDATA:-/mnt/docker/appdata/cowork}/config/.env
fi
[ -r "$ENV_FILE" ] && [ -w "$ENV_FILE" ] || { echo "retire_error=env_unreadable"; exit 64; }
BAK="$ENV_FILE.bak.mcp-retire-$ID"
KEYS="MCP_SERVERS"
[ "$ID" = nextcloud ] && KEYS="MCP_SERVERS MCP_SERVER_URL MCP_NEXTCLOUD_ORIGINS"

# stdin: .env. stdout: the .env without the ID entry / the extra keys. stderr: "removed_entry=<name>" / "removed_key=<KEY>".
strip() {
  awk -v id="$ID" -v extra="$([ "$ID" = nextcloud ] && echo 1 || echo 0)" '
    function trim(s) { sub(/^[ \t]+/, "", s); sub(/[ \t\r]+$/, "", s); return s }
    {
      line = $0; l = $0; sub(/^[ \t]*(export[ \t]+)?/, "", l)
      if (match(l, /^MCP_SERVERS[ \t]*=/)) {
        v = trim(substr(l, RLENGTH + 1)); q = ""
        if (v ~ /^".*"$/ || v ~ /^\047.*\047$/) { q = substr(v, 1, 1); v = substr(v, 2, length(v) - 2) }
        n = split(v, a, ","); out = ""; kept = 0
        for (i = 1; i <= n; i++) {
          name = a[i]; sub(/\|.*/, "", name); name = trim(name)
          if (name == id) { print "removed_entry=" id > "/dev/stderr"; continue }
          out = (kept++ ? out "," : "") a[i]
        }
        if (kept == 0) { print "removed_key=MCP_SERVERS (no entry left)" > "/dev/stderr"; next }
        pre = line; sub(/MCP_SERVERS[ \t]*=.*/, "", pre); print pre "MCP_SERVERS=" q out q; next
      }
      if (extra == 1 && (match(l, /^MCP_SERVER_URL[ \t]*=/) || match(l, /^MCP_NEXTCLOUD_ORIGINS[ \t]*=/))) {
        k = l; sub(/[ \t]*=.*/, "", k); print "removed_key=" k > "/dev/stderr"; next
      }
      print line
    }'
}

case "$MODE" in
  dry|apply)
    NEW=$(mktemp "${ENV_FILE}.new.XXXXXX"); chmod 600 "$NEW"; trap 'rm -f "$NEW"' EXIT
    strip < "$ENV_FILE" > "$NEW" 2> "$NEW.log" || { rm -f "$NEW.log"; echo "retire_error=rewrite_failed"; exit 1; }
    cat "$NEW.log"; if [ -s "$NEW.log" ]; then changed=1; else changed=0; fi; rm -f "$NEW.log"
    if [ "$changed" = 0 ]; then echo "retire_note=nothing_to_retire (no $ID entry or key present)"; exit 0; fi
    if [ "$MODE" = dry ]; then echo "retire_dry=ok (run: $0 $ID apply, then recreate web)"; exit 0; fi
    [ -e "$BAK" ] || { cp -p "$ENV_FILE" "$BAK" && chmod 600 "$BAK"; }
    cat "$NEW" > "$ENV_FILE"; echo "retire_apply=done backup=$(basename "$BAK") (recreate web next)" ;;
  rollback)
    [ -r "$BAK" ] || { echo "retire_error=no_backup_to_roll_back_to"; exit 64; }
    TMP=$(mktemp "${ENV_FILE}.new.XXXXXX"); chmod 600 "$TMP"; trap 'rm -f "$TMP"' EXIT
    # Drop the current lines of the keys, then put the backup's lines of those keys back (original text, original order).
    awk -v keys="$KEYS" 'BEGIN { n = split(keys, k, " "); for (i = 1; i <= n; i++) want[k[i]] = 1 }
      { l = $0; sub(/^[ \t]*(export[ \t]+)?/, "", l); sub(/[ \t]*=.*/, "", l); if (!(l in want)) print }' "$ENV_FILE" > "$TMP"
    awk -v keys="$KEYS" 'BEGIN { n = split(keys, k, " "); for (i = 1; i <= n; i++) want[k[i]] = 1 }
      { l = $0; sub(/^[ \t]*(export[ \t]+)?/, "", l); sub(/[ \t]*=.*/, "", l); if (l in want) print }' "$BAK" >> "$TMP"
    cat "$TMP" > "$ENV_FILE"; echo "retire_rollback=done (keys: $KEYS; recreate web next)" ;;
esac
