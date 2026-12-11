#!/usr/bin/env bash
# Offline check of the templates against the real pinned Hermes: two synthetic accounts, containers with NO network,
# no model call, nothing published. Proves auth refusal, isolation, the toolset limit, and backup/restore without
# keys. Everything it creates is under WORKDIR; its containers are removed on exit.
#   smoke-local.sh WORKDIR
. "$(dirname "$0")/lib.sh"
WORK=${1:?empty work directory}
mkdir -p "$WORK"; WORK=$(cd "$WORK" && pwd)
[ -z "$(ls -A "$WORK")" ] || die "$WORK is not empty"
! paused || die "paused"
export NOEVIA_HERMES_ROOT=$WORK/root NOEVIA_HERMES_PROJECT_PREFIX=nv-hermes-smoke
export NOEVIA_HERMES_MODEL=synthetic-model NOEVIA_HERMES_MODEL_BASE_URL=http://192.0.2.1:9/v1 NOEVIA_HERMES_CONTEXT_LENGTH=131072
export NOEVIA_HERMES_COMPOSE_OVERRIDE=$WORK/offline.yaml
unset NOEVIA_HERMES_CONF NOEVIA_HERMES_DIARY_MCP_URL
ROOT=$NOEVIA_HERMES_ROOT PROJECT_PREFIX=$NOEVIA_HERMES_PROJECT_PREFIX
printf 'services:\n  hermes:\n    network_mode: none\n    networks: !reset []\n    ports: !reset []\n    sysctls: !reset {}\n' > "$WORK/offline.yaml"

A=nv-$(openssl rand -hex 12) B=nv-$(openssl rand -hex 12)
for p in "$A" "$B"; do
  printf 'NV_PROFILE=%s\nNV_API_KEY=%s\nNV_MCP_SCOPE=nvs1.%s\n' "$p" "$(openssl rand -hex 32)" "$(openssl rand -hex 32)" > "$WORK/$p.bundle"
  "$HERE/provision.sh" --apply --bundle "$WORK/$p.bundle" >/dev/null
done

cleanup() { for p in "$A" "$B"; do [ -f "$ROOT/instances/$p/instance.vars" ] && compose "$p" down >/dev/null 2>&1; done; true; }
trap cleanup EXIT

PASS=0 FAILED=0
t() { if [ "$1" = "$2" ]; then PASS=$((PASS + 1)); say "ok    $3 ($2)"; else FAILED=$((FAILED + 1)); say "FAIL  $3: want $1 got $2"; fi; }
# req <instance> <METHOD> <path> <key or empty> [json body] -> "<status> <body>". The key travels on stdin.
req() {
  local cid; cid=$(docker ps -q --filter "label=com.docker.compose.project=$PROJECT_PREFIX-$1")
  printf '%s\n%s\n' "$4" "${5:-}" | docker exec -i "$cid" /venv/env/bin/python -I -c '
import sys, urllib.request, urllib.error
key, body = sys.stdin.readline().strip(), sys.stdin.readline().strip()
r = urllib.request.Request("http://127.0.0.1:8642" + sys.argv[2], method=sys.argv[1], data=body.encode() or None)
if key: r.add_header("Authorization", "Bearer " + key)
if body: r.add_header("Content-Type", "application/json")
try:
    with urllib.request.urlopen(r, timeout=20) as x: print(x.status, x.read().decode("utf-8", "replace").replace("\n", " "))
except urllib.error.HTTPError as e: print(e.code, "")
except Exception as e: print("000", type(e).__name__)' "$2" "$3"
}
code() { req "$@" | cut -d' ' -f1; }
start() {
  local p
  for p in "$A" "$B"; do
    compose "$p" up -d >/dev/null 2>&1
    for _ in $(seq 60); do [ "$(code "$p" GET "/p/$p/v1/capabilities" "$(profile_key "$p")")" = 200 ] && break; sleep 2; done
  done
}

start
KA=$(profile_key "$A") KB=$(profile_key "$B")
for p in "$A" "$B"; do t 200 "$(code "$p" GET "/p/$p/v1/capabilities" "$(profile_key "$p")")" "own key on own profile"; done
t 401 "$(code "$A" GET "/p/$A/v1/capabilities" "")" "no key: capabilities"
t 401 "$(code "$A" GET "/p/$A/api/sessions" "")" "no key: session list"
t 401 "$(code "$A" POST "/p/$A/api/sessions" "" '{}')" "no key: create session"
t 401 "$(code "$A" GET /api/sessions "")" "no key: default profile"
t 401 "$(code "$A" GET "/p/$A/api/sessions" "$KB")" "account B key on account A"
t 401 "$(code "$A" GET /api/sessions "$KA")" "account key on the default profile"
t 404 "$(code "$A" GET "/p/$B/api/sessions" "$KB")" "account B profile does not exist on A's instance"

created=$(req "$A" POST "/p/$A/api/sessions" "$KA" '{"title":"synthetic-smoke-session"}')
SID=$(grep -oE '"id": *"[^"]+"' <<<"$created" | head -1 | sed 's/.*: *"//;s/"$//')
t yes "$([ -n "$SID" ] && echo yes || echo no)" "A creates a session (status ${created%% *})"
t yes "$(req "$A" GET "/p/$A/api/sessions" "$KA" | grep -qF "$SID" && echo yes || echo no)" "A lists it"
t no "$(req "$B" GET "/p/$B/api/sessions" "$KB" | grep -qF "$SID" && echo yes || echo no)" "B does not list it"
t 404 "$(code "$B" GET "/p/$B/api/sessions/$SID" "$KB")" "B cannot read it by id"
t 404 "$(code "$B" GET "/p/$B/api/sessions/$SID/messages" "$KB")" "B cannot read its messages"

