#!/usr/bin/env bash
# Download the pinned board image and check it (hash, and signature when gpg is here). Run on the Mac or Linux.
# usage: get-image.sh [DIR]
set -euo pipefail
HERE=$(cd "$(dirname "$0")" && pwd)
. "${HA_PINS:-$HERE/pins.conf}"
DIR=${1:-.}
file=$DIR/$IMAGE_NAME
sum() { if command -v sha256sum >/dev/null; then sha256sum "$1"; else shasum -a 256 "$1"; fi | awk '{print $1}'; }
if [ ! -f "$file" ]; then
  curl -fL --retry 3 -o "$file.part" "$IMAGE_URL"
  mv "$file.part" "$file"
fi
[ "$(sum "$file")" = "$IMAGE_SHA256" ] || { echo "refused: $file is not the pinned image (hash differs)" >&2; exit 1; }
echo "hash matches: $file"
if command -v gpg >/dev/null; then
  home=$(mktemp -d "$DIR/gpg.XXXXXX")
  trap 'rm -rf -- "$home"' EXIT
  [ -f "$file.asc" ] || curl -fsSL -o "$file.asc" "$IMAGE_URL.asc"
  GNUPGHOME=$home gpg --batch -q --keyserver hkps://keyserver.ubuntu.com --recv-keys "$IMAGE_SIGNING_KEY"
  GNUPGHOME=$home gpg --batch --status-fd 1 --verify "$file.asc" "$file" 2>/dev/null |
    grep -q "^\[GNUPG:\] VALIDSIG .*$IMAGE_SIGNING_KEY" || { echo "refused: bad signature on $file" >&2; exit 1; }
  echo "signature is Armbian's"
else
  echo "note: gpg is not installed; only the hash was checked"
fi
