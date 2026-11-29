'use strict';
// sbstndalton/noevia#2960: Stop declines the write cards the running reply still waits on, so the question does not stay open at the
// registry for the rest of its five-minute timeout. Synthetic data only.
const test = require('node:test'), assert = require('node:assert/strict');
const fs = require('node:fs'), path = require('node:path'), vm = require('node:vm'), ts = require('typescript');

function load(file) {
  const exports_ = {};
  const code = ts.transpileModule(fs.readFileSync(path.join(__dirname, '../../src', file), 'utf8'), {
    compilerOptions: { module: ts.ModuleKind.CommonJS, target: ts.ScriptTarget.ES2022 },
  }).outputText;
  vm.runInNewContext(code, { exports: exports_, require: () => ({}), Set, Promise, Array }, {});
  return exports_;
}
const fresh = () => load('stop-approvals.ts');
const reply = (toolCalls) => ({ id: 'a1', role: 'assistant', content: '', toolCalls });
const user = { id: 'u1', role: 'user', content: 'write it' };
const flush = () => new Promise((r) => setImmediate(r));

test('#2960 Stop denies the pending write card of the running reply', async () => {
  const m = fresh(); const denied = [];
  m.declineOnStop([user, reply([{ name: 'project_write_file', args: '{}', status: 'pending', approvalId: 'ap-1' }])], async (id) => { denied.push(id); });
  await flush();
  assert.deepEqual(denied, ['ap-1']);
});

test('#2960 only cards still waiting: answered, finished and id-less calls are left alone', async () => {
  const m = fresh(); const denied = [];
  m.decidedApprovals.add('ap-sent');
  m.declineOnStop([user, reply([
    { name: 'a', args: '{}', status: 'pending', approvalId: 'ap-sent' },
    { name: 'b', args: '{}', status: 'done', approvalId: 'ap-done' },
    { name: 'c', args: '{}', status: 'running' },
    { name: 'd', args: '{}', status: 'pending' },
    { name: 'e', args: '{}', status: 'pending', approvalId: 'ap-open' },
    { name: 'f', args: '{}', status: 'pending', approvalId: 'ap-open' },
  ])], async (id) => { denied.push(id); });
  await flush();
  assert.deepEqual(denied, ['ap-open']);
});

test('#2960 an earlier reply\'s card is not touched, and a chat with no reply denies nothing', async () => {
  const m = fresh(); const denied = [];
  m.declineOnStop([reply([{ name: 'a', args: '{}', status: 'pending', approvalId: 'old' }]), user, { id: 'a2', role: 'assistant', content: 'x' }], async (id) => { denied.push(id); });
  m.declineOnStop([user], async (id) => { denied.push(id); });
  m.declineOnStop([], async (id) => { denied.push(id); });
  await flush();
  assert.deepEqual(denied, []);
});

test('#2960 a failed post is swallowed and a card is declined once', async () => {
  const m = fresh(); let calls = 0;
  const messages = [user, reply([{ name: 'a', args: '{}', status: 'pending', approvalId: 'ap-1' }])];
  m.declineOnStop(messages, async () => { calls++; throw new Error('offline'); });
  m.declineOnStop(messages, async () => { calls++; });
  await flush();
  assert.equal(calls, 1);
});

test('#2960 the Stop button of a chat declines before it aborts, and the card shares the answered-ids set', () => {
  const app = fs.readFileSync(path.join(__dirname, '../../src/App.tsx'), 'utf8');
  assert.match(app, /onStop=\{\(\) => \{ if \(view\.kind === 'chat'\) \{ declineOnStop\(messagesRef\.current\[view\.chatId\] \?\? \[\], \(id\) => decideToolApproval\(id, 'deny'\)\); abortStream\(view\.chatId\); \} \}\}/);
  const card = fs.readFileSync(path.join(__dirname, '../../src/components/ToolCalls.tsx'), 'utf8');
  assert.match(card, /import \{ decidedApprovals \} from '\.\.\/stop-approvals';/);
  assert.ok(!/const decidedApprovals = new Set/.test(card));
});
