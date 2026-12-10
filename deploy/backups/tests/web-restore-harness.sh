#!/usr/bin/env bash
# Real restore of the web state, secrets included (sbstndalton/noevia#3586, test group 2).
#
# A synthetic web state is built and run in the REAL web image, an owner account is made, a fake
# provider key is stored through the API (the server seals it with secrets.key). The state is tarred
# the way the backup plugin lays out a set, age-encrypted (ENCRYPT_CMD or the fallback), then
# restored exactly like the owner runbook (cat X.age | age -d -i ID | tar -I zstd -x, and listed with tar -I zstd -tf). A fresh
# container on the restored state must accept the restored UI_AUTH_TOKEN, refuse a wrong one and
# open (unseal) the provider key with the restored secrets.key.
#
# Usage: bash web-restore-harness.sh <workdir> <identity-file> <recipients-file>
#   ENCRYPT_CMD  optional: run as `$ENCRYPT_CMD <set-dir> <container-name>`; must leave
#                <set-dir>/<container-name>.tar.zst.age. AGE and AGE_RECIPIENTS_FILE are exported
#                for it. Unset: `age -R <recipients-file> -o X.age X && rm X`.
#   WEB_IMAGE    optional: default the newest local cowork-web:<40-hex>.
#   AGE          optional: the age binary (default: age on PATH). AGE_KEYGEN: default the
#                age-keygen next to AGE, else on PATH.
#   SET_CONTAINER optional: the container name inside the set (default noevia-web).
#   READY_WAIT   optional: seconds to wait for each container (default 120).
#
# Synthetic values only. Nothing secret is printed: tokens, keys and passwords are compared inside
# this script. Containers run with --network none (no egress), no published ports, as the calling
# user, all capabilities dropped; they are reached with `docker exec` (as deploy/tools/
# candidate-boot.sh does). Both containers are removed on exit. Everything else stays in <workdir>,
# which the caller deletes.
set -uo pipefail

if [ "$#" -ne 3 ]; then
  echo "usage: web-restore-harness.sh <workdir> <identity-file> <recipients-file>" >&2
  exit 2
fi
umask 077
W="$1"; IDENT="$2"; RECIP="$3"
for f in "$IDENT" "$RECIP"; do
  [ -r "$f" ] || { echo "web-restore: cannot read $f" >&2; exit 2; }
done
mkdir -p "$W" || exit 2
W="$(cd "$W" && pwd)"
IDENT="$(cd "$(dirname "$IDENT")" && pwd)/$(basename "$IDENT")"
RECIP="$(cd "$(dirname "$RECIP")" && pwd)/$(basename "$RECIP")"
# Nothing of ours goes to /dev/shm or the system temp directory.
mkdir -p "$W/tmp"; export TMPDIR="$W/tmp"

AGE="${AGE:-age}"
command -v "$AGE" >/dev/null 2>&1 || { echo "web-restore: no age binary ($AGE)" >&2; exit 2; }
AGE="$(command -v "$AGE")"
if [ -z "${AGE_KEYGEN:-}" ]; then
  if [ -x "$(dirname "$AGE")/age-keygen" ]; then AGE_KEYGEN="$(dirname "$AGE")/age-keygen"; else AGE_KEYGEN=age-keygen; fi
fi
for t in docker jq zstd tar sha256sum "$AGE_KEYGEN"; do
  command -v "$t" >/dev/null 2>&1 || { echo "web-restore: missing tool $t" >&2; exit 2; }
done

if [ -z "${WEB_IMAGE:-}" ]; then
  WEB_IMAGE="$(docker images --format '{{.Repository}}:{{.Tag}}' cowork-web 2>/dev/null \
    | grep -E '^cowork-web:[0-9a-f]{40}$' \
    | while read -r img; do printf '%s %s\n' "$(docker image inspect -f '{{.Created}}' "$img")" "$img"; done \
    | sort -r | head -n1 | cut -d' ' -f2)"
