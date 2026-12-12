#!/usr/bin/env bash
# Verify that a built Docker image carries the required OCI metadata labels:
#   org.opencontainers.image.revision  (40-hex git SHA)
#   org.opencontainers.image.source    (non-empty repo URL)
#   org.opencontainers.image.version   (non-empty release version)
#   org.opencontainers.image.created   (non-empty timestamp)
#
# Usage: check-oci-labels.sh <image>
set -euo pipefail

image="${1:-}"
if [ -z "$image" ]; then
  echo "usage: check-oci-labels.sh <image>" >&2
  exit 2
fi

labels_json="$(docker inspect --format '{{json .Config.Labels}}' "$image")" || {
  echo "error: docker inspect failed for $image" >&2
  exit 1
}

python3 - "$image" "$labels_json" <<'PY'
import json
import re
import sys

image = sys.argv[1]
raw = sys.argv[2]
try:
    labels = json.loads(raw) if raw and raw != "null" else {}
except json.JSONDecodeError as exc:
    print(f"error: {image}: invalid Config.Labels JSON: {exc}", file=sys.stderr)
    sys.exit(1)

if not isinstance(labels, dict):
    print(f"error: {image}: Config.Labels is not an object", file=sys.stderr)
    sys.exit(1)

required = [
    "org.opencontainers.image.revision",
    "org.opencontainers.image.source",
    "org.opencontainers.image.version",
    "org.opencontainers.image.created",
]
missing = [k for k in required if not str(labels.get(k) or "").strip()]
if missing:
    print(f"error: {image}: missing required OCI labels: {', '.join(missing)}", file=sys.stderr)
    sys.exit(1)

rev = str(labels["org.opencontainers.image.revision"]).strip()
if not re.fullmatch(r"[0-9a-f]{40}", rev):
    print(
        f"error: {image}: org.opencontainers.image.revision={rev!r} must be a 40-hex git SHA",
        file=sys.stderr,
    )
    sys.exit(1)

print(
    f"ok: {image} OCI labels verified "
    f"(revision={rev}, version={labels['org.opencontainers.image.version']}, "
    f"source={labels['org.opencontainers.image.source']}, created={labels['org.opencontainers.image.created']})"
)
PY
