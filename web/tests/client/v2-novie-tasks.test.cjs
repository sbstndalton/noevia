'use strict';
// Tasks on Novie's page (src/v2/data/novie-tasks.ts, surfaces/NovieTasks.tsx) against the made-up door of the server's own tests: what her door says is what stands there, each thing he
// does counts once, and nothing is said that nobody knows. The tests named C1 to C6 hold the page's side of Security's conditions for that section. No network, made-up words only.
const test = require('node:test');
const assert = require('node:assert/strict');
const crypto = require('node:crypto');
const path = require('node:path');
const { startServer, withDom } = require('./v2-dom-harness.cjs');
const { makeDoor, signed } = require(path.join(__dirname, '..', '..', '..', 'rs', 'contracts', 'novie-door', 'made-up-door.cjs'));

let server;
test.before(async () => { server = await startServer(); });
test.after(async () => { await server.close(); });
const tick = async (n = 10) => { for (let i = 0; i < n; i += 1) await new Promise((r) => { setImmediate(r); }); };
const STATUS = { bad_request: 400, locked: 423 };
const TITLE = 'Frost plan for the balcony';

/** Her door behind a server that only passes on. `line.cut` breaks the line: `before` nothing arrives, `after` her door has it and the answer is lost. */
function madeUp({ withTasks = true } = {}) {
  const door = makeDoor({ stepMs: 1 }), line = { cut: null, refuse: null, hangs: false, blind: false, tries: true }, posts = [], timers = [];
  door.set({ withTasks });
  const ask = (fields) => new Promise((done) => { const lines = []; door.handle(JSON.stringify({ v: 1, id: crypto.randomUUID(), ...fields }), (l) => lines.push(JSON.parse(l)), () => done(lines)); });
  let pass = null;
  const open = async () => {
    const [c] = await ask({ do: 'unlock', step: 'begin' }), challenge = signed('unlock', Buffer.from(c.options.challenge, 'base64url')).toString('base64url');
    const [u] = await ask({ do: 'unlock', step: 'answer', challenge_id: c.challenge_id, credential: door.key.touch({ ...c.options, challenge }, door.origins[0]) });
    pass = u.pass;
  };
  const visible = { now: true }, answerOf = ({ act, ...rest }, mine) => ask({ do: `task-${act}`, ...mine, ...rest });
  const deps = {
    fetch: async (url, init = {}) => {
      const [p, query = ''] = url.replace('/api/novie-tab', '').split('?'), q = Object.fromEntries(new URLSearchParams(query)), b = init.body ? JSON.parse(init.body) : {}, mine = pass ? { pass } : {};
      if (init.method === 'POST') posts.push({ p, b });
      const say = (v, status = 200) => new Response(JSON.stringify(v), { status, headers: { date: new Date().toUTCString() } });
      if (line.cut === 'before') throw new Error('offline');
      if (line.hangs && p === '/task' && init.method === 'POST') { line.hangs = false; await answerOf(b, mine); return new Promise(() => {}); }
      if (line.blind && p === '/task' && init.method !== 'POST') throw new Error('offline');
      if (line.refuse && p === '/task' && init.method === 'POST') { const no = line.refuse; line.refuse = null; return say({ event: 'error', retry_after: null, ...no }, STATUS[no.code] ?? 429); }
      const answer = async (fields, good) => { const lines = await ask(fields), last = lines.at(-1); if (line.cut === 'after') throw new Error('offline'); return last.event === 'error' ? say(last, STATUS[last.code] ?? 409) : good(lines.slice(0, -1)); };
      const bare = ({ v, id, n, event, ...x }) => x;
      if (p === '/status') return answer({ do: 'status', ...mine }, ([s]) => say(bare(s)));
      if (p === '/history') return answer({ do: 'history', ...mine, limit: 50, ...(q.before ? { before: q.before } : {}) }, (all) => say({ messages: all.filter((l) => l.event === 'message').map(bare), older: all.find((l) => l.event === 'page').older }));
      if (p === '/tasks') return answer({ do: 'tasks', ...mine, ...q }, (all) => say({ tasks: all.filter((l) => l.event === 'task').map(bare), ...bare(all.at(-1)) }));
      if (p === '/task-write' && line.stuck) return say({ event: 'error', code: 'door_failed' }, 503);
      if (p === '/task-write') { const last = (await ask({ do: 'task-done', ...mine, write: q.write, task: 'k_0000000000' })).at(-1); return ['other_text', 'not_found'].includes(last.code) ? say({ arrived: last.code === 'other_text' }) : say(last, STATUS[last.code] ?? 409); }
      if (p === '/task' && init.method !== 'POST') return answer({ do: 'task', ...mine, ...q }, ([t]) => say(bare(t)));
      if (p === '/task') { const { act, ...rest } = b; return answer({ do: `task-${act}`, ...mine, ...rest }, ([t]) => say(t.event === 'stopping' ? { stopping: true } : bare(t))); }
      if (p === '/seen') return answer({ do: 'seen', ...mine, ...b }, ([s]) => say(bare(s)));
      return say({ event: 'error', code: 'not_found' }, 409);
    },
    touch: async () => ({ id: 'k' }), uuid: () => crypto.randomUUID(), tab: () => 't1', now: () => Date.now(), visible: () => visible.now, opening: { take: () => false, still: () => false },
    later: (fn, ms) => { const it = { fn, ms }; timers.push(it); return () => { const i = timers.indexOf(it); if (i >= 0) timers.splice(i, 1); }; },
  };
  const told = []; deps.shell = (said) => told.push(said); deps.tries = () => line.tries;
  const hers = (...all) => door.set({ hers: all });
  /** Lets what waits for a while happen now. */
  const later = async () => { for (const it of timers.splice(0)) it.fn(); await tick(30); };
  return { told, door, line, posts, deps, open, hers, later, visible, tasks: () => door.tasks(), writes: (act) => posts.filter((x) => x.p === '/task' && x.b.act === act).map((x) => x.b), forget: () => { pass = null; } };
}
async function hersTab(d, m, user = 'u1') {
  const { NovieTab } = await d.ssr('/src/v2/data/novie-tab.ts'), tab = new NovieTab(user, m.deps);
  await tab.open(); await tick(20);
  return tab;
}
const settle = async (d, n = 40) => { await d.act(async () => { await tick(n); }); };
async function show(d, m, part, props = {}, tab = null) {
  const its = tab ?? await hersTab(d, m), all = await d.ssr('/src/v2/surfaces/NovieTasks.tsx');
  await d.mount(d.React.createElement(all[part], { tab: its, ...props })); await settle(d);
  return its;
}
/** The names of tasks in the talk are only for who tries them (data/try-new.ts). */
const TRIES = { handler: (p) => (p === '/api/features' ? { flags: { tryNew: true }, features: [] } : undefined) };
const tryThem = async (d) => { d.w.localStorage.setItem('noevia.v2.tryNew.tasks.u1', 'true'); (await d.ssr('/src/shared/request-cache.ts')).clearRequestCache(); };
const press = async (d, el) => { await d.click(el); await settle(d); };
/** One task of every kind. */
const every = (m) => {
  const start = (title, whose, more = {}) => ({ do: 'start', title, whose, ...more });
  m.hers(start('Name the folders', 'her', { line: 'Twelve folders so far' }), start('Water plan', 'him'), start('Old photos', 'both'), start('Book list', 'him'), start('Paper boats', 'her'), start('Shelf', 'him'), start('Radio', 'him'), start(TITLE, 'both'),
    { do: 'runs', task: 'Name the folders' }, { do: 'asks', task: TITLE, question: `Which one first?\n${'It is a long question. '.repeat(12)}Really?` }, { do: 'result', task: 'Old photos', text: 'Forty of them are sorted.' }, { do: 'fails', task: 'Book list', reason: 'The list didn’t open.' },
    { do: 'declines', task: 'Paper boats', reason: 'Not this week.' }, { do: 'done', task: 'Shelf', closing: 'The shelf stands.' }, { do: 'rests', task: 'Radio' });
};

test('the list: her door\'s states in their groups, whose each is, the whole of a question, and one count that is nobody\'s but the door\'s', async () => {
  await withDom(server, {}, async (d) => {
    const m = madeUp(); await m.open(); every(m); m.door.set({ outside: 2 });
    const tab = await show(d, m, 'NovieTasks'), { countOf } = await d.ssr('/src/v2/data/novie-tasks.ts');
    const names = () => d.qa('[data-task-group]').map((g) => [g.dataset.taskGroup, g.querySelectorAll('[data-task]').length]);
    assert.deepEqual(names(), [['needs_you', 1], ['ready', 1], ['failed', 1], ['working', 1], ['waiting', 1], ['resting', 0], ['done', 0]], 'the last two are folded, and a group with nothing in it is not there');
    const row = (title) => d.qa('[data-task]').find((r) => r.textContent.includes(title));
    assert.match(row(TITLE).querySelector('.nk-next').textContent, /Really\?$/); assert.ok(row(TITLE).querySelector('.nk-next').hasAttribute('data-whole'), 'a question is never cut');
    assert.match(row(TITLE).textContent, /Together/); assert.match(row('Name the folders').textContent, /Novie’s · Working$/); assert.match(row('Water plan').textContent, /Yours/);
    assert.match(row('Book list').textContent, /The list didn’t open\./);
    assert.equal(row('Water plan').querySelector('.nk-next'), null, 'she hasn\'t said where she is, so nothing is made up');
    // Two questions elsewhere, one here, a result and a failure he hasn't opened.
    assert.equal(countOf(tab.tasks.snapshot().list.attention), 5);
    await press(d, d.q('[data-task-group=resting] button[aria-expanded=false]')); assert.deepEqual(d.qa('[data-task-group=resting] [data-task]').map((r) => r.dataset.state).sort(), ['declined', 'resting']);
    assert.match(row('Paper boats').textContent, /Not this week\..*Novie said no/s);
    await press(d, d.q('[data-task-group=done] button')); assert.match(row('Shelf').textContent, /The shelf stands\./);
    await d.setValue(d.q('[data-task-search]'), 'photos sorted'); await settle(d); assert.deepEqual(d.qa('[data-task]').length, 0); await d.setValue(d.q('[data-task-search]'), 'shelf stands'); await settle(d);
    assert.deepEqual(d.qa('[data-task] .nk-title').map((x) => x.textContent), ['Shelf'], 'it looks through all a row says');
  });
});

