#!/usr/bin/env bash
# Fail-closed release gate: verify that a built service image's compiled binaries match the kit commit.
#
# Usage:
#   check-service-binaries.sh --service model-manager --image <image> --kit-commit <sha> \
#       [--repo <dir>] [--dockerfile <path>] [--skip-oci-revision]
#
# Checks (all fail-closed):
#   1. Dockerfile ARG NOEVIA_RS_REF is a 40-hex commit in --repo and an ancestor of --kit-commit;
#      when ARG NOEVIA_RS_SUBTREE=rs, none of the service's Rust source paths changed between
#      NOEVIA_RS_REF and --kit-commit (catches stale Dockerfile pins before/during release rehearsal).
#   2. Image OCI label org.opencontainers.image.revision equals --kit-commit (unless --skip-oci-revision).
#   3. Image build stamp /usr/local/share/noevia/model-manager.rs-ref equals Dockerfile NOEVIA_RS_REF.
#   4. Actual compiled binaries inside the image match the kit commit contract:
#      - /usr/local/bin/noevia-inference-gate contains every /gate/v1/* and /internal/* route literal
#        and every GATE_* / INFERENCE_GATE_* env key declared in rs/bins/noevia-inference-gate/src/
#        at --kit-commit.
#      - /usr/local/bin/noevia-model-manager reports native-routing via --features.
set -euo pipefail

usage() {
  echo "usage: $0 --service model-manager --image <image> --kit-commit <sha> [--repo <dir>] [--dockerfile <path>] [--skip-oci-revision]" >&2
  exit 2
}

service=""
image=""
kit_commit=""
repo="."
dockerfile=""
skip_oci_revision=0

while [ $# -gt 0 ]; do
  case "$1" in
    --service) service="${2:-}"; shift 2 ;;
    --image) image="${2:-}"; shift 2 ;;
    --kit-commit) kit_commit="${2:-}"; shift 2 ;;
    --repo) repo="${2:-}"; shift 2 ;;
    --dockerfile) dockerfile="${2:-}"; shift 2 ;;
    --skip-oci-revision) skip_oci_revision=1; shift ;;
    -h|--help) usage ;;
    *) echo "error: unknown argument: $1" >&2; usage ;;
  esac
done

[ -n "$service" ] && [ -n "$image" ] && [ -n "$kit_commit" ] || usage
if [ "$service" != "model-manager" ]; then
  echo "error: unsupported --service '$service' (supported: model-manager)" >&2
  exit 2
fi

fail() {
  echo "FAIL: $*" >&2
  exit 1
}

git -C "$repo" rev-parse --git-dir >/dev/null 2>&1 || fail "not a git repository: $repo"
kit_full="$(git -C "$repo" rev-parse --verify "${kit_commit}^{commit}" 2>/dev/null)" \
  || fail "kit commit '$kit_commit' not found in $repo"

if [ -z "$dockerfile" ]; then
  dockerfile="$repo/services/model-manager/Dockerfile"
fi
[ -f "$dockerfile" ] || fail "Dockerfile not found: $dockerfile"

ref_count="$(grep -c "^ARG NOEVIA_RS_REF=" "$dockerfile" || true)"
[ "$ref_count" = "1" ] || fail "$dockerfile must declare exactly one ARG NOEVIA_RS_REF= line (found $ref_count)"
rs_ref="$(sed -n "s/^ARG NOEVIA_RS_REF=//p" "$dockerfile")"
[[ "$rs_ref" =~ ^[0-9a-f]{40}$ ]] || fail "$dockerfile ARG NOEVIA_RS_REF='$rs_ref' is not a 40-hex commit"

rs_subtree="$(sed -n "s/^ARG NOEVIA_RS_SUBTREE=//p" "$dockerfile" | head -1)"
git -C "$repo" rev-parse --verify "${rs_ref}^{commit}" >/dev/null 2>&1 \
  || fail "Dockerfile NOEVIA_RS_REF=$rs_ref is not a commit in $repo"
git -C "$repo" merge-base --is-ancestor "$rs_ref" "$kit_full" 2>/dev/null \
  || fail "Dockerfile NOEVIA_RS_REF=$rs_ref is not an ancestor of kit commit $kit_full"

# Gate 1: when pinning the monorepo rs/ subtree, ensure none of the service's Rust paths drifted.
if [ "$rs_subtree" = "rs" ]; then
  watched_paths=(
    rs/bins/noevia-inference-gate
    rs/bins/noevia-model-manager
    rs/crates/agent-status
    rs/crates/inference-admission
    rs/crates/gguf
    rs/crates/model-autoconfig
    rs/crates/model-files
    rs/crates/model-card-settings
    rs/crates/hw-baseline
    rs/crates/llamacpp-presets
    rs/crates/backend-telemetry
    rs/crates/server-auth
  )
  drifted="$(git -C "$repo" diff --name-only "$rs_ref" "$kit_full" -- "${watched_paths[@]}")"
  if [ -n "$drifted" ]; then
    echo "FAIL: $dockerfile NOEVIA_RS_REF ($rs_ref) is stale vs kit commit $kit_full; service Rust sources changed:" >&2
    printf '  %s\n' $drifted >&2
    echo "FAIL: bump ARG NOEVIA_RS_REF and ARG NOEVIA_RS_SHA256 in $dockerfile before releasing" >&2
    exit 1
  fi
