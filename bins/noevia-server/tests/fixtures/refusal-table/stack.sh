#!/bin/sh
# One recording of record-node.cjs (the port-9 refusal table oracle) on a fresh synthetic stack:
# tools/front/replay-front.sh with <front binary> and the noevia-core checkout <core> behind it.
# With an rs-main front the answers are Node's (cases.json); with the branch's front they must match.
#   stack.sh <rs checkout> <front binary> <core checkout> <out.json> <label>
# Fails loudly when the core checkout, its pinned dav-parse.wasm or the binary is missing.
set -u
rs="$1"; bin="$2"; core="$3"; out="$4"; label="$5"
export TMPDIR="${TMPDIR:-/cache/tmp}"
here="$(cd "$(dirname "$0")" && pwd)"
[ -x "$bin" ] || { echo "stack: missing binary $bin" >&2; exit 2; }
[ -f "$core/server/index.cjs" ] || { echo "stack: missing core checkout $core" >&2; exit 2; }
want=$(sed -n 's/^DAV_PARSE_WASM_SHA256=//p' "$core/server/dav-parse.lock")
got=$(sha256sum "$core/server/wasm/dav-parse.wasm" 2>/dev/null | cut -d' ' -f1)
[ -n "$want" ] && [ "$want" = "$got" ] || { echo "stack: $core/server/wasm/dav-parse.wasm missing or not the pinned build" >&2; exit 2; }
head=$(cat "$core/.core-head" 2>/dev/null || git -C "$core" rev-parse HEAD)
data="$(mktemp -d "$TMPDIR/rt-data.XXXXXX")"
log="$TMPDIR/rt-$label.log"
cd "$rs" || exit 2
NOEVIA_REPLAY_NATIVE_MOVE_START="$(od -An -tx1 -N16 /dev/urandom | tr -d ' \n')"
export NOEVIA_REPLAY_NATIVE_MOVE_START
UI_DATA_DIR="$data" UI_PORT=18021 UI_HOST=127.0.0.1 setsid sh tools/front/replay-front.sh "$core" "$bin" > "$log" 2>&1 &
pid=$!
i=0
until curl -fsS -o /dev/null http://127.0.0.1:18021/api/ready 2>/dev/null; do
  i=$((i+1)); [ $i -gt 180 ] && { echo "stack: $label not ready" >&2; tail -20 "$log" >&2; kill -- -$pid 2>/dev/null; exit 3; }
  sleep 1
done
node "$here/record-node.cjs" http://127.0.0.1:18021 "$data" contracts/http/routes.toml "$head" "$out"
rc=$?
kill -- -$pid 2>/dev/null; sleep 2; kill -9 -- -$pid 2>/dev/null
rm -rf "$data"
echo "stack: $label recorder exit $rc"
exit $rc
