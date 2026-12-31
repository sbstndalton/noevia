'use strict';
// Waiting line on the Tasks page (PLAN-TASKS-LINE.md, src/v2/data/novie-tasks.ts, src/v2/next/tasks/NextTasks.tsx):
// - Without `line` in GET /tasks, the page behaves exactly as today (no `line: true` sent, `one_at_a_time` preserved).
// - With `line`, add/reply/answer/retry send `line: true`, `in_line` never claims started, `moveUp` sends `move` with `before`,
//   `takeBack` sends `take_back` and puts words back in the box (`not_found` is no fault), `startNow` sends `start` with `line: true`,
//   `line_full` keeps words in the box and says the line is full, and `asleep`/`her_time` both map identically to `later`.
// Made-up server only; no network.
const test = require('node:test');
const assert = require('node:assert/strict');
const { startServer, withDom } = require('./v2-dom-harness.cjs');

let server;
test.before(async () => { server = await startServer(); });
test.after(async () => { await server.close(); });

const tick = async (n = 10) => { for (let i = 0; i < n; i += 1) await new Promise((r) => { setImmediate(r); }); };
const tid = (n) => `00000000-0000-4000-8000-${String(n).padStart(12, '0')}`;
const row = (n, state = 'working', over = {}) => ({
  task: tid(n), title: `Task ${n}`, state, why: null, round: 1, question: null, choices: [], put_off: null,
  result: null, cut: false, kept: true, stopping: false, since: Date.now() - 60000, updated: Date.now(), allowed: null, helpers: null, step: null,
  can: { reply: false, stop: state === 'working', retry: state === 'failed', done: state === 'ready' }, ...over,
});

function makeStore(Mod, handler) {
  const sent = [];
  let n = 0;
  const store = new Mod.NovieTasksStore('u1', {
    ask: async (method, path, body) => { sent.push({ method, path, body }); return handler(method, path, body); },
    look: async () => {},
    tab: () => 't1',
    tries: () => true,
    uuid: () => tid(900 + (++n)),
    now: () => Date.now(),
    clock: () => Date.now(),
    later: () => () => {},
    visible: () => true,
    locked: () => {},
  });
  return { store, sent };
}

test('older server without line: sends no line:true and keeps state.line null', async () => {
  const Mod = await server.ssrLoadModule('/src/v2/data/novie-tasks.ts');
  const { store, sent } = makeStore(Mod, async (m, p) => {
    if (m === 'GET' && p === '/tasks') return { tasks: [row(1, 'working')], needs_you: 0, number: 1 };
    if (m === 'POST' && p === '/task') throw { code: 'one_at_a_time' };
    return {};
  });
  store.tell(1);
  await tick(15);
  assert.equal(store.snapshot().line, null);
  store.add('Second task');
  await tick(15);
  const post = sent.find((x) => x.method === 'POST' && x.path === '/task');
  assert.equal(post.body.line, undefined);
  assert.equal(store.snapshot().why[''], 'one_at_a_time');
  assert.equal(store.snapshot().drafts[''], 'Second task');
});