test('lies: nothing "works" that doesn\'t run, out of reach there is no clock and no number, and an older door has no tasks anywhere', async () => {
  await withDom(server, {}, async (d) => {
    const m = madeUp(); await m.open(); m.hers({ do: 'start', title: 'Water plan', whose: 'him' }, { do: 'runs', task: 'Water plan' });
    const tab = await show(d, m, 'NovieTasks'), row = () => d.q('[data-task]');
    assert.ok(row().querySelector('[data-turns]'));
    // He writes in the talk: her round stops, and its step begins again later. The place is taken, and nobody says by what.
    m.door.tasks(); m.door.set({ restart: true }); await d.act(async () => { await m.later(); }); await settle(d);
    assert.equal(row().dataset.state, 'waiting'); assert.ok(!row().querySelector('[data-turns]')); assert.match(row().textContent, /This step starts again/); assert.doesNotMatch(row().textContent, /Working/);
    m.hers({ do: 'runs', task: 'Water plan' }); await d.act(async () => { await m.later(); }); await settle(d); assert.ok(row().querySelector('[data-turns]'));
    m.line.cut = 'before'; await d.act(async () => { await m.later(); }); await settle(d);
    assert.match(d.q('[data-task-lost]').textContent, /Can’t reach Novie right now\. This is from/); assert.ok(!row().querySelector('[data-turns]'), 'nothing turns'); assert.doesNotMatch(row().textContent, /\d\smin|just now/, 'no clock');
    assert.deepEqual(m.told.at(-1), { on: true, count: null }, 'no number, and never a 0');
    m.line.cut = null; await d.act(async () => { await tab.open(); await tick(30); }); assert.deepEqual(m.told.at(-1), { on: true, count: 0 });
    m.forget(); await d.act(async () => { await tab.open(); await tick(30); }); assert.deepEqual(m.told.at(-1), { on: true, count: null }, 'locked: their place stays, the number goes'); await m.open(); await d.act(async () => { await tab.open(); await tick(30); });
    m.door.set({ withTasks: false }); await d.act(async () => { await tab.open(); await tick(30); }); assert.deepEqual(m.told.at(-1), { on: false, count: null }); assert.equal(tab.tasks.snapshot().list, null);
    tab.close(); assert.equal(m.told.at(-1), null, 'a sign-out leaves nothing');
  });
  await withDom(server, {}, async (d) => { const m = madeUp(), tab = await hersTab(d, m); assert.equal(tab.snapshot().at, 'locked'); assert.deepEqual(m.told, [], 'locked from the start, nobody knows, and nothing is told'); tab.close(); });
  await withDom(server, {}, async (d) => { const m = madeUp({ withTasks: false }); await m.open(); await show(d, m, 'NovieTasks'); assert.ok(!d.q('.nk')); assert.equal(m.door.heard.some((h) => h.do.startsWith('task')), false, 'the talk alone doesn\'t ask for them'); });
});

test('each thing he does counts once: over a broken line, and over a reload, after which it is only asked about', async () => {
  await withDom(server, {}, async (d) => {
    const m = madeUp(); await m.open(); let tab = await show(d, m, 'NovieTasks');
    const box = () => d.q('[data-task-box=new] textarea'), say = async (words) => { await d.setValue(box(), words); await press(d, d.q('[data-task-send]')); };
    m.line.cut = 'after'; await say('Will it freeze?');
    assert.match(d.q('[data-task-going]').textContent, /Sending/); assert.equal(box().value, ''); assert.equal(m.tasks().length, 1, 'her door has it, and the page doesn\'t know');
    await press(d, d.q('[data-task-send]')); assert.equal(m.writes('add').length, 1, 'a second press is the same press');
    const kept = JSON.parse(d.w.localStorage.getItem('noevia.v2.novieTasks.u1:t1')); assert.deepEqual(kept.map(({ at, ...x }) => (Math.abs(Date.now() - at) < 60_000 ? x : at)), [{ write: m.writes('add')[0].write, act: 'add' }], 'the id is there before anything came back, and nothing else');
    // A reload: a new page, with what the browser has. It asks, and sends nothing.
    m.line.cut = null; tab = await show(d, m, 'NovieTasks', {}, await hersTab(d, m)); await d.act(async () => { await tab.open(); await tick(40); });
    assert.match(d.q('[data-task-left=arrived]').textContent, /has arrived/); assert.equal(m.writes('add').length, 1, 'never sent again by itself'); assert.equal(m.tasks().length, 1); assert.equal(d.w.localStorage.getItem('noevia.v2.novieTasks.u1:t1'), null);
    await press(d, d.q('[data-task-left-read]')); assert.ok(!d.q('[data-task-left]'));
    assert.equal(tab.tasks.snapshot().list.rows.length, 1);
  });
});

test('a write nobody can answer for is said, tried again with the same id, or left; one that is refused gives him his words back', async () => {
  await withDom(server, {}, async (d) => {
    const m = madeUp(); await m.open(); let now = Date.now(); m.deps.now = () => now;
    const tab = await show(d, m, 'NovieTasks');
    m.line.cut = 'before'; await d.setValue(d.q('[data-task-box] textarea'), 'Buy soil'); await press(d, d.q('[data-task-send]'));
    now += 700_000; await d.act(async () => { await m.later(); });
    assert.match(d.q('[data-task-box]').textContent, /isn’t clear whether that arrived/); assert.equal(m.writes('add').length, 1, 'not for ever');
    assert.equal(d.q('[data-task-again]').disabled, tab.tasks.snapshot().lost); m.line.cut = null; await d.act(async () => { await tab.open(); await tick(30); }); await press(d, d.q('[data-task-again]')); assert.equal(new Set(m.writes('add').map((b) => b.write)).size, 1); assert.equal(m.tasks().length, 1); assert.ok(!d.q('[data-task-again]'));
    m.door.set({ fail: 'too_many' }); await d.act(async () => { tab.tasks.add('One more', null); await tick(30); });
    assert.equal(d.q('[data-task-box] textarea').value, 'One more'); assert.match(d.q('[data-task-why]').textContent, /50 tasks are open/);
  });
});

test('words from a document lose what can\'t be seen before they go out, and an answer nobody can read is asked about before anything is said', async () => {
  await withDom(server, {}, async (d) => {
    const { sendable } = await d.ssr('/src/v2/data/novie-tasks.ts');
    assert.equal(sendable('One\fTwo\r\nThree\u0000\u001b\tfour \ud83c\udf4b\ud83c'), 'One\nTwo\nThree\tfour \u{1f34b}');
    const m = madeUp(); await m.open(); const tab = await show(d, m, 'NovieTasks');
    tab.tasks.add('\u0000\u0001', null); await settle(d); assert.equal(m.writes('add').length, 0, 'nothing is left of it');
    await d.setValue(d.q('[data-task-box] textarea'), 'Plant\u000c basil'); await press(d, d.q('[data-task-send]')); assert.equal(m.writes('add')[0].text, 'Plant\n basil'); assert.ok(!d.q('[data-task-why]:not(:empty)'));
    const id = m.tasks()[0].task, { fetch } = m.deps, asked = []; let odd = true;
    m.deps.fetch = async (url, init = {}) => { const res = await fetch(url, init); if (init.method === 'POST' && url.endsWith('/task') && odd) return new Response(JSON.stringify({ event: 'error', code: 'door_failed' }), { status: 503, headers: { date: new Date().toUTCString() } }); if (init.method !== 'POST') asked.push(url); return res; };
    asked.length = 0; await d.act(async () => { tab.tasks.done(id); await tick(40); });
    assert.ok(asked.some((u) => u.includes(`/task?task=${id}`)) && asked.some((u) => u.endsWith('/tasks')), 'it is asked how it stands'); assert.equal(tab.tasks.snapshot().tasks[id].it.state, 'done'); assert.ok(!d.q('[data-task-why]:not(:empty)'), 'and nothing is called failed');
    odd = false; await d.act(async () => { await m.later(); await m.later(); }); assert.equal(tab.tasks.snapshot().tries.length, 0); assert.equal(new Set(m.writes('done').map((b) => b.write)).size, 1);
    tab.close();
  });
});

test('one task: what he gets, the step she is at, the others folded, and only the buttons her door gives', async () => {
  await withDom(server, {}, async (d) => {
    const m = madeUp(); await m.open(); m.hers({ do: 'start', title: TITLE, whose: 'both', promise: 'A plan for the cold nights.', steps: ['Look up the nights', 'Ask', 'Write the plan'], line: 'Looking up' }, { do: 'runs', task: TITLE }, { do: 'step', task: TITLE, detail: 'Two nights' }, { do: 'runs', task: TITLE });
    const id = m.tasks()[0].task, tab = await show(d, m, 'NovieTask', { id }), has = (n) => !!d.q(`[data-task-${n}]`);
    assert.equal(d.q('h1').textContent, TITLE); assert.notEqual(d.w.document.activeElement, d.q('h1'), 'a page that opens by itself takes no focus'); assert.match(d.q('[data-task-stands]').textContent, /Working · Together/); assert.match(d.q('.nk-promise').textContent, /cold nights/);
    assert.equal(d.q('[data-step=now]').textContent, 'Ask'); assert.deepEqual(d.qa('.nk-fold button').map((b) => b.textContent), ['1 step done', '1 more step']); assert.ok(d.q('.nk-steps ol[hidden]'));
    assert.deepEqual([has('stop'), has('done'), has('retry')], [true, true, false]);
    m.door.set({ slowStop: true }); await press(d, d.q('[data-task-stop]'));
    assert.match(d.q('[data-task-stands]').textContent, /Stopping…/); assert.equal(has('stop'), false); assert.equal(d.q('[data-novie-task]').dataset.state, 'working', 'it is not stopped before her round has ended');
    m.hers({ do: 'stopped', task: id }); await d.act(async () => { await m.later(); }); await settle(d); assert.equal(d.q('[data-novie-task]').dataset.state, 'stopped'); assert.match(d.q('[data-task-stands]').textContent, /Stopped/);
    m.hers({ do: 'fails', task: id }); await d.act(async () => { await tab.tasks.load(); await tick(30); }); assert.equal(has('retry'), true); await press(d, d.q('[data-task-retry]')); assert.equal(d.q('[data-novie-task]').dataset.state, 'waiting'); assert.equal(has('retry'), false);
    m.door.set({ falsely: { task: { state: 'dreaming' } } }); // the server says `unknown` to such a word, and gives no buttons
    m.door.set({ falsely: { task: { state: 'unknown', can: { reply: false, stop: false, retry: false, done: false } } } }); await d.act(async () => { await tab.tasks.read(id); await tick(20); });
    assert.deepEqual([has('stop'), has('done'), has('retry'), has('box')], [false, false, false, false]); assert.match(d.q('[data-task-stands]').textContent, /doesn’t know how it stands/);
  });
  await withDom(server, {}, async (d) => { const m = madeUp(); await m.open(); await show(d, m, 'NovieTask', { id: 'k_0000000000' }); assert.match(d.q('[role=alert]').textContent, /isn’t there any more/); });
});

test('C2: an answer to a task is an answer: never the way of an "Allow", with nothing of it, and on two devices the first one counts', async () => {
  await withDom(server, {}, async (d) => {
    const m = madeUp(); await m.open(); m.hers({ do: 'start', title: TITLE, whose: 'both' }, { do: 'asks', task: TITLE, question: 'May I clear the folder?', choices: ['Allow once', 'No'] });
    const id = m.tasks()[0].task, tab = await show(d, m, 'NovieTask', { id }), other = await hersTab(d, m, 'u2');
    assert.equal(d.qa('[data-novie-ask], [data-approve]').length, 0, 'not the card of an "Allow"');
    await other.tasks.read(id); const question = d.q('[data-task-question]').dataset.taskQuestion;
    await press(d, d.q('[data-task-choice="1"]'));
    assert.deepEqual(Object.keys(m.writes('answer')[0]).sort(), ['act', 'choice', 'question', 'task', 'write']); assert.equal(m.posts.some((x) => x.p === '/approval'), false); assert.equal(m.door.touches, 1, 'only the one that opened her');
    assert.ok(!d.q('[data-task-question]')); assert.match(d.q('[data-entry=question]').textContent, /Answer: No/);
    other.tasks.answer(id, question, { choice: 0 }); await tick(40);
    const there = other.tasks.snapshot().tasks[id].it; assert.equal(there.record.find((e) => e.kind === 'question').answer, 'No'); assert.equal(there.settled.question, question);
    tab.close(); other.close();
  });
});

