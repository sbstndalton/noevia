'use strict';
// Tasks in the new front end (src/v2/next/tasks/) against the made-up server: his order of things, only what is true, and what isn't there yet says so and is no button. What a task does is
// tested with today's look (v2-novie-tasks.test.cjs); both use the same store, question, box and card. No network, made-up words only.
const test = require('node:test');
const assert = require('node:assert/strict');
const { startServer, withDom } = require('./v2-dom-harness.cjs');
const { madeUp, tick } = require('../../qa/made-up-tab.cjs');

let server;
test.before(async () => { server = await startServer(); });
test.after(async () => { await server.close(); });
const TITLE = 'Frost plan for the balcony';
const PLANS = [{ id: 's1', kind: 'brief', title: 'Morning brief', prompt: '', rule: 'r', timezone: 'UTC', enabled: true, description: 'Every day at 7' }, { id: 's2', kind: 'task', title: 'Water the basil', prompt: 'x', rule: 'r', timezone: 'UTC', enabled: false, description: 'On Mondays' }];
/** `plans`: null is a server without schedules, 'broken' one that fails. */
const answers = (plans, asked = []) => ({ handler: (p, method = 'GET') => {
  if (!p.startsWith('/api/agents/')) return undefined;
  asked.push(`${method} ${p}`);
  if (plans === 'broken') return new Response('{}', { status: 500, headers: { 'content-type': 'application/json' } });
  if (p === '/api/agents/schedules' && method === 'GET') return plans ? { schedules: plans } : new Response('{}', { status: 404 });
  const [, id, act] = /schedules\/([^/]+)(?:\/(\w+))?$/.exec(p) ?? [];
  if (act === 'parse' || id === 'parse') return { parsed: { kind: 'task', rule: 'r9', timezone: 'UTC', description: 'On Fridays at 9', task: 'Tidy up', confirm: 'Every Friday at 9: Tidy up' } };
  const it = plans.find((x) => x.id === id);
  if (it && act) { it.enabled = act === 'resume'; return { schedule: it }; }
  if (it) { plans.splice(plans.indexOf(it), 1); return {}; }
  if (p === '/api/agents/schedules') { const s = { ...PLANS[1], id: 's9', title: 'Tidy up', enabled: true }; plans.push(s); return { schedule: s }; }
  return { runId: 'r1' };
} });
const settle = async (d, n = 60) => { await d.act(async () => { await tick(n); }); };
async function show(d, m, id, tab = null) {
  const { NovieTab } = await d.ssr('/src/v2/data/novie-tab.ts'), { NextTasks } = await d.ssr('/src/v2/next/tasks/NextTasks.tsx'), its = tab ?? new NovieTab('u1', m.deps);
  if (!tab) { await its.open(); await tick(20); }
  await d.mount(d.React.createElement(NextTasks, { key: id ?? 'all', tab: its, id })); await settle(d);
  return its;
}
const press = async (d, el) => { await d.click(el); await settle(d); };