test('with line: add/reply/answer/retry send line:true; moveUp, takeBack, startNow, not_found, line_full, and why:later', async () => {
  const Mod = await server.ssrLoadModule('/src/v2/data/novie-tasks.ts');
  let curLine = {
    max: 20,
    why: 'asleep',
    rows: [
      { task: tid(2), title: 'Check greenhouse', kind: 'add', since: 1767120000000 },
      { task: tid(3), title: 'Sort seeds', kind: 'add', since: 1767120001000 },
    ],
  };
  let nextError = null;
  const { store, sent } = makeStore(Mod, async (m, p, body) => {
    if (m === 'GET' && p === '/tasks') return { tasks: [row(1, 'working')], needs_you: 0, number: 2, line: curLine };
    if (m === 'POST' && p === '/task') {
      if (nextError) { const e = nextError; nextError = null; throw { code: e }; }
      if (body.act === 'add') return { in_line: { task: tid(4), title: body.text, kind: 'add', since: 1767120002000 }, place: 3 };
      if (body.act === 'move') { curLine = { ...curLine, rows: [curLine.rows[1], curLine.rows[0]] }; return { line: curLine }; }
      if (body.act === 'take_back') { curLine = { ...curLine, rows: [curLine.rows[0]] }; return { text: 'Sort seeds', line: curLine }; }
      if (body.act === 'start') { curLine = { ...curLine, rows: [curLine.rows[1], curLine.rows[0]] }; return { in_line: curLine.rows[0], place: 1, line: curLine }; }
      return {};
    }
    return {};
  });
  store.tell(2);
  await tick(15);
  assert.equal(store.snapshot().line.why, 'later', 'asleep maps to later');
  assert.equal(Mod.lineQueueOf({ ...curLine, why: 'her_time' }).why, 'later', 'her_time maps to later identically');

  // add sends line:true and never claims started when answered with in_line
  store.add('Water beds');
  await tick(15);
  assert.equal(sent.find((x) => x.body?.act === 'add').body.line, true);
  assert.equal(store.snapshot().list.rows.some((r) => r.title === 'Water beds'), false);

  // reply, answer, retry also send line:true
  store.reply(tid(1), 'More water');
  store.answer(tid(1), 1, { choice: 0 });
  store.retry(tid(1));
  await tick(15);
  for (const act of ['reply', 'answer', 'retry']) {
    assert.equal(sent.find((x) => x.body?.act === act).body.line, true, `${act} sends line:true`);
  }

  // moveUp sends move with before = previous row id
  store.moveUp(tid(3));
  await tick(15);
  assert.deepEqual(sent.find((x) => x.body?.act === 'move').body, { act: 'move', write: sent.find((x) => x.body?.act === 'move').body.write, task: tid(3), before: tid(2) });
  assert.equal(store.snapshot().line.rows[0].task, tid(3));

  // takeBack returns text to the box
  store.takeBack(tid(3));
  await tick(15);
  assert.equal(store.snapshot().drafts[''], 'Sort seeds');

  // takeBack with not_found or moved_on is NOT a fault and never restores stale words
  nextError = 'not_found';
  store.takeBack(tid(2));
  await tick(15);
  assert.equal(store.snapshot().why[tid(2)], undefined);
  const draftBeforeMovedOn = store.snapshot().drafts[''];
  nextError = 'moved_on';
  store.takeBack(tid(2));
  await tick(15);
  assert.equal(store.snapshot().why[tid(2)], undefined);
  assert.equal(store.snapshot().drafts[''], draftBeforeMovedOn);
  assert.equal(Mod.lineRowOf({ task: tid(9), title: 'Default fits', kind: 'add', since: 1 }).fits, true, 'missing fits counts as true');
  assert.equal(Mod.lineRowOf({ task: tid(9), title: 'No fit', kind: 'add', since: 1, fits: false }).fits, false);

  // startNow sends start with line:true
  store.startNow(tid(2));
  await tick(15);
  assert.equal(sent.find((x) => x.body?.act === 'start').body.line, true);

  // line_full keeps words in the box
  nextError = 'line_full';
  store.add('Overflow task');
  await tick(15);
  assert.equal(store.snapshot().why[''], 'line_full');
  assert.ok(store.snapshot().drafts[''].includes('Overflow task'));
});

test('take_back retries with the exact same write id when the answer is lost', async () => {
  const Mod = await server.ssrLoadModule('/src/v2/data/novie-tasks.ts');
  const timers = [];
  const sent = [];
  let attempts = 0;
  const line = { max: 20, why: 'busy', rows: [{ task: tid(5), title: 'Trim hedges', kind: 'add', since: 1767120000000 }] };
  const store = new Mod.NovieTasksStore('u1', {
    ask: async (method, path, body) => {
      sent.push({ method, path, body });
      if (method === 'GET' && path === '/tasks') return { tasks: [row(1, 'working')], needs_you: 0, number: 1, line };
      if (method === 'POST' && path === '/task' && body.act === 'take_back') {
        attempts += 1;
        if (attempts === 1) throw { code: 'lost' };
        return { text: 'Trim hedges', line: { max: 20, why: null, rows: [] } };
      }
      return {};
    },
    look: async () => {},
    tab: () => 't1',
    tries: () => true,
    uuid: () => tid(777 + sent.length),
    now: () => Date.now(),
    clock: () => Date.now(),
    later: (fn, ms) => { if (ms < 10_000) timers.push(fn); return () => {}; },
    visible: () => true,
    locked: () => {},
  });
  store.tell(1);
  await tick(15);
  store.takeBack(tid(5));
  await tick(15);
  assert.equal(attempts, 1);
  assert.equal(timers.length, 1);
  await timers[0]();
  await tick(15);
  assert.equal(attempts, 2);
  const backs = sent.filter((x) => x.body?.act === 'take_back');
  assert.equal(backs.length, 2);
  assert.equal(backs[0].body.write, backs[1].body.write, 'same write id reused on retry');
  assert.equal(store.snapshot().drafts[''], 'Trim hedges');
});