test('C3: a task comes back into the talk once for each question and result, only by the door\'s own field, and what lies in the talk or the list is not opened', async () => {
  await withDom(server, TRIES, async (d) => {
    await tryThem(d); const { onceEach, backOf } = await d.ssr('/src/v2/data/novie-tasks.ts');
    const m = madeUp(); await m.open(); const { chat } = m.door;
    m.door.set({ begins: JSON.stringify({ back: { task: 'k_q7m2x9k4ta', turn: 1, kind: 'result', outcome: 1 } }) });
    m.hers({ do: 'start', title: TITLE, whose: 'both', chat }, { do: 'asks', task: TITLE, question: 'Which one first?', choices: ['Lemon', 'Basil'] });
    m.door.history.push(JSON.parse(JSON.stringify({ ...m.door.history.at(-1), message: 'm_twice' }))); // the same one again
    const tab = await hersTab(d, m), { NovieChat } = await d.ssr('/src/v2/surfaces/NovieChat.tsx');
    await d.mount(d.React.createElement(NovieChat, { tab })); await settle(d);
    assert.equal(d.qa('[data-task-back]').length, 1, 'one card, and none made of words'); assert.match(d.q('[data-task-back]').textContent, new RegExp(TITLE)); assert.equal(d.qa('[data-task-choice]').length, 2);
    await press(d, d.q('[data-task-choice="0"]')); assert.ok(!d.q('[data-task-choice]')); assert.match(d.q('[data-task-over]').textContent, /Answer: Lemon/);
    m.hers({ do: 'runs', task: TITLE }, { do: 'result', task: TITLE }); await d.act(async () => { await tab.open(); await tick(40); }); await settle(d);
    assert.deepEqual(d.qa('[data-task-back]').map((x) => x.dataset.taskBack), ['question', 'result']); assert.ok(d.q('[data-task-look]'));
    await show(d, m, 'NovieTasks', {}, tab); await settle(d);
    assert.equal(m.writes('opened').length, 0, 'neither the talk nor the list opens a result'); assert.equal(tab.tasks.snapshot().list.attention.ready_unopened, 1);
    const id = m.tasks()[0].task; await tab.tasks.read(id);
    m.visible.now = false; tab.tasks.opened(id, 1); assert.equal(m.writes('opened').length, 0, 'nor does a page nobody looks at');
    m.visible.now = true; tab.tasks.opened(id, 2); assert.equal(m.writes('opened').length, 0, 'nor one there isn\'t'); tab.tasks.opened(id, 1); tab.tasks.opened(id, 1); await tick(40);
    assert.deepEqual(m.writes('opened').map((b) => b.outcome), [1]); assert.equal(tab.tasks.snapshot().list.attention.ready_unopened, 0);
    const q = { task: 'k_q7m2x9k4ta', turn: 1, kind: 'question', question: 'n_1', choices: [], answer: null };
    for (const bad of [null, 'x', { ...q, task: 'elsewhere' }, { ...q, kind: 'allow' }, { ...q, choices: ['a', 'b', 'c', 'd', 'e'] }, { ...q, kind: 'result' }]) assert.deepEqual(backOf(bad), {});
    assert.equal(onceEach([q, { ...q, turn: 2 }, { ...q, question: 'n_2' }], (x) => backOf(x).back).length, 2, 'two questions of one turn are two cards');
    tab.close();
  });
});

test('for who doesn\'t try them nothing in the talk speaks of tasks: her question is a message of hers', async () => {
  for (const [on, handler, tries] of [[true, TRIES.handler, true], [false, TRIES.handler, false], [false, undefined, true]]) await withDom(server, { handler }, async (d) => {
    if (tries) await tryThem(d); else (await d.ssr('/src/shared/request-cache.ts')).clearRequestCache();
    const m = madeUp(); await m.open(); m.hers({ do: 'start', title: TITLE, whose: 'both', chat: m.door.chat }, { do: 'asks', task: TITLE, question: 'Which one first?', choices: ['Lemon', 'Basil'] });
    const tab = await hersTab(d, m), { NovieChat } = await d.ssr('/src/v2/surfaces/NovieChat.tsx');
    await d.mount(d.React.createElement(NovieChat, { tab })); await settle(d, 80);
    assert.equal(d.qa('[data-task-back], [data-task-link], [data-task-question]').length > 0, on); assert.match(d.q('[data-novie-tab]').textContent, /Which one first\?/); tab.close();
  });
});

test('C2 S4: no "Allow" on his tasks: a new device is said here and leads to the talk, and her own question is left to the line above every page', async () => {
  await withDom(server, { hash: '#/agents/our-tasks' }, async (d) => {
    const m = madeUp(); await m.open(); m.hers({ do: 'start', title: TITLE, whose: 'both' }); const tab = await hersTab(d, m), { OurTasks } = await d.ssr('/src/v2/surfaces/OurTasks.tsx'), id = m.tasks()[0].task, look = async () => { await d.act(async () => { await tab.open(); await tick(40); }); };
    const soon = new Date(Date.now() + 200_000).toISOString().replace(/\.\d+/, ''), asking = { keys: { most: 8, asking: { ask: 'k_3Fq9sT2vXa7LmC4pRw8JdN', name: 'Windows', since: new Date().toISOString(), until: soon }, list: [{ ask: null, name: null, at: null, noted: true }] } };
    for (const which of [undefined, id]) {
      await d.mount(d.React.createElement(OurTasks, { key: which ?? 'all', tab, id: which })); await settle(d); assert.ok(!d.q('[data-novie-behind]'), 'nobody asks');
      const card = { run: 'r_1', request: 'a_1', generation: 1, command: 'rm -r made-up', reason: null, choices: ['once', 'deny'], expires: new Date(Date.now() + 60_000).toISOString() };
      await d.act(async () => { tab.set({ card, cardEnds: Date.now() + 60_000 }); }); assert.ok(!d.q('[data-novie-behind]'), 'not said twice'); assert.equal(d.qa('[data-novie-allow], [data-novie-ask]').length, 0);
      await d.act(async () => { tab.set({ card: null, cardEnds: 0 }); }); m.door.set({ falsely: { state: asking } }); await look(); assert.equal(d.q('[data-novie-behind]').dataset.novieBehind, 'device'); assert.equal(d.qa('[data-novie-allow], [data-novie-ask]').length, 0);
      await press(d, d.q('[data-novie-behind]')); assert.equal(d.w.location.hash, '#/agents'); m.door.set({ falsely: null }); await look(); d.w.location.hash = '#/agents/our-tasks';
    }
    assert.equal(m.posts.some((x) => x.p === '/approval'), false); tab.close();
  });
});

/** The browser's locks: which tabs are open, and one page after the other. `null`: a browser without them. */
async function withLocks(d, open, fn) {
  const was = Object.getOwnPropertyDescriptor(d.w.navigator, 'locks'); let last = Promise.resolve();
  Object.defineProperty(d.w.navigator, 'locks', { configurable: true, value: open && { request: (name, cb) => { if (!name.endsWith('take')) return Promise.resolve(); const next = last.then(cb); last = next.catch(() => {}); return next; }, query: async () => ({ held: open.map((x) => ({ name: `noevia.v2.novieTab.draft:${x}` })) }) } });
  try { return await fn(); } finally { if (was) Object.defineProperty(d.w.navigator, 'locks', was); else delete d.w.navigator.locks; }
}
/** One write that has arrived, and nobody here heard it. */
async function halfSent(d, m, tab, words) { m.line.cut = 'after'; await d.act(async () => { tab.tasks.add(words, null); await tick(30); }); m.line.cut = null; assert.equal(m.tasks().length, 1); }
const ids = (m, act) => new Set(m.writes(act).map((b) => b.write));

test('A1: it arrived, its answer was lost, and the next try is refused as busy or locked before her door looks: the words don\'t come back under a new id, and it counts once', async () => {
  for (const no of [{ code: 'too_many', retry_after: 5 }, { code: 'busy', retry_after: 2 }, 'locked']) await withDom(server, {}, async (d) => {
    const m = madeUp(); await m.open(); let tab = await show(d, m, 'NovieTasks'); await halfSent(d, m, tab, 'Will it freeze?');
    if (typeof no === 'string') m.forget(); else m.line.refuse = no;
    await d.act(async () => { await m.later(); });
    const s = tab.tasks.snapshot(); assert.deepEqual([s.drafts, s.tries.length, s.why], [{}, 1, {}], `${JSON.stringify(no)}: nothing in the box, nothing called refused`);
    await m.open(); await d.act(async () => { await tab.open(); await tick(40); await m.later(); await m.later(); });
    assert.equal(tab.tasks.snapshot().tries.length, 0); assert.equal(ids(m, 'add').size, 1); assert.equal(m.tasks().length, 1, JSON.stringify(no)); tab.close();
  });
  // Refused at its very first try nothing has counted: then the words are his again.
  await withDom(server, {}, async (d) => { const m = madeUp(); await m.open(); const tab = await show(d, m, 'NovieTasks'); m.line.refuse = { code: 'locked' }; await d.act(async () => { tab.tasks.add('x', null); await tick(30); }); assert.deepEqual(tab.tasks.snapshot().drafts, { '': 'x' }); assert.equal(tab.tasks.snapshot().tries.length, 0); tab.close(); });
});

test('A2: his words are never gone without a word: a second task beside an unclear one, "Leave it", an answer somebody was faster with, a session that runs out', async () => {
  await withDom(server, {}, async (d) => {
    const m = madeUp(); await m.open(); let now = Date.now(); m.deps.now = () => now; const tab = await show(d, m, 'NovieTasks');
    m.line.cut = 'before'; await d.act(async () => { tab.tasks.add('First words', null); await tick(20); }); now += 700_000; await d.act(async () => { await m.later(); }); m.line.cut = null; await d.act(async () => { await tab.open(); await tick(30); });
    assert.equal(d.q('[data-task-unclear]').textContent, 'First words', 'which words it is about');
    await d.act(async () => { tab.tasks.add('Second words', null); await tick(40); }); assert.deepEqual(tab.tasks.snapshot().tries.map((x) => x.body.text), ['First words'], 'the first is still there'); assert.equal(m.tasks().length, 1);
    await press(d, d.q('[data-task-drop]')); assert.equal(d.q('[data-task-box] textarea').value, 'First words'); assert.ok(!d.q('[data-task-unclear]')); tab.close();
  });
  await withDom(server, {}, async (d) => {
    const m = madeUp(); await m.open(); m.hers({ do: 'start', title: TITLE, whose: 'both' }, { do: 'asks', task: TITLE, question: 'Which one first?', choices: ['Lemon', 'Basil'] }); const id = m.tasks()[0].task, tab = await show(d, m, 'NovieTask', { id });
    m.hers({ do: 'heard', task: TITLE, answer: 'Lemon' }); await d.setValue(d.q('[data-task-box] textarea'), 'The basil, please'); await press(d, d.q('[data-task-send]'));
    assert.match(d.q('[data-task-why]').textContent, /answered already/); assert.equal(d.q('[data-task-box] textarea').value, 'The basil, please'); tab.close();
  });
  await withDom(server, {}, async (d) => {
    const m = madeUp(); await m.open(); const { NovieTab } = await d.ssr('/src/v2/data/novie-tab.ts'), tab = await hersTab(d, m); m.line.cut = 'before'; tab.tasks.add('on its way', null); await tick(20); tab.tasks.type('', 'half a thought');
    const kept = tab.unsent(); tab.close(); assert.equal(d.w.localStorage.getItem('noevia.v2.novieTasks.u1:t1'), null); m.line.cut = null; m.deps.shell = undefined;
    const again = new NovieTab('u1', m.deps, kept); await again.open(); await tick(40); await m.later(); assert.equal(again.tasks.snapshot().drafts[''], 'half a thought'); assert.equal(m.tasks().length, 1); assert.equal(ids(m, 'add').size, 1); again.close();
  });
});

