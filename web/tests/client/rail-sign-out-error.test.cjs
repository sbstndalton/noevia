'use strict';
// A failed sign-out in the v2 account menu (and on Settings → Account) must be reported, not left as an unhandled
// promise rejection. The menu item is radix-driven, so this checks the wiring in the source: every signOut() call has a
// catch that shows the translated message (shell.signOutFailed in the v2 shell catalogue).
const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');

const root = path.resolve(__dirname, '../..');
const rail = fs.readFileSync(path.join(root, 'src/v2/shell/Rail.tsx'), 'utf8');
const panes = fs.readFileSync(path.join(root, 'src/v2/shell/SettingsPanes.tsx'), 'utf8');
const shellEn = fs.readFileSync(path.join(root, 'src/v2/i18n/shell/en-GB.ts'), 'utf8');

test('the account menu sign-out reports a failure instead of leaving it unhandled', () => {
  const calls = [...rail.matchAll(/signOut\(\)/g)];
  assert.ok(calls.length >= 1, 'the account menu no longer calls signOut()');
  assert.equal(rail.match(/onSelect=\{\(\) => void signOut\(\)\}/), null, 'the Sign out item still fires signOut() with no catch');
  assert.match(rail, /signOut\(\)\.catch\(\(\) => window\.alert\(t\('shell\.signOutFailed'\)\)\)/);
});

test('the Settings → Account sign-out button reports a failure too', () => {
  assert.equal(panes.match(/onClick=\{\(\) => void signOut\(\)\}/), null);
  assert.match(panes, /signOut\(\)\.catch\(\(\) => window\.alert\(t\('shell\.signOutFailed'\)\)\)/);
});

test('the sign-out failure message exists in the en-GB source', () => {
  assert.match(shellEn, /"shell\.signOutFailed": "Could not sign out\. Please retry\."/);
});
