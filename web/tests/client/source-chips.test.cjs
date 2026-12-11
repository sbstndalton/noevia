'use strict';
// #552: the chips under a project reply, and the display name shared with the context panel.
const test = require('node:test'), assert = require('node:assert/strict'), fs = require('node:fs'), path = require('node:path'), vm = require('node:vm'), ts = require('typescript');
const read = (file) => fs.readFileSync(path.join(__dirname, '../..', file), 'utf8');
const load = (file) => { const exports = {}; vm.runInNewContext(ts.transpileModule(read(file), { compilerOptions: { module: ts.ModuleKind.CommonJS } }).outputText, { exports, require }); return exports; };
const { sourceChips, displayName } = load('src/shared/source-chips.ts');

test('a synced file shows its own name, not the storage path that goes stale on a project rename', () => {
  assert.equal(displayName('noevia projects/Old name/Text/longline.txt'), 'longline.txt');
  assert.equal(displayName('note-a.md'), 'note-a.md');
});

test('one chip per file in prompt order; a file that left the project is marked unavailable', () => {
  const sources = [
    { id: 'a', file: 'note-b.md', snippet: 'first', kind: 'excerpt' },
    { id: 'a', file: 'docs/note-a.md', snippet: 'second', kind: 'excerpt' },
    { id: 'a', file: 'note-b.md', snippet: 'again', kind: 'excerpt' },
    { id: 'g', file: 'deleted.md', snippet: 'x', kind: 'file' },
  ];
  const chips = sourceChips(sources, [{ name: 'note-b.md' }, { name: 'docs/note-a.md' }]);
  assert.deepEqual(JSON.parse(JSON.stringify(chips.map((c) => [c.label, c.available, c.snippet]))), [['note-b.md', true, 'first'], ['note-a.md', true, 'second'], ['deleted.md', false, 'x']]);
  assert.equal(sourceChips(undefined, undefined).length, 0);
});

test('same-named files get the shortest tail that tells them apart; the full path rides along (#1809)', () => {
  const { distinguishingNames } = load('src/shared/source-chips.ts');
  const names = ['readme.md', 'docs/readme.md', 'docs/api/auth.md', 'a/docs/readme.md', 'solo.md'];
  const labels = Object.fromEntries(JSON.parse(JSON.stringify([...distinguishingNames(names)])));
  assert.deepEqual(labels, { 'readme.md': 'readme.md', 'docs/readme.md': 'docs/readme.md', 'docs/api/auth.md': 'auth.md', 'a/docs/readme.md': 'a/docs/readme.md', 'solo.md': 'solo.md' });
  const chips = sourceChips([{ id: 'x', file: 'docs/readme.md', snippet: 's', kind: 'file' }, { id: 'y', file: 'readme.md', snippet: 't', kind: 'file' }], [{ name: 'readme.md' }, { name: 'docs/readme.md' }]);
  assert.deepEqual(JSON.parse(JSON.stringify(chips.map((c) => [c.label, c.path]))), [['docs/readme.md', 'docs/readme.md'], ['readme.md', 'readme.md']]);
});

test('#1814: backslash-separated paths label like slash paths', () => {
  assert.equal(displayName('docs\\api\\auth.md'), 'auth.md');
  const chips = sourceChips([{ id: 'a', file: 'folder\\readme.md', snippet: '', kind: 'file' }, { id: 'b', file: 'folder\\docs\\readme.md', snippet: '', kind: 'file' }, { id: 'c', file: 'a\\b\\solo.md', snippet: '', kind: 'file' }], []);
  assert.deepEqual(JSON.parse(JSON.stringify(chips.map((c) => [c.label, c.path]))), [['folder/readme.md', 'folder\\readme.md'], ['docs/readme.md', 'folder\\docs\\readme.md'], ['solo.md', 'a\\b\\solo.md']]);
});