test('all tasks: how many need him first and large, the groups in his order, upright bars beside words, and the box adds one and stays', async () => {
  await withDom(server, answers([...PLANS]), async (d) => {
    const m = madeUp(), { hers } = m; for (const x of ['Shelf', 'Old photos', 'Water plan', 'Folders', TITLE]) m.its.add(x); hers.is('Shelf', 'done', { result: 'It stands.' }); hers.ends('Old photos', 'Forty are sorted.'); hers.is('Water plan', 'failed', { why: 'model' }); hers.is('Folders', 'waiting', { why: 'asleep' }); hers.asks(TITLE, 'Which one first?', ['Lemon']);
    const tab = await show(d, m); assert.equal(d.q('.nxt-list .nxt-big').textContent, '1 needs you'); assert.ok(!d.q('.nxt-list h1'), 'the page has one h1, and that is its name');
    const rolls = d.q('[data-sky-scroll]'), room = d.q('[data-sky-stage]'); assert.equal(rolls.firstElementChild.firstElementChild, room, 'the planet has the first row'); assert.equal(room.getAttribute('aria-hidden'), 'true'); assert.equal(room.textContent, '');
    assert.deepEqual(d.qa('[data-sky-floor]').map((x) => x.dataset.taskBox), ['new']);
    assert.deepEqual(d.qa('[data-task-group]').map((g) => g.dataset.taskGroup), ['needs_you', 'ready', 'waiting', 'failed', 'schedule', 'done']); assert.match(d.q('[data-task-group=waiting]').textContent, /hasn’t begun.*asleep/); assert.match(d.q('.nx-subtitle').textContent, /No task is running\./);
    hers.is('Shelf', 'working'); await d.act(async () => { await tab.open(); await tick(40); }); assert.match(d.q('.nx-subtitle').textContent, /^She is on 1\.$/);
    hers.is('Shelf', 'done', { result: 'It stands.' }); await d.act(async () => { await tab.open(); await tick(40); }); assert.match(d.q('.nx-subtitle').textContent, /No task is running\./);
    for (const r of d.qa('[data-task]')) { assert.ok(r.querySelector('.nx-mark')); assert.ok(r.querySelector('small').textContent.trim(), 'a word beside each bar'); }
    // What isn't there is left out. That there is no waiting line he hears when he tries a second one, beside the refusal.
    assert.doesNotMatch(d.w.document.body.textContent, /Not there yet/); assert.ok(!d.q('[data-task-no-line]')); await d.setValue(d.q('textarea'), 'A second one'); await press(d, d.q('[data-task-send]')); assert.equal(d.q('[data-task-why]').dataset.taskWhy, 'one_at_a_time'); assert.match(d.q('[data-task-no-line]').textContent, /no waiting line yet/); assert.equal(d.q('textarea').value, 'A second one', 'his words stay');
    // One at a time: she has to be done with the one she hasn't begun yet.
    hers.ends('Folders', 'x'); await d.act(async () => { await tab.open(); await tick(40); });
    const sends = d.q('[data-task-send]'); assert.equal(sends.textContent, 'Send', 'in words, as in Chat'); assert.ok(sends.closest('.nx-box[data-sky-glass=thick]')); await d.setValue(d.q('textarea'), 'A packing list'); await press(d, d.q('[data-task-send]')); assert.equal(m.tasks().at(-1).title, 'A packing list'); assert.ok(d.q('.nxt-list')); assert.ok(d.qa('[data-task]').some((r) => /A packing list/.test(r.textContent))); tab.close();
  });
  await withDom(server, answers(null), async (d) => { const m = madeUp(); await show(d, m); assert.equal(d.q('.nxt-list .nxt-big').textContent, 'Nothing needs you'); assert.ok(d.q('[data-task-none]')); assert.ok(!d.q('[data-task-group=schedule]'), 'no schedules on this server: no such group'); });
});

test('one task: which of how many and Next, its question first, "You find out" sends just that, and what the server can\'t do says so', async () => {
  await withDom(server, answers(null), async (d) => {
    const m = madeUp(), one = m.its.add(TITLE), two = m.its.add('Water plan'); m.hers.ends('Water plan', 'On Mondays.'); m.hers.asks(TITLE, 'Which one first?', ['Lemon', 'Basil', 'Mint'], 'I looked.');
    const tab = await show(d, m, one.task); assert.match(d.q('.nxt-top').textContent, /1 of 2/); assert.deepEqual(d.qa('[data-task-box]').map((x) => x.dataset.taskBox), [one.task], 'one box on the page, for the open task'); assert.equal(d.qa('[data-sky-floor]').length, 1); for (const x of ['scroll', 'stage']) { const its = d.qa(`[data-sky-${x}]`); assert.equal(its.length, 1, `one sky ${x}`); assert.ok(d.q('[data-next-task]').contains(its[0]), 'the sky goes by the open task, not by the list behind it'); } await press(d, d.q('[data-next-next]')); assert.equal(d.w.location.hash, `#/agents/our-tasks/${two.task}`); await press(d, d.q('[data-next-all]')); assert.equal(d.w.location.hash, '#/agents/our-tasks');
    const ask = d.q('[data-task-question]'); assert.equal(ask.querySelector('h2').textContent, 'Which one first?'); assert.equal(d.qa('[data-task-choice]').length, 3); assert.equal(ask.querySelector('.nx-his').querySelectorAll('[data-task-choice]').length, 0, 'his two stand apart from hers');
    assert.ok(ask.compareDocumentPosition(d.q('.nk-record')) & 4, 'the question before what was said'); await press(d, d.q('[data-next-his=findOut]')); assert.deepEqual(m.writes('answer').map((b) => [b.text, b.choice, b.question]), [['You find out', undefined, 1]]); assert.equal(m.posts.some((x) => x.p === '/approval'), false);
    assert.equal(d.q('[data-next-task]').dataset.state, 'working'); assert.doesNotMatch(d.w.document.body.textContent, /Not there yet/); const stop = d.q('[data-task-stop]'), later = d.q('[data-task-later]'); assert.equal(later.textContent, 'You can write once she is done.'); assert.ok(stop.compareDocumentPosition(later) & 4, 'under Stop'); assert.ok(!d.q('textarea'), 'no box that would do nothing'); assert.doesNotMatch(d.q('[data-next-task]').textContent, /\d of \d steps|step \d/i);
    m.hers.ends(TITLE, 'The lemon tree.'); await d.act(async () => { await tab.open(); await tick(40); }); assert.ok(!d.q('[data-task-later]')); await press(d, d.q('[data-task-done]')); assert.equal(d.q('[data-next-task]').dataset.state, 'done'); assert.doesNotMatch(d.w.document.body.textContent, /Not there yet/); tab.close();
  });
});

