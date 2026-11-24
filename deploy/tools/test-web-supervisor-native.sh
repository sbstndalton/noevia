#!/usr/bin/env bash
# Tests the native supervisor of build/web-supervisor.sh (NOEVIA_RUST_SUPERVISOR=1, sbstndalton/noevia#2702)
# with a stub noevia-server and NO node on PATH: strict switch parsing (no value echoed), the front alone
# (no Node started, no project store, a fresh start id per start), restart with backoff after a crash,
# SIGTERM/SIGINT stop, the stop deadline, the pair child behind NOEVIA_RUST_SUPERVISOR_NODE=1, and the
# --health probe. The pair supervisor itself (switch unset/0) is deploy/tools/test-web-supervisor.sh's.
# PID 1 (tini) is proved in the image (sandbox), not here. Needs bash >= 4.3, like the image.
set -u
here="$(cd -- "$(dirname -- "$0")" && pwd)"
sup="$here/../../build/web-supervisor.sh"
if [ "${BASH_VERSINFO[0]}" -lt 4 ] || { [ "${BASH_VERSINFO[0]}" -eq 4 ] && [ "${BASH_VERSINFO[1]}" -lt 3 ]; }; then
  echo "skip - bash ${BASH_VERSION} has no wait -n (the image's bash does)"; exit 0
fi
work="$(mktemp -d "${TMPDIR:-/tmp}/web-supervisor-native-test.XXXXXX")"
trap 'rm -rf "$work"' EXIT
fails=0; passes=0
check() { if eval "$2"; then passes=$((passes+1)); echo "ok - $1"; else fails=$((fails+1)); echo "FAIL - $1"; fi; }
ROUTE_FEATURES="rust-chatgpt-status rust-storage-reads rust-storage-browse rust-export rust-free-chats rust-usage rust-stats rust-routing-default rust-sampling-settings rust-reasoning-settings rust-routing-mode rust-projects rust-project-chats rust-project-writes project-store"
BASE_FEATURES="code-net-guard rust-auth $ROUTE_FEATURES"

# A PATH with the tools the script uses and no node at all.
mkdir -p "$work/bin" "$work/nonode"
for t in bash env grep od tr flock mkdir sleep cat rm seq kill date sed head printf; do
  p="$(command -v "$t" 2>/dev/null)" && [ -n "$p" ] && [ "${p#/}" != "$p" ] && ln -sf "$p" "$work/nonode/$t"
done
check "the test PATH has no node" '! PATH="$work/nonode" command -v node >/dev/null 2>&1'

cat > "$work/bin/noevia-server" <<STUB
#!/usr/bin/env bash
if [ "\${1:-}" = --features ]; then printf '%s\\n' \${STUB_FEATURES-$BASE_FEATURES}; exit 0; fi
n=\$(( \$(cat "$work/starts" 2>/dev/null || echo 0) + 1 )); echo "\$n" > "$work/starts"
echo "front#\$n UPSTREAM=\${NOEVIA_LEGACY_UPSTREAM:-} START=\${NOEVIA_START_ID-unset} SPORT=\${NOEVIA_PROJECT_STORE_PORT-unset} STOK=\${NOEVIA_PROJECT_STORE_TOKEN-unset}" >> "$work/log"
trap 'echo "front#\$n TERM" >> "$work/log"; if [ -f "$work/stuck" ]; then while :; do sleep 0.05; done; fi; exit 0' TERM
for _ in \$(seq 1 600); do
  if [ -f "$work/die" ]; then rm -f "$work/die"; echo "front#\$n died" >> "$work/log"; exit 3; fi
  sleep 0.05
done
STUB
chmod +x "$work/bin/noevia-server"
reset() { rm -f "$work/log" "$work/starts" "$work/die" "$work/stuck" "$work/err"; rm -rf "$work/data"; mkdir -p "$work/data"; }
# start <env...>: the supervisor in the background with the no-node PATH; sets spid.
start() {
  env -i PATH="$work/nonode" HOME="$work" UI_DATA_DIR="$work/data" NOEVIA_SERVER_BIN="$work/bin/noevia-server" "$@" \
    bash "$sup" 2>"$work/err" &
  spid=$!
}
wait_for() { local i; for i in $(seq 1 200); do grep -q -- "$1" "$work/${2:-log}" 2>/dev/null && return 0; sleep 0.05; done; return 1; }
finish() { local i; for i in $(seq 1 260); do kill -0 "$spid" 2>/dev/null || break; sleep 0.05; done; wait "$spid"; }

