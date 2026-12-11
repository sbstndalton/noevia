#!/usr/bin/env bash
# Read-only. Fails if a plain archive holds a secret file by name, or any value from the given secret files.
#   check-backup-secrets.sh ARCHIVE SECRET_FILE...
# SECRET_FILE is either KEY=value lines (.env) or a raw one-line secret. Values are never printed.
# Works on tar / tar.gz / tar.zst, including DaServer Appdata Backup archives. It does not open nested archives.
set -euo pipefail
umask 077
[ $# -ge 2 ] || { echo "usage: $0 ARCHIVE SECRET_FILE..." >&2; exit 2; }
archive=$1; shift
pat=$(mktemp "$(dirname "$archive")/.patterns.XXXXXX"); trap 'rm -f "$pat"' EXIT
for f in "$@"; do
  sed -e 's/^[A-Za-z_][A-Za-z0-9_]*=//' -e 's/^["'\'']//' -e 's/["'\'']$//' "$f" | awk 'length >= 16' >> "$pat"
done
[ -s "$pat" ] || { echo "no secret values to look for; refusing a vacuous pass" >&2; exit 2; }
names=$(tar -tf "$archive")
if grep -E '(^|/)(\.env|[^/]*\.env|auth\.json|auth\.lock|\.api_key|[^/]*\.key|app-key-pepper)$|(^|/)pairing/' <<<"$names"; then
  echo "FAIL: secret files (listed above) are in the archive"; exit 1
fi
set +o pipefail
hits=$(tar -xOf "$archive" | LC_ALL=C grep -a -c -F -f "$pat" || true)
[ "${hits:-0}" = 0 ] || { echo "FAIL: $hits lines contain a secret value"; exit 1; }
echo "ok: $(wc -l <<<"$names") entries, none of $(wc -l < "$pat") secret values present"
