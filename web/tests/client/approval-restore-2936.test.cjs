'use strict';
const srcPath = require('./src-path.cjs');
// sbstndalton/noevia#2936, #2490: the card a waiting turn's question keeps (GET /api/tool-approvals?chat= `card`) is read as the
// pending call the chat shows again. Browser proof: qa/approval-restore-2936.cjs. Synthetic data only.
const test = require('node:test'), assert = require('node:assert/strict');
const fs = require('node:fs'), path = require('node:path'), vm = require('node:vm'), ts = require('typescript');

function load(file, requireMap = {}) {
  const exports_ = {};
  const code = ts.transpileModule(fs.readFileSync(srcPath(file), 'utf8'), {
    compilerOptions: { module: ts.ModuleKind.CommonJS, target: ts.ScriptTarget.ES2022 },
  }).outputText;
  vm.runInNewContext(code, { exports: exports_, require: (id) => { if (!(id in requireMap)) throw Error(`unexpected require ${id}`); return requireMap[id]; }, JSON, Object, Array, Error, Promise, encodeURIComponent });
  return exports_;
}
const J = (v) => JSON.parse(JSON.stringify(v));
const o = load('open-approvals.ts', { './api': { apiFetch() {} }, './stop-approvals': { declinedOnStop: new Set() } });

test('#2936 a kept write card becomes a pending call with its approval id', () => {
  const card = { id: 'ap-1', index: 0, name: 'project_write_file', args: '{"path":"qa.md"}', target: 'qa.md', targetKind: 'other', once: true, repeatOf: true, server: 'qa-srv', provenance: [{ field: 'path', source: 'web' }, 3], binding: { x: 1 } };
  const open = o.parseOpenApprovals({ pending: [{ id: 'ap-1', kind: 'write', once: true, expiresInMs: 1000, card }] });
  assert.deepEqual(J(open), [{ id: 'ap-1', kind: 'write', card: { name: 'project_write_file', args: '{"path":"qa.md"}', status: 'pending', approvalId: 'ap-1', target: 'qa.md', server: 'qa-srv', repeatOf: true, once: true, provenance: [{ field: 'path', source: 'web' }] } }]);
  assert.deepEqual(J(o.restoredCards(open)).map((c) => c.approvalId), ['ap-1']);
});

test('#2936 a card for another id, without a name, or on a routing question is not shown', () => {
  const open = o.parseOpenApprovals({ pending: [
    { id: 'a', kind: 'write', card: { id: 'b', name: 'x' } },
    { id: 'c', kind: 'write', card: { id: 'c' } },
    { id: 'd', kind: 'route', card: { id: 'd', name: 'x' } },
    { id: 'e', kind: 'write', card: 'nope' },
    { id: 'f', kind: 'write' },
  ] });
  assert.deepEqual(J(open), [{ id: 'a', kind: 'write' }, { id: 'c', kind: 'write' }, { id: 'd', kind: 'route' }, { id: 'e', kind: 'write' }, { id: 'f', kind: 'write' }]);
  assert.deepEqual(J(o.restoredCards(open)), []);
  assert.deepEqual(J(o.restoredCards(null)), []);
});
