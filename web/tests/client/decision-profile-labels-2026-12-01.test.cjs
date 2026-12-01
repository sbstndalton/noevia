'use strict';
// Review of #3525 (R3/R4): the Decision picker names profiles by protocol ("System one", "TypeSafe"), never a model,
// and an id saved before the 2026-12-01 rename selects its profile's option instead of adding a third one. The
// routing record's model is the profile id `system-one`; records saved before the rename still read as the decision service.
const test = require('node:test'), assert = require('node:assert/strict');
const fs = require('node:fs'), path = require('node:path');
const read = (p) => fs.readFileSync(path.join(__dirname, '../..', p), 'utf8');

test('the picker labels are the profile names and old ids map to their profile', () => {
  const src = read('src/components/features/DecisionServiceSettings.tsx');
  assert.match(src, /'System one'/);
  assert.match(src, /'TypeSafe'/);
  assert.doesNotMatch(src, /Kev-0\.8B|modelLaya/, 'no model name is shown');
  assert.match(src, /laya: 'system-one', 'kev-0\.8b': 'typesafe'/);
  assert.match(src, /choices\.models\.map\(profileId\)\.includes\(draft\.model\)/, 'an old saved id adds no third option');
});

test('the routing record model is the system-one profile id; old records still read', () => {
  assert.match(read('src/types.ts'), /model: 'system-one' \| 'convaiinnovations\/laya' \| null;/);
  assert.match(read('src/components/ChatView.tsx'), /decision\.model === 'system-one' \|\| decision\.model === 'convaiinnovations\/laya'/);
});
