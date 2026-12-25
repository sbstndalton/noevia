'use strict';
// Messages that wait behind a Code task, and one that is given into its work (data/code-queue.ts, surfaces/CodeQueue.tsx). Made-up server: qa/code-queue-stub.cjs. jsdom through
// Vite SSR, not a real browser: qa/v2-code-queue.cjs looks at sizes.
const test = require('node:test');
const assert = require('node:assert/strict');
const { startServer, json } = require('./v2-dom-harness.cjs');
const { openCode } = require('./v2-project-world.cjs');
const { APPROVAL } = require('./v2-code-fixtures.cjs');
const { queueServer } = require('../../qa/code-queue-stub.cjs');

let server;
test.before(async () => { server = await startServer(); });
test.after(async () => { await server.close(); });
const words = (d) => d.qa('[data-message] > p').map((x) => x.textContent);
async function page(s, fn, { hash, role = 'admin', seed } = {}) {
  if (s.tasks.length === 0) s.tasks.push(s.task());
  const { WATCH } = await server.ssrLoadModule('/src/v2/data/code-queue.ts'); WATCH.ms = 30;
  return openCode(server, { role, flags: { codeHarness: true }, hash: hash ?? `#/code/p1/${s.tasks.at(-1).id}`, routes: (rel, m, b) => { const r = s.routes(rel, m, b); return r && json(r.body, r.status); },
    seed: (d) => { for (const k of Object.keys({ ...d.w.localStorage })) if (/codeOut/.test(k)) d.w.localStorage.removeItem(k); seed?.(d); } }, (d) => fn({ ...d, s,
    box: () => d.q('[data-code-box] textarea'), write: (x) => d.setValue(d.q('[data-code-box] textarea'), x), hit: async (sel) => { const el = d.q(sel); assert.ok(el, sel); await d.click(el); await d.settle(120); } }));
}

test('without the server’s switch nothing of it shows, and the box is locked while a task works, as before', async () => {
  await page(queueServer({ queue: false, goesOn: false }), async (d) => {
    await d.write('Then the README'); assert.ok(!d.q('[data-queue-it]') && !d.q('[data-send-now]') && !d.q('[data-code-queue]')); assert.equal(d.button('Start task').disabled, true);
  });
  await page(queueServer({ goesOn: true, queue: false }), async (d) => assert.ok(!d.q('[data-queue-it]')));
});

test('while it works: "Queue" puts the message behind it, with its permissions and a number of its own; the box is empty, and it stands above', async () => {
  await page(queueServer(), async (d) => {
    assert.ok(!d.q('[data-send-now]'), 'this server takes none in the middle'); await d.write('Then the README'); assert.equal(d.q('[data-queue-it]').textContent, 'Queue'); await d.hit('[data-queue-it]');
    const [c] = d.s.calls; assert.deepEqual([c.what, c.prompt, c.continues, c.repository, c.capabilities], ['add', 'Then the README', 't1', 'api', ['read_repository', 'edit_file']]); assert.match(c.messageId, /^m-[A-Za-z0-9-]{8,62}$/);
    assert.equal(d.box().value, ''); assert.deepEqual(words(d), ['Then the README']); assert.match(d.q('[data-code-queue]').textContent, /wait until the task is done.*Comes next/);
    await d.write('And the tests'); await d.hit('[data-queue-it]'); assert.deepEqual(words(d), ['Then the README', 'And the tests']); assert.notEqual(d.s.calls[1].messageId, c.messageId);
  });
});

test('changed, moved and taken back; what is taken back stands in the box, under what he had written', async () => {
  const s = queueServer({ messages: [{ messageId: 'm-1', text: 'One' }, { messageId: 'm-2', text: 'Two' }, { messageId: 'm-3', text: 'Three' }] });
  await page(s, async (d) => {
    await d.click(d.q('[data-message="m-3"] .code-arrow')); await d.settle(120); assert.deepEqual(words(d), ['One', 'Three', 'Two']); assert.equal(s.calls.at(-1).position, 2);
    await d.click(d.qa('[data-message="m-1"] .code-arrow')[1]); await d.settle(120); assert.deepEqual(words(d), ['Three', 'One', 'Two']);
    await d.hit('[data-message="m-1"] [data-change]'); await d.setValue(d.q('[data-message="m-1"] textarea'), 'One, but better'); await d.hit('[data-save]'); assert.deepEqual(words(d), ['Three', 'One, but better', 'Two']);
    await d.write('My own words'); await d.hit('[data-message="m-2"] [data-take-back]'); assert.deepEqual(words(d), ['Three', 'One, but better']); assert.equal(d.box().value, 'My own words\n\nTwo');
  });
});

test('too late to change it: it has begun with the old words, and the new ones are in the box', async () => {
  const s = queueServer({ messages: [{ messageId: 'm-1', text: 'Old words' }] });
  await page(s, async (d) => {
    await d.hit('[data-message="m-1"] [data-change]'); await d.setValue(d.q('[data-message="m-1"] textarea'), 'New words'); s.refuse.change = [409, 'begun']; await d.hit('[data-save]');
    assert.equal(d.box().value, 'New words'); assert.match(d.q('[data-code-queue] [role="alert"]').textContent, /begun already, with the old words\. Your new ones are in the box/);
  });
});