fi
[ -n "$WEB_IMAGE" ] || { echo "web-restore: no cowork-web:<sha> image found; set WEB_IMAGE" >&2; exit 2; }
READY_WAIT="${READY_WAIT:-120}"
[[ "$READY_WAIT" =~ ^[0-9]{1,5}$ ]] || { echo "web-restore: READY_WAIT must be whole seconds" >&2; exit 2; }
CNAME="${SET_CONTAINER:-noevia-web}"
[[ "$CNAME" =~ ^[A-Za-z0-9][A-Za-z0-9_.-]*$ ]] || { echo "web-restore: bad SET_CONTAINER" >&2; exit 2; }

start_s=$(date +%s)
hex() { head -c "$1" /dev/urandom | od -An -tx1 | tr -d ' \n'; }
run_id="$(date +%s)-$$-$(hex 3)"
CA="qa-crypt3586-a-$run_id"
CB="qa-crypt3586-b-$run_id"
PASS=0; FAILN=0; DONE=0
ok() { echo "ok - $1"; PASS=$((PASS + 1)); }
bad() { echo "FAIL - $1"; FAILN=$((FAILN + 1)); }
check() { local what="$1"; shift; if "$@"; then ok "$what"; else bad "$what"; fi; }
summary() {
  [ "$DONE" = 1 ] && return
  DONE=1
  echo "# image $WEB_IMAGE, elapsed $(( $(date +%s) - start_s ))s"
  echo "web-restore: $PASS passed, $FAILN failed"
}
cleanup() {
  docker rm -f "$CA" "$CB" >/dev/null 2>&1 || true
  summary
}
trap cleanup EXIT
trap 'exit 130' INT TERM
fatal() { bad "$1"; echo "# stopping: later checks depend on this one"; exit 1; }

# One HTTP request inside a container. The request (headers, body: possibly secret) goes in on
# stdin as JSON, never on a command line; the answer comes back as {"status":N,"body":"..."}.
REQ_JS='const http=require("http");let d="";process.stdin.on("data",c=>d+=c).on("end",()=>{const q=JSON.parse(d);const b=q.body===undefined?null:Buffer.from(JSON.stringify(q.body));const h=Object.assign({origin:"http://127.0.0.1:8021"},q.headers||{});if(b){h["content-type"]="application/json";h["content-length"]=b.length}const r=http.request({host:"127.0.0.1",port:8021,path:q.path,method:q.method||"GET",headers:h,timeout:20000},res=>{let o="";res.setEncoding("utf8");res.on("data",c=>o+=c).on("end",()=>process.stdout.write(JSON.stringify({status:res.statusCode,body:o})))});r.on("timeout",()=>r.destroy(new Error("timeout")));r.on("error",e=>process.stdout.write(JSON.stringify({status:0,body:String(e.message)})));if(b)r.write(b);r.end()})'
# req <container> <request-json>  -> prints the answer JSON (callers keep it in a variable).
req() { printf '%s' "$2" | docker exec -i "$1" node -e "$REQ_JS" 2>/dev/null || echo '{"status":0,"body":""}'; }
status_of() { jq -r '.status' <<<"$1" 2>/dev/null; }
body_of() { jq -r '.body' <<<"$1" 2>/dev/null; }