fi

# Gate 2: verify OCI revision label against kit commit.
if [ "$skip_oci_revision" = "0" ]; then
  oci_rev="$(docker inspect --format '{{index .Config.Labels "org.opencontainers.image.revision"}}' "$image" 2>/dev/null || true)"
  [ "$oci_rev" = "$kit_full" ] \
    || fail "$image OCI org.opencontainers.image.revision='${oci_rev:-<missing>}' != kit commit $kit_full"
fi

# Gate 3: verify compiled rs-ref stamp inside image matches Dockerfile NOEVIA_RS_REF.
img_rs_ref="$(docker run --rm --pull never --network none --entrypoint cat "$image" /usr/local/share/noevia/model-manager.rs-ref 2>/dev/null | tr -d '\r\n' || true)"
[ "$img_rs_ref" = "$rs_ref" ] \
  || fail "$image /usr/local/share/noevia/model-manager.rs-ref='${img_rs_ref:-<missing>}' != Dockerfile NOEVIA_RS_REF=$rs_ref (stale image or pre-stamp build)"

# Gate 4a: verify noevia-model-manager binary runs and reports native-routing.
mm_features="$(docker run --rm --pull never --network none --entrypoint /usr/local/bin/noevia-model-manager "$image" --features 2>/dev/null || true)"
printf '%s\n' "$mm_features" | grep -Fx "native-routing" >/dev/null \
  || fail "$image /usr/local/bin/noevia-model-manager --features missing native-routing"

# Gate 4b: extract /usr/local/bin/noevia-inference-gate and verify every route & env key from kit commit is baked in.
tmpdir="$(mktemp -d "${TMPDIR:-/tmp}/check-service-binaries.XXXXXX")"
cid=""
cleanup() {
  if [ -n "${cid:-}" ]; then
    docker rm -f "$cid" >/dev/null 2>&1 || true
  fi
  rm -rf "$tmpdir"
}
trap cleanup EXIT

cid="$(docker create --pull never "$image" 2>/dev/null)" \
  || fail "docker create failed for $image"
docker cp "$cid:/usr/local/bin/noevia-inference-gate" "$tmpdir/noevia-inference-gate" 2>/dev/null \
  || fail "$image missing /usr/local/bin/noevia-inference-gate"

python3 - "$repo" "$kit_full" "$tmpdir/noevia-inference-gate" <<'PY'
import re
import subprocess
import sys
from pathlib import Path

repo, kit_full, bin_path = sys.argv[1], sys.argv[2], Path(sys.argv[3])
data = bin_path.read_bytes()
if len(data) == 0:
    print("FAIL: /usr/local/bin/noevia-inference-gate is empty", file=sys.stderr)
    sys.exit(1)

def git_show_files(prefix):
    out = subprocess.check_output(
        ["git", "-C", repo, "ls-tree", "-r", "--name-only", kit_full, prefix],
        text=True,
    )
    texts = []
    for rel in out.splitlines():
        if rel.endswith(".rs"):
            texts.append(
                subprocess.check_output(
                    ["git", "-C", repo, "show", f"{kit_full}:{rel}"],
                    text=True,
                )
            )
    return "\n".join(texts)

src_all = git_show_files("rs/bins/noevia-inference-gate/src")
if not src_all:
    print(f"FAIL: no Rust sources under rs/bins/noevia-inference-gate/src at {kit_full}", file=sys.stderr)
    sys.exit(1)

routes = sorted(set(re.findall(r"\"(/(?:gate/v1(?:/[a-z0-9_-]+)*|internal/[a-z0-9_-]+))\"", src_all)))
env_src = subprocess.check_output(
    ["git", "-C", repo, "show", f"{kit_full}:rs/bins/noevia-inference-gate/src/env.rs"],
    text=True,
)
env_keys = sorted(set(re.findall(r"\"((?:GATE|INFERENCE_GATE)_[A-Z0-9_]+)\"", env_src)))

if not routes:
    print(f"FAIL: extracted 0 gate routes from {kit_full}", file=sys.stderr)
    sys.exit(1)
if not env_keys:
    print(f"FAIL: extracted 0 gate env keys from {kit_full}", file=sys.stderr)
    sys.exit(1)

missing_routes = [r for r in routes if r.encode("utf-8") not in data]
missing_envs = [k for k in env_keys if k.encode("utf-8") not in data]

if missing_routes or missing_envs:
    if missing_routes:
        print(f"FAIL: /usr/local/bin/noevia-inference-gate missing routes from {kit_full}: {missing_routes}", file=sys.stderr)
    if missing_envs:
        print(f"FAIL: /usr/local/bin/noevia-inference-gate missing env keys from {kit_full}: {missing_envs}", file=sys.stderr)
    sys.exit(1)

print(
    f"ok: model-manager image binaries verified against kit {kit_full[:8]} "
    f"(routes={len(routes)}, env_keys={len(env_keys)}, bin_bytes={len(data)})"
)
PY
