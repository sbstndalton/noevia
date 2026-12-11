#!/bin/bash
# Tests env-retire-mcp.sh against a temporary .env (no Docker, no kit.conf). Run: bash tests/test-env-retire-mcp.sh
set -uo pipefail
HERE=$(cd -- "$(dirname -- "$0")" && pwd); S="$HERE/../env-retire-mcp.sh"
T=$(mktemp -d); trap 'rm -rf "$T"' EXIT; fail=0
ok() { if [ "$2" = "$3" ]; then echo "ok   $1"; else echo "FAIL $1: want [$3] got [$2]"; fail=1; fi; }
E="$T/.env"
cat > "$E" <<'EOF'
COWORK_VERSION=abc
MCP_SERVER_URL=http://nextcloud-mcp:8000/mcp
MCP_NEXTCLOUD_ORIGINS=https://drive.example.com
MCP_SERVERS="nextcloud|http://nextcloud-mcp:8000/mcp|nextcloud,tavily|https://mcp.tavily.com/mcp|bearer:TAVILY_API_KEY,noevia|http://127.0.0.1:8022/mcp|internal"
NOEVIA_RUST_MCP_CALLS=1
EOF
cp "$E" "$T/orig"
export ENV_FILE="$E"
out=$(bash "$S" nextcloud 2>&1); ok "dry names entry" "$(echo "$out" | grep -c 'removed_entry=nextcloud')" 1
ok "dry names both keys" "$(echo "$out" | grep -c 'removed_key=MCP_')" 2
ok "dry leaks no URL or token" "$(echo "$out" | grep -ciE 'http|TAVILY|drive.example')" 0
ok "dry changes nothing" "$(cmp -s "$E" "$T/orig" && echo same)" same
bash "$S" nextcloud apply > /dev/null 2>&1
ok "apply drops the two keys" "$(grep -cE '^MCP_(SERVER_URL|NEXTCLOUD_ORIGINS)=' "$E")" 0
ok "apply keeps tavily and noevia, drops nextcloud" "$(grep '^MCP_SERVERS=' "$E")" 'MCP_SERVERS="tavily|https://mcp.tavily.com/mcp|bearer:TAVILY_API_KEY,noevia|http://127.0.0.1:8022/mcp|internal"'
ok "apply keeps other lines" "$(grep -cE '^(COWORK_VERSION=abc|NOEVIA_RUST_MCP_CALLS=1)$' "$E")" 2
ok "backup is 0600" "$(stat -c %a "$E.bak.mcp-retire-nextcloud" 2>/dev/null || stat -f %Lp "$E.bak.mcp-retire-nextcloud")" 600
out=$(bash "$S" nextcloud 2>&1); ok "second run: nothing to retire" "$(echo "$out" | grep -c nothing_to_retire)" 1
echo 'LATER_FLIP=1' >> "$E"
bash "$S" nextcloud rollback > /dev/null 2>&1
ok "rollback restores the three keys" "$(grep -E '^MCP_' "$E" | sort | cmp -s - <(grep -E '^MCP_' "$T/orig" | sort) && echo same)" same
ok "rollback keeps a later change" "$(grep -c '^LATER_FLIP=1$' "$E")" 1
bash "$S" bad/id > /dev/null 2>&1; ok "bad id refused" "$?" 64
bash "$S" nextcloud rollback > /dev/null 2>&1; rm -f "$E.bak.mcp-retire-nextcloud"
bash "$S" nextcloud rollback > /dev/null 2>&1; ok "rollback without backup refused" "$?" 64
# only the last entry left: dropping it removes the key
printf 'MCP_SERVERS=nextcloud|http://x/mcp|nextcloud\nA=1\n' > "$E"
bash "$S" nextcloud apply > /dev/null 2>&1; ok "last entry removes the key" "$(grep -c '^MCP_SERVERS' "$E")" 0
exit $fail