test('A3: "50 tasks are open" only when her door says so of a new one, never when somebody is only busy', async () => {
  await withDom(server, {}, async (d) => {
    const m = madeUp(); await m.open(); const tab = await show(d, m, 'NovieTasks');
    m.line.refuse = { code: 'too_many', retry_after: 5 }; await d.act(async () => { tab.tasks.add('One more', null); await tick(30); }); assert.ok(!d.q('[data-task-why]:not(:empty)')); await d.act(async () => { await m.later(); }); assert.equal(m.tasks().length, 1); assert.equal(ids(m, 'add').size, 1);
    m.line.refuse = { code: 'too_many' }; await d.act(async () => { tab.tasks.done(m.tasks()[0].task); await tick(30); }); assert.equal(tab.tasks.snapshot().why[m.tasks()[0].task], 'wrong');
    m.line.refuse = { code: 'too_many' }; await d.act(async () => { tab.tasks.add('And another', null); await tick(30); }); assert.match(d.q('[data-task-why]').textContent, /50 tasks are open/); tab.close();
  });
});

test('A4: a question is over only when something newer than it says so; one nobody knows of yet has no buttons, and one that was stopped is over', async () => {
  await withDom(server, {}, async (d) => {
    const m = madeUp(); await m.open(); m.hers({ do: 'start', title: TITLE, whose: 'both' }, { do: 'runs', task: TITLE }); const tab = await hersTab(d, m), id = m.tasks()[0].task, { TaskCameBack } = await d.ssr('/src/v2/surfaces/NovieTasks.tsx'), E = d.React.createElement;
    const card = async (at, question = 'n_1') => { await d.mount(E(TaskCameBack, { key: question, back: { task: id, turn: 1, kind: 'question', question, choices: ['Lemon', 'Basil'], answer: null }, at, words: 'Which one first?', store: tab.tasks }, 'Which one first?')); };
    m.line.cut = 'before'; await card(new Date(Date.now() + 60_000).toISOString()); await settle(d);
    assert.ok(!d.q('[data-task-over]'), 'the list is older than the question'); assert.ok(!d.q('[data-task-choice]')); assert.match(d.q('[data-task-back]').textContent, /Which one first\?/);
    m.line.cut = null; m.hers({ do: 'asks', task: TITLE, question: 'Which one first?', choices: ['Lemon', 'Basil'] }); await d.act(async () => { await tab.open(); await tick(40); }); const { record } = tab.tasks.snapshot().tasks[id]?.it ?? await (async () => { await tab.tasks.read(id); return tab.tasks.snapshot().tasks[id].it; })();
    const entry = record.find((e) => e.kind === 'question').entry; await card(new Date().toISOString(), entry); await settle(d); assert.equal(d.qa('[data-task-choice]').length, 2);
    await d.act(async () => { tab.tasks.stop(id); await tick(40); }); await settle(d); assert.ok(d.q('[data-task-over]')); assert.ok(!d.q('[data-task-choice]'));
    // Its task isn't in the list that was loaded: it is asked about, and closed.
    tab.tasks.set({ list: { ...tab.tasks.snapshot().list, rows: [] }, tasks: {} }); await card(new Date().toISOString(), entry); await settle(d); await settle(d); assert.ok(d.q('[data-task-over]'), 'stopped long ago'); tab.close();
  });
});

test('A5 B2: a result he has seen is told as opened, also after a try that got lost and beside an older one; a failure is opened by its reason', async () => {
  await withDom(server, {}, async (d) => {
    const m = madeUp(); await m.open(); let now = Date.now(); m.deps.now = () => now; m.hers({ do: 'start', title: TITLE, whose: 'both' }, { do: 'result', task: TITLE }); const tab = await hersTab(d, m), id = m.tasks()[0].task; await tab.tasks.read(id);
    m.line.cut = 'before'; tab.tasks.opened(id, 1); await tick(20); now += 70_000; await m.later(); m.line.cut = null; assert.equal(tab.tasks.snapshot().tries.length, 0, 'it doesn\'t lie there for ever');
    await tab.open(); await tick(30); m.hers({ do: 'result', task: TITLE, text: 'Better.' }); await tab.tasks.read(id); tab.tasks.opened(id, 1); tab.tasks.opened(id, 2); await tick(60); assert.deepEqual(m.writes('opened').map((b) => b.outcome), [1, 1, 2], 'the newer one doesn\'t wait for the older'); assert.equal(m.writes('opened').at(-1).outcome, 2);
    await tab.open(); await tick(40); assert.equal(tab.tasks.snapshot().list.attention.ready_unopened, 0, 'the number goes down'); tab.close();
  });
  await withDom(server, {}, async (d) => {
    const m = madeUp(); await m.open(); m.hers({ do: 'start', title: TITLE, whose: 'both' }, { do: 'fails', task: TITLE, reason: 'The page didn’t open.' }); await show(d, m, 'NovieTask', { id: m.tasks()[0].task });
    assert.equal(d.qa('[data-task-unopened]').length <= 1, true); const marks = d.q('[data-task-unopened]'); if (marks) assert.match(marks.textContent, /The page didn’t open/); else assert.equal(m.writes('opened').length, 1);
  });
});

test('A6 A7: "keeps no tasks" only when her door has said it, and "can\'t be found" only when the beginning has been looked at', async () => {
  await withDom(server, { hash: '#/agents/our-tasks' }, async (d) => {
    const m = madeUp(); await m.open(); const { NovieTab } = await d.ssr('/src/v2/data/novie-tab.ts'), { OurTasks } = await d.ssr('/src/v2/surfaces/OurTasks.tsx'), tab = await hersTab(d, m);
    // An answer is being written, and nobody has asked her door about tasks yet.
    await d.mount(d.React.createElement(OurTasks, { tab })); await d.act(async () => { tab.tasks.clear(); }); assert.ok(!d.q('[data-task-off]')); assert.ok(d.q('[data-task-soon]'), 'nothing is said of what nobody knows'); assert.ok(NovieTab);
    for (let i = 0; i < 130; i += 1) m.door.history.push({ message: `m_${i}`, at: new Date(Date.now() - (200 - i) * 60_000).toISOString(), who: i % 2 ? 'novie' : 'him', text: `line ${i}`, cut: false, pictures: 0 });
    await d.act(async () => { await tab.open(); await tick(40); }); assert.ok(tab.snapshot().older); m.line.cut = 'before'; await d.act(async () => { await tab.goTo('m_3'); }); assert.equal(tab.snapshot().notThere, 'far');
    m.line.cut = null; await d.act(async () => { await tab.goTo('m_3'); }); assert.equal(tab.snapshot().notThere, false); assert.equal(tab.has('m_3'), true); await d.act(async () => { await tab.goTo('m_nowhere'); }); assert.equal(tab.snapshot().notThere, 'gone'); tab.close();
  });
});

test('B1: a question that was laid into the talk twice is seen with the one that is drawn, and nothing after it stays new', async () => {
  await withDom(server, {}, async (d) => {
    const m = madeUp(); await m.open(); m.door.begin('Bertha has a bud.'); const tab = await hersTab(d, m), { onceEach } = await d.ssr('/src/v2/data/novie-tasks.ts'); tab.saw(tab.snapshot().lines.at(-1).id); await tick(40); assert.deepEqual(tab.snapshot().unread, [], 'how far he has seen is known');
    // Her door's times are whole seconds: what comes in the same one counts as one moment.
    const second = () => new Promise((r) => { setTimeout(r, 1100); }); await second();
    m.hers({ do: 'start', title: TITLE, whose: 'both', chat: m.door.chat }, { do: 'asks', task: TITLE, question: 'Which one?', choices: ['a', 'b'] }); const { back } = m.door.history.at(-1); await second(); m.door.begin('Which one?', { back }); await second(); m.door.begin('And the lime has two.'); await tab.open(); await tick(40); assert.equal(tab.snapshot().unread.length, 3);
    for (const l of onceEach(tab.snapshot().lines, (x) => x.back)) tab.saw(l.id); await tick(60); assert.deepEqual(tab.snapshot().unread, []); tab.close();
  });
});

test('C1 to C3: he hears when what he writes has become an answer, a try without a time is none, and nothing of his stays for somebody else', async () => {
  await withDom(server, {}, async (d) => {
    const m = madeUp(); await m.open(); m.hers({ do: 'start', title: TITLE, whose: 'both' }, { do: 'runs', task: TITLE }); const id = m.tasks()[0].task, tab = await show(d, m, 'NovieTask', { id });
    await d.setValue(d.q('[data-task-box] textarea'), 'By the way'); await settle(d); assert.ok(!d.q('[data-task-meant]'));
    m.hers({ do: 'asks', task: TITLE, question: 'Cold or warm?', choices: ['Cold', 'Warm'] }); await d.act(async () => { await tab.open(); await tick(40); }); assert.match(d.q('[data-task-meant]').textContent, /What you send now is your answer/);
    m.hers({ do: 'heard', task: TITLE, answer: 'Cold' }); await d.act(async () => { await tab.open(); await tick(40); }); assert.ok(!d.q('[data-task-meant]'), 'as when he began'); tab.close();
    const at = Date.now(); d.w.localStorage.setItem('noevia.v2.novieTasks.u1:t1', JSON.stringify([{ act: 'add', at }, { write: 'w', act: 'odd', at }, { write: 'w2', act: 'done' }, { write: 'w3', act: 'done', at }]));
    const { NovieTasksStore } = await d.ssr('/src/v2/data/novie-tasks.ts'), s = new NovieTasksStore('u1', { ...m.deps, clock: Date.now }).snapshot(); assert.deepEqual([s.drafts, s.tries, s.left], [{}, [], [{ write: 'w3', act: 'done', at, how: 'asking' }]]);
    const { claimNovieHints, clearNovieHints } = await d.ssr('/src/shared/novie-hints.ts'), there = () => d.w.localStorage.getItem('noevia.v2.novieTasks.u1:t1');
    claimNovieHints('u1'); assert.ok(there()); const one = JSON.stringify([{ write: 'w4', act: 'add', at }]); for (const x of ['u1:t2', 'u2:t9']) d.w.localStorage.setItem(`noevia.v2.novieTasks.${x}`, one); claimNovieHints('u2'); assert.equal(there(), null, 'another account'); const all = () => Object.keys(d.w.localStorage).filter((k) => k.startsWith('noevia.v2.novieTasks.')); assert.deepEqual(all(), ['noevia.v2.novieTasks.u2:t9'], 'every tab of the one before'); d.w.localStorage.setItem('noevia.v2.novieTasks.u2:t8', one); clearNovieHints(); assert.deepEqual(all(), [], 'a sign-out, every tab');
  });
});

test('she asks, he presses Stop, he writes, she asks something else: the new question stands there, and the stopped one is over, here and in the talk', async () => {
  await withDom(server, {}, async (d) => {
    const m = madeUp(); await m.open(); m.hers({ do: 'start', title: TITLE, whose: 'both' }, { do: 'asks', task: TITLE, question: 'The old one?', choices: ['a', 'b'] }); const id = m.tasks()[0].task, tab = await show(d, m, 'NovieTask', { id }), old = d.q('[data-task-question]').dataset.taskQuestion;
    await press(d, d.q('[data-task-stop]')); await d.act(async () => { tab.tasks.reply(id, 'Once more, please'); await tick(30); }); m.hers({ do: 'runs', task: TITLE }, { do: 'asks', task: TITLE, question: 'The new one?', choices: ['c', 'd'] }); await d.act(async () => { await tab.open(); await tick(40); }); await settle(d);
    assert.equal(d.qa('[data-task-question]').length, 1); assert.match(d.q('[data-task-question]').textContent, /The new one\?/); assert.match(d.qa('[data-entry=question]').map((e) => e.textContent).join(), /The old one\?This question is over/);
    await press(d, d.q('[data-task-choice="1"]')); assert.notEqual(m.writes('answer').at(-1).question, old); assert.equal(tab.tasks.snapshot().why[id], undefined);
    m.hers({ do: 'runs', task: TITLE }, { do: 'asks', task: TITLE, question: 'A third?', choices: [] }); await tab.open(); await tick(30); await tab.tasks.read(id); const { TaskCameBack } = await d.ssr('/src/v2/surfaces/NovieTasks.tsx');
    await d.mount(d.React.createElement(TaskCameBack, { back: { task: id, turn: 1, kind: 'question', question: old, choices: ['a', 'b'], answer: null }, at: new Date().toISOString(), words: 'The old one?', store: tab.tasks }, 'The old one?')); await settle(d);
    assert.ok(!d.q('[data-task-choice]'), 'no buttons again'); assert.ok(d.q('[data-task-over]')); tab.close();
  });
});

