#!/usr/bin/env node
'use strict';
// Recorded answers of noevia-core's in-app MCP `project_search` for its word-for-word pass (noevia#3243:
// server/mcp-internal-tools.cjs literalMatches, run by server/mcp-internal.cjs createHandler's tools/call with a minted
// token) for crates/server-projects src/inapp_search.rs: tests/node_inapp_literal.rs replays every call through
// begin, literal_matches and finish_with.
//
//   NOEVIA_CORE_CHECKOUT=<core checkout> \
//     node crates/server-projects/tests/record_inapp_literal.cjs > crates/server-projects/tests/fixtures/node-inapp-literal.v1.json
//   ... node crates/server-projects/tests/record_inapp_literal.cjs --check crates/server-projects/tests/fixtures/node-inapp-literal.v1.json
//     records again and fails unless the result is byte-identical to the committed file.
//
// Synthetic QA data only, no files written: every text is a file's own `content`. The ports are fakes: getProject
// answers the case's project, ragAvailable is true (the front's index reader is always there) and search answers the
// case's hits. Recorded per call: the JSON-RPC result core's server answers. Each core source file's sha256 is recorded.
// (tests/record_inapp_search.cjs keeps the contract of the search's own hits and the clip switch.)

const crypto = require('node:crypto');
const fs = require('node:fs');
const path = require('node:path');

const checkout = process.env.NOEVIA_CORE_CHECKOUT;
if (!checkout) {
  process.stderr.write('Set NOEVIA_CORE_CHECKOUT to a core checkout.\n');
  process.exit(2);
}
const root = path.resolve(checkout);
for (const k of ['log', 'info', 'warn', 'error', 'debug']) console[k] = (...a) => process.stderr.write(`${a.map(String).join(' ')}\n`);
const SOURCE_FILES = ['server/mcp-internal.cjs', 'server/mcp-internal-tools.cjs'];
const sources = Object.fromEntries(SOURCE_FILES.map((f) => [f, crypto.createHash('sha256').update(fs.readFileSync(path.join(root, f))).digest('hex')]));
const { createHandler, mintToken } = require(path.join(root, 'server', 'mcp-internal.cjs'));
const { createInternalTools } = require(path.join(root, 'server', 'mcp-internal-tools.cjs'));

const KEY = Buffer.alloc(32, 9);
const USER = '0000aaaa-1111-2222-3333-444455559999';
const hit = (file, body) => ({ file, body, score: 0.5 });
const FILES = [
  { name: 'QA-small.md', content: 'Our quarterly BUDGET is 12k.\nNext line.' },
  { name: 'QA-long.md', content: `${'x'.repeat(1000)} The Budget line ${'y'.repeat(1000)}` },
  { name: 'QA-start.md', content: `budget first ${'z'.repeat(500)}` },
  { name: 'QA-end.md', content: `${'w'.repeat(500)} last budget` },
  { name: 'QA-emoji.md', content: `${'a'.repeat(5)}😀${'b'.repeat(299)}needle${'c'.repeat(299)}😀${'d'.repeat(5)}` },
  { name: 'QA-emoji-near.md', content: `😀needle😀 and 日本語のテキスト` },
  { name: 'QA-num.md', content: 7 },
  { name: 'QA-none.md' },
  { name: 'QA-empty.md', content: '' },
  { name: 5, content: 'budget in a file with a number for a name' },
  { title: 'QA-untitled.md', content: 'budget' },
  'QA-string-entry',
  3,
  ['QA-array-entry'],
  { name: 'QA-accent.md', content: 'Élan and ÉLAN, a.b*c and (x)' },
];
const base = { id: 'qa-lit', name: 'QA literal', files: FILES };
const many = { id: 'qa-lit', files: Array.from({ length: 7 }, (_, i) => ({ name: `QA-${i}.md`, content: `qa ${i}` })) };