toolsets=$(req "$A" GET "/p/$A/v1/toolsets" "$KA" | cut -d' ' -f2-)
enabled=$(python3 -c '
import json, sys
d = json.loads(sys.argv[1]); d = d.get("data", d) if isinstance(d, dict) else d
print(",".join(sorted(x["name"] for x in d if x.get("enabled"))))' "$toolsets" 2>/dev/null || echo unreadable)
t "file,memory" "$enabled" "enabled toolsets in the account profile"
t no "$(docker inspect "$(docker ps -q --filter "label=com.docker.compose.project=$PROJECT_PREFIX-$A")" | grep -qF "$KA" && echo yes || echo no)" "key absent from docker inspect"

# The rules are read-only from inside the container; state, skills and the workspace are not.
digest() { (cd "$ROOT/instances/$A/policy" && find . -type f -print0 | sort -z | xargs -0 sha256sum | sha256sum); }
before=$(digest)
probes=$(docker exec -i "$(docker ps -q --filter "label=com.docker.compose.project=$PROJECT_PREFIX-$A")" \
  /venv/env/bin/python -I - "$A" < "$HERE/probe-readonly.py")
while read -r verdict what; do t ok "$verdict" "$what"; done <<<"$probes"
t "$before" "$(digest)" "policy files unchanged after the probes"
erofs=$({ grep -rhiE 'read-only file system|EROFS|Errno 30' "$ROOT"/instances/*/home/logs "$ROOT"/instances/*/home/profiles/*/logs 2>/dev/null || true
  for p in "$A" "$B"; do compose "$p" logs 2>/dev/null | grep -iE 'read-only file system|EROFS|Errno 30' || true; done; })
[ -z "$erofs" ] || printf '%s\n' "$erofs" | cut -c1-300 > "$WORK/readonly-errors.log"
t none "$([ -z "$erofs" ] && echo none || echo some)" "Hermes tried to write nothing it may not (see readonly-errors.log)"

for p in "$A" "$B"; do compose "$p" stop >/dev/null 2>&1; done
leaks=$({ grep -rlaF -e "$KA" -e "$KB" "$ROOT" 2>/dev/null || true; } | { grep -v '/\.env$' || true; } | wc -l | tr -d ' ')
t 0 "$leaks" "files other than .env that hold an account key"

"$HERE/backup.sh" --apply --plain-synthetic "$WORK/backup.tar.gz" >"$WORK/backup.log" 2>&1 && r=0 || r=$?
t 0 "$r" "plain backup passes the secret scan"
openssl rand -hex 32 > "$WORK/backup.pass"
NOEVIA_HERMES_BACKUP_KEY_FILE=$WORK/backup.pass "$HERE/backup.sh" --apply "$WORK/enc.tar.gz" >>"$WORK/backup.log" 2>&1 && r=0 || r=$?
t "0 no" "$r $([ -e "$WORK/enc.tar.gz" ] && echo yes || echo no)" "encrypted backup written, no plain copy left"
# The scanner must be able to fail: an archive made without exclusions has to be rejected.
tar -czf "$WORK/leaky.tar.gz" -C "$ROOT" instances
"$HERE/check-backup-secrets.sh" "$WORK/leaky.tar.gz" "$ROOT/instances/$A/policy/profile/.env" >/dev/null 2>&1 && r=0 || r=$?
t 1 "$r" "scanner rejects an archive with keys"
rm -f "$WORK/leaky.tar.gz"

cleanup
NOEVIA_HERMES_BACKUP_KEY_FILE=$WORK/backup.pass "$HERE/restore.sh" --apply "$WORK/enc.tar.gz.gpg" "$WORK/restored" >/dev/null
t 0 "$(find "$WORK/restored" -name .env | wc -l | tr -d ' ')" "restored tree holds no .env"
ROOT=$WORK/restored; export NOEVIA_HERMES_ROOT=$ROOT
for p in "$A" "$B"; do "$HERE/provision.sh" --apply --bundle "$WORK/$p.bundle" >/dev/null; done
start
t yes "$(req "$A" GET "/p/$A/api/sessions" "$(profile_key "$A")" | grep -qF "$SID" && echo yes || echo no)" "A's session is back after restore + re-provision"
t 401 "$(code "$A" GET "/p/$A/api/sessions" "")" "restored instance still refuses without a key"

# The pause watchdog must stop running instances when the pause file appears.
export NOEVIA_PAUSE_FILE=$WORK/PAUSED
"$HERE/stage.sh" watch >"$WORK/watchdog.log" 2>&1 &
watcher=$!
: > "$NOEVIA_PAUSE_FILE"
for _ in $(seq 30); do running "$A" || running "$B" || break; sleep 2; done
kill "$watcher" 2>/dev/null || true
t no "$({ running "$A" || running "$B"; } && echo yes || echo no)" "pause file stops every instance"

say "passed $PASS, failed $FAILED"
[ "$FAILED" = 0 ]
