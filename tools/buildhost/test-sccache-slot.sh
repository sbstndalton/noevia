#!/usr/bin/env bash
# Self-test for tools/buildhost/sccache-slot.sh (runs without a real Rust build or live cache).
set -euo pipefail

HERE=$(cd "$(dirname "$0")" && pwd)
WRAP="$HERE/sccache-slot.sh"
TMP=$(mktemp -d "${TMPDIR:-/tmp}/test-sccache-slot.XXXXXX")
trap 'rm -rf -- "$TMP"' EXIT

pass=0
fail=0
check() {
  local name=$1; shift
  if "$@"; then
    echo "PASS: $name"
    pass=$((pass + 1))
  else
    echo "FAIL: $name"
    fail=$((fail + 1))
  fi
}

# Stub sccache that tracks start-server and increments stats on a marker file.
mkdir -p "$TMP/bin" "$TMP/cache" "$TMP/targets" "$TMP/locks"
cat > "$TMP/bin/sccache" <<'EOF'
#!/usr/bin/env bash
STATE="${SCCACHE_DIR:-/tmp}/.stub-stats"
DAEMON_PID="${SCCACHE_DIR:-/tmp}/.stub-daemon.pid"
case "${1:-}" in
  --start-server)
    if [ ! -f "$DAEMON_PID" ] || ! kill -0 "$(cat "$DAEMON_PID" 2>/dev/null)" 2>/dev/null; then
      # Simulate a background daemon that lives beyond the wrapper (must NOT hold flock fd 8).
      sleep 30 >/dev/null 2>&1 </dev/null &
      echo $! > "$DAEMON_PID"
    fi
    exit 0
    ;;
  --show-stats)
    h=0; m=0
    [ -f "$STATE" ] && read -r h m < "$STATE"
    echo "Cache hits (Rust)                     $h"
    echo "Cache misses (Rust)                   $m"
    exit 0
    ;;
  *)
    exit 0
    ;;
esac
EOF
chmod +x "$TMP/bin/sccache" "$WRAP"
export PATH="$TMP/bin:$PATH"
# Keep existing self-tests isolated from any real host daemon.
export SCCACHE_SYSTEMD_UNIT=""
export SCCACHE_SERVER_PORT=45999
unset SCCACHE_SERVER_UDS || true

stop_stub_daemon() {
  local pf="$TMP/cache/.stub-daemon.pid"
  [ -f "$pf" ] && kill "$(cat "$pf")" 2>/dev/null || true
  rm -f "$pf"
}
trap 'stop_stub_daemon; rm -rf -- "$TMP"' EXIT

# Provide a test-only flock shim on macOS (Linux build host uses real util-linux flock).
if ! command -v flock >/dev/null 2>&1; then
  cat > "$TMP/bin/flock" <<'FLOCKEOF'
#!/usr/bin/env python3
import fcntl, os, sys
nonblock = False
fd = None
args = sys.argv[1:]
i = 0
while i < len(args):
    a = args[i]
    if a == "-n":
        nonblock = True; i += 1
    elif a == "-w":
        i += 2
    elif a.isdigit():
        fd = int(a); i += 1
    else:
        i += 1
if fd is None:
    sys.exit(2)
flags = fcntl.LOCK_EX | (fcntl.LOCK_NB if nonblock else 0)
try:
    fcntl.flock(fd, flags)
    sys.exit(0)
except BlockingIOError:
    sys.exit(1)
FLOCKEOF
  chmod +x "$TMP/bin/flock"
fi

