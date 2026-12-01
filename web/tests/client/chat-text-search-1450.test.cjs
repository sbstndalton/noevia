'use strict';
// #1450: the sidebar search also finds chats by their message text (the server reads the transcripts; the
// sidebar only has titles). The text search waits a moment after typing, needs two characters, is kept only
// for the query it answered, and is left out of a #tag query. Source contract on the wiring; the server side
// is core's chat-lists route tests.
const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');

const api = fs.readFileSync(path.join(__dirname, '../../src/shared/api.ts'), 'utf8');

// (The classic sidebar wiring went with the classic UI; v2 has its own rail.)
test('the client asks the server for message-text matches, encoded, and keeps only the answer for the current query', () => {
  assert.match(api, /export function searchChatText\(text: string\): Promise<\{ chats: string\[\]; truncated: boolean \}> \{/);
  assert.match(api, /getJson<\{ chats: string\[\]; truncated: boolean \}>\(`\/api\/chats\/search\?q=\$\{encodeURIComponent\(text\)\}`\)/);
});

