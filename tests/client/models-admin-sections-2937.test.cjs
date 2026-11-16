'use strict';
// sbstndalton/noevia#2937: a member could open /models?section=routing and ?section=performance and see administrators' controls
// (the server refuses the Performance reads). Performance is now an administrators' section; Routing stays, a member saves their own
// workspace's routing there (PUT /api/auto-roles, /api/routing-default). The pure half: which sections an account sees and where an
// address for a refused one lands.
// The browser proof is qa/models-member-sections-2937.cjs.
const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs'), path = require('node:path'), vm = require('node:vm'), ts = require('typescript');

function load(name) {
  const exports_ = {};
  const code = ts.transpileModule(fs.readFileSync(path.join(__dirname, '../../src', name), 'utf8'), { compilerOptions: { module: ts.ModuleKind.CommonJS, target: ts.ScriptTarget.ES2022 } }).outputText;
  vm.runInNewContext(code, { exports: exports_, require: (id) => { throw Error(`unexpected require ${id}`); }, Object, Set });
  return exports_;
}
const ids = (sections) => JSON.parse(JSON.stringify(sections.map(([id]) => id)));

test('#2937: an administrator sees all four sections, a member all but Performance', () => {
  const m = load('components/models/sections.ts');
  assert.deepEqual(ids(m.visibleSections(true)), ['models', 'routing', 'performance', 'advanced']);
  assert.deepEqual(ids(m.visibleSections(false)), ['models', 'routing', 'advanced']);
});

test('#2937: a member asking for an administrators\' section gets Models; nothing is shown before the role is known', () => {
  const m = load('components/models/sections.ts');
  for (const tab of ['performance']) {
    assert.equal(m.allowedSection(tab, true), tab);
    assert.equal(m.allowedSection(tab, false), 'models');
    assert.equal(m.allowedSection(tab, null), null);
  }
  for (const tab of ['models', 'routing', 'advanced']) for (const admin of [true, false, null]) assert.equal(m.allowedSection(tab, admin), tab);
});

test('#2937: the page gates Performance on the profile role, as the Settings nav does', () => {
  const page = fs.readFileSync(path.join(__dirname, '../../src/components/models/ModelsSettings.tsx'), 'utf8');
  assert.match(page, /fetchProfile\(\)\.then\(\(p\) => \{ if \(live\) setAdmin\(p\.user\.role === 'admin'\)/);
  assert.match(page, /\{shown === 'performance' && <>/);
});
