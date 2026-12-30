'use strict';
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const test = require('node:test');

const root = path.resolve(__dirname, '../..');
const read = (rel) => fs.readFileSync(path.join(root, rel), 'utf8');

test('next menu search page reuses search helpers, excludes Diary content, and shows honest states', () => {
  const src = read('src/v2/next/menu/search/index.tsx');
  const en = read('src/v2/i18n/nextMenu/en-GB.ts');

  assert.match(src, /searchChatText/);
  assert.match(src, /searchProjectFileText/);
  assert.match(src, /destinationHits/);
  assert.match(src, /fileHits/);
  assert.match(src, /findTasks/);
  assert.match(src, /parseSidebarQuery/);
  assert.match(src, /hasTag/);
  assert.match(src, /ArrowDown/);
  assert.match(src, /ArrowUp/);
  assert.match(src, /Enter/);
  assert.match(src, /e\.key\.toLowerCase\(\) !== 'k'/);
  assert.match(src, /failures\.length === 0/);
  assert.match(src, /nx-not-yet/);
  assert.match(src, /nx-unknown/);
  assert.doesNotMatch(src, /diary-api|diary-talk|\/api\/diary/i);

  assert.match(en, /"Talks, tasks, code, what she made, places and settings\. Never the Diary\."/);
  assert.match(en, /"Not there yet: searching your talk with Novie, what she made and Code threads\."/);
  assert.match(en, /"Not there yet: searching your talk with Novie, her tasks, what she made and Code threads\."/);
  assert.match(en, /"Nothing with that word\."/);
});

test('all 9 nextMenu locales define every search key', () => {
  const en = read('src/v2/i18n/nextMenu/en-GB.ts');
  const keys = [...en.matchAll(/"(nextMenu\.search\.[^"]+)":/g)].map((m) => m[1]);
  assert.ok(keys.length >= 20);
  for (const loc of ['de-DE', 'es-ES', 'fr-FR', 'it-IT', 'nb-NO', 'nl-NL', 'pt-BR', 'sv-SE']) {
    const body = read(`src/v2/i18n/nextMenu/${loc}.ts`);
    for (const k of keys) assert.ok(body.includes(`"${k}":`), `${loc} missing ${k}`);
  }
});