test('after a stop, a failure or a no nothing goes on by itself: he says "Go on"; after a question or the lock it does, and there is no button', async () => {
  for (const [held, re] of [['stopped', /You stopped the task/], ['failed', /The task failed/], ['declined', /didn’t accept the change/], ['something_new', /only when you say so/]]) {
    const s = queueServer({ held, runs: true, messages: [{ messageId: 'm-1', text: 'Next' }] }); s.tasks.push(s.task({ status: held === 'stopped' ? 'cancelled' : 'completed', result: { tools: 1 } }));
    await page(s, async (d) => {
      assert.match(d.q('[data-held]').textContent, re, held); assert.equal(d.q('[data-go-on]').textContent, 'Go on'); await d.hit('[data-go-on]'); await d.settle(150);
      assert.deepEqual([s.calls[0].what, s.calls[0].startFresh], ['go_on', undefined]); assert.equal(d.w.location.hash, '#/code/p1/t2', 'the page goes along to the message that began'); assert.equal(d.qa('[data-earlier-task]').length, 1); assert.ok(!d.q('[data-message]'));
    });
  }
  for (const held of ['question', 'locked']) await page(queueServer({ held, messages: [{ messageId: 'm-1', text: 'Next' }] }), async (d) => { assert.ok(d.q('[data-held]')); assert.ok(!d.q('[data-go-on]'), held); });
  const s = queueServer({ held: 'branch_gone', messages: [{ messageId: 'm-1', text: 'Next' }] });
  await page(s, async (d) => { assert.equal(d.q('[data-go-on]').textContent, 'Go on without that work'); await d.hit('[data-go-on]'); assert.equal(s.calls[0].startFresh, true); });
});

test('"Send now" only where the server takes one in the middle: it is handed over, and after a stop it comes back unread, for the box', async () => {
  const s = queueServer({ now: true });
  await page(s, async (d) => {
    s.tasks[0].now = true; await d.settle(80); await d.write('Look in the other folder'); await d.hit('[data-send-now]');
    assert.equal(s.calls[0].what, 'now'); assert.equal(d.box().value, ''); assert.match(d.q('[data-given="step"]').textContent, /Look in the other folder.*read after the step/);
    Object.assign(s.tasks[0], { status: 'cancelled', updatedAt: Date.now() + 5 }); s.added[0].state = 'not_read'; await d.settle(150);
    assert.match(d.q('[data-given="not_read"]').textContent, /This was not read/); await d.hit('[data-put-back]'); assert.equal(d.box().value, 'Look in the other folder'); assert.ok(!d.q('[data-given]'));
  });
});

test('words the server took and that are nowhere any more are never gone without a word: they are shown, with the way back into the box', async () => {
  const s = queueServer();
  await page(s, async (d) => {
    await d.write('Do not lose this'); await d.hit('[data-queue-it]'); s.messages = []; await d.waitFor(() => d.q('[data-lost]'), { what: 'the lost words to be shown' });
    assert.match(d.q('[data-lost]').textContent, /Do not lose this.*no longer waits, and it was not read/); await d.hit('[data-lost] [data-put-back]'); assert.equal(d.box().value, 'Do not lose this'); assert.ok(!d.q('[data-lost]'));
  });
  // It became a task: that is where it went, and nothing is said.
  const t = queueServer();
  await page(t, async (d) => { await d.write('This one begins'); await d.hit('[data-queue-it]'); Object.assign(t.tasks[0], { status: 'completed', result: { tools: 1 } }); t.begin(); await d.waitFor(() => d.w.location.hash === '#/code/p1/t2', { what: 'the page to follow' }); for (let i = 0; i < 6; i++) await d.settle(60); assert.equal(d.w.location.hash, '#/code/p1/t2'); assert.ok(!d.q('[data-lost]')); assert.equal(d.box().value, ''); });
});

test('a message the server refuses stays in the box and says why; an answer that never came loses nothing either', async () => {
  for (const [status, code, re] of [[409, 'queue_full', /Ten messages wait already/], [409, 'chain_broken', /can’t be read any more/], [409, 'something_new', /That didn’t work/], [503, undefined, /can’t take this right now/]]) {
    const s = queueServer({ refuse: { add: [status, code] } });
    await page(s, async (d) => { await d.write('My words'); await d.hit('[data-queue-it]'); assert.equal(d.box().value, 'My words'); const said = d.q('[data-code-queue] [role="alert"]').textContent; assert.match(said, re); assert.doesNotMatch(said, /Made-up|_/); await d.settle(200); assert.ok(!d.q('[data-lost]')); });
  }
});

