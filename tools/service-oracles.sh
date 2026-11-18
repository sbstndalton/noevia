#!/usr/bin/env bash
# Fetch the pinned retired-Python service sources that the docling-service, sensitivity-service,
# noevia-docling and noevia-laya oracle tests read (NOEVIA_DOCLING_REFERENCE, NOEVIA_LAYA_REFERENCE),
# then print both variables in env-file form (noevia#3104). The pins are the ones the CI rust job
# downloads; crates/docling-service/tests/service_oracles_pins.rs keeps the two lists equal.
#
# Usage: tools/service-oracles.sh <cache dir>
#   Each archive is downloaded once, checked against its pinned SHA-256 and extracted to
#   <cache dir>/<name>-<commit>/; an existing extraction is reused. Build hosts keep the output as
#   /cache/oracles/env, which their login profile loads for variables that are not already set:
#     tools/service-oracles.sh /cache/oracles > /cache/oracles/env.new && mv /cache/oracles/env.new /cache/oracles/env
# Network: codeload.github.com only. No credentials are read.
set -euo pipefail

# name commit archive-sha256 subdirectory variable
ORACLES=(
  "docling bbed9b8a5af9f66ea3133fd8ee5495013d11d6c7 d35a0351a98514411a0e87f112d041e53096b1cda6d3e3b409a4765f9601d9bb docling NOEVIA_DOCLING_REFERENCE"
  "laya 920d57d82d8f4c817760255cff602e15ccc64448 540e14cf3e495e74387cb6f39b12395615b31e8737bf304e757a0d3ab8976ffd laya NOEVIA_LAYA_REFERENCE"
)

[ $# -eq 1 ] || { echo "usage: $0 <cache dir>" >&2; exit 2; }
mkdir -p "$1"
cache=$(cd "$1" && pwd -P)

for entry in "${ORACLES[@]}"; do
  read -r name commit sha dir var <<<"$entry"
  dest="$cache/$name-$commit"
  if [ ! -d "$dest/$dir" ]; then
    work=$(mktemp -d "$cache/.fetch-$name.XXXXXX")
    trap 'rm -rf "$work"' EXIT
    curl -fsSL --max-time 300 --max-filesize 104857600 -o "$work/source.tgz" \
      "https://codeload.github.com/sbstndalton/noevia-services/tar.gz/$commit"
    echo "$sha  $work/source.tgz" | sha256sum -c --quiet - >&2
    mkdir "$work/tree"
    tar -xzf "$work/source.tgz" -C "$work/tree" --strip-components=1 --no-same-owner --no-same-permissions
    [ -d "$work/tree/$dir" ] || { echo "$name: archive has no $dir/" >&2; exit 1; }
    rm -rf "$dest"
    mv "$work/tree" "$dest"
    rm -rf "$work"
    trap - EXIT
  fi
  echo "$var=$dest/$dir"
done
