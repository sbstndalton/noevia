#!/usr/bin/env bash
# Print the four --build-arg flags for OCI image metadata labels:
#   OCI_REVISION  (git commit SHA, 40-hex in release/CI; 7-40 hex accepted for test shims)
#   OCI_SOURCE    (repo URL, default https://github.com/sbstndalton/noevia)
#   OCI_VERSION   (release version, default <revision>)
#   OCI_CREATED   (RFC3339 UTC timestamp, default current UTC time)
#
# Usage: oci-build-args.sh [revision] [version]
# Output: one token per line (--build-arg\nKEY=VAL) for safe array loading.
set -euo pipefail

revision="${1:-${OCI_REVISION:-}}"
if [ -z "$revision" ]; then
  revision="$(git rev-parse HEAD 2>/dev/null || true)"
fi
if [[ ! "$revision" =~ ^[0-9a-f]{7,40}$ ]]; then
  echo "oci-build-args: revision '$revision' must be a 7-40 hex git SHA" >&2
  exit 2
fi

source_url="${OCI_SOURCE:-https://github.com/sbstndalton/noevia}"
version="${2:-${OCI_VERSION:-$revision}}"
created="${OCI_CREATED:-$(date -u +%Y-%m-%dT%H:%M:%SZ)}"

if [ -z "$source_url" ] || [ -z "$version" ] || [ -z "$created" ]; then
  echo "oci-build-args: OCI_SOURCE, OCI_VERSION, and OCI_CREATED must be non-empty" >&2
  exit 2
fi

printf '%s\n' \
  "--build-arg" "OCI_REVISION=$revision" \
  "--build-arg" "OCI_SOURCE=$source_url" \
  "--build-arg" "OCI_VERSION=$version" \
  "--build-arg" "OCI_CREATED=$created"
