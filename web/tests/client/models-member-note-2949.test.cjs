'use strict';
// #2949: a member's Models page said "Change one here ... Only an administrator can change these" above the
// Fast / Smart / Code / Vision / Creative rows, which are the member's own routing (changed under Routing). The
// note now says which rows are theirs and which only an administrator changes. (The repo renders no components
// in node tests, so the wiring is pinned from source, like reranker-switch-2397.test.cjs.)
const test = require('node:test'), assert = require('node:assert/strict');
const fs = require('node:fs'), path = require('node:path');
const { catalogue, LOCALES } = require('./i18n-catalogue.cjs');

const src = fs.readFileSync(path.join(__dirname, '../../src/components/models/ServiceAssignments.tsx'), 'utf8');

test('#2949 a member gets their own note, not the administrator intro plus "only an administrator can change these"', () => {
  assert.doesNotMatch(src, /mm\.assign\.readOnly/, 'the blanket read-only sentence is gone');
  assert.match(src, /\{info && !admin \? t\('mm\.assign\.memberNote'\) : t\('mm\.assign\.intro'\)\}/);
});

test('#2949 the member note names the routing rows as theirs and the way to change them, and the rest as administrator-only', () => {
  const en = catalogue('en-GB');
  const note = en['mm.assign.memberNote'];
  assert.ok(note, 'en-GB has the key');
  for (const word of ['Fast', 'Smart', 'your own routing', 'Routing', 'administrator', 'other rows']) assert.ok(note.includes(word), `mentions ${word}`);
  assert.doesNotMatch(note, /Change one here/);
  assert.equal(en['mm.assign.readOnly'], undefined);
});

test('#2949 every language has the note and none keeps the old sentence', () => {
  for (const locale of LOCALES) {
    const c = catalogue(locale);
    assert.ok(c['mm.assign.memberNote'], `${locale} has mm.assign.memberNote`);
    assert.equal(c['mm.assign.readOnly'], undefined, `${locale} dropped mm.assign.readOnly`);
  }
});