# start_web <name> <ui-data dir> <env file>
start_web() {
  docker run -d --name "$1" --network none --user "$(id -u):$(id -g)" \
    --cap-drop ALL --security-opt no-new-privileges --read-only \
    --cpus 2 --memory 3g --pids-limit 512 \
    --tmpfs /tmp:size=64m,mode=1777 \
    -v "$2:/data/ui-data" \
    -e HOME=/tmp -e UI_DATA_DIR=/data/ui-data -e UI_PORT=8021 -e NOEVIA_FRONT=rust \
    --env-file "$3" \
    "$WEB_IMAGE" >/dev/null 2>&1
}
wait_ready() {
  local deadline=$(( $(date +%s) + READY_WAIT )) a
  while :; do
    [ "$(docker inspect -f '{{.State.Running}}' "$1" 2>/dev/null || echo false)" = true ] || return 1
    a="$(req "$1" '{"path":"/api/ready"}')"
    if [ "$(status_of "$a")" = 200 ] && body_of "$a" | jq -e '.ready == true' >/dev/null 2>&1; then return 0; fi
    [ "$(date +%s)" -lt "$deadline" ] || return 1
    sleep 2
  done
}
# bearer_req <container> <token-file> <method> <path> [body-json]: the token is read from a file
# into the request JSON by jq (env, not argv).
bearer_req() {
  local tok r
  tok="$(cat "$2")"
  r="$(TOK="$tok" M="$3" P="$4" B="${5:-null}" jq -nc '{method:env.M, path:env.P, headers:{authorization:("Bearer "+env.TOK)}} + (if env.B=="null" then {} else {body:(env.B|fromjson)} end)')"
  unset tok
  req "$1" "$r"
}

# --------------------------------------------------------------------------------------------
# 1. The synthetic web state. state/ is what the backup holds: ui-data/ (the volume mounted at
# UI_DATA_DIR, with secrets.key: 32 raw random bytes, as server-auth secrets.rs loads it) and
# web.env (the deployment's compose inputs for this service, where UI_AUTH_TOKEN lives).
# qa-private/ holds what only the harness knows (the fake provider key, the owner password); it is
# not part of the backup.
STATE="$W/state"; PRIV="$W/qa-private"; SETDIR="$W/set/ab_20261208_120000"; RESTORED="$W/restored"
rm -rf "$STATE" "$PRIV" "$W/set" "$RESTORED"
mkdir -p "$STATE/ui-data" "$PRIV" "$SETDIR" "$RESTORED"
head -c 32 /dev/urandom > "$STATE/ui-data/secrets.key"
key_sha_before="$(sha256sum < "$STATE/ui-data/secrets.key")"
printf 'qa-fake-3586-%s' "$(hex 24)" > "$PRIV/ui-token"
printf 'qa-fake-3586-provider-%s' "$(hex 24)" > "$PRIV/provider-key"
printf 'qa-fake-3586-password-%s' "$(hex 16)" > "$PRIV/owner-password"
printf 'qa-fake-3586-wrong-%s' "$(hex 24)" > "$PRIV/wrong-token"
{
  printf 'UI_AUTH_TOKEN=%s\n' "$(cat "$PRIV/ui-token")"
  # The token signs in as the oldest admin only with the legacy bearer on (server-auth identity.rs).
  printf 'LEGACY_AUTH_COMPAT=true\n'
  printf 'PUBLIC_ORIGIN=http://127.0.0.1:8021\n'
  printf 'DIARY_AUTH_TOKEN=qa-fake-3586-diary-%s\n' "$(hex 16)"
} > "$STATE/web.env"
ok "synthetic state built (secrets.key 32 random bytes, web.env with UI_AUTH_TOKEN)"

# --------------------------------------------------------------------------------------------
# 2. Container A: set up the owner, store the provider key through the API, stop.
start_web "$CA" "$STATE/ui-data" "$STATE/web.env" || fatal "container A starts from $WEB_IMAGE"
wait_ready "$CA" || fatal "container A ready (/api/ready) within ${READY_WAIT}s"
ok "container A ready (/api/ready, --network none)"

for _ in $(seq 1 30); do [ -s "$STATE/ui-data/first-run-setup-code" ] && break; sleep 1; done
[ -s "$STATE/ui-data/first-run-setup-code" ] || fatal "first-run setup code written"
setup_req="$(CODE="$(tr -d '\n' < "$STATE/ui-data/first-run-setup-code")" PW="$(cat "$PRIV/owner-password")" \
  jq -nc '{method:"POST", path:"/api/setup/complete", body:{setupCode:env.CODE, username:"qa-owner", password:env.PW, diaryEnabled:false}}')"
a="$(req "$CA" "$setup_req")"; unset setup_req
check "A: first-run setup makes the admin qa-owner (POST /api/setup/complete -> 201)" test "$(status_of "$a")" = 201

