// Loads src/v2/genui/schema.ts for a test (it has no imports, so it can run on its own in a plain context).
const fs = require('node:fs');
const path = require('node:path');
const vm = require('node:vm');
const ts = require('typescript');

function loadModule(file) {
  const source = fs.readFileSync(path.join(__dirname, '../../src/v2/genui', file), 'utf8');
  const code = ts.transpileModule(source, { compilerOptions: { module: ts.ModuleKind.CommonJS, target: ts.ScriptTarget.ES2022 } }).outputText;
  const exported = {};
  vm.runInNewContext(code, { exports: exported });
  return exported;
}
const loadSchema = () => loadModule('schema.ts');

module.exports = { loadSchema, loadModule };
