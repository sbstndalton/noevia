#!/usr/bin/env bash
# Static + runtime-shim tests for OCI revision/source/version/created labels.
set -euo pipefail

here="$(cd -- "$(dirname -- "$0")" && pwd)"
root="$(cd -- "$here/../.." && pwd)"
check_script="$here/check-oci-labels.sh"

passes=0
fails=0
check() {
  if eval "$2"; then
    passes=$((passes + 1))
    echo "ok - $1"
  else
    fails=$((fails + 1))
    echo "FAIL - $1" >&2
  fi
}

# 1. Static check: every release Dockerfile declares the 4 OCI ARGs and LABELs in its runtime stage.
static_check_dockerfile() {
  python3 - "$1" <<'PY'
import re
import sys
from pathlib import Path

path = Path(sys.argv[1])
text = path.read_text()
# Check from the runtime FROM stage (for egress-proxy, FROM ... AS runtime; otherwise last FROM).
lines = text.splitlines()
from_indices = [i for i, line in enumerate(lines) if re.match(r"^\s*FROM\s+", line, re.I)]
if not from_indices:
    print(f"{path}: no FROM found", file=sys.stderr)
    sys.exit(1)
runtime_idx = from_indices[-1]
for i in from_indices:
    if re.search(r"\bAS\s+runtime\b", lines[i], re.I):
        runtime_idx = i
        break
stage_text = "\n".join(lines[runtime_idx:])

required_args = ["OCI_REVISION", "OCI_SOURCE", "OCI_VERSION", "OCI_CREATED"]
required_labels = [
    "org.opencontainers.image.revision",
    "org.opencontainers.image.source",
    "org.opencontainers.image.version",
    "org.opencontainers.image.created",
]
missing = [a for a in required_args if not re.search(rf"^\s*ARG\s+{a}\b", stage_text, re.M)]
missing += [l for l in required_labels if l not in stage_text]
if missing:
    print(f"{path}: missing in runtime stage: {', '.join(missing)}", file=sys.stderr)
    sys.exit(1)
PY
}

for df in \
  "$root/build/web.Dockerfile" \
  "$root/services/diary/Dockerfile" \
  "$root/core/code-sandbox/Dockerfile" \
  "$root/deploy/egress-proxy/Dockerfile"; do
  rel="${df#"$root/"}"
  check "Dockerfile $rel declares all OCI ARGs and LABELs" "static_check_dockerfile \"$df\""
done

# 2. Negative static check: a Dockerfile without OCI labels fails.
work="$(mktemp -d "${TMPDIR:-/tmp}/oci-labels-test.XXXXXX")"
trap 'rm -rf "$work"' EXIT
printf 'FROM node:22-bookworm\nCMD ["true"]\n' > "$work/bad.Dockerfile"
check "static check rejects Dockerfile missing OCI labels" "! static_check_dockerfile \"$work/bad.Dockerfile\" 2>/dev/null"

# 3. Runtime-shim tests for check-oci-labels.sh
mkdir -p "$work/bin"
cat > "$work/bin/docker" <<'SHIM'
#!/usr/bin/env bash
if [ "$1" = "inspect" ]; then
  printf '%s\n' "${MOCK_LABELS_JSON:-null}"
  exit 0
fi
exit 1
SHIM
chmod +x "$work/bin/docker"
export PATH="$work/bin:$PATH"

sha40="44dc32b1c37fe0aa4a4d4b9797d8f3fed6e92127"
check "check-oci-labels.sh passes with valid 40-hex revision and all metadata" \
  "MOCK_LABELS_JSON='{\"org.opencontainers.image.revision\":\"$sha40\",\"org.opencontainers.image.source\":\"https://github.com/sbstndalton/noevia\",\"org.opencontainers.image.version\":\"pb39\",\"org.opencontainers.image.created\":\"2026-12-02T08:00:00Z\"}' bash \"$check_script\" cowork-web:test >/dev/null"

check "check-oci-labels.sh fails on null labels" \
  "! MOCK_LABELS_JSON='null' bash \"$check_script\" cowork-web:test >/dev/null 2>&1"

check "check-oci-labels.sh fails on short/non-40-hex revision" \
  "! MOCK_LABELS_JSON='{\"org.opencontainers.image.revision\":\"44dc32b\",\"org.opencontainers.image.source\":\"https://github.com/sbstndalton/noevia\",\"org.opencontainers.image.version\":\"pb39\",\"org.opencontainers.image.created\":\"2026-12-02T08:00:00Z\"}' bash \"$check_script\" cowork-web:test >/dev/null 2>&1"

check "check-oci-labels.sh fails when source/version/created is empty" \
  "! MOCK_LABELS_JSON='{\"org.opencontainers.image.revision\":\"$sha40\",\"org.opencontainers.image.source\":\"\",\"org.opencontainers.image.version\":\"pb39\",\"org.opencontainers.image.created\":\"2026-12-02T08:00:00Z\"}' bash \"$check_script\" cowork-web:test >/dev/null 2>&1"

check "check-oci-labels.sh fails with missing image arg" \
  "! bash \"$check_script\" >/dev/null 2>&1"

echo "passed=$passes failed=$fails"
[ "$fails" -eq 0 ]
