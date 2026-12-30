'use strict';
// Static CSS guardrails for next/rooms (Account/passkey/two-step colours-only, ModelsHome excluded, Allow cards untouched).
const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');

const read = (...parts) => fs.readFileSync(path.join(__dirname, '..', '..', ...parts), 'utf8');

test('rooms CSS keeps Account/passkey/two-step strictly colours-only and excludes ModelsHome and Allow cards', () => {
  const settingsCss = read('src/v2/next/rooms/settings.css');
  const workspaceCss = read('src/v2/next/rooms/workspace.css');
  assert.equal(workspaceCss.includes('data-models-home'), false, 'ModelsHome is not restyled in workspace.css');
  assert.match(workspaceCss, /\.text-fg-muted:not\(\[data-approval\] \*\)/);
  assert.match(workspaceCss, /:is\(\.border-border, \.border-t\):not\(\[data-approval\] \*\)/);

  const blocks = [...settingsCss.matchAll(/([^{}]+)\{([^{}]+)\}/g)];
  let seenAccountRule = 0;
  for (const [, rawSel, rawBody] of blocks) {
    const sel = rawSel.trim();
    const targetsAccount = sel.includes('[data-settings-section="account"]') || sel.includes('[data-settings-section="privacy-data"]');
    const isExcluded = sel.includes(':not([data-settings-section="account"]');
    if (!targetsAccount || isExcluded) continue;
    seenAccountRule += 1;
    assert.doesNotMatch(
      rawBody,
      /\b(border|border-radius|padding|margin|min-height|height|width|display|grid|flex|font-size|font-family|box-shadow|gap)\s*:/,
      `Account/privacy-data rule must stay colours-only: ${sel}`,
    );
  }
  assert.ok(seenAccountRule >= 2, 'expected colours-only rules for account/privacy-data');
});