test('a fourth choice: none is a button; "Not yet" and "You find out" stand apart as his, go as his English words, and neither stands where she wants to run something', async () => {
  await withDom(server, answers(null), async (d) => {
    const m = madeUp(), one = m.its.add(TITLE); m.hers.asks(TITLE, 'Which season?', ['Spring', 'Summer', 'Fall', 'Winter']); const tab = await show(d, m, one.task), ask = d.q('[data-task-question]');
    assert.equal(ask.querySelectorAll('[data-task-choice]').length, 0); assert.deepEqual([...ask.querySelector('[data-task-choices=text]').children].map((x) => x.textContent), ['Spring', 'Summer', 'Fall', 'Winter']); assert.ok(d.q('[data-task-box] textarea'), 'his own words');
    const his = ask.querySelector('.nx-his'); assert.equal(his.getAttribute('aria-label'), 'Your answer'); assert.deepEqual([...his.querySelectorAll('button')].map((b) => b.dataset.nextHis), ['notYet', 'findOut']);
    await press(d, d.q('[data-next-his=notYet]')); assert.deepEqual(m.writes('answer').map((b) => [b.text, b.choice, b.question]), [['Not yet', undefined, 1]]); assert.ok(!d.q('[data-task-question]'), 'answered: it is gone');
    m.ask({ run: 'r_1', request: 'a_1', generation: 1, command: 'rm -r made-up', reason: 'deletes a folder', choices: ['once', 'deny'], expires: new Date(Date.now() + 200_000).toISOString(), task: one.task }); m.hers.wantsToRun(TITLE);
    await d.act(async () => { await tab.open(); await tick(40); }); assert.ok(d.q('[data-novie-ask]')); assert.equal(d.qa('[data-next-his], [data-task-choice], [data-task-question]').length, 0); tab.close();
  });
  const { HIS_WORDS } = await server.ssrLoadModule('/src/v2/next/HisAnswer.tsx'); assert.deepEqual({ ...HIS_WORDS }, { notYet: 'Not yet', findOut: 'You find out' });
});

test('the dots are soft behind every card, also behind her question; and a mere step gives no notice, no number and no sound', async () => {
  await withDom(server, answers([...PLANS]), async (d) => {
    const m = madeUp(); for (const x of ['Shelf', 'Photos', TITLE]) m.its.add(x); m.hers.ends('Photos', 'Sorted.'); m.hers.asks(TITLE, 'Which one?', ['Lemon']); let rang = 0; d.w.Notification = class { constructor() { rang += 1; } }; d.w.Audio = class { play() { rang += 1; } };
    const tab = await show(d, m); assert.ok(d.q('[data-task-group=ready] [data-sky-glass]')); assert.ok(d.q('[data-task-group=needs_you] [data-sky-glass]')); const before = m.told.at(-1), lines = tab.snapshot().lines.length;
    m.hers.is('Shelf', 'working', { since: Date.now() - 90_000 }); await d.act(async () => { await tab.open(); await tick(40); }); assert.deepEqual(m.told.at(-1), before, 'the number in the menu stays'); assert.equal(tab.snapshot().lines.length, lines, 'nothing in Our talk'); assert.equal(rang, 0); tab.close();
  });
});

