#!/usr/bin/env bash
# Release build of the web image with the version stamp guaranteed (issue #574).
# A plain `docker build` without --build-arg COWORK_VERSION stamps version.json as
# 0.2.0+...; this always passes it, turns on the Dockerfile guard, and checks the
# built image's dist/version.json before returning.
#
# Since the repo split cutover (#952) the build context is an ASSEMBLED release tree: the
# unpacked deploy/tools/assemble-release.sh tarball (noevia/, web/, core/, services/, rs/,
# rs-pins/, release-refs), built with noevia/build/web.Dockerfile. Since the monorepo
# consolidation every part of that tree comes from this repo at <sha>. On the server that tree is
# releases/<sha>/ itself.
#
# Usage: build-web-release.sh <sha> [tree-dir]
#   tree-dir defaults to $COWORK_SOURCE_DIR when set, else the current directory.
# Tag: cowork-web:<sha> (the tag compose.yaml expects). Run on the Docker host.
set -euo pipefail
sha="${1:-}"
if [[ ! "$sha" =~ ^[0-9a-f]{7,40}$ ]]; then
  echo "usage: build-web-release.sh <release-sha> [tree-dir]" >&2
  exit 2
fi
tree="${2:-${COWORK_SOURCE_DIR:-.}}"
dockerfile="$tree/noevia/build/web.Dockerfile"
if [[ ! -f "$dockerfile" || ! -f "$tree/release-refs" ]]; then
  echo "error: $tree is not an assembled release tree (needs noevia/build/web.Dockerfile and release-refs; see deploy/tools/assemble-release.sh)" >&2
  exit 2
fi
# The tree must be the release being tagged: release-refs names the noevia sha it was assembled at.
tree_sha="$(sed -n 's/^NOEVIA_SHA=//p' "$tree/release-refs")"
if [[ "$tree_sha" != "$sha" ]]; then
  echo "error: $tree was assembled at noevia ${tree_sha:-<none>}, not $sha" >&2
  exit 2
fi
image="cowork-web:$sha"
# #1148: this helper never builds or tags Diary; the guard makes that a refusal, not a convention.
guard_script="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)/../preflight/diary-image-guard.sh"
[[ -f "$guard_script" ]] || { echo "error: $guard_script is missing; not building (#1148)" >&2; exit 2; }
# shellcheck source=../preflight/diary-image-guard.sh
source "$guard_script"
guard_diary_image docker build -f "$dockerfile" --build-arg "COWORK_VERSION=$sha" -t "$image" "$tree" || exit $?
# A tree from before the monorepo consolidation fetches the private noevia-rs pin through the BuildKit secret
# gh_read (lib/gh-read.sh; never an ARG). A monorepo tree carries its Rust snapshots (rs/, rs-pins/) and its
# Dockerfile mounts no secret, so none is read or passed.
secret_args=()
if grep -q 'id=gh_read' "$dockerfile"; then
  # shellcheck source=lib/gh-read.sh
  source "$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)/lib/gh-read.sh"
  gh_secret="$(gh_read_secret_arg)" || exit 2
  secret_args=(--secret "$gh_secret")
fi
oci_revision="${OCI_REVISION:-$sha}"
oci_source="${OCI_SOURCE:-https://github.com/sbstndalton/noevia}"
oci_version="${OCI_VERSION:-$sha}"
oci_created="${OCI_CREATED:-$(date -u +%Y-%m-%dT%H:%M:%SZ)}"
docker build ${secret_args[@]+"${secret_args[@]}"} -f "$dockerfile" \
  --build-arg "COWORK_VERSION=$sha" \
  --build-arg REQUIRE_RELEASE_VERSION=1 \
  --build-arg "OCI_REVISION=$oci_revision" \
  --build-arg "OCI_SOURCE=$oci_source" \
  --build-arg "OCI_VERSION=$oci_version" \
  --build-arg "OCI_CREATED=$oci_created" \
  -t "$image" "$tree"
stamped="$(docker run --rm --entrypoint cat "$image" /app/dist/version.json)"
if ! grep -q "\"version\":\"$sha\"" <<<"$stamped"; then
  echo "error: $image dist/version.json is not stamped with $sha: $stamped" >&2
  exit 1
fi
echo "ok: $image stamped $sha ($stamped)"
