#!/usr/bin/env node
'use strict';
// What of the v2 interface is still English written straight into a screen (language work, docs/qa/v2-classic-removal-plan-2026-11-29.md A11).
//   node scripts/v2-i18n-todo.cjs            a per-file table, most English first
//   node scripts/v2-i18n-todo.cjs --list     every hit, with its line
//   node scripts/v2-i18n-todo.cjs <file>...  only those files (paths under src/v2)
// A HEURISTIC, not a parser. It counts, per file, the places a person would read that hold an English sentence not routed through t():
//   - JSX text of two or more words that starts with a capital:           <p>Nothing here yet.</p>
//   - a text attribute with such a literal (aria-label, title, placeholder, alt, label, hint, description):  aria-label="Open the menu"
//   - a message handed to a status or error setter, or to plainError as its fixed fallback:  setStatus('That did not save.'), plainError(e, 'Try again.')
//   - a model sentence returned from lib/*-model.ts: a quoted capitalised sentence of 4+ words that ends like a sentence ('.', '!', '?')
// What it cannot see: a sentence built from pieces, text that starts in lower case, or a label in a data table. Use it to plan, then read the file.
// The same scan backs tests/client/v2-i18n.test.cjs (the files already converted may not regress).
const fs = require('node:fs');
const path = require('node:path');

const V2 = path.join(__dirname, '..', 'src', 'v2');
const I18N_DIR = path.join(V2, 'i18n');

const WORD = "[A-Za-z0-9'’“”\"&,.:;!?…()/+·–-]+";
const SENTENCE = new RegExp(`^[A-Z][a-z'’]+(?:\\s+${WORD})+$`); // capital first word, then at least one more word
const looksEnglish = (text) => {
  const t = text.replace(/\s+/g, ' ').trim();
  if (!t || t.length < 5 || !SENTENCE.test(t)) return false;
  if (/^[A-Z][a-z]+(?:[A-Z][a-z]+)+\b/.test(t)) return false; // CamelCase identifier
  return /[a-z]{2}/.test(t);
};

/** Blank out comments (keeping line numbers) so a sentence inside one is never counted. */
function stripComments(src) {
  return src
    .replace(/\/\*[\s\S]*?\*\//g, (m) => m.replace(/[^\n]/g, ' '))
    .replace(/(^|[^:'"`\\])\/\/[^\n]*/g, (m, lead) => lead + ' '.repeat(m.length - lead.length))
    .replace(/\{\/\*[\s\S]*?\*\/\}/g, (m) => m.replace(/[^\n]/g, ' '));
}

const lineOf = (src, index) => src.slice(0, index).split('\n').length;

/** The English literals of one source text: [{ line, kind, text }]. */
function scan(source) {
  const src = stripComments(source);
  const hits = [];
  const add = (index, kind, text) => { if (looksEnglish(text)) hits.push({ line: lineOf(src, index), kind, text: text.replace(/\s+/g, ' ').trim() }); };
  // JSX text between a closing `>` and the next `<`; expressions in braces split it, so each piece is judged alone.
  for (const m of src.matchAll(/>([^<>{}=]*[A-Za-z][^<>{}]*)</g)) { if (!/^\s*[,;)\]]/.test(m[1]) && !/\b(const|let|return|function|import|export|=>)\b/.test(m[1])) add(m.index + 1, 'text', m[1]); }
  // Text attributes with a string literal.
  for (const m of src.matchAll(/\b(aria-label|title|placeholder|alt|label|hint|description|aria-description)=(?:"([^"]*)"|'([^']*)')/g)) add(m.index, `attr ${m[1]}`, m[2] ?? m[3]);
  // A message passed to a status or error setter, an alert, or plainError's fixed fallback.
  for (const m of src.matchAll(/\b(setStatus|setError|setProblem|setSaveError|setNote|setNotice|setEntryNotice|alert|toast)\(\s*(['"`])((?:\\.|(?!\2)[^\\\n])*)\2/g)) add(m.index, m[1], m[3]);
  for (const m of src.matchAll(/\bplainError\([^,()]+(?:\([^)]*\))?,\s*(['"`])((?:\\.|(?!\1)[^\\\n])*)\1/g)) add(m.index, 'plainError fallback', m[2]);
  // A model or helper file returning a whole sentence: quoted, capitalised, 4+ words, ends like a sentence.
  for (const m of src.matchAll(/(['"`])([A-Z][^'"`\n]{12,}?[.!?])\1/g)) {
    if (m[2].split(/\s+/).length >= 4 && !hits.some((h) => h.text === m[2].replace(/\s+/g, ' ').trim())) add(m.index, 'sentence', m[2]);
  }
  return hits.sort((a, b) => a.line - b.line);
}

/** The source of the named top-level functions only (a file that is converted one pane at a time). `export function X` and `function X` both count. */
function extractFunctions(source, names) {
  const out = [];
  for (const name of names) {
    const start = source.search(new RegExp(`^(?:export )?(?:async )?function ${name}\\b`, 'm'));
    if (start < 0) throw new Error(`function ${name} not found`);
    const end = source.indexOf('\n}\n', start);
    out.push(source.slice(start, end < 0 ? source.length : end + 3));
  }
  return out.join('\n');
}

function* walk(dir) {
  for (const e of fs.readdirSync(dir, { withFileTypes: true })) {
    const p = path.join(dir, e.name);
    if (p === I18N_DIR) continue; // the catalogues are the translations
    if (e.isDirectory()) yield* walk(p);
    else if (/\.(tsx?)$/.test(e.name) && !/\.conflict\d*$/.test(e.name)) yield p;
  }
}

const usesT = (src) => /from '(?:\.\.\/)+i18n(?:\/[a-z]+)?'/.test(src) && /\b(?:useT|tNow|tPlural|t)\s*\(/.test(src);

function report(files) {
  return files.map((f) => {
    const src = fs.readFileSync(f, 'utf8');
    const hits = scan(src);
    const calls = (src.match(/\bt(?:\.plural)?\(\s*['`]/g) || []).length;
    return { file: path.relative(V2, f), lines: src.split('\n').length, literals: hits.length, calls, routed: usesT(src), hits };
  });
}

module.exports = { scan, extractFunctions, looksEnglish, stripComments, report, V2, walk };

if (require.main === module) {
  const args = process.argv.slice(2);
  const list = args.includes('--list');
  const named = args.filter((a) => !a.startsWith('--'));
  const files = named.length ? named.map((n) => path.resolve(path.join(V2, n.replace(/^src\/v2\//, '')))) : [...walk(V2)];
  const rows = report(files).sort((a, b) => b.literals - a.literals || a.file.localeCompare(b.file));
  const pad = (s, n) => String(s).padEnd(n);
  console.log(`${pad('file', 46)} ${pad('English', 8)} ${pad('t()', 5)} status`);
  let total = 0;
  for (const r of rows) {
    total += r.literals;
    const status = r.routed ? (r.literals ? 'partly converted' : 'converted') : r.literals ? 'not started' : 'no text';
    if (r.literals || r.routed || list) console.log(`${pad(r.file, 46)} ${pad(r.literals, 8)} ${pad(r.calls, 5)} ${status}`);
    if (list) for (const h of r.hits) console.log(`    ${r.file}:${h.line}  [${h.kind}]  ${h.text.slice(0, 110)}`);
  }
  console.log(`\n${rows.filter((r) => r.literals).length} of ${rows.length} files still hold English literals (${total} in all); ${rows.filter((r) => r.routed).length} files route text through t().`);
}
