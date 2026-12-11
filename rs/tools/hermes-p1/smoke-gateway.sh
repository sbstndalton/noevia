#!/usr/bin/env bash
# The real gateway against real pinned Hermes instances, offline: two synthetic accounts, each instance on a Docker
# network with no way out, a scripted stand-in instead of a model, a synthetic cowork.db, and the gateway on this
# host's loopback. No model runs, nothing is published. Everything is under WORKDIR; containers are removed on exit.
#   smoke-gateway.sh WORKDIR BINDIR     (BINDIR holds the built hermes-gateway and hermes-derive)
. "$(dirname "$0")/lib.sh"
WORK=${1:?empty work directory} BIN=${2:?directory with the built binaries}
mkdir -p "$WORK"; WORK=$(cd "$WORK" && pwd); BIN=$(cd "$BIN" && pwd)
[ -z "$(ls -A "$WORK")" ] || die "$WORK is not empty"
! paused || die "paused"
export NOEVIA_HERMES_ROOT=$WORK/root NOEVIA_HERMES_PROJECT_PREFIX=nv-hermes-gw
export NOEVIA_HERMES_MODEL=synthetic-model NOEVIA_HERMES_MODEL_BASE_URL=http://127.0.0.1:9999/v1 NOEVIA_HERMES_CONTEXT_LENGTH=131072
export NOEVIA_HERMES_COMPOSE_OVERRIDE=$WORK/internal.yaml
unset NOEVIA_HERMES_CONF NOEVIA_HERMES_DIARY_MCP_URL
ROOT=$NOEVIA_HERMES_ROOT PROJECT_PREFIX=$NOEVIA_HERMES_PROJECT_PREFIX
# internal: this host can reach the container, the container can reach nothing.
printf 'services:\n  hermes:\n    ports: !reset []\nnetworks:\n  default:\n    internal: true\n' > "$WORK/internal.yaml"

for f in scope upstream; do openssl rand -hex 32 > "$WORK/$f.key"; chmod 600 "$WORK/$f.key"; done
mkdir -p "$WORK/data" "$WORK/state"; chmod 700 "$WORK/state"
PROFILES=()
for account in qa-hermes-a qa-hermes-b; do
  "$BIN/hermes-derive" --scope-secret-file "$WORK/scope.key" --upstream-secret-file "$WORK/upstream.key" \
    --account "$account" --out "$WORK/$account.bundle" >/dev/null
  PROFILES+=("$(sed -n 's/^NV_PROFILE=//p' "$WORK/$account.bundle")")
  "$HERE/provision.sh" --apply --bundle "$WORK/$account.bundle" >/dev/null
  rm -f "${WORK:?}/${account:?}.bundle"
done

GW=
cleanup() {
  [ -z "$GW" ] || kill "$GW" 2>/dev/null || true
  for p in "${PROFILES[@]}"; do compose "$p" down >/dev/null 2>&1 || true; done
}
trap cleanup EXIT

: > "$WORK/upstreams.tsv"
for p in "${PROFILES[@]}"; do
  compose "$p" up -d >/dev/null 2>&1
  cid=$(docker ps -q --filter "label=com.docker.compose.project=$PROJECT_PREFIX-$p")
  [ -n "$cid" ] || die "instance did not start"
  docker exec -d "$cid" /venv/env/bin/python -I -c "$(cat "$HERE/stub-model.py")"
  ip=$(docker inspect -f '{{range .NetworkSettings.Networks}}{{.IPAddress}}{{end}}' "$cid")
  printf '%s %s:8642\n' "$p" "$ip" >> "$WORK/upstreams.tsv"
done
chmod 600 "$WORK/upstreams.tsv"
ADDRS=$(awk '{split($2,a,":"); printf "%s%s", (NR>1?",":""), a[1]}' "$WORK/upstreams.tsv")

python3 -I - "$HERE/../../crates/server-store/tests/fixtures/node-schema.sql" "$WORK/data/cowork.db" <<'PY'
import hashlib, sqlite3, sys
db = sqlite3.connect(sys.argv[2])
db.executescript(open(sys.argv[1]).read())
h = lambda s: hashlib.sha256(s.encode()).hexdigest()
far = 4_000_000_000_000
for u in ("qa-hermes-a", "qa-hermes-b"):
    db.execute("INSERT INTO users(id,username,username_norm,display_name,role,password_hash,webauthn_user_id,created_at,updated_at)"
               " VALUES(?,?,?,?,'member','x',?,0,0)", (u, u, u, u, u))
    db.execute("INSERT INTO sessions VALUES(?,?,?,0,?,?,'qa','127.0.0.1')", (h("s-" + u), u, h("c-" + u), far, far))
db.commit()
PY

PORT=$(python3 -I -c 'import socket; s=socket.socket(); s.bind(("127.0.0.1",0)); print(s.getsockname()[1])')
env -i NOEVIA_HERMES_GATEWAY=1 NOEVIA_HERMES_BIND="127.0.0.1:$PORT" PUBLIC_ORIGIN=https://qa.noevia.test \
  UI_DATA_DIR="$WORK/data" NOEVIA_HERMES_SCOPE_SECRET_FILE="$WORK/scope.key" \
  NOEVIA_HERMES_UPSTREAM_SECRET_FILE="$WORK/upstream.key" NOEVIA_HERMES_UPSTREAMS_FILE="$WORK/upstreams.tsv" \
  NOEVIA_HERMES_UPSTREAM_ADDRS="$ADDRS" NOEVIA_HERMES_STATE_DIR="$WORK/state" \
  "$BIN/hermes-gateway" > "$WORK/gateway.log" 2>&1 &
GW=$!

rc=0
python3 -I "$HERE/smoke-gateway.py" "$PORT" || rc=$?

leaks=0
for f in "$WORK/scope.key" "$WORK/upstream.key"; do ! grep -qaFf "$f" "$WORK/gateway.log" "$WORK"/state/* || leaks=1; done
for p in "${PROFILES[@]}"; do ! grep -qaF "$(profile_key "$p")" "$WORK/gateway.log" "$WORK"/state/* || leaks=1; done
if [ "$leaks" = 0 ]; then say "ok    no secret or key in the gateway log or its state"; else say "FAIL  a key is in the log or state"; rc=1; fi
exit "$rc"
