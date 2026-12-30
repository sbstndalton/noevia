'use strict';
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const test = require('node:test');

const root = path.resolve(__dirname, '../..');
const read = (rel) => fs.readFileSync(path.join(root, rel), 'utf8');

test('next menu code page keeps required honest copy, door handling, and waiting count', () => {
  const src = read('src/v2/next/menu/code/index.tsx');
  const door = read('src/v2/next/menu/code/door-state.ts');
  const en = read('src/v2/i18n/nextMenu/en-GB.ts');

  assert.match(src, /export const CODE_OPENS_TODAY = true;/);
  assert.match(src, /<CodeSurface \/>/);
  assert.match(src, /href=\{door\.href\}/);
  assert.doesNotMatch(src, /target=["']_blank["']/);
  assert.doesNotMatch(src, /<iframe\b/i);
  assert.match(src, /nx-not-yet/);
  assert.match(src, /nx-unknown/);
  assert.match(src, /needsYou/);

  assert.match(door, /parseDoorState/);
  assert.match(door, /fetchContinueOrigin/);
  assert.match(door, /startAddress/);

  assert.match(en, /"Open your coding app"/);
  assert.match(en, /"It can only chat so far\."/);
  assert.match(en, /"Code as today"/);
  assert.match(en, /"Not there yet: the lights of your Code threads\."/);
  assert.match(en, /"Can’t tell right now\."/);
  assert.match(en, /"Try again"/);
});

test('all 9 nextMenu locales define every code key', () => {
  const en = read('src/v2/i18n/nextMenu/en-GB.ts');
  const keys = [...en.matchAll(/"(nextMenu\.code\.[^"]+)":/g)].map((m) => m[1]);
  assert.ok(keys.length >= 10);
  for (const loc of ['de-DE', 'es-ES', 'fr-FR', 'it-IT', 'nb-NO', 'nl-NL', 'pt-BR', 'sv-SE']) {
    const body = read(`src/v2/i18n/nextMenu/${loc}.ts`);
    for (const k of keys) assert.ok(body.includes(`"${k}":`), `${loc} missing ${k}`);
  }
});
