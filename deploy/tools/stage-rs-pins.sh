#!/usr/bin/env bash
# Stage the byte-pinned source snapshots an image build context needs, from this repo's own history (monorepo
# layout; see lib/context-pins.sh). assemble-release.sh does this for every release tree; run this by hand to build
# one image straight from a monorepo checkout, or in CI.
#
#   stage-rs-pins.sh [--commit <sha>] <context-dir>...
#
#   <context-dir>  an image build context: services/<sidecar>, core/code-sandbox or deploy/egress-proxy (or a copy)
#   --commit       every pin must be in the history of this commit (default HEAD of the repo this script is in)
#
# Writes <context-dir>/rs-pins/<ref>.tar (git-ignored) and checks each against the sha256 its Dockerfile or lock
# declares. No network and no token: nothing is fetched from GitHub.
set -euo pipefail
here="$(cd -- "$(dirname -- "$0")" && pwd)"
. "$here/lib/context-pins.sh"
repo="$(git -C "$here" rev-parse --show-toplevel)"
commit=HEAD
if [ "${1:-}" = --commit ]; then commit="${2:?--commit needs a sha}"; shift 2; fi
[ $# -gt 0 ] || { echo "usage: stage-rs-pins.sh [--commit <sha>] <context-dir>..." >&2; exit 2; }
commit="$(git -C "$repo" rev-parse --verify "$commit^{commit}")"
cache="$(mktemp -d "${TMPDIR:-/tmp}/stage-rs-pins.XXXXXX")"
trap 'rm -rf "$cache"' EXIT
for ctx in "$@"; do
  [ -d "$ctx" ] || { echo "stage-rs-pins: no directory $ctx" >&2; exit 1; }
  grep -q 'rs-pins/' "$ctx/Dockerfile" 2>/dev/null || { echo "stage-rs-pins: $ctx/Dockerfile does not build from rs-pins/" >&2; exit 1; }
  ctx_pins_stage "$repo" "$commit" "$cache" "$ctx"
done
