#!/usr/bin/env bash
# sbstndalton/noevia#2157: the transcript sanitiser fixture the Rust differential test replays
# (crates/server-projects/tests/fixtures/node-history-sanitize.v1.json) must be what core's own
# sanitizeHistory records today. Regenerates it from a core checkout and compares the recorded cases
# (the fixture also names the core commit it was recorded at, which is not compared).
#
#   tools/check-history-sanitize-fixture.sh <core checkout> [fixture]
#
# Exit 0: identical. Exit 1: the sanitiser moved or the fixture was edited; re-record with
# tools/gen-history-sanitize-fixtures.cjs and review the case diff. Needs node and jq.
set -euo pipefail
# A missing jq would make both sides of the diff empty and print "matches": fail instead.
command -v jq >/dev/null 2>&1 || { echo "check-history-sanitize-fixture: needs jq" >&2; exit 2; }
command -v node >/dev/null 2>&1 || { echo "check-history-sanitize-fixture: needs node" >&2; exit 2; }
here="$(cd "$(dirname "$0")" && pwd)"
core="${1:?usage: check-history-sanitize-fixture.sh <core checkout> [fixture]}"
fixture="${2:-$here/../crates/server-projects/tests/fixtures/node-history-sanitize.v1.json}"
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
node "$here/gen-history-sanitize-fixtures.cjs" "$core" "$work/regenerated.json"
# Each side goes to a file first: a failing jq inside a process substitution would not stop the script.
jq -S .cases "$work/regenerated.json" >"$work/a.json"
jq -S .cases "$fixture" >"$work/b.json"
if ! diff "$work/a.json" "$work/b.json" >"$work/diff.txt"; then
  head -40 "$work/diff.txt" >&2
  echo "check-history-sanitize-fixture: $fixture no longer matches core's sanitizeHistory" >&2
  exit 1
fi
echo "check-history-sanitize-fixture: fixture matches core's sanitizeHistory"