# Strict switches: anything but unset, "", 0, 1 refuses before any process starts, and the value never shows.
for bad in 2 yes true on " 1" "1 " SECRETVALUE; do
  reset
  env -i PATH="$work/nonode" UI_DATA_DIR="$work/data" NOEVIA_SERVER_BIN="$work/bin/noevia-server" NOEVIA_RUST_SUPERVISOR="$bad" bash "$sup" 2>"$work/err"; rc=$?
  check "NOEVIA_RUST_SUPERVISOR='$bad' refuses (2) without starting" '[ $rc -eq 2 ] && [ ! -e "$work/log" ] && grep -q "must be unset, empty, 0 or 1" "$work/err"'
  [ "$bad" = SECRETVALUE ] && check "the refused value is not echoed" '! grep -q SECRETVALUE "$work/err"'
  env -i PATH="$work/nonode" UI_DATA_DIR="$work/data" NOEVIA_SERVER_BIN="$work/bin/noevia-server" NOEVIA_RUST_SUPERVISOR=1 NOEVIA_RUST_SUPERVISOR_NODE="$bad" bash "$sup" 2>"$work/err"; rc=$?
  check "NOEVIA_RUST_SUPERVISOR_NODE='$bad' refuses (2) without starting" '[ $rc -eq 2 ] && [ ! -e "$work/log" ] && grep -q "SUPERVISOR_NODE must be" "$work/err" && ! grep -q SECRETVALUE "$work/err"'
done

# The front alone, no Node: legacy upstream UI_PORT+1000 (nothing there), no project store, a start id.
reset; start NOEVIA_RUST_SUPERVISOR=1
check "native: the front starts with no node on PATH" 'wait_for "front#1 UPSTREAM"'
check "native: legacy upstream is UI_PORT+1000 on loopback" 'grep -q "front#1 UPSTREAM=http://127.0.0.1:9021 " "$work/log"'
check "native: a 32-hex start id" 'grep -Eq "front#1 .*START=[0-9a-f]{32} " "$work/log"'
check "native: no project store port or token (no Node to serve)" 'grep -q "front#1 .*SPORT=unset STOK=unset" "$work/log"'
check "native: says it runs alone" 'grep -q "native supervisor: running noevia-server alone, no Node" "$work/err"'
# Crash: restarted after 1 s with a new start id.
touch "$work/die"
check "native: a crashed front is restarted" 'wait_for "front#2 UPSTREAM"'
check "native: the crash is logged with its code and the backoff" 'grep -q "noevia-server exited (3); restarting in 1s" "$work/err"'
s1=$(sed -n 's/^front#1 .*START=\([0-9a-f]*\) .*/\1/p' "$work/log"); s2=$(sed -n 's/^front#2 .*START=\([0-9a-f]*\) .*/\1/p' "$work/log")
check "native: each start gets its own start id" '[ -n "$s1" ] && [ -n "$s2" ] && [ "$s1" != "$s2" ]'
touch "$work/die"
check "native: second crash backs off 2 s" 'wait_for "restarting in 2s" err'
check "native: and restarts again" 'wait_for "front#3 UPSTREAM"'
# SIGTERM: the front is stopped, the supervisor exits 0 and starts nothing more.
kill -TERM "$spid"; finish; rc=$?
check "native: SIGTERM exits 0" '[ $rc -eq 0 ]'
check "native: SIGTERM reaches the front" 'grep -q "front#3 TERM" "$work/log"'
sleep 1.2
check "native: nothing restarts after a stop" '[ "$(cat "$work/starts")" = 3 ]'
# SIGTERM during the backoff sleep: exits 0 without another start.
reset; start NOEVIA_RUST_SUPERVISOR=1; wait_for "front#1 UPSTREAM"; touch "$work/die"; wait_for "restarting in 1s" err
kill -TERM "$spid"; finish; rc=$?
check "native: a stop during the backoff exits 0" '[ $rc -eq 0 ]'
sleep 1.2
check "native: and does not start the front again" '[ "$(cat "$work/starts")" = 1 ]'
# SIGINT works the same. (A background job of a script starts with SIGINT ignored, which bash cannot
# trap; tini hands it over default, so the test resets it the same way before exec.)
if command -v python3 >/dev/null 2>&1; then
  reset
  env -i PATH="$work/nonode" HOME="$work" UI_DATA_DIR="$work/data" NOEVIA_SERVER_BIN="$work/bin/noevia-server" NOEVIA_RUST_SUPERVISOR=1 \
    "$(command -v python3)" -c 'import os, signal, sys; signal.signal(signal.SIGINT, signal.SIG_DFL); os.execv(sys.argv[1], sys.argv[1:])' \
    "$(command -v bash)" "$sup" 2>"$work/err" & spid=$!
  wait_for "front#1 UPSTREAM"
  kill -INT "$spid"; finish; rc=$?
  check "native: SIGINT exits 0 and stops the front" '[ $rc -eq 0 ] && grep -q "front#1 TERM" "$work/log"'
