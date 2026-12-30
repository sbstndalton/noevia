#!/usr/bin/env node
'use strict';
// Adds strings to a v2 translation area in ALL ten locales at once (src/v2/i18n/<area>/).
//   node scripts/v2-i18n-add.cjs <area> <bundle.cjs>
// The bundle is a CommonJS module exporting { 'dotted.key': [en-GB, de-DE, es-ES, fr-FR, it-IT, nb-NO, nl-NL, pt-BR, sv-SE, en-US?], ... }.
// The tenth item (American spelling) is only given where it differs from en-GB. A new area is created (folder, index.ts, keys.ts entry).
// Rejects: empty text, a locale whose {placeholders} differ from English, a key that already exists with different English.
const fs = require('node:fs');
const path = require('node:path');
const vm = require('node:vm');
const ts = require('typescript');

const ROOT = path.join(__dirname, '..', 'src', 'v2', 'i18n');
const LOCALES = ['en-GB', 'de-DE', 'es-ES', 'fr-FR', 'it-IT', 'nb-NO', 'nl-NL', 'pt-BR', 'sv-SE'];
const cap = (s) => s[0].toUpperCase() + s.slice(1);
const [area, bundleFile] = process.argv.slice(2);
const REINDEX = bundleFile === '--reindex' || bundleFile === '--us';
const US_ONLY = bundleFile === '--us';
if (!area || !bundleFile || !/^[a-z][A-Za-z0-9]*$/.test(area)) { console.error('usage: node scripts/v2-i18n-add.cjs <area> <bundle.cjs>   |   node scripts/v2-i18n-add.cjs <area> --reindex'); process.exit(2); }
const AREA = area.toUpperCase();
const typeName = `${cap(area)}Key`;
const constName = (loc) => `${loc.replace('-', '_').toUpperCase()}_${AREA}`;
const dir = path.join(ROOT, area);
const file = (loc) => path.join(dir, `${loc}.ts`);

function loadTs(f) {
  const code = ts.transpileModule(fs.readFileSync(f, 'utf8'), { compilerOptions: { module: ts.ModuleKind.CommonJS, target: ts.ScriptTarget.ES2022 } }).outputText;
  const exp = {}; vm.runInNewContext(code, { exports: exp, require: () => ({}) });
  return Object.values(exp).find((v) => v && typeof v === 'object') || {};
}
const placeholders = (s) => [...new Set(s.match(/\{[A-Za-z0-9_]+\}/g) || [])].sort().join(',');
const q = (s) => JSON.stringify(s);

const bundle = REINDEX ? {} : require(path.resolve(bundleFile));
/** British to American spelling for the few words noevia's English uses; en-US keeps a key only when this changes it. Add a word here when a string needs one. */
const AMERICAN = [[/\bcolour(s|ed|ful)?\b/gi, 'color$1'], [/\bsummaris(e|es|ed|ing)\b/gi, 'summariz$1'], [/\borganis(e|es|ed|ing|ation)\b/gi, 'organiz$1'], [/\bbehaviour(s)?\b/gi, 'behavior$1'],
  [/\bcentre(s)?\b/gi, 'center$1'], [/\bcatalogue(s)?\b/gi, 'catalog$1'], [/\bfavour(s|ite|ites)?\b/gi, 'favor$1'], [/\bgrey\b/gi, 'gray'], [/\bcancelled\b/gi, 'canceled'], [/\bprogramme(s)?\b/gi, 'program$1'], [/\bmeasur(e)\b/gi, 'measur$1'], [/\bdefence\b/gi, 'defense']];