test('a finished task goes on with his next message; an earlier one that can’t be read ends that, and the next is a new task', async () => {
  const s = queueServer(); s.tasks.push(s.task({ status: 'completed', result: { tools: 1 }, assistantOutput: { text: 'Tidied.', truncated: false }, files: ['notes.md'] }));
  await page(s, async (d) => {
    assert.ok(!d.q('[data-queue-it]'), 'nothing stands before it'); await d.write('Now a test'); await d.click(d.button('Start task')); await d.settle(200);
    assert.deepEqual([s.starts[0].continues, /^m-/.test(s.starts[0].messageId)], ['t1', true]); assert.equal(d.w.location.hash, '#/code/p1/t2'); assert.match(d.q('[data-earlier]').textContent, /Tidy the notes.*Tidied\..*Changed: notes\.md/);
  });
  const b = queueServer({ chainFails: 'chain_broken' }); b.tasks.push(b.task({ status: 'completed', result: { tools: 1 } }), b.task({ status: 'completed', continues: 't1', result: { tools: 1 } }));
  await page(b, async (d) => { assert.match(d.q('.code-box-busy').textContent, /can’t be read any more.*new task/); await d.write('x'); await d.click(d.button('Start task')); await d.settle(150); assert.equal(b.starts[0].continues, undefined); });
});

test('a question holds what waits: it stands in the box’s place, and the messages above it', async () => {
  const s = queueServer({ held: 'question', messages: [{ messageId: 'm-1', text: 'Next' }] }); s.tasks.push(s.task({ status: 'waiting_approval', approval: APPROVAL }));
  await page(s, async (d) => { assert.ok(d.question()); assert.match(d.q('[data-held]').textContent, /after your answer/); assert.deepEqual(words(d), ['Next']); });
});

test('the list has one row for all that belongs together: the first name, the newest state, how many wait; a member gets none of it', async () => {
  const { onePerChain } = await server.ssrLoadModule('/src/v2/data/code-tasks.ts');
  const r = (id, over) => ({ id, projectId: 'p1', projectName: 'K', title: `T${id}`, status: 'completed', stage: null, updatedAt: 1, approvalAction: null, ...over });
  assert.deepEqual(onePerChain([r('1', { chain: '1', last: false }), r('2', { chain: '1', last: true, status: 'running', queued: 2 }), r('3')]).map((x) => [x.id, x.title, x.status, x.queued]), [['2', 'T1', 'running', 2], ['3', 'T3', 'completed', undefined]]);
  await page(queueServer({ messages: [{ messageId: 'm-1', text: 'Next' }] }), async (d) => assert.ok(!d.q('[data-code-queue]') && !d.q('[data-code-box]')), { role: 'member' });
});

test('changed on another device meanwhile: nothing is written over, and his words are in the box', async () => {
  const s = queueServer({ messages: [{ messageId: 'm-1', text: 'As he saw it' }] });
  await page(s, async (d) => {
    await d.hit('[data-message="m-1"] [data-change]'); await d.setValue(d.q('[data-message="m-1"] textarea'), 'His change'); s.messages[0].text = 'From the phone'; await d.hit('[data-save]');
    assert.equal(s.calls.at(-1).was, 'As he saw it'); assert.deepEqual(words(d), ['From the phone']); assert.equal(d.box().value, 'His change'); assert.match(d.q('[data-code-queue] [role="alert"]').textContent, /changed elsewhere/);
  });
});

test('the earlier work is gone: the start says so, keeps the words, and offers to go on without it', async () => {
  const s = queueServer({ refuse: { start: [409, 'branch_gone'] } }); s.tasks.push(s.task({ status: 'completed', result: { tools: 1 } }));
  await page(s, async (d) => {
    assert.ok(!d.q('[data-start-without]')); await d.write('Once more'); await d.click(d.button('Start task')); await d.settle(150);
    assert.match(d.q('.code-bottom > [role="alert"]').textContent, /no longer there/); assert.equal(d.box().value, 'Once more'); await d.hit('[data-start-without]');
    assert.deepEqual([s.starts[0].startFresh, s.starts[0].prompt], [true, 'Once more']); assert.equal(d.w.location.hash, '#/code/p1/t2');
  });
});

test('messages whose tasks are gone stand on the page of a new task, with the way back into the box', async () => {
  const s = queueServer({ left: [{ chain: 'old', held: 'chain_gone', messages: [{ messageId: 'm-9', text: 'Left over', state: 'held' }] }] });
  await page(s, async (d) => { assert.match(d.q('[data-queues-left]').textContent, /Left over/); await d.hit('[data-queues-left] [data-put-back]'); assert.equal(s.calls[0].continues, 'old'); assert.equal(d.box().value, 'Left over'); assert.ok(!d.q('[data-queues-left]')); }, { hash: '#/code/p1' });
});

test('a queue that is held stands among what waits for him in the list; one that goes on by itself does not', async () => {
  const { needGroups } = await server.ssrLoadModule('/src/v2/data/code-tasks.ts');
  const of = (over) => needGroups([{ id: '1', projectId: 'p1', projectName: 'K', title: 'T', status: 'completed', stage: null, updatedAt: 1, approvalAction: null, queued: 1, ...over }])[0].need;
  assert.deepEqual([of({ queueHeld: 'stopped' }), of({ queueHeld: 'locked' }), of({ queueHeld: null }), of({ queueHeld: 'stopped', queued: 0 })], ['waiting', 'earlier', 'earlier', 'earlier']);
});
