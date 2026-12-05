#!/usr/bin/env node
'use strict';
// Finds translations classic already has for the same English, so v2 keeps the same words for the same things.
//   node scripts/v2-i18n-reuse.cjs <english.json> [out.cjs]
// english.json is { 'dotted.key': 'English text' }. Writes a bundle (see v2-i18n-add.cjs) with every exact match filled in from
// src/shared/i18n (every segment) and v2's own areas, and prints the keys still to translate. A "near" match (case, final full stop,
// curly quotes ignored) is filled in too but listed so it can be checked.
const fs = require('node:fs');
const path = require('node:path');
const vm = require('node:vm');
const ts = require('typescript');

const SHARED = path.join(__dirname, '..', 'src', 'shared', 'i18n');
const V2 = path.join(__dirname, '..', 'src', 'v2', 'i18n');
const LOCALES = ['en-GB', 'de-DE', 'es-ES', 'fr-FR', 'it-IT', 'nb-NO', 'nl-NL', 'pt-BR', 'sv-SE'];
function loadTs(f) {
  const code = ts.transpileModule(fs.readFileSync(f, 'utf8'), { compilerOptions: { module: ts.ModuleKind.CommonJS, target: ts.ScriptTarget.ES2022 } }).outputText;
  const exp = {}; vm.runInNewContext(code, { exports: exp, require: () => ({}) });
  return Object.assign({}, ...Object.values(exp).filter((v) => v && typeof v === 'object'));
}
const dirs = [SHARED, ...['settings', 'diary', 'projects', 'customise', 'models', 'assistants'].map((d) => path.join(SHARED, d)),
  ...fs.readdirSync(V2, { withFileTypes: true }).filter((e) => e.isDirectory()).map((e) => path.join(V2, e.name))];
const byLoc = {};
for (const loc of LOCALES) {
  byLoc[loc] = {};
  for (const d of dirs) { const f = path.join(d, `${loc}.ts`); if (fs.existsSync(f)) Object.assign(byLoc[loc], Object.fromEntries(Object.entries(loadTs(f)).filter(([, v]) => typeof v === 'string'))); }
}
const norm = (s) => s.toLowerCase().replace(/[’‘]/g, "'").replace(/[“”]/g, '"').replace(/[.…]+$/, '').replace(/\s+/g, ' ').trim();
const exact = new Map(), near = new Map();
for (const [k, v] of Object.entries(byLoc['en-GB'])) {
  if (LOCALES.every((l) => typeof byLoc[l][k] === 'string')) {
    if (!exact.has(v)) exact.set(v, k);
    if (!near.has(norm(v))) near.set(norm(v), k);
  }
}
const input = JSON.parse(fs.readFileSync(process.argv[2], 'utf8'));
const out = {}, miss = [], nears = [];
for (const [key, en] of Object.entries(input)) {
  let src = exact.get(en), kind = 'exact';
  if (!src) { src = near.get(norm(en)); kind = 'near'; }
  if (!src) { miss.push(key); continue; }
  out[key] = LOCALES.map((l, i) => (i === 0 ? en : byLoc[l][src]));
  if (kind === 'near') nears.push(`${key} <- ${src}: ${JSON.stringify(byLoc['en-GB'][src])}`);
}
if (process.argv[3]) fs.writeFileSync(process.argv[3], `module.exports = ${JSON.stringify(out, null, 1)};\n`);
console.log(`reused ${Object.keys(out).length} of ${Object.keys(input).length}`);
if (nears.length) console.log(`near matches (check):\n  ${nears.join('\n  ')}`);
console.log(`to translate (${miss.length}):\n${miss.map((k) => `  ${k}: ${JSON.stringify(input[k])}`).join('\n')}`);
