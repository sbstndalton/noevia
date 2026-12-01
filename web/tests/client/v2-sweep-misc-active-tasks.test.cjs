'use strict';
// Sweep (misc): overlapping active-task refreshes (poll, visibility, answered event) must not let an
// older response overwrite a newer one. The gate is a pure module so it loads without React.
const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const vm = require('node:vm');
const ts = require('typescript');

const ROOT = path.join(__dirname, '..', '..');
const source = fs.readFileSync(path.join(ROOT, 'src/v2/data/latest-request.ts'), 'utf8');
const code = ts.transpileModule(source, { compilerOptions: { module: ts.ModuleKind.CommonJS, target: ts.ScriptTarget.ES2022 } }).outputText;
const exported = {};
vm.runInNewContext(code, { exports: exported });
const { latestRequestGate } = exported;

const later = (ms) => new Promise((resolve) => setTimeout(resolve, ms));

test('an older response that lands after a newer request started is dropped', async () => {
  const gate = latestRequestGate();
  const applied = [];
  const load = async (label, ms) => {
    const current = gate.begin();
    await later(ms);
    if (current()) applied.push(label);
  };
  await Promise.all([load('older badge', 40), load('newer badge', 5)]);
  assert.deepEqual(applied, ['newer badge']);
});

test('sequential refreshes each apply, and only the most recent begin() stays current', async () => {
  const gate = latestRequestGate();
  const first = gate.begin();
  assert.equal(first(), true);
  const second = gate.begin();
  assert.equal(first(), false);
  assert.equal(second(), true);
  const applied = [];
  const third = gate.begin();
  if (third()) applied.push('third');
  assert.deepEqual(applied, ['third']);
});

test('the active-tasks provider checks the gate before every state write in refresh', () => {
  const tsx = fs.readFileSync(path.join(ROOT, 'src/v2/data/active-tasks.tsx'), 'utf8');
  assert.match(tsx, /import \{ latestRequestGate \} from '\.\/latest-request';/);
  assert.match(tsx, /const current = gate\.begin\(\);/);
  assert.match(tsx, /if \(!current\(\)\) return;\n\s*if \(r\.status === 403\)/);
  assert.match(tsx, /if \(!current\(\)\) return;\n\s*setTasks\(parsed\.tasks\);/);
  // The failure is a fixed translated sentence (the server's or the network's words are not shown), written only for the newest request.
  assert.match(tsx, /if \(!current\(\)\) return;\n(\s*\/\/[^\n]*\n)?\s*setError\(t\('shell\.activeTaskStatusFailed'\)\)/);
});
