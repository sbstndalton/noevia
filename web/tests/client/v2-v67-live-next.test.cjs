'use strict';
const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const { groups, bucket, progress, runKey } = require('../../src/v2/next/tasks/task-model.ts');
const read = (file) => fs.readFileSync(path.join(__dirname, '../../src/v2/next', file), 'utf8');

test('v66 keeps a dedicated vertical rail and folds only the list', () => {
  const bar = read('side/NextSideBar.tsx');
  assert.match(bar, /className="vrail"/);
  assert.match(bar, /!slim && <div className="vlist"/);
  assert.match(bar, /needs > 0 && <em/);
  assert.match(read('side/side.css'), /--nx-vrail-w: 72px/);
  assert.doesNotMatch(bar, /DropdownMenuTrigger/);
});
test('v67 queues and finished results never create a fourth group', () => {
  assert.deepEqual(groups, ['needs_you', 'working', 'done']);
  for (const state of ['working', 'running', 'queued', 'waiting', 'checking']) assert.equal(bucket(state), 'working', state);
  for (const state of ['ready', 'done', 'stopped', 'failed', 'cancelled']) assert.equal(bucket(state), 'done', state);
  for (const state of ['needs-input', 'needs_you']) assert.equal(bucket(state), 'needs_you');
});
test('v67 never guesses a count from a missing, truncated or inactive step rail', () => {
  assert.equal(progress(), null);
  assert.equal(progress([{ state: 'done' }]), null);
  assert.equal(progress({ more: true, list: [{ state: 'started' }] }), null);
  assert.deepEqual(progress([{ state: 'done' }, { state: 'running' }, { state: 'pending' }]), { current: '2', total: '3' });
});
test('v67 cards and detail share the run identity across Watch in Code and Back', () => {
  assert.equal(runKey('42'), 'run:42');
  assert.match(read('tasks/TaskList.tsx'), /id: runKey\(run.id\)/);
  assert.doesNotMatch(read('tasks/TaskList.tsx'), /diffSummary|toolCalls|harnessBadge/);
  assert.match(read('tasks/RunPage.tsx'), /#\/agents\/more\/code\/\$\{encodeURIComponent\(id\)\}/);
  assert.match(read('menu/code/index.tsx'), /data-back-to-task=.*encodeURIComponent\(runKey\(run.id\)\)/);
  assert.match(read('tasks/RunPage.tsx'), /await steerAgentRun\(id, text.trim\(\)\)/);
});
