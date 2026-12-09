#!/bin/sh
# Install the host-hygiene git hooks (pre-commit and pre-push). Idempotent: running it twice
# changes nothing, and an existing hook is extended, never overwritten.
# Do not bypass with --no-verify: the pre-push hook and CI scan again, and a bypass is a leak.
set -eu

root=$(git rev-parse --show-toplevel)
hooks=$(git -C "$root" rev-parse --git-path hooks)
case "$hooks" in /*) ;; *) hooks="$root/$hooks" ;; esac
mkdir -p "$hooks"

BEGIN='# >>> host-hygiene >>>'
END='# <<< host-hygiene <<<'

install_one() {
  name=$1
  body=$2
  file="$hooks/$name"
  if [ -f "$file" ] && grep -qF "$BEGIN" "$file"; then
    # replace our block in place (keeps anything else the hook does)
    tmp=$(mktemp)
    awk -v b="$BEGIN" -v e="$END" '
      $0==b {skip=1}
      !skip {print}
      $0==e {skip=0}
    ' "$file" >"$tmp"
    mv "$tmp" "$file"
  fi
  if [ ! -f "$file" ]; then
    printf '#!/bin/sh\n' >"$file"
  fi
  {
    printf '%s\n' "$BEGIN"
    printf '%s\n' "$body"
    printf '%s\n' "$END"
  } >>"$file"
  chmod +x "$file"
}

install_one pre-commit 'scan="$(git rev-parse --show-toplevel)/tools/host-hygiene/scan.py"
if [ -f "$scan" ]; then python3 "$scan" --staged || exit 1; fi'

install_one pre-push 'scan="$(git rev-parse --show-toplevel)/tools/host-hygiene/scan.py"
if [ -f "$scan" ]; then python3 "$scan" --push "$1" || exit 1; fi'

echo "host-hygiene: hooks installed in $hooks"