test('NextTasks renders waiting line group with controls, adds-in-line note, and hides it when line is null', () => withDom(server, {}, async (d) => {
  d.w.document.head.append(Object.assign(d.w.document.createElement('meta'), { name: 'noevia-front', content: 'next' }));
  const { NovieTab } = await d.ssr('/src/v2/data/novie-tab.ts');
  const { NextTasks } = await d.ssr('/src/v2/next/tasks/NextTasks.tsx');
  const ago = (m) => new Date(Date.now() - m * 60000).toISOString().replace(/\.\d+/, '');
  const line = {
    max: 20,
    why: 'later',
    rows: [
      { task: tid(2), title: 'Check greenhouse', kind: 'add', since: 1767120000000, fits: false },
      { task: tid(3), title: 'Sort seeds', kind: 'reply', since: 1767120001000 },
    ],
  };
  let hasLine = true;
  const tab = new NovieTab('u1', {
    fetch: async (url) => {
      const p = url.replace('/api/novie-tab', '');
      if (p === '/status') return new Response(JSON.stringify({ unlocked: true, until: ago(-300), novie: 'awake', wakes: null, runs: [], waiting: [], approval: null, tasks: 1 }), { status: 200 });
      if (p.startsWith('/history')) return new Response(JSON.stringify({ messages: [], older: null }), { status: 200 });
      if (p === '/tasks') return new Response(JSON.stringify({ tasks: [row(1, 'working')], needs_you: 0, number: hasLine ? 2 : 3, ...(hasLine ? { line } : {}) }), { status: 200 });
      return new Response('{}', { status: 404 });
    },
    touch: async () => ({}), make: async () => ({}), uuid: () => tid(888), tab: () => 't1', now: () => Date.now(), later: () => () => {}, visible: () => true, tries: () => true, opening: { take: () => false, still: () => false },
  });
  await d.act(async () => { await tab.open(); await tick(20); });
  await d.mount(d.React.createElement(NextTasks, { tab }));
  await d.settle(50);

  const group = d.q('[data-task-line-group]');
  assert.ok(group, 'waiting line group rendered');
  assert.equal(d.q('[data-task-line-why="later"]')?.textContent, 'Starts when she is free.');
  assert.equal(d.qa('[data-line-row]').length, 2);
  // fits: false row says it no longer fits, has NO Start now, keeps Take back.
  assert.equal(d.q(`[data-line-row="${tid(2)}"]`).getAttribute('data-line-fits'), 'false');
  assert.match(d.q(`[data-line-row="${tid(2)}"] [data-line-no-fit]`).textContent, /no longer fits/);
  assert.equal(d.q(`[data-line-row="${tid(2)}"] [data-line-start]`), null);
  assert.ok(d.q(`[data-line-row="${tid(2)}"] [data-line-back]`));
  // Missing fits counts as true: Start now, Move up, Take back all present.
  assert.ok(d.q(`[data-line-row="${tid(3)}"] [data-line-start]`));
  assert.ok(d.q(`[data-line-row="${tid(3)}"] [data-line-up]`));
  assert.ok(d.q(`[data-line-row="${tid(3)}"] [data-line-back]`));
  assert.ok(d.q('[data-task-adds-line]'), 'adds-in-line hint shown while one works');

  // Without `line` from the server, waiting line UI disappears completely.
  hasLine = false;
  await d.act(async () => { await tab.tasks.load(); await tick(20); });
  assert.equal(d.q('[data-task-line-group]'), null);
  assert.equal(d.q('[data-task-adds-line]'), null);
}));

