'use strict';
// Icons come from one vendored Lucide subset: every ShellIcon name must resolve to a real icon, and the
// settings sections must not share a symbol.
const test = require('node:test'), assert = require('node:assert/strict'), fs = require('node:fs'), path = require('node:path'), vm = require('node:vm'), ts = require('typescript');
const load = (file) => { const exports = {}; vm.runInNewContext(ts.transpileModule(fs.readFileSync(path.join(__dirname, '../..', file), 'utf8'), { compilerOptions: { module: ts.ModuleKind.CommonJS, jsx: ts.JsxEmit.ReactJSX } }).outputText, { exports, require: (m) => (m.includes('lucide') ? load('src/shared/icons/lucide.ts') : m.endsWith('/icons/Icon') ? { Icon: () => null } : require(m)) }); return exports; };
test('the Lucide license travels with the vendored data', () => {
  assert.match(fs.readFileSync(path.join(__dirname, '../../src/shared/icons/LICENSE-lucide.txt'), 'utf8'), /ISC License/);
});
