'use strict';
// noevia#3068: the model evidence panel shows the settings a model's source recommends, when the
// server sends a `cardSettings` block (it does only with its card switch on).
const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const src = fs.readFileSync(path.join(__dirname, '../../src/components/models/EvidenceList.tsx'), 'utf8');
const locales = fs.readdirSync(path.join(__dirname, '../../src/i18n/models'))
  // The nine full catalogues; fields-*.ts, index.ts and the en-US spelling overlay are not.
  .filter((f) => /^[a-z]{2}-[A-Z]{2}\.ts$/.test(f) && f !== 'en-US.ts').map((f) => f.slice(0, -3));
const cat = (loc) => fs.readFileSync(path.join(__dirname, '../../src/i18n/models', `${loc}.ts`), 'utf8');
const KEYS = ['title', 'for', 'unavailable', 'revision', 'context', 'maxOutput', 'thinkingOn', 'thinkingOff', 'notApplied'];

test('the panel reads cardSettings from the evidence answer and from the import answer', () => {
  assert.equal(src.match(/setCard\(v\.cardSettings \|\| null\)/g)?.length, 2);
  assert.match(src, /if \(r\.status === 404\) \{ if \(live\) \{ setRows\(\[\]\); setExternal\(null\); setCard\(null\); \} return; \}/);
});

test('without a cardSettings block nothing new renders', () => {
  assert.match(src, /if \(!rows\?\.length && !hasExternal && !card\) return null;/);
  assert.match(src, /\{card && <section className="mm-evidence mm-evidence-card"/);
});

test('sampling values are shown under the engine\'s own request field names, top_k and min_p included', () => {
  assert.match(src, /const CARD_FIELDS = \['temperature', 'top_p', 'top_k', 'min_p', 'presence_penalty', 'repeat_penalty'\];/);
  assert.match(src, /card\?\.recommended\?\.nativeRequestFields\?\.\[k\]/);
});

test('an unavailable card shows its reason, and the values are marked as from the source and not applied', () => {
  assert.match(src, /t\('mm\.evidence\.card\.unavailable', \{ reason: card\.reason \|\| card\.status \}\)/);
  assert.match(src, /mm-evidence-card"[^\n]*\n\s*<h4>\{t\('mm\.evidence\.card\.title'\)\} <span className="mm-evidence-badge"/);
  assert.match(src, /t\('mm\.evidence\.card\.notApplied'\)/);
});

test('every locale has every card settings message with its placeholders', () => {
  assert.equal(locales.length, 9);
  for (const loc of locales) {
    const text = cat(loc);
    for (const key of KEYS) assert.match(text, new RegExp(`\\n  'mm\\.evidence\\.card\\.${key}': `), `${loc} ${key}`);
    for (const [key, slot] of [['for', '{model}'], ['unavailable', '{reason}'], ['revision', '{revision}'], ['context', '{tokens}'], ['maxOutput', '{tokens}']]) {
      const line = text.split('\n').find((l) => l.startsWith(`  'mm.evidence.card.${key}': `));
      assert.ok(line.includes(slot), `${loc} ${key} ${slot}`);
    }
  }
});