test('beside the talk: the same list, without a box, without a second first heading and without anything for the sky; a press opens the task', async () => {
  await withDom(server, answers([...PLANS]), async (d) => {
    const m = madeUp(), one = m.its.add(TITLE); m.hers.asks(TITLE, 'Which one?', ['Lemon']); const { NovieTab } = await d.ssr('/src/v2/data/novie-tab.ts'), { TasksBeside } = await d.ssr('/src/v2/next/tasks/NextTasks.tsx'), tab = new NovieTab('u1', m.deps); await tab.open(); await tick(20);
    await d.mount(d.React.createElement(TasksBeside, { tab })); await settle(d); assert.equal(d.q('[data-next-beside] h2').textContent, 'Tasks', 'only its name'); assert.equal(d.qa('h1, textarea, input, [data-task-seeks], [data-task-repeats], [data-next-count], .nxt-sub, [data-sky-scroll], [data-sky-stage], [data-sky-floor], [data-task-group=schedule]').length, 0);
    await press(d, d.q(`[data-task="${one.task}"]`)); assert.equal(d.w.location.hash, `#/agents/our-tasks/${one.task}`);
    m.line.cut = 'before'; await d.act(async () => { await m.later(); }); await settle(d); assert.match(d.q('[data-next-beside] [data-task-lost]').textContent, /Can’t reach Novie right now/, 'an old list says that it is one'); m.line.cut = null; await d.act(async () => { await tab.open(); await tick(40); }); m.lock(); await d.act(async () => { await tab.open(); await tick(40); }); assert.ok(!d.q('[data-next-beside]'), 'locked: nothing of it'); tab.close();
  });
});

test('Search opens its field and closes it again, with nothing left out; Repeat a task leads to the line that adds one, and is not there without schedules', async () => {
  await withDom(server, answers([...PLANS]), async (d) => {
    const m = madeUp(); m.its.add(TITLE); m.its.add('Water plan'); const tab = await show(d, m), chip = d.q('[data-task-seeks]'); assert.ok(!d.q('[data-task-search]')); assert.equal(chip.getAttribute('aria-expanded'), 'false');
    await press(d, chip); assert.equal(d.w.document.activeElement, d.q('[data-task-search]')); await d.setValue(d.q('[data-task-search]'), 'water'); assert.equal(d.qa('[data-task]').length, 1); await press(d, chip); assert.ok(!d.q('[data-task-search]')); assert.equal(d.qa('[data-task]').length, 2);
    d.w.Element.prototype.scrollIntoView = () => undefined; await press(d, d.q('[data-task-repeats]')); assert.equal(d.w.document.activeElement, d.q('[data-schedule-new]')); tab.close();
  });
  await withDom(server, answers(null), async (d) => { const m = madeUp(), tab = await show(d, m); assert.equal(d.qa('[data-task-repeats], [data-task-seeks]').length, 0); tab.close(); });
});

test('put off by her: a group of its own without a light or a number, her words once, "Ask again" and Done, and no word of it in the box of the browser', async () => {
  await withDom(server, answers(null), async (d) => {
    const m = madeUp(), one = m.its.add(TITLE), why = 'PUTOFF4412 the oven is busy'; m.hers.putsOff(TITLE, why, 'I looked at it.');
    const tab = await show(d, m); assert.deepEqual(d.qa('[data-task-group]').map((g) => g.dataset.taskGroup), ['put_off']); assert.equal(d.q('.nxt-list .nxt-big').textContent, 'Nothing needs you'); assert.equal(d.q('[data-task-group=put_off] .nx-mark').dataset.state, 'waiting', 'no light'); assert.match(d.q('[data-task]').textContent, /PUTOFF4412/);
    await press(d, d.q('[data-task]')); await show(d, m, one.task, tab); assert.match(d.q('[data-task-stands]').textContent, /Put off by Novie/); assert.equal(d.q('[data-task-put-off]').textContent, why); assert.doesNotMatch(d.q('[data-next-task]').textContent, /TASK-NOT-NOW/); assert.match(d.q('.nk-record').textContent, /I looked at it\./);
    assert.ok(!d.q('[data-task-retry]') && !d.q('[data-task-stop]') && d.q('[data-task-done]') && d.q('[data-task-box] textarea')); assert.doesNotMatch(JSON.stringify({ ...d.w.localStorage }), /PUTOFF4412/);
    await press(d, d.q('[data-task-ask-again]')); assert.equal(m.writes('retry').length, 1); assert.equal(d.q('[data-next-task]').dataset.state, 'working'); assert.ok(!d.q('[data-task-put-off]')); tab.close();
  });
});