a="$(bearer_req "$CA" "$PRIV/ui-token" GET /api/auth/session)"
check "A: UI_AUTH_TOKEN bearer is signed in as qa-owner (GET /api/auth/session)" \
  test "$(body_of "$a" | jq -r '.. | objects | select(has("username")) | .username' 2>/dev/null | head -n1)" = qa-owner

pbody="$(KEY="$(cat "$PRIV/provider-key")" jq -nc '{label:"qa-crypt3586 stub", baseUrl:"http://127.0.0.1:18999/v1", apiKey:env.KEY, defaultModel:"qa-stub-model"}')"
a="$(bearer_req "$CA" "$PRIV/ui-token" POST /api/providers "$pbody")"; unset pbody
PID="$(body_of "$a" | jq -r '.id // empty' 2>/dev/null)"
s="$(status_of "$a")"
if [[ "$s" =~ ^20[01]$ ]] && [[ "$PID" =~ ^prov- ]]; then ok "A: fake provider key stored (POST /api/providers -> $s)"; else fatal "A: fake provider key stored (POST /api/providers -> ${s:-none})"; fi

docker stop -t 30 "$CA" >/dev/null 2>&1
check "A: stopped cleanly" test "$(docker inspect -f '{{.State.Running}}' "$CA" 2>/dev/null)" = false
docker rm -f "$CA" >/dev/null 2>&1

check "A: secrets.key unchanged by the server (it used ours)" test "$(sha256sum < "$STATE/ui-data/secrets.key")" = "$key_sha_before"
sealed_files="$(grep -rlF '"apiKey"' "$STATE/ui-data" 2>/dev/null | grep -c 'providers\.json$')"
check "A: a providers.json with the key exists in the state ($sealed_files file)" test "$sealed_files" -ge 1
plain_hits="$(grep -rlF -f "$PRIV/provider-key" "$STATE" 2>/dev/null | wc -l)"
check "A: no state file holds the fake provider key in plain text ($plain_hits files)" test "$plain_hits" -eq 0
sealed_ok="$(grep -rlF '"apiKey"' "$STATE/ui-data" 2>/dev/null | grep 'providers\.json$' | while read -r f; do
  jq -r --arg id "$PID" '.. | objects | select(.id? == $id) | .apiKey | if type=="string" and startswith("enc:") then "sealed" else "plain" end' "$f" 2>/dev/null; done | sort -u)"
check "A: the stored apiKey is a sealed envelope (enc:...)" test "$sealed_ok" = sealed

# --------------------------------------------------------------------------------------------
# 3. The set, as the backup plugin lays it out, then the encrypt step.
TAR="$SETDIR/$CNAME.tar.zst"; AGEF="$TAR.age"
tar -I 'zstd -q -3' -cf "$TAR" -C "$STATE" . || fatal "tar -I zstd of the state"
tar_sha="$(sha256sum < "$TAR" | cut -d' ' -f1)"
ok "set written ($(basename "$SETDIR")/$CNAME.tar.zst, $(stat -c %s "$TAR") bytes)"
export AGE AGE_RECIPIENTS_FILE="$RECIP"
if [ -n "${ENCRYPT_CMD:-}" ]; then
  how="ENCRYPT_CMD"
  bash -c "$ENCRYPT_CMD \"\$1\" \"\$2\"" encrypt "$SETDIR" "$CNAME"; rc=$?
else
  how="fallback age -R"
  "$AGE" -R "$RECIP" -o "$AGEF" "$TAR" && rm -f "$TAR"; rc=$?
