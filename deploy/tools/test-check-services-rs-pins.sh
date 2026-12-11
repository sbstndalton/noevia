#!/usr/bin/env bash
# check-services-rs-pins.sh: lock with and without the optional services rs keys.
set -u
here="$(cd -- "$(dirname -- "$0")" && pwd)"
chk="$here/check-services-rs-pins.sh"
work="$(mktemp -d "${TMPDIR:-/tmp}/services-rs-pins-test.XXXXXX")"
trap 'rm -rf "$work"' EXIT
A=$(printf 'a%.0s' $(seq 40)); B=$(printf 'b%.0s' $(seq 40)); C=$(printf 'c%.0s' $(seq 40))
SA=$(printf '1%.0s' $(seq 64)); SB=$(printf '2%.0s' $(seq 64)); SC=$(printf '3%.0s' $(seq 64))
S1=$(printf 'd%.0s' $(seq 40)); S2=$(printf 'e%.0s' $(seq 40))

tree() { # <ref> <sha>
  rm -rf "$work/tree"
  for s in model-manager ocr diary docling laya; do
    mkdir -p "$work/tree/services/$s"
    printf 'FROM rust\nARG NOEVIA_RS_REF=%s\nARG NOEVIA_RS_SHA256=%s\n' "$1" "$2" > "$work/tree/services/$s/Dockerfile"
  done
}
lock() { # <file> <services-ref> [<services-rs-ref> <services-rs-sha>]
  printf 'NOEVIA_RS_REF=%s\nNOEVIA_RS_SHA256=%s\nNOEVIA_SERVICES_REF=%s\n' "$B" "$SB" "$2" > "$1"
  if [ $# -ge 4 ]; then printf 'NOEVIA_SERVICES_RS_REF=%s\nNOEVIA_SERVICES_RS_SHA256=%s\n' "$3" "$4" >> "$1"; fi
}
lock "$work/base" "$S1"

fails=0; passes=0
check() { # <name> <want-rc> <msg-grep|-> <args...>
  local name="$1" want="$2" msg="$3"; shift 3
  out=$(bash "$chk" "$@" 2>&1); rc=$?
  if { [ "$want" = 0 ] && [ $rc -eq 0 ]; } || { [ "$want" = 1 ] && [ $rc -ne 0 ] && echo "$out" | grep -q -- "$msg"; }; then
    passes=$((passes+1)); echo "ok - $name"
  else fails=$((fails+1)); echo "FAIL - $name (rc=$rc): $out"; fi
}

tree "$B" "$SB"; lock "$work/l" "$S2"
check "no services keys, Dockerfiles at the main rs pin pass (base not needed)" 0 - "$work/tree" "$work/l"
check "no services keys, Dockerfiles at an older rs fail" 1 "NOEVIA_RS_REF != release/versions.lock NOEVIA_RS_REF" "$(tree "$A" "$SA"; echo "$work/tree")" "$work/l"
tree "$B" "$SC"
check "no services keys, wrong sha256 fails" 1 "NOEVIA_RS_SHA256 !=" "$work/tree" "$work/l"

tree "$A" "$SA"; lock "$work/l" "$S1" "$A" "$SA"
check "drift declared, Services pin unchanged, Dockerfiles at the services rs pass" 0 - "$work/tree" "$work/l" "$work/base"
check "drift declared, Dockerfiles at the main rs fail" 1 "NOEVIA_SERVICES_RS_REF" "$(tree "$B" "$SB"; echo "$work/tree")" "$work/l" "$work/base"
check "drift declared, Dockerfiles at a third revision fail" 1 "NOEVIA_SERVICES_RS_REF" "$(tree "$C" "$SC"; echo "$work/tree")" "$work/l" "$work/base"
tree "$A" "$SC"
check "drift declared, ref right but sha256 differs fails" 1 "NOEVIA_RS_SHA256" "$work/tree" "$work/l" "$work/base"
tree "$A" "$SA"
check "drift declared without a base lock fails" 1 "base branch lock is unavailable" "$work/tree" "$work/l"
lock "$work/l" "$S2" "$A" "$SA"
check "drift declared and the Services pin moved fails" 1 "NOEVIA_SERVICES_REF moved" "$work/tree" "$work/l" "$work/base"
lock "$work/l" "$S1" "$B" "$SB"; tree "$B" "$SB"
check "redundant services keys fail" 1 "remove the redundant services rs keys" "$work/tree" "$work/l" "$work/base"
printf 'NOEVIA_RS_REF=%s\nNOEVIA_RS_SHA256=%s\nNOEVIA_SERVICES_REF=%s\nNOEVIA_SERVICES_RS_REF=%s\n' "$B" "$SB" "$S1" "$A" > "$work/l"
check "only one services key fails" 1 "must both be set" "$work/tree" "$work/l" "$work/base"

# Monorepo layout: no Rust keys in the lock; the five sidecars agree on one pin, which must be in the repo history.
printf 'NOEVIA_LAYOUT=monorepo\n' > "$work/m"
mkdir -p "$work/nogit"
export NOEVIA_REPO="$work/nogit"
tree "$A" "$SA"
check "monorepo: agreeing sidecar pins pass" 0 - "$work/tree" "$work/m"
sed -i.bak "s/^ARG NOEVIA_RS_REF=.*/ARG NOEVIA_RS_REF=$C/" "$work/tree/services/ocr/Dockerfile"
check "monorepo: one sidecar on another rs fails" 1 "differs from the other sidecars" "$work/tree" "$work/m"
tree "$A" "$SA"; printf 'NOEVIA_LAYOUT=monorepo\nNOEVIA_RS_REF=%s\n' "$A" > "$work/m2"
check "monorepo: a lock Rust pin fails" 1 "must not pin NOEVIA_RS_REF" "$work/tree" "$work/m2"
git init -q "$work/g" && git -C "$work/g" -c user.name=t -c user.email=t@example.invalid commit -q --allow-empty -m non-rs
no_cargo="$(git -C "$work/g" rev-parse HEAD)"
: > "$work/g/Cargo.toml" && git -C "$work/g" add Cargo.toml && git -C "$work/g" -c user.name=t -c user.email=t@example.invalid commit -q -m rs
in_hist="$(git -C "$work/g" rev-parse HEAD)"
NOEVIA_REPO="$work/g"; tree "$in_hist" "$SA"
check "monorepo: a pin in the history passes" 0 - "$work/tree" "$work/m"
tree "$no_cargo" "$SA"
check "monorepo: a history commit without Cargo.toml fails" 1 "not a noevia-rs commit" "$work/tree" "$work/m"
tree "$A" "$SA"
check "monorepo: a pin outside the history fails" 1 "not in this repo's history" "$work/tree" "$work/m"
unset NOEVIA_REPO

# The model manager alone may pin the rs/ subtree of this repo's own history (ARG NOEVIA_RS_SUBTREE=rs).
git init -q "$work/h" && mkdir -p "$work/h/rs" && : > "$work/h/Cargo.toml" && : > "$work/h/rs/Cargo.toml" \
  && git -C "$work/h" add -A && git -C "$work/h" -c user.name=t -c user.email=t@example.invalid commit -q -m both
both="$(git -C "$work/h" rev-parse HEAD)"
git init -q "$work/h2" && mkdir -p "$work/h2/rs" && : > "$work/h2/Cargo.toml" && git -C "$work/h2" add -A \
  && git -C "$work/h2" -c user.name=t -c user.email=t@example.invalid commit -q -m rootonly
rootonly="$(git -C "$work/h2" rev-parse HEAD)"
subtree_tree() { # <model-manager-ref> <others-ref> <others-sha>
  tree "$2" "$3"
  printf 'FROM rust\nARG NOEVIA_RS_REF=%s\nARG NOEVIA_RS_SHA256=%s\nARG NOEVIA_RS_SUBTREE=rs\n' "$1" "$SB" > "$work/tree/services/model-manager/Dockerfile"
}
NOEVIA_REPO="$work/nogit"; export NOEVIA_REPO
subtree_tree "$B" "$A" "$SA"
check "monorepo: model-manager on an rs/ subtree pin and the other four agreeing pass" 0 - "$work/tree" "$work/m"
subtree_tree "$B" "$A" "$SA"; sed -i.bak "s/^ARG NOEVIA_RS_REF=.*/ARG NOEVIA_RS_REF=$C/" "$work/tree/services/ocr/Dockerfile"
check "monorepo: with a subtree model-manager the other four must still agree" 1 "differs from the other sidecars" "$work/tree" "$work/m"
subtree_tree "$B" "$A" "$SA"; printf 'ARG NOEVIA_RS_SUBTREE=rs\n' >> "$work/tree/services/ocr/Dockerfile"
check "monorepo: another sidecar with NOEVIA_RS_SUBTREE fails" 1 "only model-manager may pin an rs/ subtree" "$work/tree" "$work/m"
subtree_tree "$B" "$A" "$SA"; sed -i.bak 's/^ARG NOEVIA_RS_SUBTREE=.*/ARG NOEVIA_RS_SUBTREE=bins/' "$work/tree/services/model-manager/Dockerfile"
check "monorepo: a subtree other than rs fails" 1 "NOEVIA_RS_SUBTREE must be rs" "$work/tree" "$work/m"
subtree_tree "$B" "$A" "$SA"; printf 'ARG NOEVIA_RS_SUBTREE=rs\n' >> "$work/tree/services/model-manager/Dockerfile"
check "monorepo: a second NOEVIA_RS_SUBTREE line fails" 1 "exactly one ARG NOEVIA_RS_SUBTREE= line" "$work/tree" "$work/m"
 NOEVIA_REPO="$work/h"; NOEVIA_PIN_MAIN="$both"; export NOEVIA_PIN_MAIN; subtree_tree "$both" "$both" "$SA"
check "monorepo: a subtree pin with rs/Cargo.toml in the history passes" 0 - "$work/tree" "$work/m"
NOEVIA_REPO="$work/h2"; NOEVIA_PIN_MAIN="$rootonly"; subtree_tree "$rootonly" "$rootonly" "$SA"
check "monorepo: a subtree pin without rs/Cargo.toml fails" 1 "has no rs/Cargo.toml" "$work/tree" "$work/m"
NOEVIA_REPO="$work/h"; NOEVIA_PIN_MAIN="$both"; subtree_tree "$A" "$both" "$SA"
check "monorepo: a subtree pin outside the history fails" 1 "subtree pin $A is not in this repo's history\|subtree pin $A is not in the history of" "$work/tree" "$work/m"
# ...and it must be on main, not merely in the history of the commit being built (a PR must not pin its own branch)
git -C "$work/h" -c user.name=t -c user.email=t@example.invalid commit -q --allow-empty -m later; later="$(git -C "$work/h" rev-parse HEAD)"
NOEVIA_PIN_MAIN="$both"; subtree_tree "$later" "$later" "$SA"
check "monorepo: a subtree pin newer than main fails" 1 "is not in the history of $both" "$work/tree" "$work/m"
subtree_tree "$both" "$both" "$SA"
check "monorepo: a subtree pin on main passes" 0 - "$work/tree" "$work/m"
NOEVIA_PIN_MAIN=no-such-ref
check "monorepo: no main ref to check against fails closed" 1 "no no-such-ref to check" "$work/tree" "$work/m"
unset NOEVIA_PIN_MAIN
unset NOEVIA_REPO

# #2894: a later empty ARG line resets the pin the image builds with; the check must not read past it.
NOEVIA_REPO="$work/nogit"; export NOEVIA_REPO
for k in NOEVIA_RS_REF NOEVIA_RS_SHA256; do
  tree "$A" "$SA"; printf 'ARG %s=\n' "$k" >> "$work/tree/services/ocr/Dockerfile"
  check "monorepo: a second, empty ARG $k= line fails" 1 "exactly one ARG $k= line" "$work/tree" "$work/m"
  tree "$B" "$SB"; printf 'ARG %s=\n' "$k" >> "$work/tree/services/diary/Dockerfile"; lock "$work/l" "$S2"
  check "lock pins: a second, empty ARG $k= line fails" 1 "exactly one ARG $k= line" "$work/tree" "$work/l"
done
tree "$A" "$SA"; sed -i.bak '/^ARG NOEVIA_RS_SHA256=/d' "$work/tree/services/ocr/Dockerfile"
check "monorepo: a missing ARG NOEVIA_RS_SHA256 line fails with its name" 1 "exactly one ARG NOEVIA_RS_SHA256= line" "$work/tree" "$work/m"
unset NOEVIA_REPO

echo "$passes passed, $fails failed"; [ "$fails" = 0 ]
