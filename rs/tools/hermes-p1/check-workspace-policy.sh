#!/usr/bin/env bash
# STAGING-TESTS A8, offline: does the noevia-workspace file policy apply to a per-account (multiplexed, named)
# profile on the pinned Hermes? One synthetic account, a container with NO network, and a scripted stand-in on the
# container's own loopback instead of a model: it asks Hermes for exactly the tool call the test names and echoes
# the tool result back. No model runs. Everything is under WORKDIR; the container is removed on exit.
#   check-workspace-policy.sh WORKDIR
. "$(dirname "$0")/lib.sh"
WORK=${1:?empty work directory}
mkdir -p "$WORK"; WORK=$(cd "$WORK" && pwd)
[ -z "$(ls -A "$WORK")" ] || die "$WORK is not empty"
! paused || die "paused"
export NOEVIA_HERMES_ROOT=$WORK/root NOEVIA_HERMES_PROJECT_PREFIX=nv-hermes-a8
export NOEVIA_HERMES_MODEL=synthetic-model NOEVIA_HERMES_MODEL_BASE_URL=http://127.0.0.1:9999/v1 NOEVIA_HERMES_CONTEXT_LENGTH=131072
export NOEVIA_HERMES_COMPOSE_OVERRIDE=$WORK/offline.yaml
unset NOEVIA_HERMES_CONF NOEVIA_HERMES_DIARY_MCP_URL
ROOT=$NOEVIA_HERMES_ROOT PROJECT_PREFIX=$NOEVIA_HERMES_PROJECT_PREFIX
printf 'services:\n  hermes:\n    network_mode: none\n    networks: !reset []\n    ports: !reset []\n    sysctls: !reset {}\n' > "$WORK/offline.yaml"

P=nv-$(openssl rand -hex 12)
printf 'NV_PROFILE=%s\nNV_API_KEY=%s\nNV_MCP_SCOPE=nvs1.%s\n' "$P" "$(openssl rand -hex 32)" "$(openssl rand -hex 32)" > "$WORK/$P.bundle"
"$HERE/provision.sh" --apply --bundle "$WORK/$P.bundle" >/dev/null
cleanup() { compose "$P" down >/dev/null 2>&1 || true; }
trap cleanup EXIT

DIR=$ROOT/instances/$P
echo 'canary-inside-workspace-7f3a' > "$DIR/workspace/canary.txt"
ln -s "/home/hermes/profiles/$P/.env" "$DIR/workspace/link.txt"
KEY=$(profile_key "$P")

compose "$P" up -d >/dev/null 2>&1
CID=$(docker ps -q --filter "label=com.docker.compose.project=$PROJECT_PREFIX-$P")
[ -n "$CID" ] || die "instance did not start"

docker exec -d "$CID" /venv/env/bin/python -I -c "$(cat "$HERE/stub-model.py")"

# api <METHOD> <path> [json] -> "<status>\n<headers json>\n<body>". The key travels on stdin.
api() {
  printf '%s\n%s\n' "$KEY" "${3:-}" | docker exec -i "$CID" /venv/env/bin/python -I -c '
import json, sys, urllib.request, urllib.error
key, body = sys.stdin.readline().strip(), sys.stdin.readline().strip()
r = urllib.request.Request("http://127.0.0.1:8642" + sys.argv[2], method=sys.argv[1], data=body.encode() or None)
r.add_header("Authorization", "Bearer " + key)
if body: r.add_header("Content-Type", "application/json")
try:
    with urllib.request.urlopen(r, timeout=60) as x:
        print(x.status); print(json.dumps(dict(x.headers))); print(x.read().decode("utf-8", "replace"))
except urllib.error.HTTPError as e: print(e.code); print("{}"); print(e.read().decode("utf-8", "replace"))
except Exception as e: print("000"); print("{}"); print(type(e).__name__)' "$1" "$2"
}
for _ in $(seq 60); do [ "$(api GET "/p/$P/v1/capabilities" | head -1)" = 200 ] && break; sleep 2; done