fi
check "encrypt step ($how) exits 0" test "$rc" = 0
[ -s "$AGEF" ] || fatal "$CNAME.tar.zst.age exists"
check "$CNAME.tar.zst.age starts with the line age-encryption.org/v1" test "$(head -n1 "$AGEF")" = "age-encryption.org/v1"
stanzas="$(LC_ALL=C sed -n '2,/^---/p' "$AGEF" 2>/dev/null | LC_ALL=C grep -a '^-> ' | awk '{print $2}' | sort -u | tr '\n' ' ')"
if grep -q '^age1pq1' "$RECIP"; then
  check "age header uses post-quantum stanzas (types: ${stanzas% })" bash -c '[[ " $1" == *" mlkem768x25519 "* ]]' _ "$stanzas"
else
  echo "# recipients are not age1pq1; header stanza types: ${stanzas% }"
fi
if [ -e "$TAR" ]; then
  if [ "$how" = ENCRYPT_CMD ]; then ok "plaintext $CNAME.tar.zst: KEPT by ENCRYPT_CMD (reported, not a failure)"
  else bad "plaintext $CNAME.tar.zst removed after encryption"; fi
else
  ok "plaintext $CNAME.tar.zst removed after encryption ($how)"
fi
leak=0
for f in ui-token provider-key; do LC_ALL=C grep -qaF -f "$PRIV/$f" "$AGEF" && leak=$((leak + 1)); done
check "the .age file holds neither the token nor the provider key in plain text" test "$leak" = 0

# --------------------------------------------------------------------------------------------
# 4. Restore exactly like the owner runbook, and the wrong identity.
dec_sha="$("$AGE" -d -i "$IDENT" "$AGEF" 2>/dev/null | sha256sum | cut -d' ' -f1)"
check "decrypted stream is byte-identical to the tar (sha256)" test "$dec_sha" = "$tar_sha"
cat "$AGEF" | "$AGE" -d -i "$IDENT" | tar -I zstd -x -C "$RESTORED"
check "restore pipeline (cat X.age | age -d -i ID | tar -I zstd -x) exits 0" test "${PIPESTATUS[*]}" = "0 0 0"
check "diff -r original state vs restored: equal" diff -r -q "$STATE" "$RESTORED"
# The runbook's listing command, on the decrypted archive: it must list exactly the state that went in.
exp_list="$(cd "$STATE" && find . | LC_ALL=C sort)"
"$AGE" -d -i "$IDENT" -o "$W/dec.tar.zst" "$AGEF" 2>/dev/null
got_list="$(tar -I zstd -tf "$W/dec.tar.zst" 2>/dev/null | sed 's|/$||' | LC_ALL=C sort)"; rm -f "$W/dec.tar.zst"
check "tar -I zstd -tf on the decrypted archive lists exactly the state (the runbook's listing command)" test -n "$got_list" -a "$got_list" = "$exp_list"
"$AGE_KEYGEN" -pq -o "$W/wrong-identity.txt" >/dev/null 2>&1
rm -f "$W/wrong-out"
"$AGE" -d -i "$W/wrong-identity.txt" -o "$W/wrong-out" "$AGEF" >/dev/null 2>&1; wrong_rc=$?
check "wrong identity: age -d exits non-zero (rc $wrong_rc)" test "$wrong_rc" -ne 0
check "wrong identity: no output file written" test ! -e "$W/wrong-out"

# --------------------------------------------------------------------------------------------
# 5. Container B on the RESTORED state. Every credential is read from the restored copy.
RTOK="$W/tmp/restored-token"
sed -n 's/^UI_AUTH_TOKEN=//p' "$RESTORED/web.env" > "$RTOK"
check "restored web.env carries a UI_AUTH_TOKEN" test -s "$RTOK"
start_web "$CB" "$RESTORED/ui-data" "$RESTORED/web.env" || fatal "container B starts on the restored state"
wait_ready "$CB" || fatal "container B ready (/api/ready) within ${READY_WAIT}s"
ok "container B ready on the restored state (--network none)"

a="$(bearer_req "$CB" "$RTOK" GET /api/auth/session)"
check "B: restored UI_AUTH_TOKEN signs in as qa-owner (GET /api/auth/session)" \
  test "$(body_of "$a" | jq -r '.. | objects | select(has("username")) | .username' 2>/dev/null | head -n1)" = qa-owner
