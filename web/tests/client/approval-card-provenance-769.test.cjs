const srcPath = require('./src-path.cjs');
// #769: the approval card names where a write's sensitive argument came from ("Contains text from
// <source> in <field>"). The rendered card was classic-only and went with it; the pending-card state is shared with v2.
const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const vm = require('node:vm');
const ts = require('typescript');

const load = (file) => {
  const exports = {};
  vm.runInNewContext(ts.transpileModule(fs.readFileSync(srcPath(file), 'utf8'), { compilerOptions: { module: ts.ModuleKind.CommonJS } }).outputText, { exports, require: () => ({}) });
  return exports;
};

test('the pending card keeps only well-formed provenance notes, in chat and in the Diary', () => {
  const { pendingToolCall } = load('tool-call-state.ts');
  const card = pendingToolCall({ name: 'http_post', args: '{}', id: 'ap-1', provenance: [{ field: 'url', source: 'tool result: web_fetch' }, { field: 'x' }, 'junk', null, { unchecked: true, field: 7 }] });
  assert.deepEqual(JSON.parse(JSON.stringify(card.provenance)), [{ field: 'url', source: 'tool result: web_fetch' }, { field: null, source: null, unchecked: true }]);
  assert.equal('provenance' in pendingToolCall({ name: 'http_post', args: '{}', id: 'ap-2' }), false);
  assert.equal('provenance' in pendingToolCall({ name: 'http_post', args: '{}', id: 'ap-3', provenance: 'not a list' }), false);
});