# 1. Pre-existing stale file in slot-1 is wiped before command runs, and created files are wiped on exit.
mkdir -p "$TMP/targets/slot-1"
echo "stale-artifact" > "$TMP/targets/slot-1/stale.bin"
echo "10 5" > "$TMP/cache/.stub-stats"
out1=$(bash "$WRAP" --cache-dir "$TMP/cache" --max-size 2M --target-root "$TMP/targets" --lock-dir "$TMP/locks" --slots 2 -- bash -c '
  [ ! -e "$CARGO_TARGET_DIR/stale.bin" ] || { echo "STALE_PRESENT"; exit 9; }
  [ "$RUSTC_WRAPPER" = "sccache" ] || { echo "NO_WRAPPER"; exit 10; }
  echo "built" > "$CARGO_TARGET_DIR/new.bin"
  echo "18 7" > "$SCCACHE_DIR/.stub-stats"
')
check "wipes stale target before run, sets RUSTC_WRAPPER, wipes target after" \
  bash -c '[[ "$1" == *"rust_hits_delta=8 rust_misses_delta=2 hit_rate=80.0% target_wiped=1 rc=0"* ]] && [ ! -e "$2/targets/slot-1" ]' _ "$out1" "$TMP"

# 2. Failed command (planted fault) preserves non-zero rc AND still wipes target dir.
set +e
out2=$(bash "$WRAP" --cache-dir "$TMP/cache" --max-size 2M --target-root "$TMP/targets" --lock-dir "$TMP/locks" --slots 2 -- bash -c '
  echo "faulty-bin" > "$CARGO_TARGET_DIR/faulty.bin"
  exit 101
')
rc2=$?
set -e
check "preserves planted failure exit code 101, reuses slot-1 (daemon did not leak lock), and still wipes target" \
  bash -c '[ "$1" = "101" ] && [[ "$2" == *"slot=slot-1"* ]] && [[ "$2" == *"target_wiped=1 rc=101"* ]] && [ ! -e "$3/targets/slot-1" ]' _ "$rc2" "$out2" "$TMP"

# 2b. A background child process spawned inside "$@" does NOT inherit flock fd 8 (slot-1 stays reusable immediately).
BG_PID_FILE="$TMP/bg-child.pid"
out2b=$(bash "$WRAP" --cache-dir "$TMP/cache" --max-size 2M --target-root "$TMP/targets" --lock-dir "$TMP/locks" --slots 1 -- bash -c '
  sleep 20 >/dev/null 2>&1 </dev/null &
  echo $! > "'"$BG_PID_FILE"'"
')
out2c=$(bash "$WRAP" --cache-dir "$TMP/cache" --max-size 2M --target-root "$TMP/targets" --lock-dir "$TMP/locks" --slots 1 -- true)
[ -f "$BG_PID_FILE" ] && kill "$(cat "$BG_PID_FILE")" 2>/dev/null || true
check "background subprocess inside command does not hold slot flock fd 8" \
  bash -c '[[ "$1" == *"slot=slot-1"* ]] && [[ "$2" == *"slot=slot-1"* ]]' _ "$out2b" "$out2c"

# 3. Size cap enforcement: oversized cache is pruned oldest-first down below cap, keeping newest file.
python3 - "$TMP/cache" <<'PY'
import os, sys, time
d = sys.argv[1]
now = time.time()
for i, age in enumerate([300, 200, 100, 10]):
    p = os.path.join(d, f"obj-{i}.bin")
    with open(p, "wb") as f:
        f.write(b"x" * (600 * 1024))
    os.utime(p, (now - age, now - age))
PY
out3=$(bash "$WRAP" --cache-dir "$TMP/cache" --max-size 1M --target-root "$TMP/targets" --lock-dir "$TMP/locks" --slots 2 -- true 2>&1)
check "prunes oldest cache objects when cache exceeds --max-size cap" \
  bash -c '[ ! -e "$1/cache/obj-0.bin" ] && [ ! -e "$1/cache/obj-1.bin" ] && [ -e "$1/cache/obj-3.bin" ] && [[ "$2" == *"pruned cache"* ]]' _ "$TMP" "$out3"

# 3b. --no-cache-evict never unlinks files even when cache exceeds --max-size cap.
out3b=$(bash "$WRAP" --no-cache-evict --cache-dir "$TMP/cache" --max-size 100K --target-root "$TMP/targets" --lock-dir "$TMP/locks" --slots 2 -- true 2>&1)
check "--no-cache-evict skips manual pruning even when cache exceeds --max-size" \
  bash -c '[ -e "$1/cache/obj-3.bin" ] && [[ "$2" == *"cache_evict=disabled"* ]] && [[ "$2" != *"pruned cache"* ]]' _ "$TMP" "$out3b"

# 3c. Live TCP daemon on SCCACHE_SERVER_PORT prevents manual pruning even with --offline-evict.
python3 - "$TMP/tcp.pid" "$TMP/tcp.port" <<'PY' &
import os, socket, sys
pid_path, port_path = sys.argv[1], sys.argv[2]
with open(pid_path, "w") as f:
    f.write(str(os.getpid()))
s = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
s.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
s.bind(("127.0.0.1", 0))
s.listen(5)
with open(port_path, "w") as f:
    f.write(str(s.getsockname()[1]))
while True:
    try:
        c, _ = s.accept()
        c.close()
    except Exception:
        break
PY
for _ in $(seq 1 50); do [ -s "$TMP/tcp.port" ] && break; sleep 0.05; done
TCP_PORT=$(cat "$TMP/tcp.port")
TCP_PID=$(cat "$TMP/tcp.pid")
out3c=$(SCCACHE_SERVER_PORT="$TCP_PORT" bash "$WRAP" --offline-evict --cache-dir "$TMP/cache" --max-size 100K --target-root "$TMP/targets" --lock-dir "$TMP/locks" --slots 2 -- true 2>&1)
kill "$TCP_PID" 2>/dev/null || true
wait "$TCP_PID" 2>/dev/null || true
check "live daemon TCP port prevents manual pruning even with --offline-evict" \
  bash -c '[ -e "$1/cache/obj-3.bin" ] && [[ "$2" == *"refusing --offline-evict"* ]] && [[ "$2" == *"cache_evict=skipped-live"* ]] && [[ "$2" != *"pruned cache"* ]]' _ "$TMP" "$out3c"

# 4. Way back (--disable / NOEVIA_SCCACHE_SLOT=0) unsets RUSTC_WRAPPER and uses a unique wiped target dir.
out4=$(NOEVIA_SCCACHE_SLOT=0 bash "$WRAP" --cache-dir "$TMP/cache" --max-size 2M --target-root "$TMP/targets" --lock-dir "$TMP/locks" --slots 2 -- bash -c '
  [ -z "${RUSTC_WRAPPER:-}" ] || { echo "WRAPPER_STILL_SET"; exit 11; }
  [[ "$CARGO_TARGET_DIR" == */noscc-* ]] || { echo "BAD_TGT=$CARGO_TARGET_DIR"; exit 12; }
  echo "ok" > "$CARGO_TARGET_DIR/a"
')
check "way back (NOEVIA_SCCACHE_SLOT=0) disables sccache and wipes unique target" \
  bash -c '[[ "$1" == *"slot=disabled"* ]] && [[ "$1" == *"target_wiped=1 rc=0"* ]] && [ -z "$(ls -A "$2/targets")" ]' _ "$out4" "$TMP"

# 5. Concurrent exclusion (when flock is available): two simultaneous jobs never share a slot target dir.
if command -v flock >/dev/null 2>&1; then
  bash "$WRAP" --cache-dir "$TMP/cache" --max-size 2M --target-root "$TMP/targets" --lock-dir "$TMP/locks" --slots 2 -- bash -c 'echo "$CARGO_TARGET_DIR" > "'"$TMP"'/c1"; sleep 1.2' > "$TMP/c1.out" &
  p1=$!
  sleep 0.3
  bash "$WRAP" --cache-dir "$TMP/cache" --max-size 2M --target-root "$TMP/targets" --lock-dir "$TMP/locks" --slots 2 -- bash -c 'echo "$CARGO_TARGET_DIR" > "'"$TMP"'/c2"; sleep 0.5' > "$TMP/c2.out" &
  p2=$!
  wait "$p1"; wait "$p2"
  t1=$(cat "$TMP/c1"); t2=$(cat "$TMP/c2")
  check "two concurrent runs receive distinct wiped slot target dirs" \
    bash -c '[ -n "$1" ] && [ -n "$2" ] && [ "$1" != "$2" ] && [ ! -e "$1" ] && [ ! -e "$2" ]' _ "$t1" "$t2"
else
  echo "SKIP: concurrent flock test (flock not installed on this OS; verified on Linux build host)"
fi

echo "RESULTS: pass=$pass fail=$fail"
[ "$fail" = 0 ]