test('one task that didn\'t come anew: he is told, Stop still works, and it is asked for again with the next look', async () => {
  await withDom(server, {}, async (d) => {
    const m = madeUp(); await m.open(); m.hers({ do: 'start', title: TITLE, whose: 'both' }, { do: 'runs', task: TITLE }); const id = m.tasks()[0].task, tab = await show(d, m, 'NovieTask', { id });
    m.line.blind = true; await d.act(async () => { await tab.tasks.read(id); await tick(20); }); assert.match(d.q('[data-task-stale]').textContent, /Still trying/); assert.equal(d.q('[data-task-stop]').disabled, false);
    m.line.blind = false; await d.act(async () => { await tab.open(); await tick(40); }); assert.ok(!d.q('[data-task-stale]')); tab.close();
  });
});

test('A1 again: a session that ends in the middle of a write, and a request that never ends: the same id, once', async () => {
  await withDom(server, {}, async (d) => {
    const m = madeUp(); await m.open(); const { NovieTab } = await d.ssr('/src/v2/data/novie-tab.ts'), tab = await hersTab(d, m);
    m.line.hangs = true; tab.tasks.add('Will it freeze?', null); await tick(20); assert.equal(m.tasks().length, 1); assert.ok(d.w.localStorage.getItem('noevia.v2.novieTasks.u1:t1')?.includes(m.writes('add')[0].write), 'the id is kept before anything comes back'); assert.equal(tab.tasks.snapshot().tries[0].unsure, undefined);
    const kept = tab.unsent(); tab.close(); m.deps.shell = undefined; const again = new NovieTab('u1', m.deps, kept); m.line.refuse = { code: 'locked' }; await again.open(); await tick(40);
    assert.deepEqual([again.tasks.snapshot().drafts, again.tasks.snapshot().tries.length], [{}, 1]); await again.open(); await tick(40); await m.later(); assert.equal(m.tasks().length, 1); assert.equal(ids(m, 'add').size, 1); assert.equal(again.tasks.snapshot().tries.length, 0);
    m.line.hangs = true; again.tasks.add('And tomorrow?', null); await tick(20); await m.later(); await m.later(); const [one] = m.tasks().map((x) => x.task); m.line.hangs = true; again.tasks.done(one); again.tasks.done(one); await tick(20); assert.equal(m.writes('done').length, 1, 'two presses are one'); await m.later(); await m.later(); assert.equal(again.tasks.snapshot().tries.length, 0, 'it doesn\'t say "Sending" for ever'); assert.equal(m.tasks().length, 2); again.close();
  });
});

test('A7 again: locked while it looks further back, nobody says that the message is gone', async () => {
  await withDom(server, {}, async (d) => {
    const m = madeUp(); await m.open(); for (let i = 0; i < 130; i += 1) m.door.history.push({ message: `m_${i}`, at: new Date(Date.now() - (200 - i) * 60_000).toISOString(), who: i % 2 ? 'novie' : 'him', text: `line ${i}`, cut: false, pictures: 0 });
    const tab = await hersTab(d, m), going = tab.goTo('m_3'); m.forget(); await tab.open(); await tick(40); await going; assert.equal(tab.snapshot().at, 'locked'); assert.deepEqual([tab.snapshot().notThere, tab.wanted], [false, null]); tab.close();
  });
});

test('PRIVACY: after typing, sending and answering no word of a task is in the browser, only ids and kinds', async () => {
  await withDom(server, { hash: '#/agents/our-tasks' }, async (d) => {
    const m = madeUp(); await m.open(); const tab = await show(d, m, 'NovieTasks'), everything = () => JSON.stringify([{ ...d.w.localStorage }, { ...d.w.sessionStorage }, d.w.location.href, d.w.history.state, d.w.document.title]), none = (when) => assert.doesNotMatch(everything(), /quince|marmalade/i, when);
    await d.setValue(d.q('[data-task-box] textarea'), 'Plan the quince marmalade'); none('typed'); m.line.cut = 'after'; await press(d, d.q('[data-task-send]')); none('under way'); assert.ok(d.w.localStorage.getItem('noevia.v2.novieTasks.u1:t1'));
    m.line.cut = null; await d.act(async () => { await m.later(); }); none('sent'); const id = m.tasks()[0].task; m.hers({ do: 'asks', task: id, question: 'Quince or lemon?', choices: ['Quince', 'Lemon'] });
    await show(d, m, 'NovieTask', { id }, tab); m.line.cut = 'after'; await press(d, d.q('[data-task-choice="0"]')); none('a choice under way'); m.line.cut = null; await d.act(async () => { await m.later(); await m.later(); }); await d.act(async () => { tab.tasks.reply(id, 'More marmalade'); await tick(30); }); none('answered');
    // Another page of the app and back: his words are in this page's memory.
    tab.tasks.type(id, 'half a quince'); await d.unmount?.(); await show(d, m, 'NovieTask', { id }, tab); assert.equal(d.q('[data-task-box] textarea').value, 'half a quince'); none('half a thought'); tab.close();
  });
});

test('after a reload: arrived, not arrived, or nobody can say; "not arrived" only when nothing can be on its way any more', async () => {
  await withDom(server, {}, async (d) => {
    const m = madeUp(); await m.open(); let now = Date.now(); m.deps.now = () => now; const write = crypto.randomUUID();
    d.w.localStorage.setItem('noevia.v2.novieTasks.u1:t1', JSON.stringify([{ write, act: 'add', at: now }])); const tab = await show(d, m, 'NovieTasks'), says = () => d.q('[data-task-left]')?.dataset.taskLeft, look = async () => { await d.act(async () => { await tab.open(); await tick(40); }); };
    assert.equal(says(), 'asking', 'it may still be on its way'); m.line.cut = 'before'; await look(); assert.equal(says(), 'unknown'); m.line.cut = null; await look(); assert.equal(says(), 'asking'); m.line.stuck = true; await look(); assert.equal(says(), 'unknown', 'she is there, and only this gets no answer: nobody can say'); assert.match(d.q('[data-task-left]').textContent, /Nobody can say right now/); assert.ok(d.q('[data-task-left-read]'), 'he can put it away'); m.line.stuck = false; now += 60_000; await look(); assert.equal(says(), 'asking', 'a Stop can take longer'); now += 20_000; await look(); assert.equal(says(), 'not'); assert.match(d.q('[data-task-left]').textContent, /your new task\. That didn’t arrive/);
    assert.equal(m.posts.filter((x) => x.p === '/task').length, 0, 'nothing is sent by itself'); assert.equal(m.tasks().length, 0);
    // He hasn't read it yet, and loads the page once more: it is still said, until he has.
    const next = await show(d, m, 'NovieTasks', {}, await hersTab(d, m)); assert.equal(says(), 'not'); await press(d, d.q('[data-task-left-read]')); assert.equal(says(), undefined); assert.equal(d.w.localStorage.getItem('noevia.v2.novieTasks.u1:t1'), null); tab.close(); next.close();
  });
  // Asked too early, and the answer comes late: that says nothing. And one that is refused holds up no other.
  await withDom(server, {}, async (d) => {
    const m = madeUp(); await m.open(); let now = Date.now(), hold = null; m.deps.now = () => now; const { fetch } = m.deps, [a, b] = [crypto.randomUUID(), crypto.randomUUID()];
    m.deps.fetch = async (url, init) => { if (url.includes(a)) return new Response(JSON.stringify({ event: 'error', code: 'bad_request' }), { status: 400 }); const res = await fetch(url, init); if (url.includes(b) && hold) await hold; return res; };
    d.w.localStorage.setItem('noevia.v2.novieTasks.u1:t1', JSON.stringify([{ write: a, act: 'stop', at: now }, { write: b, act: 'add', at: now }])); let go; hold = new Promise((r) => { go = r; }); const tab = await show(d, m, 'NovieTasks'), says = () => d.qa('[data-task-left]').map((x) => x.dataset.taskLeft);
    now += 100_000; hold = null; await d.act(async () => { go(); await tick(40); }); assert.deepEqual(says(), ['unknown', 'asking'], 'the question was from before'); await d.act(async () => { await tab.open(); await tick(40); }); assert.deepEqual(says(), ['unknown', 'not']); tab.close();
  });
  // A tab he has duplicated has a copy. While the first one is open, that one tells.
  for (const [open, there] of [[['other'], 0], [[], 1], [null, 0]]) await withDom(server, {}, (d) => withLocks(d, open, async () => {
    const m = madeUp(), other = JSON.stringify([{ write: crypto.randomUUID(), act: 'add', at: Date.now() }]); await m.open(); d.w.localStorage.setItem('noevia.v2.novieTasks.u1:other', other); const tab = await show(d, m, 'NovieTasks'); await settle(d);
    assert.equal(d.qa('[data-task-left]').length, there, JSON.stringify(open)); assert.equal(d.w.localStorage.getItem('noevia.v2.novieTasks.u1:other'), there ? null : other, 'taken over, or left alone'); tab.close();
  }));
  // Two pages that open at the same moment after the app was shut: one of them says it.
  await withDom(server, {}, (d) => withLocks(d, [], async () => {
    const m = madeUp(), n = madeUp(); await m.open(); await n.open(); m.deps.tab = () => 'a1'; n.deps.tab = () => 'b1'; d.w.localStorage.setItem('noevia.v2.novieTasks.u1:gone', JSON.stringify([{ write: crypto.randomUUID(), act: 'add', at: Date.now() }]));
    const [a, b] = await Promise.all([hersTab(d, m), hersTab(d, n)]); await tick(60); assert.equal(a.tasks.snapshot().left.length + b.tasks.snapshot().left.length, 1); a.close(); b.close();
  }));
  // What an older version of this page wrote there, words and all, goes at once.
  await withDom(server, {}, async (d) => { const m = madeUp(); await m.open(); const { claimNovieHints } = await d.ssr('/src/shared/novie-hints.ts'); d.w.sessionStorage.setItem('noevia.v2.novieTasks.u1', JSON.stringify({ drafts: { '': 'old words' }, tries: [] })); claimNovieHints('u1'); assert.equal(d.w.sessionStorage.getItem('noevia.v2.novieTasks.u1'), null); });
});

test('"needs you" always has its question: her door\'s own word counts before the record', async () => {
  const { asksNow } = await server.ssrLoadModule('/src/v2/data/novie-tasks.ts'), q = (entry, text) => ({ entry, kind: 'question', text, answer: null }), ev = (event) => ({ entry: `e_${event}`, kind: 'event', event });
  assert.equal(asksNow({ state: 'needs_you', question: 'B?', record: [q('1', 'A?'), q('2', 'B?'), ev('rested')] }).entry, '2'); assert.equal(asksNow({ state: 'needs_you', question: null, record: [q('1', 'A?'), ev('stopped'), q('2', 'B?')] }).entry, '2');
  assert.equal(asksNow({ state: 'needs_you', question: 'A?', record: [q('1', 'A?'), ev('stopped'), q('2', 'A?')] }).entry, '2', 'the same words once more'); assert.equal(asksNow({ state: 'waiting', question: null, record: [q('1', 'A?')] }), undefined);
});

