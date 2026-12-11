#!/bin/bash
# Guard for the vendored upstream code under deploy/cli-runner/sidecar (see VENDOR.md). Run from the repo root.
set -u
S=deploy/cli-runner/sidecar
V=$S/vendor
fail=0
bad() { echo "check-vendor: $*" >&2; fail=1; }

grep -q '^Copyright (c) 2026 T3 Tools Inc\.$' "$V/LICENSE" || bad "vendor/LICENSE lost the upstream copyright line"
grep -q '^MIT License' "$V/LICENSE" || bad "vendor/LICENSE is not the MIT text"
grep -q '92ef2e37' "$S/VENDOR.md" || bad "VENDOR.md does not name the pinned commit"
[ -f "$S/THIRD-PARTY.md" ] || bad "THIRD-PARTY.md is missing"

# no stray archive metadata (macOS ._* AppleDouble files, .DS_Store) anywhere under the sidecar
junk=$(find "$S" \( -name '._*' -o -name '.DS_Store' \) -print)
[ -z "$junk" ] || bad "stray metadata files: $junk"

# every vendored file matches the recorded hash, and no file is unlisted
tmp=$(mktemp); trap 'rm -f "$tmp"' EXIT
(cd "$S" && find vendor -type f | LC_ALL=C sort | xargs sha256sum) >"$tmp"
if ! diff -q "$tmp" "$S/VENDOR.sha256" >/dev/null; then
  bad "vendored files differ from VENDOR.sha256 (changed, added or removed): $(diff "$tmp" "$S/VENDOR.sha256" | grep -c '^[<>]') lines"
  diff "$tmp" "$S/VENDOR.sha256" | head -10 >&2
fi

# package manifests: no scripts (nothing runs at install), and effect 4.1.6 is the only dependency
for pj in "$V"/*/package.json "$S/package.json"; do
  [ -f "$pj" ] || { bad "$pj is missing"; continue; }
  python3 - "$pj" <<'PY' || bad "$pj: must have no scripts, no dev/optional/peer dependencies and only effect 4.1.6"
import json, sys
d = json.load(open(sys.argv[1]))
ok = (not d.get("scripts")
      and not any(d.get(k) for k in ("devDependencies", "optionalDependencies", "peerDependencies", "bin", "postinstall"))
      and d.get("dependencies") == {"effect": "4.1.6"})
sys.exit(0 if ok else 1)
PY
done
[ -f "$S/package-lock.json" ] || bad "package-lock.json is missing (the image installs with npm ci --ignore-scripts)"

# upstream brand: allowed only in the three attribution files
brand='t3tools|T3 Code|T3 Tools|T3 Connect|T3Wordmark|t3\.codes|t3code|pingdotgg|\bT3_|\bT3\b'
hits=$(grep -rInE "$brand" "$S" --exclude=VENDOR.sha256 --exclude=check-vendor.sh --exclude=package-lock.json \
  | grep -vE "^$S/(vendor/LICENSE|VENDOR\.md|THIRD-PARTY\.md):" || true)
[ -z "$hits" ] || bad "upstream brand name outside the attribution files:
$hits"

# files that read tokens, credentials or usage
names=$(find "$S" -type f \( -iname '*usage*' -o -iname '*credential*' -o -iname '*tokenbroker*' -o -iname '*chatgpt*' -o -iname '*managedhome*' \) ! -name check-vendor.sh)
[ -z "$names" ] || bad "credential/usage reader files present: $names"

src=(--include='*.ts' --include='*.cts' --include='*.mts' --include='*.js' --include='*.cjs' --include='*.mjs' --include='*.json')

# imports: relative, effect or effect/*, and node:util only; no dynamic import, require or other loaders
mods=$(grep -rIhoE "(from|import)[[:space:]]+[\"'][^\"']+[\"']" "$V" "${src[@]}" | sed -E "s/^(from|import)[[:space:]]+[\"']//; s/[\"']$//" | sort -u)
while IFS= read -r m; do
  [ -z "$m" ] && continue
  case "$m" in ./*|../*|effect|effect/*|node:util) ;; *) bad "import outside the allow-list (relative, effect, effect/*, node:util): $m" ;; esac
done <<<"$mods"
dyn=$(grep -rInE "\brequire\(|\bimport\(|\beval\(|new Function\b|createRequire|\bprocess\.(env|exit|argv|cwd|kill|stdin|stdout|stderr|binding|dlopen)|globalThis|new WebSocket|child_process|node:(fs|net|http|https|http2|dns|os|tls|dgram|worker_threads|vm|cluster|path|crypto|module)\b" "$V" "${src[@]}" | grep -vE '^\S+:[0-9]+:[[:space:]]*(//|\*)' || true)
[ -z "$dyn" ] || bad "forbidden construct (dynamic load, process/global access, fs/net/os module, eval) in vendored code:
$dyn"

# token/credential paths, network calls, telemetry, update checks (generated schema files only describe types)
code=$(grep -rInE 'homedir\(|\.credentials|auth\.json|keychain|Keychain' "$V" "${src[@]}" | grep -v '/_generated/' || true)
[ -z "$code" ] || bad "token/credential path access in vendored code:
$code"
net=$(grep -rInE 'fetch\(|XMLHttpRequest|https?\.request|net\.connect|dns\.|checkForUpdate|autoUpdate|sendBeacon' "$V" "${src[@]}" | grep -v '/_generated/' || true)
[ -z "$net" ] || bad "network or update-check call in vendored code:
$net"

[ "$fail" = 0 ] && echo "check-vendor: ok"
exit "$fail"