const cases = [
  { note: 'small file found, no hits', args: { query: 'budget' }, hits: [] },
  { note: 'upper-case query', args: { query: 'BUDGET' }, hits: [] },
  { note: 'mixed-case phrase in a long file, both ends cut', args: { query: 'budget LINE' }, hits: [] },
  { note: 'a hit repeating an excerpt is dropped, others kept in order', args: { query: 'Budget line' },
    hits: [hit('QA-long.md', 'xx The Budget line yy'), hit('QA-gone.md', 'budget line, stale'), hit('QA-long.md', 'another chunk'),
      hit('QA-small.md', 'BUDGET LINE? no: a semantic neighbour'), hit('QA-end.md', 'w w w')] },
  { note: 'pairs kept whole at both edges', args: { query: 'NEEDLE' }, hits: [] },
  { note: 'non-ASCII is not folded', args: { query: 'élan' }, hits: [] },
  { note: 'non-ASCII exact', args: { query: 'ÉLAN' }, hits: [] },
  { note: 'pattern characters are literal', args: { query: 'A.B*C' }, hits: [] },
  { note: 'parentheses', args: { query: '(x)' }, hits: [] },
  { note: 'a line break inside the query', args: { query: 'BUDGET is 12k.\nNext' }, hits: [] },
  { note: 'trimmed query', args: { query: '   last BUDGET \n' }, hits: [] },
  { note: 'longer than any text', args: { query: 'q'.repeat(5000) }, hits: [] },
  { note: 'nothing word for word, a semantic hit', args: { query: 'spending plan' }, hits: [hit('QA-small.md', 'Our quarterly BUDGET is 12k.')] },
  { note: 'nothing at all', args: { query: 'absent phrase' }, hits: [hit('QA-gone.md', 'stale')] },
  { note: 'a numeric name is not a file name', args: { query: 'number for a name' }, hits: [] },
  { note: 'astral query', args: { query: '😀NEEDLE😀' }, hits: [] },
  { note: 'CJK query', args: { query: '日本語' }, hits: [] },
  { note: 'at most five files', project: many, args: { query: 'QA' }, hits: [hit('QA-6.md', 'qa 6 chunk'), hit('QA-1.md', 'one')] },
  { note: 'excerpts and hits past the cap', args: { query: 'b' },
    hits: [hit('QA-small.md', 'h'.repeat(4000)), hit('QA-long.md', 'k'.repeat(4000))] },
  { note: 'files null', project: { id: 'qa-lit', files: null }, args: { query: 'budget' }, hits: [hit('QA-small.md', 'x')] },
  { note: 'files missing', project: { id: 'qa-lit' }, args: { query: 'budget' }, hits: [] },
];

async function main() {
  const out = [];
  delete process.env.NOEVIA_INAPP_CLIP_SAFE;
  for (const c of cases) {
    const project = c.project || base;
    const definitions = createInternalTools({
      cap: 8000,
      getProject: (id) => (id === project.id ? JSON.parse(JSON.stringify(project)) : null),
      ragAvailable: () => true,
      search: async () => c.hits.map((h) => ({ ...h })),
    });
    const handle = createHandler({ key: KEY, definitions });
    const message = { jsonrpc: '2.0', id: 1, method: 'tools/call', params: { name: 'project_search', arguments: c.args } };
    const reply = await handle(message, mintToken(KEY, { uid: USER, pid: project.id }));
    if (reply.status !== 200 || !reply.body || !reply.body.result) throw new Error(`recorder: ${c.note}: ${JSON.stringify(reply)}`);
    out.push({ note: c.note, project, arguments: JSON.stringify(c.args), hits: c.hits.map((h) => [h.file, h.body]), result: reply.body.result });
  }
  const text = `${JSON.stringify({ version: 1, sources, cases: out }, null, 1)}\n`;
  const check = process.argv.indexOf('--check');
  if (check >= 0) {
    const want = fs.readFileSync(process.argv[check + 1], 'utf8');
    if (want !== text) {
      process.stderr.write('record_inapp_literal: the recording differs from the committed fixture\n');
      process.exit(1);
    }
    process.stderr.write(`record_inapp_literal: ${out.length} calls identical\n`);
    return;
  }
  process.stdout.write(text);
}

main().catch((e) => { process.stderr.write(`${e.stack || e}\n`); process.exit(1); });