fi
# A front that ignores SIGTERM is killed at the 8 s deadline.
reset; start NOEVIA_RUST_SUPERVISOR=1; wait_for "front#1 UPSTREAM"; touch "$work/stuck"
t0=$SECONDS; kill -TERM "$spid"; finish; rc=$?; took=$((SECONDS - t0))
check "native: a stuck front is killed at the deadline (exit 0, 7-11 s)" '[ $rc -eq 0 ] && [ $took -ge 7 ] && [ $took -le 11 ] && grep -q "stop deadline reached" "$work/err"'
# The Node-free front checks still refuse.
reset; start NOEVIA_RUST_SUPERVISOR=1 STUB_FEATURES="code-net-guard $ROUTE_FEATURES"; finish; rc=$?
check "native: a front without rust-auth refuses (2), nothing starts" '[ $rc -eq 2 ] && [ ! -e "$work/starts" ]'
reset; start NOEVIA_RUST_SUPERVISOR=1 STUB_FEATURES="code-net-guard rust-auth rust-usage"; finish; rc=$?
check "native: a front missing route features refuses (2)" '[ $rc -eq 2 ] && grep -q "lacks the front route feature" "$work/err"'
reset; start NOEVIA_RUST_SUPERVISOR=1 NOEVIA_FRONT=node; finish; rc=$?
check "native: NOEVIA_FRONT=node refuses (2)" '[ $rc -eq 2 ] && [ ! -e "$work/starts" ]'
reset; start NOEVIA_RUST_SUPERVISOR=1 UI_PORT=65000; finish; rc=$?
check "native: a UI_PORT with no room for the legacy port refuses (2)" '[ $rc -eq 2 ] && [ ! -e "$work/starts" ]'
# The pair lock: a pair (or another front) holding the data directory's lock blocks the start.
reset; exec 8>"$work/data/embedding-pair.lock"; flock -n 8
start NOEVIA_RUST_SUPERVISOR=1; finish; rc=$?
check "native: a held pair lock refuses (2)" '[ $rc -eq 2 ] && grep -q "not quiescent" "$work/err" && [ ! -e "$work/starts" ]'
exec 8>&-
# Retired switches are still scrubbed and never reach the front.
reset; start NOEVIA_RUST_SUPERVISOR=1 NOEVIA_PROJECT_STORE_TOKEN=inheritedinheritedinheritedinherited NOEVIA_START_ID=deadbeefdeadbeefdeadbeefdeadbeef
wait_for "front#1 UPSTREAM"
check "native: an inherited store token or start id never reaches the front" 'grep -q "STOK=unset" "$work/log" && ! grep -q deadbeefdeadbeef "$work/log"'
kill -TERM "$spid"; finish

