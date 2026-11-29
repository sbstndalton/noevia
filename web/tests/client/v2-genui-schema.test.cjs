const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const vm = require('node:vm');
const ts = require('typescript');

const source = fs.readFileSync(path.join(__dirname, '../../src/v2/genui/schema.ts'), 'utf8');
const code = ts.transpileModule(source, { compilerOptions: { module: ts.ModuleKind.CommonJS, target: ts.ScriptTarget.ES2022 } }).outputText;
const exported = {};
vm.runInNewContext(code, { exports: exported });
const { validateSpec, LIMITS } = exported;

const opts = [{ id: 'a', label: 'A' }, { id: 'b', label: 'B' }];
const valid = {
  choices: { type: 'choices', id: 'c', mode: 'single', options: opts, prompt: 'Pick' },
  form: { type: 'form', id: 'f', fields: [{ id: 't', kind: 'text', label: 'T' }, { id: 'n', kind: 'number', label: 'N', min: 1 }, { id: 's', kind: 'select', label: 'S', options: opts }, { id: 'k', kind: 'checkbox', label: 'K' }] },
  checklist: { type: 'checklist', id: 'l', items: [{ id: '1', label: 'x', checked: true }] },
  table: { type: 'table', columns: [{ id: 'a', label: 'A' }], rows: [['1']] },
  chart: { type: 'chart', kind: 'line', xLabel: 'x', yLabel: 'y', points: [{ label: 'a', value: 1 }] },
  diagram: { type: 'diagram', nodes: [{ id: 'a', label: 'A' }, { id: 'b', label: 'B' }], edges: [{ from: 'a', to: 'b' }] },
  code: { type: 'code', text: 'if (a < b) {}' },
  diff: { type: 'diff', text: '-a\n+b' },
  approval: { type: 'approval', id: 'ap', title: 'Do it?', rows: [{ key: 'k', value: 'v' }] },
  progress: { type: 'progress', steps: [{ label: 'a', state: 'done' }] },
  explainer: { type: 'explainer', heading: 'H', blocks: ['b'], tryIt: { type: 'choices', id: 'try', mode: 'multi', options: opts } },
};
const one = (n) => validateSpec({ v: 1, root: n });

for (const [k, n] of Object.entries(valid)) test(`valid ${k}`, () => assert.equal(one(n).ok, true, JSON.stringify(one(n))));

test('a list of nodes is accepted; root and nodes together are not', () => {
  assert.equal(validateSpec({ v: 1, nodes: [valid.table, valid.code] }).ok, true);
  assert.equal(validateSpec({ v: 1, root: valid.table, nodes: [valid.code] }).ok, false);
  assert.equal(validateSpec({ v: 1 }).ok, false);
});
test('version, shape and unknown component are rejected', () => {
  assert.equal(validateSpec({ v: 2, root: valid.table }).ok, false);
  assert.equal(validateSpec(null).ok, false);
  assert.equal(validateSpec('x').ok, false);
  assert.match(one({ type: 'iframe' }).reason, /unknown component/);
});
test('unknown keys are rejected at every level', () => {
  assert.match(one({ ...valid.table, onClick: 'x' }).reason, /unknown key/);
  assert.match(one({ ...valid.choices, options: [{ id: 'a', label: 'A', image: 'x.png' }] }).reason, /unknown key/);
  assert.match(validateSpec({ v: 1, root: valid.table, extra: 1 }).reason, /unknown key/);
});
test('HTML in a string is rejected, but code/diff bodies are text', () => {
  for (const s of ['<b>x</b>', '<img src=x onerror=a()>', 'a &lt; b', 'javascript:alert(1)']) assert.equal(one({ ...valid.choices, prompt: s }).ok, false, s);
  assert.equal(one({ ...valid.code, text: '<div>ok as text</div>' }).ok, true);
  assert.equal(one({ ...valid.code, title: '<b>x</b>' }).ok, false);
});
test('a URL string is kept as plain text', () => {
  const r = one({ ...valid.table, rows: [['https://example.com/a?b=1']] });
  assert.equal(r.ok, true);
  assert.equal(r.spec.nodes[0].rows[0][0], 'https://example.com/a?b=1');
});
test('caps: string length, table rows, chart points, diagram nodes, total nodes', () => {
  assert.equal(one({ ...valid.choices, prompt: 'x'.repeat(LIMITS.string + 1) }).ok, false);
  assert.equal(one({ ...valid.choices, prompt: 'x'.repeat(LIMITS.string) }).ok, true);
  assert.equal(one({ ...valid.table, rows: Array.from({ length: 51 }, () => ['1']) }).ok, false);
  assert.equal(one({ ...valid.table, rows: Array.from({ length: 50 }, () => ['1']) }).ok, true);
  assert.equal(one({ ...valid.chart, points: Array.from({ length: 101 }, (_, i) => ({ label: String(i), value: i })) }).ok, false);
  assert.equal(one({ ...valid.chart, points: Array.from({ length: 100 }, (_, i) => ({ label: String(i), value: i })) }).ok, true);
  const nodes = (n) => Array.from({ length: n }, (_, i) => ({ id: `n${i}`, label: 'N' }));
  assert.equal(one({ ...valid.diagram, nodes: nodes(21), edges: [] }).ok, false);
  assert.equal(one({ ...valid.diagram, nodes: nodes(20), edges: [] }).ok, true);
  const many = (n) => Array.from({ length: n }, () => valid.code);
  assert.equal(validateSpec({ v: 1, nodes: many(60) }).ok, true);
  assert.equal(validateSpec({ v: 1, nodes: many(61) }).ok, false);
});
test('table rows must match the columns; edges must name real nodes; ids must be unique', () => {
  assert.equal(one({ ...valid.table, rows: [['1', '2']] }).ok, false);
  assert.equal(one({ ...valid.diagram, edges: [{ from: 'a', to: 'zzz' }] }).ok, false);
  assert.equal(validateSpec({ v: 1, nodes: [valid.choices, valid.choices] }).ok, false);
  assert.equal(one({ ...valid.chart, points: [{ label: 'a', value: Infinity }] }).ok, false);
});
test('options on a non-select field and min on a text field are rejected', () => {
  assert.equal(one({ ...valid.form, fields: [{ id: 't', kind: 'text', label: 'T', options: opts }] }).ok, false);
  assert.equal(one({ ...valid.form, fields: [{ id: 't', kind: 'text', label: 'T', min: 1 }] }).ok, false);
});
test('the bad fixture from the stub is rejected with a reason and never throws', () => {
  const stub = fs.readFileSync(path.join(__dirname, '../../qa/v2-stub-server.cjs'), 'utf8');
  assert.match(stub, /bad: \{ v: 1/);
  const r = one({ type: 'form', id: 'x', fields: [{ id: 'a', kind: 'text', label: '<img src=x onerror=alert(1)>' }], injected: true });
  assert.equal(r.ok, false);
  assert.equal(typeof r.reason, 'string');
});