test('take_back restores words to the right box by row kind (add -> new, answer/reply -> task, retry -> none)', async () => {
  const Mod = await server.ssrLoadModule('/src/v2/data/novie-tasks.ts');
  let curLine = {
    max: 20,
    why: 'busy',
    rows: [
      { task: tid(10), title: 'Tomato beds', kind: 'answer', since: 1767120000000, fits: true },
      { task: tid(11), title: 'Shed latch', kind: 'retry', since: 1767120001000, fits: true },
    ],
  };
  const { store } = makeStore(Mod, async (m, p, body) => {
    if (m === 'GET' && p === '/tasks') return { tasks: [row(1, 'working')], needs_you: 0, number: 1, line: curLine };
    if (m === 'POST' && p === '/task' && body.act === 'take_back') {
      curLine = { ...curLine, rows: curLine.rows.filter((r) => r.task !== body.task) };
      return { text: body.task === tid(10) ? 'The blue one' : 'Retry words', line: curLine };
    }
    return {};
  });
  store.tell(1);
  await tick(15);
  // Answer taken back goes to that task's own box; new-task box stays empty.
  store.takeBack(tid(10));
  await tick(15);
  assert.equal(store.snapshot().drafts[tid(10)], 'The blue one');
  assert.equal(store.snapshot().drafts[''], undefined, 'new-task box stays empty for a taken-back answer');
  // Retry taken back restores to no box.
  store.takeBack(tid(11));
  await tick(15);
  assert.equal(store.snapshot().drafts[tid(11)], undefined);
  assert.equal(store.snapshot().drafts[''], undefined);
});

test('task whose answer waits in line hides question buttons and says it waits, and LeftOpen names line buttons', () => withDom(server, {}, async (d) => {
  d.w.document.head.append(Object.assign(d.w.document.createElement('meta'), { name: 'noevia-front', content: 'next' }));
  const { NovieTab } = await d.ssr('/src/v2/data/novie-tab.ts');
  const { NextTasks } = await d.ssr('/src/v2/next/tasks/NextTasks.tsx');
  const { Way } = await d.ssr('/src/v2/surfaces/NovieTasks.tsx');
  const ago = (m) => new Date(Date.now() - m * 60000).toISOString().replace(/\.\d+/, '');
  const asked = row(20, 'needs_you', { question: 'Which colour?', choices: ['Red', 'Blue'], can: { reply: false, stop: false, retry: false, done: false } });
  const line = { max: 20, why: 'busy', rows: [{ task: tid(20), title: asked.title, kind: 'answer', since: 1767120000000, fits: true }] };
  const tab = new NovieTab('u1', {
    fetch: async (url) => {
      const p = url.replace('/api/novie-tab', '');
      if (p === '/status') return new Response(JSON.stringify({ unlocked: true, until: ago(-300), novie: 'awake', wakes: null, runs: [], waiting: [], approval: null, tasks: 1 }), { status: 200 });
      if (p.startsWith('/history')) return new Response(JSON.stringify({ messages: [], older: null }), { status: 200 });
      if (p === '/tasks') return new Response(JSON.stringify({ tasks: [asked], needs_you: 1, number: 2, line }), { status: 200 });
      if (p.startsWith('/task?task=')) return new Response(JSON.stringify({ task: { ...asked, talk: [], older: null } }), { status: 200 });
      if (p.startsWith('/task-write')) return new Response(JSON.stringify({ arrived: true }), { status: 200 });
      return new Response('{}', { status: 404 });
    },
    touch: async () => ({}), make: async () => ({}), uuid: () => tid(889), tab: () => 't1', now: () => Date.now(), later: () => () => {}, visible: () => true, tries: () => true, opening: { take: () => false, still: () => false },
  });
  await d.act(async () => { await tab.open(); await tick(20); });
  await d.mount(d.React.createElement(NextTasks, { tab, id: tid(20) }));
  await d.settle(50);
  // List row shows Waiting in line instead of the question; task view hides question buttons and says Your answer waits in line.
  assert.match(d.q(`[data-task="${tid(20)}"]`).textContent, /Waiting in line/);
  assert.equal(d.q('[data-task-question]'), null, 'question buttons hidden while answer waits in line');
  assert.match(d.q('[data-task-in-line="answer"]').textContent, /Your answer waits in line/);
  // LeftOpen names the line buttons cleanly.
  const { NovieTasksStore } = await d.ssr('/src/v2/data/novie-tasks.ts');
  const leftStore = new NovieTasksStore('u1', {
    ask: async () => ({ arrived: true }), look: async () => {}, tab: () => 't1', tries: () => true, uuid: () => tid(890), now: () => Date.now(), clock: () => Date.now(), later: () => () => {}, visible: () => true, locked: () => {},
  }, {
    drafts: {},
    tries: [],
    left: [
      { write: 'l1', act: 'move', at: Date.now(), how: 'arrived' },
      { write: 'l2', act: 'take_back', at: Date.now(), how: 'arrived' },
      { write: 'l3', act: 'start', at: Date.now(), how: 'arrived' },
    ],
  });
  await d.mount(d.React.createElement(d.React.Fragment, null, d.React.createElement(NextTasks, { tab, id: tid(20) }), d.React.createElement(Way, { task: '', store: leftStore, why: undefined })));
  await d.settle(20);
  assert.ok(leftStore.snapshot().left.length === 3);
  const { TaskBox } = await d.ssr('/src/v2/surfaces/NovieTasks.tsx');
  await d.mount(d.React.createElement(TaskBox, { store: leftStore, state: leftStore.snapshot(), name: '', placeholder: 'Add', busy: false, send: () => {} }));
  await d.settle(20);
  const leftText = d.q('[data-task-box]').textContent;
  assert.match(leftText, /“Move up”/);
  assert.match(leftText, /“Take back”/);
  assert.match(leftText, /“Start now”/);
}));

