// Where a source file lives now: tests name files by their old path under src/, and the modules both screens share
// moved to src/shared/ (same name, same sub-folder). Not a test file (the runner only picks *.test.cjs).
const fs = require('node:fs');
const path = require('node:path');

const SRC = path.join(__dirname, '../../src');

function srcPath(...parts) {
  const rel = path.join(...parts);
  const direct = path.join(SRC, rel);
  if (fs.existsSync(direct)) return direct;
  const shared = path.join(SRC, 'shared', rel);
  return fs.existsSync(shared) ? shared : direct;
}

module.exports = srcPath;
module.exports.SRC = SRC;

/** src/shared/safe-storage.ts run inside a vm sandbox whose globals are `globals` ({ localStorage, sessionStorage }): the tests that
 *  load a shared module through vm hand this to the module's require('./safe-storage'), so it reads the same fake storage the test set. */
module.exports.safeStorageModule = function safeStorageModule(globals = {}) {
  const vm = require('node:vm');
  const ts = require('typescript');
  const code = ts.transpileModule(fs.readFileSync(srcPath('shared/safe-storage.ts'), 'utf8'), { compilerOptions: { module: ts.ModuleKind.CommonJS, target: ts.ScriptTarget.ES2022 } }).outputText;
  const exports_ = {};
  const sandbox = { exports: exports_, Map, String };
  Object.defineProperties(sandbox, Object.getOwnPropertyDescriptors(globals)); // a getter that throws must stay a getter
  vm.runInNewContext(code, sandbox);
  return exports_;
};
