'use strict';
// #3493 (live QA): the hints that tell a person where to set something up named three different Settings pages
// ("Settings → Storage", "Settings → Diary & storage", "Settings → Connected apps", and "Settings > Connectors" in
// the model's notes) and one of them showed the server setting MCP_NEXTCLOUD_ORIGINS, which the model then relayed
// as "open your MCP settings". Storage and connectors both live under Settings → Integrations. No hint names a
// server setting. Internal identifiers (nextcloud box ids and other internal names) are unchanged.
const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');

const OLD_PATHS = /Settings (?:→|>) (?:Storage|Diary & storage|Connected apps|Connectors)\b/;
const SERVER_SETTING = /\b[A-Z][A-Z0-9]*_[A-Z0-9_]{2,}\b/;

test('#3493: the tool-list reasons point at Settings → Integrations and name no server setting', () => {
  const { REASONS } = require('./toolboxes-permitted.cjs');
  for (const [code, text] of Object.entries(REASONS)) {
    assert.doesNotMatch(text, OLD_PATHS, code);
    assert.doesNotMatch(text, SERVER_SETTING, code);
  }
  assert.equal(REASONS.connect, 'Connect this account in Settings → Integrations first.');
  assert.equal(REASONS.signIn, 'Sign in to this service in Settings → Integrations first.');
});

test('#3493: the note for a named connector that is not available points at Settings > Integrations', () => {
  const { toolRouteNotes } = require('./tool-route-notes.cjs');
  const text = [true, false].map((automatic) => toolRouteNotes({ message: 'List my Nextcloud files', offered: [], onServer: ['nextcloud-files'], automatic })).join('\n');
  assert.match(text, /Settings > Integrations/);
  assert.doesNotMatch(text, OLD_PATHS);
});

test('#3493: no setup hint in the server sources names an old Settings page or a server setting', () => {
  // The literal hints of the files that give them; comments and identifiers are not user-facing.
  const files = ['mcp-wiring.cjs', 'toolboxes-permitted.cjs', 'tool-route-notes.cjs'];
  for (const file of files) {
    const source = fs.readFileSync(path.join(__dirname, file), 'utf8');
    const literals = source.match(/'(?:[^'\\\n]|\\.)*'|`(?:[^`\\]|\\.)*`/g) || [];
    for (const literal of literals.filter((l) => /Settings|ERROR:/.test(l))) {
      assert.doesNotMatch(literal, OLD_PATHS, `${file}: ${literal}`);
      assert.doesNotMatch(literal.replace(/\$\{[^}]*\}/g, ''), SERVER_SETTING, `${file}: ${literal}`);
    }
  }
});