test('task with a fits:false row hides question buttons and shows Take back right on the task page until removed', () => withDom(server, {}, async (d) => {
  d.w.document.head.append(Object.assign(d.w.document.createElement('meta'), { name: 'noevia-front', content: 'next' }));
  const { NovieTab } = await d.ssr('/src/v2/data/novie-tab.ts');
  const { NextTasks } = await d.ssr('/src/v2/next/tasks/NextTasks.tsx');
  const ago = (m) => new Date(Date.now() - m * 60000).toISOString().replace(/\.\d+/, '');
  const asked = row(21, 'needs_you', { question: 'Which pot?', choices: ['Clay', 'Wood'], can: { reply: false, stop: false, retry: false, done: false } });
  let line = { max: 20, why: 'later', rows: [{ task: tid(21), title: asked.title, kind: 'reply', since: 1767120000000, fits: false }] };
  const tab = new NovieTab('u1', {
    fetch: async (url, init) => {
      const p = url.replace('/api/novie-tab', '');
      if (p === '/status') return new Response(JSON.stringify({ unlocked: true, until: ago(-300), novie: 'awake', wakes: null, runs: [], waiting: [], approval: null, tasks: 1 }), { status: 200 });
      if (p.startsWith('/history')) return new Response(JSON.stringify({ messages: [], older: null }), { status: 200 });
      if (p === '/tasks') return new Response(JSON.stringify({ tasks: [asked], needs_you: 1, number: line.rows.length ? 2 : 3, line }), { status: 200 });
      if (p.startsWith('/task?task=')) return new Response(JSON.stringify({ task: { ...asked, talk: [], older: null } }), { status: 200 });
      if (p === '/task' && init?.method === 'POST') { line = { ...line, rows: [] }; return new Response(JSON.stringify({ text: 'Old reply', line }), { status: 200 }); }
      if (p.startsWith('/task-write')) return new Response(JSON.stringify({ arrived: true }), { status: 200 });
      return new Response('{}', { status: 404 });
    },
    touch: async () => ({}), make: async () => ({}), uuid: () => tid(891), tab: () => 't1', now: () => Date.now(), later: () => () => {}, visible: () => true, tries: () => true, opening: { take: () => false, still: () => false },
  });
  await d.act(async () => { await tab.open(); await tick(20); });
  await d.mount(d.React.createElement(NextTasks, { tab, id: tid(21) }));
  await d.settle(50);
  // Question buttons hidden while stale row sits in line; Take back stands right on the task page.
  assert.equal(d.q('[data-task-question]'), null);
  const stale = d.q('[data-task-in-line="stale"]');
  assert.ok(stale);
  assert.match(stale.textContent, /no longer fits/);
  await d.click(stale.querySelector('[data-line-back]'));
  await d.settle(50);
  // Once taken back, question buttons appear again.
  assert.equal(d.q('[data-task-in-line]'), null);
  assert.ok(d.q('[data-task-question]'));
}));
