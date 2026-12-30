'use strict';
// His tasks for Novie (src/v2/data/novie-tasks.ts): the page says only what the server said, words that weren't taken keep their number, and an older answer takes nothing back.
// A made-up server; no network.
const test = require('node:test');
const assert = require('node:assert/strict');
const { startServer, withDom } = require('./v2-dom-harness.cjs');

let server;
test.before(async () => { server = await startServer(); });
test.after(async () => { await server.close(); });

const task = (more = {}) => ({ id: 't1', request: 'Plan the shelf', state: 'working', why: null, question: null, choices: [], result: null, cut: false, stopping: false, answer: null, changed: 1, ...more });
const said = (v, status = 200) => new Response(JSON.stringify(v), { status });

test('words that were not taken keep their number; new words get a new one', async () => {
  await withDom(server, {}, async (d) => {
    const { NovieTasks } = await d.ssr('/src/v2/data/novie-tasks.ts');
    const sent = []; let answer = () => { throw new Error('no line'); };
    const store = new NovieTasks(async (url, init) => { if (!init?.method) return said({ tasks: [], reached: true }); sent.push(JSON.parse(init.body)); return answer(); });
    assert.equal(await store.add('Plan the shelf'), false);
    assert.deepEqual(store.snapshot().why, { at: 'new', code: 'lost' });
    answer = () => said({ event: 'error', code: 'task_working', retry_after: null }, 409);
    assert.equal(await store.add('Plan the shelf'), false);
    assert.equal(store.snapshot().why.code, 'task_working');
    answer = () => said({ task: task() });
    assert.equal(await store.add('Plan the shelf'), true);
    assert.equal(new Set(sent.map((s) => s.message_id)).size, 1);
    await store.add('Plan the roof');
    assert.notEqual(sent[3].message_id, sent[0].message_id);
    store.clear();
    assert.equal(store.snapshot().tasks, null);
  });
});

test('an answer that is older than his press takes nothing back, and a state the page does not know is no task', async () => {
  await withDom(server, {}, async (d) => {
    const { NovieTasks, taskOf } = await d.ssr('/src/v2/data/novie-tasks.ts');
    let old, first = true;
    const store = new NovieTasks(async (url, init) => {
      if (init?.method) return said({ task: task({ state: 'done' }) });
      if (first) { first = false; return new Promise((r) => { old = () => r(said({ tasks: [task({ state: 'ready' })], reached: true })); }); }
      return said({ tasks: [task({ state: 'done' })], reached: true });
    });
    const look = store.look();
    await store.done('t1'); old(); await look;
    assert.equal(store.snapshot().tasks[0].state, 'done');
    assert.equal(taskOf(task({ state: 'finished' })), null);
    assert.equal(taskOf(null), null);
    assert.deepEqual(taskOf(task({ choices: ['a', 7, '', 'b', 'c', 'd'] })).choices, ['a', 'b', 'c']);
  });
});
