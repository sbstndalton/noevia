#!/usr/bin/env bash
# Run the local-builder replay trial through the Noevia /v1 gateway.
# Host-agnostic: pass all URLs and paths via flags. Never prints the token.
set -euo pipefail

GATEWAY=""
TOKEN_FILE=""
TRIAL_DIR=""
WORKTREE_ROOT=""
ROLE="smart"
SEEDS="11 29"
PAUSE_DIR=""
TEST_RUNNER=""
PI_CMD="pi"
PI_NODE_MODULES=""
SANDBOX=""
SHIM_PORT="18991"
MIN_IDLE_SECONDS="900"
SKIP_WINDOW_CHECK="0"

while [ $# -gt 0 ]; do
  case "$1" in
    --gateway) GATEWAY="$2"; shift 2 ;;
    --token-file) TOKEN_FILE="$2"; shift 2 ;;
    --trial-dir) TRIAL_DIR="$2"; shift 2 ;;
    --worktree-root) WORKTREE_ROOT="$2"; shift 2 ;;
    --role) ROLE="$2"; shift 2 ;;
    --seeds) SEEDS="$2"; shift 2 ;;
    --pause-dir) PAUSE_DIR="$2"; shift 2 ;;
    --test-runner) TEST_RUNNER="$2"; shift 2 ;;
    --pi-cmd) PI_CMD="$2"; shift 2 ;;
    --pi-node-modules) PI_NODE_MODULES="$2"; shift 2 ;;
    --sandbox) SANDBOX="$2"; shift 2 ;;
    --shim-port) SHIM_PORT="$2"; shift 2 ;;
    --min-idle-seconds) MIN_IDLE_SECONDS="$2"; shift 2 ;;
    --skip-window-check) SKIP_WINDOW_CHECK="1"; shift ;;
    *) echo "unknown option: $1" >&2; exit 2 ;;
  esac
done

[ -n "$GATEWAY" ] && [ -n "$TOKEN_FILE" ] && [ -n "$TRIAL_DIR" ] && [ -n "$WORKTREE_ROOT" ] || {
  echo "usage: run-trial.sh --gateway URL --token-file FILE --trial-dir DIR --worktree-root DIR [--role smart] [--seeds '11 29']" >&2
  exit 2
}

SCRIPT_DIR="$(cd "$(dirname "$0")" && pwd -P)"

# 1. Quiet window check: never 07:20-09:30 UTC (02:20-04:30 AM ET).
if [ "$SKIP_WINDOW_CHECK" != "1" ]; then
  hm="$(date -u +%H%M)"
  if [ "$hm" -ge 0720 ] && [ "$hm" -le 0930 ]; then
    echo "refused: inside 07:20-09:30 UTC quiet window ($hm)" >&2
    exit 75
  fi
fi

# 2. Pause-file check.
if [ -n "$PAUSE_DIR" ]; then
  for pf in PAUSED PROD-LLAMA-OFFLINE; do
    if [ -e "$PAUSE_DIR/$pf" ]; then
      echo "refused: pause file present ($PAUSE_DIR/$pf)" >&2
      exit 75
    fi
  done
fi

# 3. Start loopback shim with HTTPS/HTTP upstream, 0600 bearer token file, and /api/inference/queue adapter.
SHIM_LOG="$TRIAL_DIR/shim.log"
SHIM_PID=""
cleanup() {
  if [ -n "$SHIM_PID" ] && kill -0 "$SHIM_PID" 2>/dev/null; then
    kill "$SHIM_PID" 2>/dev/null || true
    wait "$SHIM_PID" 2>/dev/null || true
  fi
}
trap cleanup EXIT INT TERM

node "$SCRIPT_DIR/shim.cjs" \
  --upstream "$GATEWAY" \
  --port "$SHIM_PORT" \
  --token-file "$TOKEN_FILE" \
  --queue-path /api/inference/queue \
  >> "$SHIM_LOG" 2>&1 &
SHIM_PID=$!

# Wait for shim to listen
for _ in $(seq 1 30); do
  if curl -sf "http://127.0.0.1:$SHIM_PORT/v1/models" >/dev/null 2>&1; then
    break
  fi
  sleep 0.2