test('Stop out of reach: it can be pressed, says that it didn\'t get through, never goes out by itself, and says "stopped" only when her door has', async () => {
  for (const back of [false, true]) await withDom(server, {}, async (d) => {
    const m = madeUp(); await m.open(); m.hers({ do: 'start', title: TITLE, whose: 'both' }, { do: 'runs', task: TITLE }); m.door.set({ slowStop: true }); const id = m.tasks()[0].task, tab = await show(d, m, 'NovieTask', { id }), stop = () => d.q('[data-task-stop]'), page = () => d.q('.nk').textContent;
    m.line.cut = 'before'; await d.act(async () => { await tab.open(); await tick(30); }); await settle(d); assert.equal(tab.tasks.snapshot().lost, true); assert.equal(stop().disabled, false);
    if (back) m.line.cut = null; // the last look failed, and this press gets through
    await press(d, stop()); await settle(d);
    if (!back) {
      assert.match(d.q('[data-task-why]').textContent, /Couldn’t reach Novie\. She may still be working on this\./); assert.doesNotMatch(page(), /Stopped|Stopping/); assert.equal(m.writes('stop').length, 1); assert.equal(stop().disabled, false, 'once more, if he wants');
      m.line.cut = null; await d.act(async () => { await m.later(); await tab.open(); await tick(40); await m.later(); }); assert.equal(m.writes('stop').length, 1, 'never by itself'); assert.equal(m.tasks()[0].state, 'working'); await press(d, stop());
    }
    assert.equal(m.tasks()[0].state, 'working', 'her round goes on for a moment'); assert.match(d.q('[data-task-stands]').textContent, /Stopping/); assert.doesNotMatch(d.q('[data-task-stands]').textContent, /Stopped/);
    m.hers({ do: 'stopped', task: TITLE }); await d.act(async () => { await tab.open(); await tick(40); }); assert.match(d.q('[data-task-stands]').textContent, /Stopped/); tab.close();
  });
});

test('a Stop that got through after all takes its sentence away, and one that a lock or the end of a session has caught is only asked about', async () => {
  await withDom(server, {}, async (d) => {
    const m = madeUp(); await m.open(); m.hers({ do: 'start', title: TITLE, whose: 'both' }, { do: 'runs', task: TITLE }); m.door.set({ slowStop: true }); const id = m.tasks()[0].task, tab = await show(d, m, 'NovieTask', { id });
    m.line.cut = 'after'; await press(d, d.q('[data-task-stop]')); await settle(d); assert.match(d.q('[data-task-why]').textContent, /may still be working/);
    m.line.cut = null; await d.act(async () => { await tab.open(); await tick(40); }); assert.match(d.q('[data-task-stands]').textContent, /Stopping/); assert.ok(!d.q('[data-task-why]:not(:empty)'), 'both at once would be a contradiction'); tab.close();
  });
  for (const how of ['locked', 'ran out']) await withDom(server, {}, async (d) => {
    const m = madeUp(); await m.open(); m.hers({ do: 'start', title: TITLE, whose: 'both' }, { do: 'runs', task: TITLE }); m.door.set({ slowStop: true }); const id = m.tasks()[0].task, { NovieTab } = await d.ssr('/src/v2/data/novie-tab.ts'), tab = await hersTab(d, m); await tab.tasks.read(id);
    m.line.hangs = true; tab.tasks.stop(id); await tick(20); assert.equal(m.writes('stop').length, 1); let now = tab;
    if (how === 'locked') { m.forget(); await tab.open(); await tick(20); await m.open(); await tab.open(); } else { const kept = tab.unsent(); tab.close(); m.deps.shell = undefined; now = new NovieTab('u1', m.deps, kept); await now.open(); }
    await tick(60); assert.equal(m.writes('stop').length, 1, `${how}: never by itself`); if (how === 'ran out') assert.deepEqual(now.tasks.snapshot().left.map((x) => x.how), ['arrived']);
    await m.later(); await m.later(); assert.equal(m.writes('stop').length, 1); assert.equal(now.tasks.snapshot().tries.length, 0); now.close();
  });
});

test('a list that breaks off, a store that can\'t be read, a door that fails: never "no tasks", and never "keeps none"', async () => {
  for (const [what, ill, well] of [['breaks off', { breaksList: true }, { breaksList: false }], ['store', { noStore: true }, { noStore: false }], ['fails', { fail: 'door_failed' }, { fail: null }]]) for (const before of [false, true]) await withDom(server, { hash: '#/agents/our-tasks' }, async (d) => {
    const m = madeUp(); await m.open(); m.hers({ do: 'start', title: TITLE, whose: 'both' }); const { OurTasks } = await d.ssr('/src/v2/surfaces/OurTasks.tsx'); if (!before) m.door.set(ill);
    const tab = await hersTab(d, m), says = () => d.w.document.body.textContent, look = async () => { await d.act(async () => { await tab.open(); await tick(40); }); await settle(d); }; if (before) { m.door.set(ill); if (what === 'breaks off') m.hers({ do: 'line', task: TITLE, line: 'More' }); }
    await d.mount(d.React.createElement(OurTasks, { tab })); await settle(d); await look();
    const reached = what !== 'fails'; assert.equal(/The tasks can’t be loaded right now/.test(says()), reached, `${what} ${before}: she is there, only this doesn't come`); assert.equal(/Can’t reach Novie right now/.test(says()), !reached, `${what} ${before}`); assert.doesNotMatch(says(), /No tasks yet|doesn’t keep tasks yet/, what); assert.equal(!!d.q('[data-task]'), before, 'what was there stays, and half a list is none');
    m.door.set(well); await look(); await look(); assert.ok(d.q('[data-task]'), `${what}: there again`); assert.doesNotMatch(says(), /Can’t reach|can’t be loaded/); tab.close();
  });
});

test('checking: neither working nor done, in words of its own, and with the buttons her door gives', async () => {
  await withDom(server, {}, async (d) => {
    const m = madeUp(); await m.open(); m.hers({ do: 'start', title: TITLE, whose: 'both' }, { do: 'runs', task: TITLE }, { do: 'vanishes', task: TITLE }); const id = m.tasks()[0].task, tab = await show(d, m, 'NovieTasks'), row = () => d.q('[data-task-group=checking] [data-task]');
    assert.match(d.q('[data-task-group=checking]').textContent, /Checking what happened/); assert.doesNotMatch(d.q('.nk').textContent, /Working|Done/); assert.ok(!row().querySelector('[data-turns]')); assert.ok(!row().querySelector('[data-sign]')); assert.equal(tab.tasks.snapshot().list.attention.needs_you, 0);
    await show(d, m, 'NovieTask', { id }, tab); assert.match(d.q('[data-task-stands]').textContent, /Checking what happened/); assert.equal(d.q('[data-task-stop]').disabled, false); m.door.set({ slowStop: true }); await press(d, d.q('[data-task-stop]')); assert.match(d.q('[data-task-stands]').textContent, /Stopping/); assert.ok(!d.q('[data-task-stop]'));
    tab.close();
  });
});

test('a step that had already done something asks him: the program\'s sentence in his language, not as her words, here, in the list and in the talk', async () => {
  await withDom(server, TRIES, async (d) => {
    await tryThem(d); const { didOf } = await d.ssr('/src/v2/data/novie-tasks.ts');
    assert.deepEqual(didOf('This step had already sent a message, run a command and used another tool before it stopped. Do it again?'), ['message', 'command', 'tool']); for (const odd of ['This step had already sang before it stopped. Do it again?', 'Do it again?', 'This step had already sent a message before it stopped. Do it again? Or not?']) assert.equal(didOf(odd), null); assert.equal(didOf('This step had already constructor before it stopped. Do it again?'), null);
    const m = madeUp(); await m.open(); m.hers({ do: 'start', title: TITLE, whose: 'both', chat: m.door.chat }, { do: 'runs', task: TITLE }, { do: 'vanishes', task: TITLE }, { do: 'settles', task: TITLE, did: ['sent a message', 'run a command'] }); const id = m.tasks()[0].task, tab = await show(d, m, 'NovieTasks');
    const says = /This step had already done something before it stopped: a message sent and a command run\. Do it again\?/; assert.match(d.q('[data-task-group=needs_you] [data-task]').textContent, says); await d.setValue(d.q('[data-task-search]'), 'message sent'); assert.equal(d.qa('[data-task]').length, 1, 'found by the words he reads'); await d.setValue(d.q('[data-task-search]'), '');
    await show(d, m, 'NovieTask', { id }, tab); assert.match(d.q('[data-task-question]').textContent, says); assert.match(d.q('[data-task-fixed]').textContent, /isn’t in Novie’s own words/); assert.deepEqual(d.qa('[data-task-choice]').map((b) => b.textContent), ['Do it again', 'Skip it']); assert.doesNotMatch(d.q('.nk').textContent, /This step starts again/, 'that is just what is asked'); assert.ok(!d.q('[data-approve], [data-novie-ask]'));
    const { NovieChat } = await d.ssr('/src/v2/surfaces/NovieChat.tsx'); await d.mount(d.React.createElement(NovieChat, { tab })); await settle(d); assert.match(d.q('[data-task-back]').textContent, says); assert.ok(d.q('[data-task-fixed]'));
    await press(d, d.q('[data-task-choice="1"]')); assert.equal(m.writes('answer')[0].choice, 1); assert.match(d.q('[data-task-over]').textContent, /Answer: Skip it/); assert.ok(d.q('[data-task-fixed]'), 'over, and still not her words');
    await show(d, m, 'NovieTask', { id }, tab); assert.match(d.q('[data-entry=question]').textContent, /Her program/); tab.close();
  });
  for (const lang of ['de-DE', 'es-ES', 'fr-FR', 'it-IT', 'nb-NO', 'nl-NL', 'pt-BR', 'sv-SE']) assert.match(require('node:fs').readFileSync(path.join(__dirname, `../../src/v2/i18n/novie/${lang}.ts`), 'utf8'), /"novie\.task\.repeat": "[^"]*\{what\}/, lang);
});

test('how long: no number under a minute, and the minutes after it', async () => {
  await withDom(server, {}, async (d) => {
    const m = madeUp(); await m.open(); m.hers({ do: 'start', title: TITLE, whose: 'both' }, { do: 'runs', task: TITLE }, { do: 'start', title: 'Second', whose: 'him' }); const tab = await show(d, m, 'NovieTasks'), text = (state) => d.q(`[data-state=${state}]`).textContent;
    assert.match(text('working'), /Working$/); assert.match(text('waiting'), /just now/); assert.doesNotMatch(d.q('.nk').textContent, /0\smin/);
    const ago = new Date(Date.now() - 5.5 * 60_000).toISOString(); m.door.set({ falsely: { task: { since: ago, updated: ago } } }); m.hers({ do: 'line', task: TITLE, line: 'More' }); await d.act(async () => { await tab.open(); await tick(40); });
    assert.match(text('working'), /Working for 5\smin/); assert.match(text('waiting'), /5\smin/); assert.doesNotMatch(text('waiting'), /just now/); tab.close();
  });
});

test('a word for a state that this page has never heard of keeps its place in the list', async () => {
  const { groupTasks, groupOf } = await server.ssrLoadModule('/src/v2/data/novie-tasks.ts'); assert.equal(groupOf('dreaming'), 'unknown'); assert.deepEqual(groupTasks([{ task: 'k_a', state: 'dreaming' }, { task: 'k_b', state: 'ready' }]).map((g) => [g.group, g.rows.length]), [['ready', 1], ['unknown', 1]]);
});