const americanise = (text) => AMERICAN.reduce((t, [re, to]) => t.replace(re, (m, ...g) => { const out = to.replace('$1', g[0] ?? ''); return m[0] === m[0].toUpperCase() ? out[0].toUpperCase() + out.slice(1) : out; }), text);
const errors = [];
const existing = fs.existsSync(file('en-GB')) ? loadTs(file('en-GB')) : null;
const fresh = !existing;
const add = {}; // key -> {loc: text}
for (const [key, row] of Object.entries(bundle)) {
  if (!/^[a-z][A-Za-z0-9]*(\.[A-Za-z0-9_]+)+$/.test(key)) { errors.push(`${key}: key must look like area.name`); continue; }
  if (!Array.isArray(row) || row.length < 9 || row.length > 10) { errors.push(`${key}: need 9 texts (en, de, es, fr, it, nb, nl, pt, sv) and an optional en-US`); continue; }
  const en = row[0];
  if (existing && key in existing) { if (existing[key] !== en) errors.push(`${key}: already exists with different English`); continue; }
  const rec = {};
  LOCALES.forEach((loc, i) => {
    const text = row[i];
    if (typeof text !== 'string' || !text.trim()) errors.push(`${key}: ${loc} is empty`);
    else if (placeholders(text) !== placeholders(en)) errors.push(`${key}: ${loc} changes placeholders (${placeholders(en)} vs ${placeholders(text)})`);
    else rec[loc] = text;
  });
  const us = row[9] != null ? row[9] : americanise(en);
  if (us !== en) rec['en-US'] = us;
  add[key] = rec;
}
if (US_ONLY && existing) {
  const have = fs.existsSync(file('en-US')) ? loadTs(file('en-US')) : {};
  for (const [key, en] of Object.entries(existing)) { const us = americanise(en); if (us !== en && !(key in have)) add[key] = { 'en-US': us }; }
}
if (errors.length) { console.error(errors.join('\n')); process.exit(1); }

if (fresh) fs.mkdirSync(dir, { recursive: true });
const append = (loc, lines) => {
  const f = file(loc);
  if (!fs.existsSync(f)) {
    const head = loc === 'en-GB'
      ? `// ${AREA} strings, British English: the source of every other language and the fallback for a key one lacks.\nexport const ${constName(loc)} = {\n};\nexport type ${typeName} = keyof typeof ${constName(loc)};\n`
      : loc === 'en-US'
        ? `// ${AREA} strings in American English: only the words that are spelled differently. Everything else comes from en-GB.\nimport type { ${typeName} } from './en-GB';\nexport const ${constName(loc)}: Partial<Record<${typeName}, string>> = {\n};\n`
        : `// ${AREA} strings, ${loc}.\nimport type { ${typeName} } from './en-GB';\nexport const ${constName(loc)}: Record<${typeName}, string> = {\n};\n`;
    fs.writeFileSync(f, head);
  }
  const src = fs.readFileSync(f, 'utf8');
  const at = src.indexOf('\n};\n');
  if (at < 0) throw new Error(`${f}: cannot find the closing brace`);
  fs.writeFileSync(f, lines.length ? `${src.slice(0, at)}\n${lines.join('\n')}${src.slice(at)}` : src);
};
for (const loc of [...LOCALES, 'en-US']) {
  const lines = Object.entries(add).filter(([, rec]) => rec[loc] !== undefined).map(([k, rec]) => `  ${q(k)}: ${q(rec[loc])},`);
  if (lines.length || !fs.existsSync(file(loc))) append(loc, lines);
}
// index.ts is regenerated every time: English now, each other locale as a chunk. American English gets a chunk only when it has overrides, so a
// reader of en-US waits for nothing it does not need.
{
  const usKeys = fs.existsSync(file('en-US')) ? Object.keys(loadTs(file('en-US'))).length : 0;
  const locales = [...LOCALES.filter((l) => l !== 'en-GB'), ...(usKeys ? ['en-US'] : [])];
  const imports = locales.map((l) => `  ${q(l)}: () => import('./${l}').then((m) => m.${constName(l)}),`).join('\n');
  fs.writeFileSync(path.join(dir, 'index.ts'), `// Registers the ${area} strings: English now, every other locale as its own chunk (a fixed map of literal imports; see ../registry.ts).\n// Import this module from the screens that use these keys. (Generated by scripts/v2-i18n-add.cjs; en-US is listed only while it has overrides.)\nimport { defineArea } from '../registry';\nimport { ${constName('en-GB')} } from './en-GB';\n\ndefineArea('${area}', ${constName('en-GB')}, {\n${imports}\n});\n`);
  const kf = path.join(ROOT, 'keys.ts');
  let k = fs.readFileSync(kf, 'utf8');
  if (!k.includes(`./${area}/en-GB`)) {
    k = k.replace(/(import type \{[^}]*\} from '\.\/[A-Za-z0-9]+\/en-GB';\n)(?![\s\S]*import type \{[^}]*\} from '\.\/[A-Za-z0-9]+\/en-GB';)/, `$1import type { ${typeName} } from './${area}/en-GB';\n`);
    k = k.replace(/export type V2Key = ([^;]*);/, `export type V2Key = $1 | ${typeName};`);
    fs.writeFileSync(kf, k);
  }
}
console.log(`${area}: added ${Object.keys(add).length} key(s)${fresh ? ' (new area)' : ''}`);
