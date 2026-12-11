#!/usr/bin/env bash
# Release lock vs the assembled sidecar Dockerfiles' Rust pins (CI "Assembled release").
#
#   check-services-rs-pins.sh <assembled-tree> <lock> [<base-lock>]
#
# Every services/{model-manager,ocr,diary,docling,laya}/Dockerfile in the assembled tree carries
# ARG NOEVIA_RS_REF / NOEVIA_RS_SHA256. They must equal the lock's NOEVIA_SERVICES_RS_REF /
# NOEVIA_SERVICES_RS_SHA256 when those optional keys are present, else NOEVIA_RS_REF /
# NOEVIA_RS_SHA256. The keys declare "the pinned Services tree was built against an older Rust
# revision than the web image": allowed only while NOEVIA_SERVICES_REF is unchanged against
# <base-lock> (the lock on the PR's base), and refused when they merely repeat the main rs keys.
# deploy/egress-proxy/Dockerfile and the web image always follow NOEVIA_RS_REF (checked in CI's egress job).
set -euo pipefail

tree="${1:?assembled tree}"; lock="${2:?lock file}"; base="${3:-}"
val() { sed -n "s/^$1=//p" "$2" | tail -1; }
fail() { echo "::error::$*"; exit 1; }
# arg KEY DOCKERFILE: sets ARGV to the value of the one `ARG KEY=` line. A second `ARG KEY=` line (even an empty one,
# which resets the default the image build uses) is refused: a command substitution of every match would drop the
# empty value and pass (#2894). Not itself run in $(...), so its fail line is printed.
arg() {
  [ "$(grep -c "^ARG $1=" "$2")" = 1 ] || fail "${2#"$tree"/} must have exactly one ARG $1= line"
  ARGV="$(sed -n "s/^ARG $1=//p" "$2")"
}

# Monorepo layout (NOEVIA_LAYOUT=monorepo): the lock pins no Rust ref. The five sidecar Dockerfiles must still
# agree on ONE noevia-rs ref and checksum, and with GIT_DIR or a checkout at hand (NOEVIA_REPO, default the
# current directory) that ref must be in the history of HEAD (an imported noevia-rs commit).
if [ "$(val NOEVIA_LAYOUT "$lock")" = monorepo ]; then
  for k in NOEVIA_RS_REF NOEVIA_RS_SHA256 NOEVIA_SERVICES_RS_REF NOEVIA_SERVICES_RS_SHA256; do
    [ -z "$(val "$k" "$lock")" ] || fail "monorepo layout: release/versions.lock must not pin $k"
  done
  want_ref=""; want_sum=""; subtree_pins=""
  for svc in model-manager ocr diary docling laya; do
    df="$tree/services/$svc/Dockerfile"
    [ -f "$df" ] || fail "services/$svc/Dockerfile missing from the assembled tree"
    arg NOEVIA_RS_REF "$df"; r="$ARGV"; arg NOEVIA_RS_SHA256 "$df"; s="$ARGV"
    [[ "$r" =~ ^[0-9a-f]{40}$ && "$s" =~ ^[0-9a-f]{64}$ ]] || fail "services/$svc/Dockerfile has no 40-hex NOEVIA_RS_REF and 64-hex NOEVIA_RS_SHA256"
    # Only the model manager may pin a subtree of THIS repo (a commit of its own history, tar = git archive <ref>:rs)
    # instead of the shared imported noevia-rs commit; it is checked below against rs/Cargo.toml and leaves the
    # agreement of the other four unchanged. Any other sidecar with the line is refused.
    if grep -q "^ARG NOEVIA_RS_SUBTREE=" "$df"; then
      [ "$svc" = model-manager ] || fail "services/$svc/Dockerfile: only model-manager may pin an rs/ subtree (ARG NOEVIA_RS_SUBTREE)"
      arg NOEVIA_RS_SUBTREE "$df"
      [ "$ARGV" = rs ] || fail "services/$svc/Dockerfile: NOEVIA_RS_SUBTREE must be rs"
      subtree_pins="$subtree_pins $r"
      continue
    fi
    [ -n "$want_ref" ] || { want_ref="$r"; want_sum="$s"; }
    [ "$r" = "$want_ref" ] && [ "$s" = "$want_sum" ] || fail "services/$svc/Dockerfile noevia-rs pin differs from the other sidecars ($want_ref)"
  done
  repo="${NOEVIA_REPO:-.}"
  if git -C "$repo" rev-parse --git-dir >/dev/null 2>&1; then
    for sp in $subtree_pins; do
      main="${NOEVIA_PIN_MAIN:-origin/main}"
      git -C "$repo" rev-parse --verify --quiet "$main^{commit}" >/dev/null \
        || fail "no $main to check the model manager's rs/ subtree pin $sp against (fetch main, or set NOEVIA_PIN_MAIN)"
      git -C "$repo" merge-base --is-ancestor "$sp" "$main" 2>/dev/null \
        || fail "the model manager's rs/ subtree pin $sp is not in the history of $main (pin a commit that is already on main)"
      git -C "$repo" merge-base --is-ancestor "$sp" HEAD 2>/dev/null \
        || fail "the model manager's rs/ subtree pin $sp is not in this repo's history (fetch with full history)"
      git -C "$repo" cat-file -e "$sp:rs/Cargo.toml" 2>/dev/null \
        || fail "the model manager's rs/ subtree pin $sp has no rs/Cargo.toml"
    done
    git -C "$repo" merge-base --is-ancestor "$want_ref" HEAD 2>/dev/null \
      || fail "the sidecars' noevia-rs pin $want_ref is not in this repo's history (fetch with full history)"
    git -C "$repo" cat-file -e "$want_ref:Cargo.toml" 2>/dev/null \
      || fail "the sidecars' noevia-rs pin $want_ref is not a noevia-rs commit"
  fi
  echo "services Dockerfile rs pins agree ($want_ref, monorepo layout)"
  exit 0