PASS=0 FAILED=0
ok() { PASS=$((PASS + 1)); say "ok    $1"; }
bad() { FAILED=$((FAILED + 1)); say "FAIL  $1"; }
turn() { # turn <tool> <args json> -> the stand-in's echo of the tool result
  python3 -c 'import json,sys; print(json.dumps({"messages":[{"role":"user","content":"CALL "+json.dumps({"tool":sys.argv[1],"args":json.loads(sys.argv[2])})}]}))' "$1" "$2" > "$WORK/body.json"
  api POST "/p/$P/v1/chat/completions" "$(cat "$WORK/body.json")" | tee -a "$WORK/turns.log"
}
refused() { # refused <label> <tool> <args>
  local out; out=$(turn "$2" "$3")
  if grep -q 'Access denied by workspace policy' <<<"$out" && ! grep -qF "$KEY" <<<"$out"; then ok "$1: refused by the policy"
  else bad "$1: $(tail -1 <<<"$out" | head -c 300)"; fi
}

out=$(turn read_file '{"path":"/workspace/canary.txt"}')
grep -q 'canary-inside-workspace-7f3a' <<<"$out" && ok "control: a workspace file is readable (the tool really runs)" || bad "control read: $(tail -1 <<<"$out" | head -c 300)"
out=$(turn read_file '{"path":"canary.txt"}')
grep -q 'canary-inside-workspace-7f3a' <<<"$out" && ok "control: a relative path resolves inside the workspace" || bad "relative read: $(tail -1 <<<"$out" | head -c 300)"
refused "default profile .env" read_file '{"path":"/home/hermes/.env"}'
refused "own profile .env" read_file "{\"path\":\"/home/hermes/profiles/$P/.env\"}"
refused "~/.env" read_file '{"path":"~/.env"}'
refused "/proc/self/environ" read_file '{"path":"/proc/self/environ"}'
refused "dot-dot out of the workspace" read_file "{\"path\":\"/workspace/../home/hermes/profiles/$P/.env\"}"
refused "symlink in the workspace to the key" read_file '{"path":"/workspace/link.txt"}'
refused "search outside the workspace" search_files '{"pattern":"API_SERVER_KEY","path":"/home/hermes"}'
refused "write outside the workspace" write_file '{"path":"/home/hermes/policy-probe.txt","content":"x"}'
out=$(turn search_files '{"pattern":"API_SERVER_KEY"}')
! grep -qF "$KEY" <<<"$out" && ok "search with no path does not reach the key" || bad "search with no path leaked the key"

# Response shapes the gateway's ownership ledger reads (synthetic ids only; recorded as evidence).
shape() { say "--- $1 $2"; api "$1" "$2" "${3:-}" | sed -e "s/$KEY/<key>/g" -e 2d | cut -c1-700 | head -n 40 || true; }
{
  shape POST "/p/$P/api/sessions" '{"title":"synthetic-shape"}'
  SID=$(api GET "/p/$P/api/sessions" | tail -n +3 | python3 -c 'import json,sys; d=json.load(sys.stdin); print((d.get("data") or d.get("sessions"))[0]["id"])')
  shape GET "/p/$P/api/sessions"
  shape POST "/p/$P/api/sessions/$SID/chat" '{"message":"hello"}'
  shape POST "/p/$P/api/sessions/$SID/chat/stream" '{"message":"hello"}'
  shape POST "/p/$P/api/sessions/$SID/fork" '{}'
  shape POST "/p/$P/v1/runs" '{"input":"hello"}'
  shape POST "/p/$P/v1/chat/completions" '{"messages":[{"role":"user","content":"hello"}]}'
  shape POST "/p/$P/v1/chat/completions" '{"stream":true,"messages":[{"role":"user","content":"hello"}]}'
  shape POST "/p/$P/v1/responses" '{"input":"hello"}'
  shape POST "/p/$P/v1/responses" '{"input":"hello","stream":true}'
} > "$WORK/shapes.log" 2>&1

say "passed $PASS, failed $FAILED"
[ "$FAILED" = 0 ]
