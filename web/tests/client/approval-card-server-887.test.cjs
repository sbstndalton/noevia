const srcPath = require('./src-path.cjs');
// #887: the approval card says which MCP server a write goes to ("via <server>") from the tool_pending
// event's `server`; all three actions and the full arguments are unchanged, and nothing shows without it.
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


test('the pending card keeps a string server id, in chat and in the Diary, and nothing else', () => {
  const { pendingToolCall } = load('tool-call-state.ts');
  assert.equal(pendingToolCall({ name: 'w', args: '{}', id: 'a1', server: 'dir-notes' }).server, 'dir-notes');
  for (const server of [undefined, '', 7, null, {}, ['x']]) assert.equal('server' in pendingToolCall({ name: 'w', args: '{}', id: 'a2', server }), false, JSON.stringify(server));
  assert.equal(pendingToolCall({ name: 'w', args: '{}', id: 'a3', server: 'x'.repeat(500) }).server.length, 200);
});
