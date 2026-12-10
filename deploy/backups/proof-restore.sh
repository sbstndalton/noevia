#!/bin/bash
# proof-restore.sh --age <age> --recipients <recipients file> --identity <identity file> [--size-mb N] [--sums <SHA256SUMS>] (noevia#3586)
# The restore proof for a set of recipients, with the EXACT recipient file the install will pin. Synthetic data only.
#   1. prints the recipients file's sha256 (and, with --sums, checks it against that file's line for "recipients.txt"),
#      the number of public lines, and refuses a file that holds a private key line;
#   2. encrypts a synthetic random file (default 20 MB) with `age -R <that file>`, decrypts it with the identity, and
#      compares sha256;
#   3. the archive leg, the command the runbook gives: a synthetic tar.zst is encrypted the same way, decrypted to a file
#      and listed with `tar -I zstd -tf`; the listing must equal the original archive's listing;
#   4. a wrong identity (a fresh throwaway key, when age-keygen is next to age) must fail and write nothing.
# Prints PASS/FAIL lines, names, sizes and hashes only: never a key, never file content. Exit 0 only when all pass.
# Files are made in a private folder under $PROOF_TMP (default: the current folder) and removed at exit.
set -uo pipefail; umask 077
AGE=; RCPT=; IDF=; MB=20; SUMS=
while [ $# -gt 0 ]; do case "$1" in
  --age) AGE=${2:?}; shift ;; --recipients) RCPT=${2:?}; shift ;; --identity) IDF=${2:?}; shift ;;
  --size-mb) MB=${2:?}; shift ;; --sums) SUMS=${2:?}; shift ;;
  *) echo "usage: proof-restore.sh --age <age> --recipients <file> --identity <file> [--size-mb N] [--sums <SHA256SUMS>]"; exit 64 ;; esac; shift; done
[ -x "$AGE" ] && [ -r "$RCPT" ] && [ -r "$IDF" ] || { echo "FAIL inputs: --age (executable), --recipients and --identity (readable) are needed"; exit 64; }
[[ "$MB" =~ ^[0-9]+$ ]] && [ "$MB" -ge 1 ] || { echo "FAIL --size-mb"; exit 64; }
for t in sha256sum tar head od; do command -v "$t" >/dev/null 2>&1 || { echo "FAIL missing tool $t"; exit 64; }; done
W=$(mktemp -d "${PROOF_TMP:-$PWD}/.proof-restore.XXXXXX") || exit 1; trap 'rm -rf -- "$W"' EXIT
fails=0
pass() { echo "PASS $*"; }
fail() { echo "FAIL $*"; fails=$((fails + 1)); }
rsha=$(sha256sum <"$RCPT" | cut -c1-64)
echo "recipients_file=$(basename -- "$RCPT") sha256=$rsha public_lines=$(grep -cE '^age1pq1[02-9ac-hj-np-z]+$' "$RCPT" || true)"
if grep -qi 'AGE-SECRET-KEY' "$RCPT"; then fail "recipients file holds a private key line"; exit 1; fi
[ -z "$(grep -vE '^(#.*|age1pq1[02-9ac-hj-np-z]+|[[:space:]]*)$' "$RCPT")" ] && pass "recipients file: only comments and age1pq1 public lines" || fail "recipients file has another kind of line"
if [ -n "$SUMS" ]; then
  want=$(awk '$2 == "recipients.txt" || $2 == "*recipients.txt" {print $1}' "$SUMS" 2>/dev/null | head -n 1)
  [ -n "$want" ] && [ "$want" = "$rsha" ] && pass "recipients file sha256 equals the bundle SHA256SUMS line" || fail "recipients file sha256 does not match the bundle SHA256SUMS"
fi
# 1. plain file round trip
head -c $((MB * 1048576)) /dev/urandom >"$W/proof.bin"; h0=$(sha256sum <"$W/proof.bin" | cut -c1-64)
"$AGE" -e -R "$RCPT" -o "$W/proof.bin.age" "$W/proof.bin" && [ "$(head -n 1 "$W/proof.bin.age")" = age-encryption.org/v1 ] && pass "encrypted $MB MB synthetic file with age -R <that recipients file>" || fail "encrypt"
st=$(head -c 65536 "$W/proof.bin.age" | LC_ALL=C grep -a -c '^-> mlkem768x25519 ' || true)
[ "${st:-0}" = "$(grep -cE '^age1pq1[02-9ac-hj-np-z]+$' "$RCPT")" ] && pass "header: one post-quantum stanza per recipient ($st)" || fail "header stanza count $st"
h1=$("$AGE" -d -i "$IDF" "$W/proof.bin.age" 2>/dev/null | sha256sum | cut -c1-64)
[ "$h1" = "$h0" ] && pass "decrypted with the identity: sha256 identical ($h0)" || fail "decrypted bytes differ"
# 2. archive leg
command -v zstd >/dev/null 2>&1 || { fail "archive leg needs zstd (the runbook's tar -I zstd -tf)"; echo "proof=FAILED ($fails)"; exit 1; }
mkdir -p "$W/tree/sub"; head -c 30000 /dev/urandom >"$W/tree/a.bin"; head -c 5000 /dev/urandom >"$W/tree/sub/b.bin"
tar -I zstd -cf "$W/set.tar.zst" -C "$W/tree" . || { fail "make the synthetic archive"; }
tar -I zstd -tf "$W/set.tar.zst" | LC_ALL=C sort >"$W/list.want"
"$AGE" -e -R "$RCPT" -o "$W/set.tar.zst.age" "$W/set.tar.zst" && "$AGE" -d -i "$IDF" -o "$W/dec.tar.zst" "$W/set.tar.zst.age" 2>/dev/null
tar -I zstd -tf "$W/dec.tar.zst" 2>/dev/null | LC_ALL=C sort >"$W/list.got"
[ -s "$W/list.got" ] && cmp -s "$W/list.want" "$W/list.got" && pass "tar -I zstd -tf on the decrypted archive lists $(wc -l <"$W/list.got") entries, equal to the original" || fail "archive listing after decrypt"
# 3. wrong identity
kg=$(dirname -- "$AGE")/age-keygen
if [ -x "$kg" ] && "$kg" -pq -o "$W/wrong.id" >/dev/null 2>&1; then
  rm -f "$W/wrong.out"; "$AGE" -d -i "$W/wrong.id" -o "$W/wrong.out" "$W/proof.bin.age" >/dev/null 2>&1; rc=$?
  [ "$rc" != 0 ] && [ ! -s "$W/wrong.out" ] && pass "a wrong identity fails (rc $rc) and writes nothing" || fail "wrong identity was accepted"
else echo "skip wrong-identity check (age-keygen not next to age)"; fi
[ "$fails" = 0 ] && { echo "proof=OK"; exit 0; } || { echo "proof=FAILED ($fails)"; exit 1; }
