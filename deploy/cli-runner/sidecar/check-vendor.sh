#!/bin/bash
# Guard for the vendored upstream code under deploy/cli-runner/sidecar (see VENDOR.md). Run from the repo root.
set -u
S=deploy/cli-runner/sidecar
fail=0
bad() { echo "check-vendor: $*" >&2; fail=1; }

grep -q '^Copyright (c) 2026 T3 Tools Inc\.$' "$S/vendor/LICENSE" || bad "vendor/LICENSE lost the upstream copyright line"
grep -q '^MIT License' "$S/vendor/LICENSE" || bad "vendor/LICENSE is not the MIT text"
grep -q '92ef2e37' "$S/VENDOR.md" || bad "VENDOR.md does not name the pinned commit"
[ -f "$S/THIRD-PARTY.md" ] || bad "THIRD-PARTY.md is missing"

# every vendored file matches the recorded hash, and no file is unlisted
tmp=$(mktemp); trap 'rm -f "$tmp"' EXIT
(cd "$S" && find vendor -type f ! -name '*.sha256' | LC_ALL=C sort | xargs sha256sum) >"$tmp"
if ! diff -q "$tmp" "$S/VENDOR.sha256" >/dev/null; then
  bad "vendored files differ from VENDOR.sha256 (changed, added or removed): $(diff "$tmp" "$S/VENDOR.sha256" | grep -c '^[<>]') lines"
  diff "$tmp" "$S/VENDOR.sha256" | head -10 >&2
fi

# upstream brand: allowed only in the three attribution files
brand='t3tools|T3 Code|T3 Tools|T3 Connect|T3Wordmark|t3\.codes|t3code|pingdotgg|\bT3_|\bT3\b'
hits=$(grep -rInE "$brand" "$S" --exclude=VENDOR.sha256 --exclude=check-vendor.sh \
  | grep -vE "^$S/(vendor/LICENSE|VENDOR\.md|THIRD-PARTY\.md):" || true)
[ -z "$hits" ] || bad "upstream brand name outside the attribution files:
$hits"

# files that read tokens, credentials or usage
names=$(find "$S" -type f \( -iname '*usage*' -o -iname '*credential*' -o -iname '*tokenbroker*' -o -iname '*chatgpt*' -o -iname '*managedhome*' \) ! -name check-vendor.sh)
[ -z "$names" ] || bad "credential/usage reader files present: $names"
code=$(grep -rInE 'homedir\(|\.credentials|auth\.json|keychain|Keychain' "$S/vendor" --include='*.ts' --include='*.js' --include='*.mjs' | grep -v '/_generated/' || true)
[ -z "$code" ] || bad "token/credential path access in vendored code:
$code"

# no telemetry, update check or network of its own (generated schema files only describe types)
net=$(grep -rInE 'fetch\(|XMLHttpRequest|https?\.request|net\.connect|dns\.|checkForUpdate|autoUpdate|sendBeacon' "$S/vendor" --include='*.ts' --include='*.js' --include='*.mjs' | grep -v '/_generated/' || true)
[ -z "$net" ] || bad "network or update-check call in vendored code:
$net"

[ "$fail" = 0 ] && echo "check-vendor: ok"
exit "$fail"