test('unclear, then refused, although the first one arrived: her door is asked before his words come back, and it is one task', async () => {
  for (const code of ['bad_request', 'not_found', 'too_many', 'moved_on']) await withDom(server, {}, async (d) => {
    const m = madeUp(); await m.open(); const tab = await show(d, m, 'NovieTasks'); await halfSent(d, m, tab, 'A packing list'); m.line.refuse = { code }; await d.act(async () => { await m.later(); });
    const s = tab.tasks.snapshot(); assert.deepEqual([s.drafts, s.tries.length, s.why], [{}, 0, {}], code); assert.equal(m.tasks().length, 1); assert.equal(d.qa('[data-task]').length, 1, 'and there it is'); tab.close();
  });
  // It didn't arrive, and is refused: his words come back, but not while the first one may still be on its way. And while nobody can say, they don't.
  await withDom(server, {}, async (d) => {
    const m = madeUp(); await m.open(); let now = Date.now(); m.deps.now = () => now; const tab = await show(d, m, 'NovieTasks'), s = () => tab.tasks.snapshot();
    m.line.cut = 'before'; await d.act(async () => { tab.tasks.add('A packing list', null); await tick(20); }); m.line.cut = null; m.line.refuse = { code: 'not_found' }; await d.act(async () => { await m.later(); }); assert.deepEqual([s().drafts, s().tries.length], [{}, 1], 'too early to say');
    now += 80_000; m.line.stuck = true; m.line.refuse = { code: 'not_found' }; await d.act(async () => { await m.later(); }); assert.deepEqual([s().drafts, s().tries.length], [{}, 1], 'nobody can say');
    m.line.stuck = false; m.line.refuse = { code: 'not_found' }; await d.act(async () => { await m.later(); }); assert.deepEqual([s().drafts, s().tries.length, s().why], [{ '': 'A packing list' }, 0, { '': 'wrong' }]); assert.equal(m.tasks().length, 0); assert.doesNotMatch(d.q('.nk').textContent, /This task isn’t there/); tab.close();
  });
});

test('what the browser keeps of writes doesn\'t pile up: a handful for each tab, and none older than a day, whichever tab it is from', async () => {
  const DAY = 24 * 3_600_000, name = (x) => `noevia.v2.novieTasks.u1:${x}`;
  await withDom(server, {}, (d) => withLocks(d, ['t1', 'other'], async () => {
    const m = madeUp(); await m.open(); const { claimNovieHints, trimTasks, keptTasks } = await d.ssr('/src/shared/novie-hints.ts'), at = Date.now(), put = (tab, ...all) => d.w.localStorage.setItem(name(tab), JSON.stringify(all)), there = (tab) => JSON.parse(d.w.localStorage.getItem(name(tab)) ?? 'null')?.map((x) => x.write) ?? null;
    // When the page opens, for every tab: also in a browser where nobody can say which of them are gone.
    put('other', { write: 'old', act: 'add', at: at - DAY - 1000 }, { write: 'new', act: 'add', at: at - DAY + 60_000 }); put('gone', { write: 'older', act: 'stop', at: at - 3 * DAY, how: 'not' }); claimNovieHints('u1');
    assert.deepEqual([there('other'), there('gone')], [['new'], null]); assert.deepEqual(keptTasks('u1', 'other', at + DAY), [], 'and what has become too old since is not read');
    // While it stays open: her next word is enough.
    let now = at; m.deps.now = () => now; const tab = await hersTab(d, m); m.line.cut = 'before'; for (let i = 0; i < 7; i += 1) { now += 1000; tab.tasks.done(`k_000000000${i}`); } await tick(20);
    const ids = tab.tasks.snapshot().tries.map((x) => x.write); assert.equal(ids.length, 7, 'in the page all of them are there'); assert.deepEqual(there('t1'), ids.slice(-5)); m.line.cut = null;
    put('t1', { write: 'a', act: 'add', at: now }); now += DAY + 1000; put('other', { write: 'b', act: 'add', at: now }); tab.tasks.tell(1); assert.deepEqual([there('t1'), there('other')], [null, ['b']]); tab.close();
    // A sign-out in another tab has taken them away: looking for old ones brings nothing back.
    d.w.localStorage.clear(); trimTasks('u1', now); assert.equal(there('other'), null);
    // More than a handful, from wherever it came.
    put('t1', ...Array.from({ length: 9 }, (_, i) => ({ write: `w${i}`, act: 'add', at: now + i }))); assert.deepEqual(keptTasks('u1', 't1', now).map((x) => x.write), ['w4', 'w5', 'w6', 'w7', 'w8']);
  }));
});

test('sent without a network, and the app shut: the next page says that it didn\'t arrive, though the tab and the words are gone', async () => {
  await withDom(server, {}, (d) => withLocks(d, [], async () => {
    const m = madeUp(); await m.open(); let now = Date.now(); m.deps.now = () => now; const gone = await hersTab(d, m); m.line.cut = 'before'; gone.tasks.add('A quince list', null); await tick(20); gone.closed = true; // shut: nothing of it runs any more, and nothing is tidied up
    assert.doesNotMatch(JSON.stringify([{ ...d.w.localStorage }, { ...d.w.sessionStorage }]), /quince/i); d.w.sessionStorage.clear(); m.line.cut = null; m.deps.tab = () => 't2'; now += 3_600_000;
    const tab = await show(d, m, 'NovieTasks'), says = () => d.q('[data-task-left]')?.dataset.taskLeft; assert.equal(says(), 'asking'); now += 80_000; await d.act(async () => { await tab.open(); await tick(40); });
    assert.equal(says(), 'not'); assert.match(d.q('[data-task-left]').textContent, /Earlier: your new task\. That didn’t arrive\. Please do it once more\./); assert.equal(m.posts.filter((x) => x.p === '/task' && m.tasks().length).length, 0); assert.equal(d.w.localStorage.getItem('noevia.v2.novieTasks.u1:t1'), null, 'taken over, and said once'); tab.close();
  }));
});

test('the switch off: the list isn\'t fetched at all, and what was there goes; on again it is there', async () => {
  await withDom(server, {}, async (d) => {
    const m = madeUp(); await m.open(); m.line.tries = false; m.hers({ do: 'start', title: TITLE, whose: 'both' }); const tab = await hersTab(d, m), asked = () => m.door.heard.filter((h) => String(h.do).startsWith('task')).length; await tab.open(); await tick(40); assert.equal(asked(), 0); assert.equal(tab.tasks.snapshot().list, null);
    m.line.tries = true; await tab.open(); await tick(40); assert.equal(tab.tasks.snapshot().list.rows.length, 1); m.line.tries = false; await tab.open(); await tick(40); assert.equal(tab.tasks.snapshot().list, null); tab.close();
  });
  // His switch, and the server's word for this account: both, and not before it has spoken.
  for (const [offered, on, want] of [[true, 'true', true], [false, 'true', false], [true, 'false', false], [true, '"yes"', false], [null, 'true', false]]) await withDom(server, { handler: (p) => (p === '/api/features' ? (offered === null ? new Response('{}', { status: 502 }) : { flags: { tryNew: offered }, features: [] }) : undefined) }, async (d) => {
    (await d.ssr('/src/shared/request-cache.ts')).clearRequestCache(); d.w.localStorage.setItem('noevia.v2.tryNew.tasks.u1', on); const { switchedOn, useTrying } = await d.ssr('/src/v2/data/try-new.ts'), user = offered === null ? 'u7' : 'u1';
    if (offered !== null) { await d.mount(d.React.createElement(function Asks() { useTrying('tasks'); return null; })); await d.settle(60); } assert.equal(switchedOn('tasks', user), want, `${offered} ${on}`); assert.equal(switchedOn('tasks', 'u2'), false, 'somebody else');
  });
});

test('four sentences, each true, and the way from one to the other: out of reach, locked, a side without tasks, really none', async () => {
  await withDom(server, { hash: '#/agents/our-tasks' }, async (d) => {
    const m = madeUp(); await m.open(); m.line.cut = 'before'; const tab = await hersTab(d, m), { OurTasks } = await d.ssr('/src/v2/surfaces/OurTasks.tsx');
    await d.mount(d.React.createElement(OurTasks, { tab })); await settle(d);
    const NONE = /No tasks yet/, REACH = /Can’t reach Novie right now/, OFF = /doesn’t keep tasks yet/, says = () => d.w.document.body.textContent, only = (one, what) => { for (const x of [NONE, REACH, OFF]) assert.equal(x.test(says()), x === one, `${what}: ${x}`); };
    const look = async () => { await d.act(async () => { await tab.open(); await tick(40); }); await settle(d); };
    only(REACH, 'never been here'); assert.doesNotMatch(says(), /This is from/); assert.deepEqual(d.qa('.nk button').map((b) => b.textContent), ['Try again'], 'nothing else to press');
    m.line.cut = null; await press(d, d.q('.nk button')); await settle(d); only(NONE, 'really none');
    m.line.cut = 'before'; await look(); only(REACH, 'none was the last that was known'); assert.match(says(), /This is from/);
    m.line.cut = null; m.hers({ do: 'start', title: TITLE, whose: 'both' }, { do: 'asks', task: TITLE, question: 'Cold or warm?', choices: ['Cold', 'Warm'] }); await look(); only(null, 'there is one'); assert.ok(d.q('[data-task]'));
    const id = m.tasks()[0].task; await tab.tasks.read(id);
    m.line.cut = 'before'; await look(); only(REACH, 'what was loaded stands'); assert.match(d.q('[data-task]').textContent, /Cold or warm/); assert.ok(!d.q('.nk-age, [data-turns]'), 'no clock');
    await d.setValue(d.q('[data-task-box] textarea'), 'kept'); assert.equal(d.q('[data-task-send]').disabled, true); assert.equal(tab.tasks.snapshot().drafts[''], 'kept', 'his words stay his');
    await d.mount(d.React.createElement(OurTasks, { key: 'one', tab, id })); await settle(d); only(REACH, 'one task'); await d.setValue(d.q('[data-task-box] textarea'), 'x');
    for (const b of d.qa('[data-task-done], [data-task-choice], [data-task-send]')) assert.equal(b.disabled, true, b.outerHTML); assert.equal(d.q('[data-task-stop]').disabled, false, 'Stop alone'); assert.ok(d.qa('[data-task-choice]').length === 2);
    m.line.cut = null; m.door.set({ withTasks: false }); await look(); only(OFF, 'a side without tasks');
    m.door.set({ withTasks: true }); m.forget(); await look(); assert.ok(d.q('[data-novie-tab=locked]'), 'locked: her lock'); only(null, 'locked');
    tab.close();
  });
});

test('a state this page doesn\'t know is shown as just that: not left out, not guessed, and with no button', async () => {
  await withDom(server, {}, async (d) => {
    const m = madeUp(); await m.open(); m.hers({ do: 'start', title: TITLE, whose: 'both' }); m.door.set({ falsely: { task: { state: 'unknown', can: { reply: false, stop: false, retry: false, done: false } } } });
    const id = m.tasks()[0].task, tab = await show(d, m, 'NovieTasks'); assert.match(d.q('[data-task-group=unknown] [data-task]').textContent, /doesn’t know how it stands/);
    await show(d, m, 'NovieTask', { id }, tab); assert.match(d.q('[data-task-stands]').textContent, /doesn’t know how it stands/); assert.equal(d.qa('[data-task-stop], [data-task-done], [data-task-retry]').length, 0); tab.close();
  });
});

