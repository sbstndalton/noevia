'use strict';
// #2963: the New project dialog kept only the first 10 picked files (three hard-coded slice(0, 10)) and said nothing, so
// 21 picked files became Sources (10). Every picked file is kept up to the project source limit the server enforces
// (contracts/folder-import.json projectLimits.sources); if some are left out, the notice names them and the limit.
// Scope: the New project dialog (ProjectsView). The project page uploads each file on its own and reports failures per file.
const test = require('node:test'), assert = require('node:assert/strict');
const fs = require('node:fs'), path = require('node:path'), vm = require('node:vm'), ts = require('typescript');
const read = (file) => fs.readFileSync(path.join(__dirname, '../..', file), 'utf8');
const load = (file) => { const exports = {}; vm.runInNewContext(ts.transpileModule(read(file), { compilerOptions: { module: ts.ModuleKind.CommonJS } }).outputText, { exports, require }); return exports; };

const file = (name) => ({ name, content: name });

test('#2963 the dialog no longer cuts the picked files at a hard-coded 10', () => {
  const view = read('src/components/ProjectsView.tsx');
  assert.doesNotMatch(view, /\.slice\(0, 10\)/);
  const { mergeSources } = load('src/sources.ts');
  assert.equal(typeof mergeSources, 'function');
  const picked = Array.from({ length: 21 }, (_, i) => file(`note-${i + 1}.md`));
  const { files, dropped } = mergeSources([], picked, 1000);
  assert.equal(files.length, 21, 'all 21 picked files are kept');
  assert.deepEqual(JSON.parse(JSON.stringify(dropped)), []);
});

test('#2963 a file picked again replaces the one with its name, and the rest keep their order', () => {
  const { mergeSources } = load('src/sources.ts');
  const { files } = mergeSources([file('a.md'), file('b.md')], [{ name: 'a.md', content: 'new' }, file('c.md')], 10);
  assert.deepEqual(JSON.parse(JSON.stringify(files.map((f) => f.name))), ['b.md', 'a.md', 'c.md']);
  assert.equal(files.find((f) => f.name === 'a.md').content, 'new');
});

test('#2963 past the limit the files are cut from the end and named, never dropped silently', () => {
  const { mergeSources } = load('src/sources.ts');
  const { files, dropped } = mergeSources([file('a.md'), file('b.md')], [file('c.md'), file('d.md'), file('e.md')], 3);
  assert.deepEqual(JSON.parse(JSON.stringify(files.map((f) => f.name))), ['a.md', 'b.md', 'c.md']);
  assert.deepEqual(JSON.parse(JSON.stringify(dropped)), ['d.md', 'e.md']);
  const view = read('src/components/ProjectsView.tsx');
  assert.match(view, /dropped\.length/, 'the dialog reports what was left out');
  assert.match(view, /projects\.folder\.skip\.projectLimit/, 'in the language the project page already uses for this limit');
});
