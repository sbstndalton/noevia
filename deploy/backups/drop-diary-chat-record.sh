#!/usr/bin/env bash
# drop-diary-chat-record.sh <ui-data-dir>
# Shared post-restore step (Security decision, Dec 25, 2026): removes every account's
# hermes-diary-chats.json AFTER restored app data is in place, so a restored backup with an
# older clean record can never un-mark chats that read the Diary after that backup.
# Deleting the record fails closed: every chat not recorded as begun after restart counts as marked.
# Prints counts only; never account IDs or file contents. Never follows symlinks.
set -euo pipefail

UI_DATA="${1:-}"
if [ -z "$UI_DATA" ] || [ "$UI_DATA" = "/" ] || [ ! -d "$UI_DATA" ]; then
  echo "drop-diary-chat-record: expected an existing UI_DATA_DIR path" >&2
  exit 2
fi

USERS_DIR="$UI_DATA/users"
if [ -L "$USERS_DIR" ]; then
  echo "drop-diary-chat-record: refusing symlinked users directory" >&2
  exit 2
fi
if [ ! -d "$USERS_DIR" ]; then
  echo "dropped_diary_chat_records=0"
  exit 0
fi

count=0
while IFS= read -r -d '' f; do
  rm -f -- "$f"
  count=$((count + 1))
done < <(find -P "$USERS_DIR" -mindepth 2 -maxdepth 2 \( -type f -o -type l \) -name 'hermes-diary-chats.json' -print0)

echo "dropped_diary_chat_records=$count"