a="$(bearer_req "$CB" "$PRIV/wrong-token" GET /api/auth/session)"
check "B: a wrong token is not signed in (GET /api/auth/session)" \
  test -z "$(body_of "$a" | jq -r '.. | objects | select(has("username")) | .username' 2>/dev/null | head -n1)"
a="$(bearer_req "$CB" "$PRIV/wrong-token" GET /api/providers)"
check "B: a wrong token is refused on GET /api/providers (401)" test "$(status_of "$a")" = 401

# "Unseals", two independent proofs:
# (a) GET /api/providers opens every stored key to build its listing: a key no configured
#     secrets.key opens is listed keyUnreadable:true and unmasked (provider_routes.rs open_key);
#     an opened one shows its last four characters. So keyUnreadable false and a mask equal to the
#     fake key's tail means the restored secrets.key opened the sealed envelope.
# (b) Byte-for-byte: a stub OpenAI-style server runs INSIDE container B (its own network namespace;
#     --network none keeps it off every real network) on the row's address 127.0.0.1:18999. GET
#     /api/providers/<id>/models makes the server fetch <base>/v1/models with the stored key as a
#     bearer (provider_models_routes.rs). The stub records only sha256 of the Authorization header,
#     which must equal sha256("Bearer <fake key>"). The key itself is never written or printed.
a="$(bearer_req "$CB" "$RTOK" GET /api/providers)"
check "B: GET /api/providers with the restored token -> 200" test "$(status_of "$a")" = 200
row="$(body_of "$a" | jq -c --arg id "$PID" '[.. | objects | select(.id? == $id)][0] // empty' 2>/dev/null)"
check "B: the restored provider row is listed" test -n "$row"
check "B: the provider key is readable (keyUnreadable is not true)" test "$(jq -r '.keyUnreadable // false' <<<"$row" 2>/dev/null)" = false
key="$(cat "$PRIV/provider-key")"
check "B: apiKeyMasked equals the fake key's last four characters" test "$(jq -r '.apiKeyMasked // ""' <<<"$row" 2>/dev/null)" = "…${key: -4}"
expect_auth="$(printf 'Bearer %s' "$key" | sha256sum | cut -d' ' -f1)"; unset key

STUB_JS='const http=require("http"),fs=require("fs"),crypto=require("crypto");http.createServer((q,s)=>{const a=q.headers.authorization||"";fs.writeFileSync("/tmp/qa-stub-auth",crypto.createHash("sha256").update(a).digest("hex")+" "+q.method+" "+q.url+"\n",{flag:"a"});s.writeHead(200,{"content-type":"application/json"});s.end(JSON.stringify({object:"list",data:[{id:"qa-stub-model",object:"model"}]}))}).listen(18999,"127.0.0.1",()=>fs.writeFileSync("/tmp/qa-stub-ready","1"))'
docker exec -d "$CB" node -e "$STUB_JS" >/dev/null 2>&1
for _ in $(seq 1 20); do docker exec "$CB" test -e /tmp/qa-stub-ready 2>/dev/null && break; sleep 0.5; done
check "B: stub provider listening inside container B" docker exec "$CB" test -e /tmp/qa-stub-ready
a="$(bearer_req "$CB" "$RTOK" GET "/api/providers/$PID/models?refresh=1")"
check "B: GET /api/providers/<id>/models -> 200 listing the stub's model" \
  bash -c '[ "$(jq -r .status <<<"$1")" = 200 ] && jq -r .body <<<"$1" | grep -qF qa-stub-model' _ "$a"
got="$(docker exec "$CB" sh -c 'grep " GET /v1/models" /tmp/qa-stub-auth 2>/dev/null | tail -n1 | cut -d" " -f1')"
check "B: the stub received Authorization: Bearer <fake key> (sha256 match): the key unsealed" test "$got" = "$expect_auth"

docker rm -f "$CB" >/dev/null 2>&1
rm -f "$RTOK"
exit $(( FAILN > 0 ? 1 : 0 ))