# NOEVIA_RUST_SUPERVISOR_NODE=1: the child is this script in pair mode (node probes and all); restarted too.
if command -v node >/dev/null 2>&1; then
  real_node="$(command -v node)"
  mkdir -p "$work/withnode"; cp -P "$work/nonode/"* "$work/withnode/"
  cat > "$work/withnode/node" <<STUB
#!/usr/bin/env bash
if [ "\${1:-}" = -e ]; then exec "$real_node" "\$@"; fi
echo "node UI_PORT=\${UI_PORT:-} SUP=\${NOEVIA_RUST_SUPERVISOR-unset}" >> "$work/log"
trap 'echo "node TERM" >> "$work/log"; exit 0' TERM
for _ in \$(seq 1 600); do sleep 0.05; done
STUB
  chmod +x "$work/withnode/node"
  reset
  env -i PATH="$work/withnode" HOME="$work" UI_DATA_DIR="$work/data" NOEVIA_SERVER_BIN="$work/bin/noevia-server" NOEVIA_RUST_SUPERVISOR=1 NOEVIA_RUST_SUPERVISOR_NODE=1 \
    bash "$sup" 2>"$work/err" & spid=$!
  check "pair child: Node starts on the legacy port" 'wait_for "node UI_PORT=9021"'
  check "pair child: the child runs with the switch off (the pair supervisor)" 'grep -q "node UI_PORT=9021 SUP=0" "$work/log"'
  check "pair child: the front starts beside it with the project store" 'wait_for "front#1 UPSTREAM=http://127.0.0.1:9021" && grep -Eq "front#1 .*SPORT=10021 STOK=[0-9a-f]{64}" "$work/log"'
  touch "$work/die"
  check "pair child: a crashed pair is restarted as a pair" 'wait_for "front#2 UPSTREAM" && grep -q "the Core/front pair exited" "$work/err"'
  kill -TERM "$spid"; finish; rc=$?
  check "pair child: SIGTERM stops front and Node, exit 0" '[ $rc -eq 0 ] && grep -q "front#2 TERM" "$work/log" && [ "$(grep -c "node TERM" "$work/log")" -ge 2 ]'
else
  echo "skip - no node on this host: the pair child (NOEVIA_RUST_SUPERVISOR_NODE=1) is not run"
fi

# --health: GET /api/setup/status; non-zero when nothing listens (curl, or bash /dev/tcp without curl).
env -i PATH="$work/nonode" UI_PORT=1 NOEVIA_RUST_SUPERVISOR=1 bash "$sup" --health >/dev/null 2>&1; rc=$?
check "--health fails when the front is not listening (no node, no curl)" '[ $rc -ne 0 ]'
if command -v python3 >/dev/null 2>&1; then
  hp="$work/hport"
  python3 -c '
import http.server, socketserver, sys
class H(http.server.BaseHTTPRequestHandler):
    def do_GET(s):
        s.send_response(200 if s.path == "/api/setup/status" else 404); s.send_header("Content-Length", "2"); s.end_headers(); s.wfile.write(b"{}")
    def log_message(s, *a): pass
srv = socketserver.TCPServer(("127.0.0.1", 0), H); open(sys.argv[1], "w").write(str(srv.server_address[1])); srv.handle_request(); srv.handle_request()
' "$hp" & hpid=$!
  for _ in $(seq 1 100); do [ -s "$hp" ] && break; sleep 0.05; done
  env -i PATH="$work/nonode" UI_PORT="$(cat "$hp")" NOEVIA_RUST_SUPERVISOR=1 bash "$sup" --health; rc=$?
  check "--health passes on a 200 (bash /dev/tcp, no node, no curl)" '[ $rc -eq 0 ]'
  if command -v curl >/dev/null 2>&1; then
    ln -sf "$(command -v curl)" "$work/nonode/curl"
    env -i PATH="$work/nonode" UI_PORT="$(cat "$hp")" NOEVIA_RUST_SUPERVISOR=1 bash "$sup" --health; rc=$?
    check "--health passes on a 200 (curl)" '[ $rc -eq 0 ]'
    rm -f "$work/nonode/curl"
  fi
  kill "$hpid" 2>/dev/null; wait "$hpid" 2>/dev/null
fi

echo "passed $passes, failed $fails"
[ "$fails" -eq 0 ]
