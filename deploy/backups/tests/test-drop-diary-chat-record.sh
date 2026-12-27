#!/usr/bin/env bash
# Tests deploy/backups/drop-diary-chat-record.sh on synthetic temp dirs only.
set -euo pipefail
HERE="$(cd -- "$(dirname -- "$0")" && pwd)"
DROP="$HERE/../drop-diary-chat-record.sh"

T="$(mktemp -d)"
trap 'rm -rf -- "$T"' EXIT

# Missing users/ succeeds with 0.
out="$(bash "$DROP" "$T")"
[ "$out" = "dropped_diary_chat_records=0" ] || { echo "FAIL missing users: $out"; exit 1; }

# Removes hermes-diary-chats.json across accounts, keeps other files, prints count only.
mkdir -p "$T/users/acct-a" "$T/users/acct-b"
echo '{"version":1}' > "$T/users/acct-a/hermes-diary-chats.json"
echo '{"version":1}' > "$T/users/acct-b/hermes-diary-chats.json"
echo '{"keep":true}' > "$T/users/acct-a/projects.json"
out="$(bash "$DROP" "$T")"
[ "$out" = "dropped_diary_chat_records=2" ] || { echo "FAIL drop count: $out"; exit 1; }
[ ! -e "$T/users/acct-a/hermes-diary-chats.json" ] || { echo "FAIL acct-a still present"; exit 1; }
[ ! -e "$T/users/acct-b/hermes-diary-chats.json" ] || { echo "FAIL acct-b still present"; exit 1; }
[ -f "$T/users/acct-a/projects.json" ] || { echo "FAIL unrelated file removed"; exit 1; }

# Refuses symlinked users directory.
S="$(mktemp -d)"
trap 'rm -rf -- "$T" "$S"' EXIT
ln -s "$T/users" "$S/users"
if bash "$DROP" "$S" >/dev/null 2>&1; then
  echo "FAIL symlinked users dir should be refused"
  exit 1
fi

echo "PASS test-drop-diary-chat-record"