test('F: a command of this task stands here with the same guarded card, and nothing else here could answer it', async () => {
  await withDom(server, answers(null), async (d) => {
    const m = madeUp(), one = m.its.add(TITLE), two = m.its.add('Water plan'); m.hers.ends('Water plan', 'x'); m.hers.wantsToRun(TITLE); m.ask({ run: 'r_1', request: 'a_1', generation: 1, command: 'rm -r made-up', reason: '', choices: ['once', 'deny'], expires: new Date(Date.now() + 200_000).toISOString(), task: one.task });
    const tab = await show(d, m, two.task); assert.ok(!d.q('[data-novie-ask]')); await show(d, m, one.task, tab); assert.match(d.q('[data-novie-ask]').textContent, /rm -r made-up/); assert.equal(d.qa('[data-task-question], textarea').length, 0); await d.waitFor(() => !d.q('[data-novie-deny]').disabled, { what: 'Deny' });
    // The clothes and the room of the talk: it stands below what scrolls, which keeps its own words; and the Stop beside it is this task's.
    const ask = d.q('[data-novie-ask]'), foot = ask.parentElement; assert.ok(ask.classList.contains('nt-docked') && foot.matches('.nt > .nt-foot-run')); assert.ok(foot.parentElement.querySelector('.nt-scroll [data-task-stands]')); assert.equal(d.qa('[data-next-his], [data-task-box]').length, 0);
    const stops = []; tab.stop = async () => { stops.push('talk'); return true; }; tab.tasks.stop = (id) => { stops.push(id); }; await press(d, d.q('.nxc-stop')); assert.deepEqual(stops, [one.task]); assert.equal(d.qa('[data-task-stop], .nxc-stop').length, 1, 'one Stop'); await d.act(async () => { tab.tasks.set({ why: { [one.task]: 'stop' } }); await tick(5); }); assert.match(ask.querySelector('[data-novie-stop-why]').textContent, /She may still be working on this/, 'a Stop that did not get through is said where he pressed it'); assert.equal(m.posts.filter((x) => x.p === '/approval').length, 0, 'it answers nothing');
    await press(d, d.q('[data-novie-deny]')); assert.equal(m.posts.find((x) => x.p === '/approval').b.task, one.task); tab.close();
  });
});

test('locked, out of reach, not kept here: each its own words, never "nothing needs you"', async () => {
  await withDom(server, answers(null), async (d) => {
    const m = madeUp(); m.its.add(TITLE); const tab = await show(d, m); m.line.cut = 'before'; await d.act(async () => { await m.later(); }); await settle(d); assert.match(d.q('.nxt-list .nxt-big').textContent, /Can’t tell right now/); assert.equal(d.qa('[data-task]').length, 1, 'what was known stays'); m.line.cut = null;
    m.lock(); await d.act(async () => { await tab.open(); await tick(40); }); assert.ok(!d.q('[data-next-tasks]'), 'locked the frame stands in front'); assert.doesNotMatch(d.w.document.body.textContent, /Frost|Nothing needs you/); m.unlock(); m.its.on = false; await d.act(async () => { await tab.open(); await tick(40); }); assert.equal(d.q('[data-next-tasks]').dataset.nextTasks, 'off');
    // It stands where the list would, under the same picture, and in no card of its own.
    const page = d.q('.nxt-board-page'); assert.ok(page.firstElementChild.matches('[data-sky-stage]')); assert.equal(page.querySelector('.nxt-big').textContent, 'Tasks'); assert.ok(page.contains(d.q('[data-next-tasks=off]'))); assert.equal(d.qa('.nx-empty, .nx-unknown').length, 0); tab.close();
  });
});