test('S1: the switch only shows the page: with it on and her side off the page says so, and nothing is asked of tasks', async () => {
  await withDom(server, { ...TRIES, hash: '#/agents/our-tasks' }, async (d) => {
    await tryThem(d); const m = madeUp({ withTasks: false }); await m.open(); const tab = await hersTab(d, m), { OurTasks } = await d.ssr('/src/v2/surfaces/OurTasks.tsx');
    for (const id of [undefined, 'k_q7m2x9k4ta']) { await d.mount(d.React.createElement(OurTasks, { key: id ?? 'all', tab, id })); await settle(d); assert.match(d.q('[data-task-off]').textContent, /doesn’t keep tasks yet/); assert.ok(!d.q('.nk, [data-novie-tab], [data-task-from]')); }
    assert.deepEqual(m.door.heard.filter((h) => String(h.do).startsWith('task')).map((h) => h.do), ['tasks'], 'once, whether it knows the word'); assert.equal(JSON.stringify([m.posts, m.door.heard]).includes('tryNew'), false); tab.close();
  });
});

test('C1 C6: a lock forgets everything her door has said of tasks; his own unsent words stay, and a sign-out takes those too', async () => {
  await withDom(server, {}, async (d) => {
    const m = madeUp(); await m.open(); every(m); const id = m.tasks()[0].task, tab = await show(d, m, 'NovieTasks');
    await tab.tasks.read(id); await d.setValue(d.q('[data-task-box] textarea'), 'half a thought'); await settle(d);
    m.forget(); await d.act(async () => { await tab.open(); await tick(30); });
    const s = tab.tasks.snapshot(); assert.deepEqual([s.on, s.list, s.tasks, s.drafts], [false, null, {}, { '': 'half a thought' }]); assert.ok(!d.q('.nk'));
    for (const all of [d.w.sessionStorage, d.w.localStorage]) assert.equal(JSON.stringify({ ...all }).includes('Frost'), false);
    tab.close(); assert.equal(d.w.localStorage.getItem('noevia.v2.novieTasks.u1:t1'), null); assert.deepEqual(tab.tasks.snapshot().drafts, {});
  });
});

test('C4: what she made for a task are the same cards as under her messages, and nothing is fetched before a press', async () => {
  await withDom(server, {}, async (d) => {
    const m = madeUp(); await m.open(); m.hers({ do: 'start', title: TITLE, whose: 'both' }, { do: 'result', task: TITLE, files: [{ name: 'page.html', data: '<h1 style="color:red">x</h1>' }, { name: 'plan.md', data: '# x' }] });
    const fetched = [], { fetch } = m.deps; m.deps.fetch = async (url, init) => { if (url.includes('/made')) fetched.push(url); return fetch(url, init); };
    await show(d, m, 'NovieTask', { id: m.tasks()[0].task });
    assert.deepEqual([...new Set(d.qa('[data-novie-made-file]').map((c) => c.dataset.novieMadeFile))], ['text/html', 'text/markdown']); assert.equal(fetched.length, 0); assert.ok(!d.q('h1[style], iframe, .nk img'));
  });
});

test('his check 4: a task that waits says why, as far as her door does, and never that it waits for a place nobody has', async () => {
  await withDom(server, {}, async (d) => {
    const { whyWaits } = await d.ssr('/src/v2/data/novie-tasks.ts'), row = (task, state) => ({ task, state }), here = { mood: 'awake', live: null, doing: null }, mine = row('k_a', 'waiting');
    for (const [rows, her, why] of [[[mine], here, 'soon'], [[mine, row('k_b', 'waiting')], here, null], [null, here, null], [[mine, row('k_b', 'checking')], here, null], [[mine, row('k_b', 'working')], { ...here, mood: 'asleep' }, 'place'], [[mine], { ...here, mood: 'asleep' }, 'asleep'], [[mine], { ...here, mood: 'away' }, 'away'], [[mine], { ...here, live: {} }, 'busy'], [[mine], { ...here, doing: { kind: 'own' } }, 'busy']]) assert.equal(whyWaits('k_a', rows, her), why);
    const m = madeUp(); await m.open(); m.hers({ do: 'start', title: TITLE, whose: 'both' }, { do: 'asks', task: TITLE, question: 'Cold or warm?', choices: ['Cold', 'Warm'] }); const id = m.tasks()[0].task, tab = await show(d, m, 'NovieTask', { id });
    await press(d, d.q('[data-task-choice="0"]')); assert.match(d.q('[data-task-stands]').textContent, /Starts in a moment/);
    m.hers({ do: 'runs', task: TITLE }); await d.act(async () => { await tab.open(); await tick(40); }); assert.match(d.q('[data-task-stands]').textContent, /Working/);
    await show(d, m, 'NovieTasks', {}, tab); m.hers({ do: 'start', title: 'Second', whose: 'him' }); await d.act(async () => { await tab.open(); await tick(40); });
    assert.match(d.q('[data-state=waiting]').textContent, /Waiting for a place/); tab.close();
  });
});

test('a file of hers stands once: in the record it is only named', async () => {
  await withDom(server, {}, async (d) => {
    const m = madeUp(); await m.open(); m.hers({ do: 'start', title: TITLE, whose: 'both' }, { do: 'result', task: TITLE, files: [{ name: 'plan.md', data: '# x' }] });
    await show(d, m, 'NovieTask', { id: m.tasks()[0].task }); assert.equal(d.qa('[data-novie-made-file]').length, 1); assert.match(d.q('[data-entry=result]').textContent, /plan\.md/);
  });
});

test('C4 S3: a picture of a task is only an entry: nothing draws or fetches it by itself, and a drawing that calls itself a PNG is never drawn', async () => {
  const evil = '<svg xmlns="http://www.w3.org/2000/svg" onload="window.__bad=1"><script>window.__bad=1</script></svg>';
  for (const [part, props] of [['NovieTasks', () => ({})], ['NovieTask', (id) => ({ id })]]) await withDom(server, {}, async (d) => {
    const m = madeUp(); await m.open(); m.hers({ do: 'start', title: TITLE, whose: 'both' }, { do: 'result', task: TITLE, files: [{ name: 'lemon.png', data: evil }] });
    const id = m.tasks()[0].task, fetched = [], { fetch } = m.deps;
    // Her door says PNG of it, and the server has looked at the bytes (made.rs): it is text.
    m.door.set({ falsely: { task: { picture: { made: 'a_0000000001', name: 'lemon.png', type: 'image/png', size: evil.length } }, whole: part === 'NovieTask' ? { files: [{ made: 'a_0000000001', name: 'lemon.png', type: 'image/png', size: evil.length }] } : {} } });
    m.deps.fetch = async (url, init) => { if (!url.includes('/made')) return fetch(url, init); fetched.push(url); return new Response(evil, { status: 200, headers: { 'content-type': 'text/plain; charset=utf-8' } }); };
    await show(d, m, part, props(id));
    const drawn = () => [!!d.q('.nk img, .nk iframe, .nk object, .nk embed, .nk [style*="url("]'), !!d.w.document.querySelector('svg[onload]'), d.w.__bad];
    assert.deepEqual([fetched.length, ...drawn()], [0, false, false, undefined], part);
    if (part === 'NovieTasks') return;
    await press(d, d.qa('[data-novie-made-file] .nt-made-look').at(-1)); const open = await d.waitFor(() => d.q('[data-novie-made-open=here]'), { what: 'the file' });
    assert.equal(open.querySelector('pre').textContent, evil, 'words, and nothing else'); assert.ok(!open.querySelector('img, iframe')); assert.deepEqual(drawn(), [false, false, undefined]);
  });
});

test('the page in today\'s look: the talk is not under it, locked it is her lock, and the way back leads to the message, also one that isn\'t loaded', async () => {
  await withDom(server, { hash: '#/agents/our-tasks' }, async (d) => {
    const m = madeUp(); await m.open(); const { chat } = m.door;
    for (let i = 0; i < 130; i += 1) m.door.history.push({ message: `m_${i}`, at: new Date(Date.now() - (200 - i) * 60_000).toISOString(), who: i % 2 ? 'novie' : 'him', text: `line ${i}`, cut: false, pictures: 0 });
    m.hers({ do: 'start', title: TITLE, whose: 'both', chat, message: 'm_3' }, { do: 'start', title: 'Elsewhere', whose: 'him', chat: 't_other', message: 'm_1' }, { do: 'start', title: 'Gone', whose: 'him', chat, message: 'm_nowhere' });
    const { OurTasks } = await d.ssr('/src/v2/surfaces/OurTasks.tsx'), { NovieChat } = await d.ssr('/src/v2/surfaces/NovieChat.tsx'), { ShellContext } = await d.ssr('/src/v2/shell/shell-context.tsx'), tab = await hersTab(d, m), E = d.React.createElement;
    const id = (title) => m.tasks().find((x) => x.title === title).task, shell = { isMobile: true, isTablet: false, inspectorOpen: false, setInspectorOpen() {} };
    const page = async (which) => { await d.mount(E(ShellContext.Provider, { value: shell }, which === 'talk' ? E(NovieChat, { key: 'talk', tab }) : E(OurTasks, { key: 'tasks', tab, id: which }))); await settle(d); };
    await page(); assert.ok(d.q('[data-novie-tasks]')); assert.equal(d.qa('[data-novie-tab], [data-novie-ask], [data-line]').length, 0, 'nothing of the talk is drawn');
    await page(id(TITLE)); assert.equal(d.qa('[data-novie-tab], [data-line]').length, 0); assert.ok(d.q('[data-task-from]'));
    await press(d, d.q('.back-btn')); assert.equal(d.w.location.hash, '#/agents/our-tasks');
    assert.equal(tab.has('m_3'), false, 'it is further back than what is loaded'); await press(d, d.q('[data-task-from]')); await settle(d, 80);
    assert.equal(d.w.location.hash, '#/agents'); assert.equal(tab.has('m_3'), true); await page('talk'); assert.equal(d.w.document.activeElement.dataset.line, 'm_3'); assert.equal(tab.wanted, null);
    await page(id('Elsewhere')); assert.ok(!d.q('[data-task-from]'), 'another talk is not opened for it: that would change it on every device');
    await page(id('Gone')); await press(d, d.q('[data-task-from]')); await settle(d, 80); await page('talk'); assert.match(d.q('[data-novie-not-there]').textContent, /can’t be found in this talk/);
    m.forget(); await d.act(async () => { await tab.open(); await tick(30); }); await page(id(TITLE)); assert.ok(d.q('[data-novie-tab=locked]'), 'her lock'); assert.ok(!d.q('.nk'));
    tab.close();
  });
});

test('nine languages have all the words, and the sentence with a time keeps its place for it', async () => {
  const fs = require('node:fs'), dir = path.join(__dirname, '..', '..', 'src', 'v2', 'i18n', 'novie'), read = (l) => Object.fromEntries([...fs.readFileSync(path.join(dir, `${l}.ts`), 'utf8').matchAll(/^ {2}"(novie\.task\.[^"]+)": "(.*)",$/gm)].map((x) => [x[1], x[2]]));
  const base = read('en-GB'), holes = (s) => (s.match(/\{\w+\}/g) ?? []).sort().join();
  assert.ok(Object.keys(base).length > 60);
  for (const l of ['de-DE', 'es-ES', 'fr-FR', 'it-IT', 'nb-NO', 'nl-NL', 'pt-BR', 'sv-SE']) { const its = read(l); assert.deepEqual(Object.keys(its).sort(), Object.keys(base).sort(), l); for (const k of Object.keys(base)) { assert.equal(holes(its[k]), holes(base[k]), `${l} ${k}`); assert.doesNotMatch(its[k], /—/); } }
});