fi

rs_ref=$(val NOEVIA_RS_REF "$lock"); rs_sum=$(val NOEVIA_RS_SHA256 "$lock")
s_ref=$(val NOEVIA_SERVICES_RS_REF "$lock"); s_sum=$(val NOEVIA_SERVICES_RS_SHA256 "$lock")

want_ref="$rs_ref"; want_sum="$rs_sum"; src=NOEVIA_RS
if [ -n "$s_ref$s_sum" ]; then
  [[ "$s_ref" =~ ^[0-9a-f]{40}$ && "$s_sum" =~ ^[0-9a-f]{64}$ ]] \
    || fail "NOEVIA_SERVICES_RS_REF and NOEVIA_SERVICES_RS_SHA256 must both be set (40-hex ref, 64-hex sha256) or both absent"
  [ "$s_ref" != "$rs_ref" ] || [ "$s_sum" != "$rs_sum" ] \
    || fail "NOEVIA_SERVICES_RS_REF/SHA256 equal NOEVIA_RS_REF/SHA256: remove the redundant services rs keys"
  [ -n "$base" ] && [ -f "$base" ] \
    || fail "services rs keys declared drift but the base branch lock is unavailable, so an unchanged NOEVIA_SERVICES_REF cannot be shown"
  cur=$(val NOEVIA_SERVICES_REF "$lock"); old=$(val NOEVIA_SERVICES_REF "$base")
  { [ -n "$cur" ] && [ "$cur" = "$old" ]; } \
    || fail "services rs keys declare drift, which is only for releases that leave the Services pin alone, but NOEVIA_SERVICES_REF moved ($old -> $cur): drop NOEVIA_SERVICES_RS_REF/SHA256 and bump the Services Dockerfiles to NOEVIA_RS_REF"
  want_ref="$s_ref"; want_sum="$s_sum"; src=NOEVIA_SERVICES_RS
fi

for svc in model-manager ocr diary docling laya; do
  df="$tree/services/$svc/Dockerfile"
  [ -f "$df" ] || fail "services/$svc/Dockerfile missing from the assembled tree"
  arg NOEVIA_RS_REF "$df"; r="$ARGV"; arg NOEVIA_RS_SHA256 "$df"; s="$ARGV"
  [ "$r" = "$want_ref" ] \
    || fail "noevia-services $svc/Dockerfile NOEVIA_RS_REF != release/versions.lock ${src}_REF ($want_ref)"
  [ "$s" = "$want_sum" ] \
    || fail "noevia-services $svc/Dockerfile NOEVIA_RS_SHA256 != release/versions.lock ${src}_SHA256"
done
echo "services Dockerfile rs pins match $src keys ($want_ref)"
