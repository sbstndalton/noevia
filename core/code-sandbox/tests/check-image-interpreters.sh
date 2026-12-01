#!/usr/bin/env bash
# Image check (#3498): the interpreters a code task may be asked to run exist in a built code-sandbox
# image, under the production container restrictions (deploy/examples/code-sandbox.override.yml):
# no network, read-only root, no capabilities, no-new-privileges, uid 1000, tmpfs scratch.
# Usage: tests/check-image-interpreters.sh <image>   (needs docker; exits non-zero on the first miss)
set -euo pipefail
image=${1:?usage: check-image-interpreters.sh <image>}
run() {
  docker run --rm --network none --read-only --cap-drop ALL --security-opt no-new-privileges:true \
    --user 1000:1000 --memory 512m --pids-limit 128 --tmpfs /tmp:rw,size=16m --entrypoint /bin/bash \
    "$image" -c "$1"
}
fail() { echo "FAIL: $*" >&2; exit 1; }

[ "$(run "id -u")" = 1000 ] || fail "not running as uid 1000"
for tool in node bash git python3; do
  run "command -v $tool >/dev/null" || fail "$tool is missing from the image"
done
[ "$(run "python3 -c \"print(1)\"")" = 1 ] || fail "python3 -c print(1)"
# Standard library only: no pip, no ensurepip/venv.
run "command -v pip3 || command -v pip || python3 -m pip --version" >/dev/null 2>&1 && fail "pip is installed"
run "python3 -c \"import ensurepip\"" >/dev/null 2>&1 && fail "ensurepip is installed"
# The issue scenario: a small script reads a CSV and prints totals.
out=$(run "cd /tmp && printf \"item,qty,price\\napple,3,0.50\\npear,2,1.25\\nfig,10,0.20\\n\" > data.csv && cat > totals.py <<PYEOF
import csv
qty = cost = 0.0
with open(\"data.csv\", newline=\"\") as f:
    for row in csv.DictReader(f):
        qty += int(row[\"qty\"]); cost += int(row[\"qty\"]) * float(row[\"price\"])
print(f\"items={int(qty)} total={cost:.2f}\")
PYEOF
python3 totals.py")
[ "$out" = "items=15 total=6.00" ] || fail "totals.py printed: $out"
echo "ok: node bash git python3 present, no pip, CSV totals: $out"