test('on a schedule: said whose they are; pause, resume, remove only after a second press, a new one is shown back before it is made, and a failure is no empty list', async () => {
  await withDom(server, answers([...PLANS.map((x) => ({ ...x }))]), async (d) => {
    const m = madeUp(), tab = await show(d, m), at = (id) => d.q(`[data-schedule=${id}]`), group = () => d.q('[data-task-group=schedule]'); assert.match(group().textContent, /Noevia’s own agent, not with Novie/); assert.match(at('s2').textContent, /On Mondays · Paused/); assert.ok(!at('s2').querySelector('[data-schedule-now]'), 'only the brief can run now');
    await press(d, at('s2').querySelector('[data-schedule-switch]')); assert.doesNotMatch(at('s2').textContent, /Paused/); await press(d, at('s2').querySelector('[data-schedule-remove]')); assert.ok(at('s2'), 'one press removes nothing'); await press(d, at('s2').querySelector('[data-schedule-remove=sure]')); assert.ok(!at('s2'));
    await press(d, at('s1').querySelector('[data-schedule-now]')); assert.match(group().textContent, /It has started/); await d.setValue(group().querySelector('input'), 'tidy up on fridays'); await press(d, d.q('[data-schedule-ask]')); assert.match(d.q('[data-schedule-offer]').textContent, /Every Friday at 9: Tidy up/); assert.ok(!at('s9')); await press(d, d.q('[data-schedule-make]')); await d.waitFor(() => at('s9'), { what: `the new one: ${group().textContent}` }); tab.close();
  });
  await withDom(server, answers('broken'), async (d) => { const m = madeUp(), tab = await show(d, m); assert.match(d.q('[data-schedules-lost]').textContent, /can’t be loaded/); tab.close(); });
});

test('the lights on the other pages: the same as on this one, no word of a task in them, the last ones stay still while nobody can say, and none for somebody else', async () => {
  await withDom(server, answers(null), async (d) => {
    const m = madeUp(), { useFillTaskLights, skyOf } = await d.ssr('/src/v2/next/tasks/lights.ts'), { getTaskLights } = await d.ssr('/src/v2/lib/dots/task-lights.ts'), { NovieTab } = await d.ssr('/src/v2/data/novie-tab.ts'), tab = new NovieTab('u1', m.deps);
    const a = m.its.add(TITLE).task, b = m.its.add('Water plan').task; m.hers.ends('Water plan', 'On Mondays.'); m.hers.is(TITLE, 'waiting'); await tab.open(); await tick(20); let there = true;
    const Fills = () => { useFillTaskLights(tab.tasks); return null; }, draw = () => d.mount(there ? d.React.createElement(Fills) : null), look = async () => { await d.act(async () => { await tab.open(); await tick(40); }); };
    await draw(); await settle(d); assert.deepEqual(getTaskLights(), { tasks: [{ id: b, state: 'ready' }], known: true, done: [] }, 'not begun yet: no light');
    m.hers.is(TITLE, 'working'); await look(); const both = getTaskLights(), s = tab.tasks.snapshot(), page = skyOf(true, s); assert.deepEqual(both, { tasks: page.tasks, known: page.known, done: [] }); assert.deepEqual(both.tasks.map((x) => x.id).sort(), [a, b].sort()); assert.doesNotMatch(JSON.stringify(both), /Frost|Water|Mondays/);
    m.hers.is(TITLE, 'checking'); await look(); assert.deepEqual(getTaskLights(), { tasks: both.tasks, known: false, done: [] }, 'being checked: as it was, and still'); m.hers.is(TITLE, 'working'); await look(); assert.equal(getTaskLights().known, true);
    m.lock(); await look(); assert.deepEqual(getTaskLights(), { tasks: both.tasks, known: false, done: [] }); there = false; await draw(); await settle(d); assert.deepEqual(getTaskLights(), { tasks: [], known: false, done: [] }); tab.close();
  });
});

test('the lights: white only for one she has begun, none for one that is checked or that only a helper is at, "completed" only by his press, and nobody knows is no empty list', async () => {
  await withDom(server, {}, async (d) => {
    const { taskLights } = await d.ssr('/src/v2/next/tasks/lights.ts'), row = (task, state) => ({ task, state });
    assert.deepEqual(taskLights([row('a', 'working'), row('b', 'needs_you'), row('c', 'ready'), row('d', 'waiting'), row('e', 'failed'), row('f', 'unclear'), row('g', 'unknown'), row('h', 'done'), row('i', 'stopped')]), { tasks: [{ id: 'a', state: 'working' }, { id: 'b', state: 'needs' }, { id: 'c', state: 'ready' }], completed: ['h'] });
    assert.deepEqual(taskLights([row('a', 'checking'), { ...row('b', 'working'), why: 'helpers' }]), { tasks: [], completed: [] }); assert.equal(taskLights(null), null); assert.deepEqual(taskLights([]), { tasks: [], completed: [] });
  });
});