done

# 4. Pre-flight: role must be listed and user lane must be idle.
MODELS_JSON="$(curl -sf "http://127.0.0.1:$SHIM_PORT/v1/models")" || {
  echo "refused: gateway /v1/models unreachable or unauthorized" >&2
  exit 75
}
node -e '
  const d = JSON.parse(process.argv[1]);
  const role = process.argv[2];
  const ok = Array.isArray(d.data) && d.data.some(m => m && m.id === role);
  if (!ok) { console.error("refused: role not listed in /v1/models:", role); process.exit(75); }
' "$MODELS_JSON" "$ROLE"

ACT_JSON="$(curl -sf "http://127.0.0.1:$SHIM_PORT/activity")" || {
  echo "refused: gateway /api/inference/queue unreachable" >&2
  exit 75
}
node -e '
  const a = JSON.parse(process.argv[1]);
  if (a.others_active !== false) { console.error("refused: user lane active"); process.exit(75); }
' "$ACT_JSON"

RESULTS="$TRIAL_DIR/results.tsv"
if [ ! -f "$RESULTS" ]; then
  printf 'task\tseed\texit_code\twall_s\tgrade_pass\n' > "$RESULTS"
fi

for seed in $SEEDS; do
  for meta in "$TRIAL_DIR"/T*.meta.json; do
    [ -f "$meta" ] || continue
    tid="$(node -e 'console.log(JSON.parse(require("fs").readFileSync(process.argv[1],"utf8")).id)' "$meta")"
    base="$(node -e 'console.log(JSON.parse(require("fs").readFileSync(process.argv[1],"utf8")).base)' "$meta")"
    test_cmd="$(node -e 'const m=JSON.parse(require("fs").readFileSync(process.argv[1],"utf8")); console.log((m.runner||"node --test")+" "+m.tests.join(" "))' "$meta")"
    work="$WORKTREE_ROOT/lbtrial-${tid}-s${seed}"
    state="$TRIAL_DIR/state-${tid}-s${seed}"
    rm -rf "$work" "$state"
    cp -a "$base" "$work"
    mkdir -p "$state"
    cfg="$state/config.json"
    node -e '
      const fs = require("fs");
      const [cfgPath, role, baseUrl, stateDir, workDir, baseDir, testCmd, testRunner, piCmd, piNm, sandbox] = process.argv.slice(1);
      const cfg = {
        role,
        roles: { [role]: role },
        gateway: true,
        baseUrl,
        stateDir,
        workDir,
        baseDir,
        testCmd,
        ...(testRunner ? { testRunner } : {}),
        piCommand: piCmd,
        ...(piNm ? { piNodeModules: piNm } : {}),
        ...(sandbox ? { sandbox } : {}),
      };
      fs.writeFileSync(cfgPath, JSON.stringify(cfg, null, 2) + "\n", { mode: 0o600 });
    ' "$cfg" "$ROLE" "http://127.0.0.1:$SHIM_PORT/v1" "$state" "$work" "$base" "$test_cmd" "$TEST_RUNNER" "$PI_CMD" "$PI_NODE_MODULES" "$SANDBOX"

    t0="$(date +%s)"
    set +e
    node "$SCRIPT_DIR/loop.cjs" \
      --config "$cfg" \
      --task "$TRIAL_DIR/${tid}.task.json" \
      --driver "$SCRIPT_DIR/lib/driver.cjs" \
      --min-idle-seconds "$MIN_IDLE_SECONDS" \
      > "$state/loop.log" 2>&1
    rc=$?
    set -e
    t1="$(date +%s)"
    wall=$((t1 - t0))

    grade_pass="0"
    if [ -f "$TRIAL_DIR/check.py" ]; then
      if python3 "$TRIAL_DIR/check.py" grade "$tid" "$seed" > "$state/grade.json" 2>&1; then
        grade_pass="1"
      fi
    fi
    printf '%s\t%s\t%s\t%s\t%s\n' "$tid" "$seed" "$rc" "$wall" "$grade_pass" >> "$RESULTS"
  done
done
