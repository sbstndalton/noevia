'use strict';
// His tasks for Novie (src/v2/data/novie-tasks.ts, surfaces/NovieTasks.tsx, OurTasks.tsx) against a made-up server (qa/made-up-tasks.cjs): what the server says is what stands there, each
// thing he does counts once, and nothing is said that nobody knows. C, E and F are the conditions of the same letters. No network, made-up words only.
const test = require('node:test');
const assert = require('node:assert/strict');
const crypto = require('node:crypto');
const path = require('node:path');
const { startServer, withDom } = require('./v2-dom-harness.cjs');
const { HEAD, FOOT } = require('../../qa/made-up-tasks.cjs');
const { madeUp, tick } = require('../../qa/made-up-tab.cjs');

let server;
test.before(async () => { server = await startServer(); });
test.after(async () => { await server.close(); });
const TITLE = 'Frost plan for the balcony';

async function hersTab(d, m, user = 'u1') {
  const { NovieTab } = await d.ssr('/src/v2/data/novie-tab.ts'), tab = new NovieTab(user, m.deps);
  await tab.open(); await tick(20);
  return tab;
}
const settle = async (d, n = 40) => { await d.act(async () => { await tick(n); }); };
const look = async (d, tab, n = 40) => { await d.act(async () => { await tab.open(); await tick(n); }); };
async function show(d, m, part, props = {}, tab = null) {
  const its = tab ?? await hersTab(d, m), all = await d.ssr(part === 'OurTasks' ? '/src/v2/surfaces/OurTasks.tsx' : '/src/v2/surfaces/NovieTasks.tsx');
  await d.mount(d.React.createElement(all[part], { tab: its, ...props })); await settle(d);
  return its;
}
const press = async (d, el) => { await d.click(el); await settle(d); };
const box = (d) => d.q('[data-task-box] textarea'), send = async (d, words) => { await d.setValue(box(d), words); await press(d, d.q('[data-task-send]')); };
const store = (d) => d.w.localStorage.getItem('noevia.v2.novieTasks.u1:t1');

test('the list: each state in its group, a question whole, and one count that is the server\'s', async () => {
  await withDom(server, {}, async (d) => {
    const m = madeUp(), { hers } = m; for (const x of ['Shelf', 'Radio', 'Book list', 'Old photos', 'Boats', 'Name the folders', TITLE]) m.its.add(x);
    hers.is('Shelf', 'done', { result: 'The shelf stands.' }); hers.is('Radio', 'stopped'); hers.is('Book list', 'failed', { why: 'model' }); hers.ends('Old photos', 'Forty of them are sorted.'); hers.is('Boats', 'unclear'); hers.asks(TITLE, `Which one first? ${'It is long. '.repeat(20)}Really?`, ['Lemon', 'Basil']);
    await show(d, m, 'NovieTasks');
    assert.deepEqual(d.qa('[data-task-group]').map((g) => [g.dataset.taskGroup, g.querySelectorAll('[data-task]').length]), [['needs_you', 1], ['ready', 1], ['working', 1], ['failed', 3], ['done', 0]], 'the last one is folded');
    const row = (title) => d.qa('[data-task]').find((r) => r.textContent.includes(title));
    assert.match(row(TITLE).querySelector('.nk-next').textContent, /Really\?$/); assert.ok(row(TITLE).querySelector('.nk-next').hasAttribute('data-whole'), 'a question is never cut');
    assert.match(row('Book list').textContent, /Her model didn’t answer/); assert.match(row('Boats').textContent, /Nobody can say how this ended.*Not clear how it ended/); assert.match(row('Radio').textContent, /Stopped/); assert.match(row('Old photos').textContent, /Forty of them/);
    assert.deepEqual(m.told.at(-1), { on: true, count: 1 }, 'how many wait for his answer');
    await press(d, d.q('[data-task-group=done] button')); assert.match(row('Shelf').textContent, /The shelf stands\./);
    await d.setValue(d.q('[data-task-search]'), 'shelf stands'); await settle(d); assert.deepEqual(d.qa('[data-task] .nk-title').map((x) => x.textContent), ['Shelf']);
  });
});

test('his checks: added it works, her question stands on it, his answer sets it working, it ends "ready", and only he marks it done', async () => {
  await withDom(server, {}, async (d) => {
    const m = madeUp(); let tab = await show(d, m, 'NovieTasks'); assert.ok(d.q('[data-task-none]'));
    await send(d, 'Make a packing list'); const { task: id } = m.tasks()[0]; assert.equal(d.q('[data-task]').dataset.state, 'working'); assert.equal(box(d).value, '');
    m.hers.asks(id, 'Cold or warm weather?', ['Cold', 'Warm'], 'Two ways.'); await look(d, tab); assert.match(d.q('[data-task-group=needs_you]').textContent, /Cold or warm weather\?/);
    await show(d, m, 'NovieTask', { id }, tab); assert.equal(d.q('[data-task-question] .nk-words').textContent, 'Cold or warm weather?'); assert.deepEqual(d.qa('[data-task-choice]').map((b) => b.textContent), ['Cold', 'Warm']);
    assert.match(d.q('.nk-record').textContent, /Two ways\./); assert.doesNotMatch(d.q('.nk-one').textContent, /TASK-QUESTION/, 'her question stands once'); assert.ok(!d.q('[data-task-done]'));
    await press(d, d.q('[data-task-choice="0"]')); assert.deepEqual(m.writes('answer').map(({ write: _, ...b }) => b), [{ act: 'answer', task: id, question: 1, choice: 0 }]); assert.equal(d.q('[data-novie-task]').dataset.state, 'working'); assert.ok(d.q('[data-task-chat-waits]'), 'his talk waits, and it says so');
    m.hers.ends(id, 'A coat and a hat.'); await look(d, tab); assert.equal(d.q('[data-novie-task]').dataset.state, 'ready'); assert.match(d.q('.nk-record').textContent, /A coat and a hat\./); assert.equal(m.writes('done').length, 0, 'never by itself');
    await press(d, d.q('[data-task-done]')); assert.equal(d.q('[data-novie-task]').dataset.state, 'done'); assert.equal(d.qa('[data-task-stop], [data-task-retry], [data-task-done], [data-task-box]').length, 0); tab.close();
  });
});

test('E: what went along with his words can be opened, letter for letter, for each message, and nothing of it stands in the talk of the task', async () => {
  await withDom(server, {}, async (d) => {
    const m = madeUp(), { task: id } = m.its.add(TITLE); m.hers.ends(TITLE, 'Done so.'); const tab = await show(d, m, 'NovieTask', { id }); await send(d, 'And the basil?');
    const fold = d.q('[data-task-along]'), list = fold.querySelector('ol'); assert.equal(fold.querySelector('button').getAttribute('aria-expanded'), 'false'); assert.equal(list.hidden, true); assert.doesNotMatch(d.q('.nk-record').textContent, /Noevia/);
    await press(d, fold.querySelector('button')); assert.equal(list.hidden, false); assert.deepEqual([...list.children].map((x) => x.textContent), [TITLE, 'And the basil?'].map((w) => `${HEAD(id)}${w}${FOOT}`)); tab.close();
  });
});

test('the task is open and its talk can\'t be read this time: the old one stays, that is said, a question and an answer stand there all the same, and the next look brings the talk', async () => {
  await withDom(server, {}, async (d) => {
    const m = madeUp(), { task: id } = m.its.add(TITLE), four = ['Spring', 'Summer', 'Fall', 'Winter']; m.hers.asks(TITLE, 'Which one first?', ['Lemon', 'Basil']); const tab = await show(d, m, 'NovieTask', { id }), look = () => d.act(async () => { await m.later(); await tick(40); }); await send(d, 'Lemon');
    m.its.reads = false; m.hers.asks(TITLE, 'Which season?', four); await look(); assert.equal(d.q('[data-novie-task]').dataset.state, 'needs_you'); assert.match(d.q('[data-task-stale]').textContent, /Still trying/);
    const q = d.q('[data-task-question]'); assert.equal(q.querySelector('.nk-words').textContent, `Which season?\n- ${four.join('\n- ')}`); assert.equal(q.querySelectorAll('button').length, 0); assert.doesNotMatch(d.q('.nk-record').textContent, /Which season/);
    m.its.reads = true; await look(); assert.ok(!d.q('[data-task-stale]')); assert.match([...d.q('.nk-record').children].at(-1).textContent, /TASK-QUESTION: Which season\?\n- Spring/); assert.doesNotMatch(d.q('[data-task-question]').textContent, /Winter/, 'once is enough');
    await send(d, 'Winter'); m.its.reads = false; m.hers.ends(TITLE, 'A trip in the snow.'); await look(); assert.equal(d.q('[data-novie-task]').dataset.state, 'ready'); assert.ok(d.q('[data-task-stale]')); assert.doesNotMatch(d.q('.nk-record').textContent, /in the snow/);
    m.its.reads = true; await look(); assert.ok(!d.q('[data-task-stale]')); assert.match(d.q('.nk-record').textContent, /A trip in the snow/); tab.close();
  });
});

test('C: her question is text and nothing else, and a press on a choice is an answer to that one question', async () => {
  await withDom(server, {}, async (d) => {
    const m = madeUp(), { task: id } = m.its.add(TITLE), bad = '<a href="https://elsewhere.invalid">Pay</a> [x](https://elsewhere.invalid) https://elsewhere.invalid'; m.hers.asks(TITLE, bad, ['<b>Yes</b>', 'No']);
    const tab = await show(d, m, 'NovieTask', { id }), q = d.q('[data-task-question]'); assert.equal(q.querySelector('.nk-words').textContent, bad); assert.equal(q.querySelectorAll('a, b, img, iframe').length, 0); assert.equal(q.querySelector('[data-task-choice="0"]').textContent, '<b>Yes</b>');
    assert.equal(d.qa('[data-novie-allow], [data-novie-ask]').length, 0);
    // She has asked something else meanwhile, and this page doesn't know: the press is for the old one, and counts nothing.
    m.hers.is(TITLE, 'working'); m.tasks()[0].round = 2; m.hers.asks(TITLE, 'Something else?', ['Yes', 'No']); await press(d, q.querySelector('[data-task-choice="1"]')); assert.equal(m.tasks()[0].state, 'needs_you'); assert.match(d.q('[data-task-why]').textContent, /isn’t possible any more/); assert.match(d.q('[data-task-question]').textContent, /Something else\?/);
    assert.equal(m.posts.some((x) => x.p === '/approval'), false); tab.close();
  });
});

test('what she says before her question stands there whole, however long it is', async () => {
  await withDom(server, {}, async (d) => { const m = madeUp(), { task: id } = m.its.add(TITLE); m.hers.asks(TITLE, 'Which one?', ['Lemon'], `${'It is a long reason. '.repeat(45)}And this is why.`); const tab = await show(d, m, 'NovieTask', { id }); assert.match(d.q('.nk-record').textContent, /And this is why\./); assert.doesNotMatch(d.q('.nk-record').textContent, /TASK-QUESTION|Which one/); tab.close(); });
});

test('while only a helper is at it the page says that, and neither that his talk waits nor a Stop', async () => {
  await withDom(server, {}, async (d) => { const m = madeUp(), { task: id } = m.its.add(TITLE), tab = await show(d, m, 'NovieTask', { id }); assert.ok(d.q('[data-task-chat-waits]')); m.hers.is(TITLE, 'working', { why: 'helpers', can: { reply: false, stop: false, retry: false, done: false } }); await look(d, tab); assert.match(d.q('[data-task-line]').textContent, /a helper is still at it/); assert.ok(!d.q('[data-task-chat-waits]')); assert.ok(!d.q('[data-task-stop]')); tab.close(); });
});

test('C: up to three choices are buttons, letter for letter; with a fourth none is, her words stand there as she wrote them, and what he writes is sent as his words', async () => {
  await withDom(server, {}, async (d) => {
    const m = madeUp(), { task: id } = m.its.add(TITLE), three = ['Spring, early', '“Summer”', 'Fall']; m.hers.asks(TITLE, 'Which season?', three); const tab = await show(d, m, 'NovieTask', { id });
    assert.deepEqual(d.qa('[data-task-choice]').map((b) => b.textContent), three); assert.ok(box(d), 'his own words are possible, too');
    m.hers.asks(TITLE, 'Which season?', ['Spring', 'Summer', 'Fall', 'Winter'], 'It is a long trip.'); await look(d, tab);
    assert.equal(d.q('[data-task-question]').querySelectorAll('button').length, 0); assert.equal([...d.q('.nk-record').children].at(-1).querySelector('.nk-words').textContent, 'It is a long trip.\n\nTASK-QUESTION: Which season?\n- Spring\n- Summer\n- Fall\n- Winter');
    await send(d, 'Winter'); assert.deepEqual(m.writes('answer').map((b) => [b.text, b.choice]), [['Winter', undefined]]); assert.ok(!d.q('[data-task-question]'), 'answered: it is gone'); tab.close();
  });
  // Her talk can't be read just now: the question and every choice stand here all the same, and none is a button.
  await withDom(server, {}, async (d) => {
    const m = madeUp(), { task: id } = m.its.add(TITLE); m.its.reads = false; m.hers.asks(TITLE, 'Which season?', ['Spring', 'Summer', 'Fall', 'Winter']); const tab = await show(d, m, 'NovieTask', { id }), q = d.q('[data-task-question]');
    assert.equal(q.querySelector('.nk-words').textContent, 'Which season?\n- Spring\n- Summer\n- Fall\n- Winter'); assert.equal(q.querySelectorAll('button').length, 0); assert.ok(box(d)); tab.close();
  });
});

const COMMAND = (task) => ({ run: 'r_1', request: 'a_1', generation: 1, command: 'rm -r made-up', reason: 'deletes a folder', choices: ['once', 'deny'], expires: new Date(Date.now() + 200_000).toISOString(), ...(task ? { task } : {}) });
test('F: a command in a task is asked on the page of that task, with the card and the guard of her talk, and answered for that task alone', async () => {
  await withDom(server, {}, async (d) => {
    const m = madeUp(), one = m.its.add(TITLE), two = m.its.add('Water plan'); m.hers.ends('Water plan', 'x'); m.hers.wantsToRun(TITLE); m.ask(COMMAND(one.task));
    const tab = await hersTab(d, m), card = () => d.q('[data-novie-ask]'); assert.equal(tab.snapshot().card.task, one.task);
    // Neither in the list, nor on another task, nor in her open talk.
    await show(d, m, 'NovieTasks', {}, tab); assert.ok(!card()); assert.match(d.q('[data-task-group=needs_you]').textContent, /She wants to run a command/);
    await show(d, m, 'NovieTask', { id: two.task }, tab); assert.ok(!card());
    const { NovieChat } = await d.ssr('/src/v2/surfaces/NovieChat.tsx'); await d.mount(d.React.createElement(NovieChat, { tab })); await settle(d); assert.ok(!card(), 'not in Our talk');
    await show(d, m, 'NovieTask', { id: one.task }, tab); assert.match(card().textContent, /rm -r made-up/); assert.equal(d.qa('[data-task-question], [data-task-choice]').length, 0, 'it is no question of the task'); assert.ok(!d.q('textarea'), 'and no words answer it');
    await d.waitFor(() => !d.q('[data-novie-deny]').disabled, { what: 'Deny' }); await press(d, d.q('[data-novie-deny]'));
    const said = m.posts.filter((x) => x.p === '/approval'); assert.deepEqual(said.map((x) => x.b), [{ step: 'answer', run: 'r_1', request: 'a_1', generation: 1, choice: 'deny', task: one.task }]); assert.ok(!card()); assert.equal(tab.snapshot().lines.length, 0, 'no line of it in Our talk'); tab.close();
  });
  // The other way round: what she asks in her talk stands on no task.
  await withDom(server, {}, async (d) => { const m = madeUp(), { task: id } = m.its.add(TITLE); m.ask(COMMAND()); const tab = await show(d, m, 'NovieTask', { id }); assert.equal(tab.snapshot().card.task, undefined); assert.ok(!d.q('[data-novie-ask]')); assert.equal(d.qa('[data-novie-allow]').length, 0); tab.close(); });
  // Where he has tasks switched off nothing of one is said.
  await withDom(server, {}, async (d) => { const m = madeUp(), { task: id } = m.its.add(TITLE); m.line.tries = false; m.ask(COMMAND(id)); const tab = await hersTab(d, m); assert.equal(tab.snapshot().card, null); tab.close(); });
});

test('F: a command in a task comes with the very next look at his tasks, and goes with one; a question of Our talk is left alone by it', async () => {
  await withDom(server, {}, async (d) => {
    const m = madeUp(), { task: id } = m.its.add(TITLE), tab = await show(d, m, 'NovieTask', { id }), look = () => d.act(async () => { await m.later(); }), card = () => tab.snapshot().card; assert.equal(card(), null);
    m.hers.wantsToRun(TITLE); m.ask(COMMAND(id)); await look(); assert.equal(card()?.task, id); assert.match(d.q('[data-novie-ask]').textContent, /rm -r made-up/);
    m.ask(null); m.hers.is(TITLE, 'working'); await look(); assert.equal(card(), null); assert.ok(!d.q('[data-novie-ask]'));
    // Its time is over: it doesn't come. Answered: it doesn't come back, though her door still names it.
    m.ask({ ...COMMAND(id), request: 'a_2', expires: new Date(Date.now() - 1000).toISOString() }); await look(); assert.equal(card(), null, 'over');
    const again = COMMAND(id); m.hers.wantsToRun(TITLE); m.ask(again); await look(); assert.equal(card()?.task, id); await d.waitFor(() => !d.q('[data-novie-deny]').disabled, { what: 'Deny' }); await press(d, d.q('[data-novie-deny]')); assert.equal(m.posts.filter((x) => x.p === '/approval').length, 1);
    m.ask(again); await look(); assert.equal(card(), null, 'answered'); assert.ok(!d.q('[data-novie-ask]')); m.ask(null);
    // In Our talk none of a task shows, however soon it is known.
    m.ask({ ...COMMAND(id), request: 'a_3', generation: 3 }); await look(); assert.equal(card()?.request, 'a_3'); const { NovieChat } = await d.ssr('/src/v2/surfaces/NovieChat.tsx'); await d.mount(d.React.createElement(NovieChat, { tab })); await settle(d); assert.equal(card()?.request, 'a_3'); assert.ok(!d.q('[data-novie-ask]'), 'not in Our talk');
    await show(d, m, 'NovieTask', { id }, tab); m.ask(null); await look(); assert.equal(card(), null);
    // Hers in Our talk: this look brings none, and takes none away.
    m.ask(COMMAND()); await look(); assert.equal(card(), null); m.ask({ ...COMMAND(), request: 'a_4' }); await d.act(async () => { await tab.open(); await tick(40); }); assert.equal(card()?.request, 'a_4'); m.ask(null); await look(); assert.equal(card()?.request, 'a_4'); tab.close();
  });
});

test('stopped after he had allowed something: it says since when that may have run, in the task and in the list, and only then', async () => {
  await withDom(server, {}, async (d) => {
    const m = madeUp(), { task: id } = m.its.add(TITLE), at = new Date(); at.setHours(5, 12, 0, 0); m.hers.is(TITLE, 'working', { allowed: at.getTime() }); const tab = await show(d, m, 'NovieTask', { id }); assert.doesNotMatch(d.q('[data-novie-task]').textContent, /may already have run/, 'she is still at it');
    m.hers.is(TITLE, 'stopped', { allowed: at.getTime() }); await look(d, tab); assert.match(d.q('[data-task-stands]').textContent, /Stopped/); assert.match(d.q('[data-task-line]').textContent, /^What you allowed at 0?5:12.* may already have run\.$/);
    await show(d, m, 'NovieTasks', {}, tab); assert.match(d.q(`[data-task="${id}"]`).textContent, /may already have run/);
    const before = new Date(at); before.setDate(before.getDate() - 1); m.hers.is(TITLE, 'stopped', { allowed: before.getTime() }); await look(d, tab); assert.match(d.q(`[data-task="${id}"]`).textContent, /What you allowed on .+ at 0?5:12.* may already have run/, 'from yesterday it says the day');
    for (const [state, more] of [['stopped', { allowed: null }], ['ready', { allowed: at.getTime(), result: 'x' }]]) { m.hers.is(TITLE, state, more); await look(d, tab); assert.doesNotMatch(d.q(`[data-task="${id}"]`).textContent, /may already have run/); } tab.close();
  });
});

test('the kind of her step: from the fixed list and only while she works; anything else is none', async () => {
  const { rowOf } = await server.ssrLoadModule('/src/v2/data/novie-tasks.ts'), row = (state, step) => rowOf({ task: '11111111-2222-4333-8444-555555555555', title: 'x', state, step })?.step;
  assert.equal(row('working', 'searching'), 'searching'); for (const no of ['diary', 'tool', 'juggling', 'constructor', '', null, 1, ['searching'], undefined]) assert.equal(row('working', no), null, String(no)); for (const state of ['waiting', 'ready', 'stopped', 'needs_you', 'odd']) assert.equal(row(state, 'searching'), null, state);
});

test('what a Stop did to her helpers: how many ended stays said, one that works only while that is known, and none only at a clear 0', async () => {
  await withDom(server, {}, async (d) => {
    const m = madeUp(), { task: id } = m.its.add(TITLE); m.hers.is(TITLE, 'stopped', { helpers: null }); const tab = await show(d, m, 'NovieTask', { id }), line = () => d.q('[data-task-line]')?.textContent ?? null; assert.equal(line(), null, 'nothing is known of helpers, and nothing is said');
    for (const [helpers, says, away] of [
      [{ ended: 2, left: 0 }, '2 helpers ended. No helper is working any more.', '2 helpers ended. No helper is working any more.'], [{ ended: null, left: 0 }, 'No helper is working any more.', 'No helper is working any more.'], [{ ended: 0, left: 0 }, null, null],
      [{ ended: 0, left: 1 }, '1 helper is still working.', null], [{ ended: 1, left: 2 }, '1 helper ended. 2 helpers are still working.', '1 helper ended.'],
      [{ ended: 1, left: null }, '1 helper ended. We can’t tell whether a helper is still working.', '1 helper ended.'], [{ ended: null, left: null }, 'We can’t tell whether a helper is still working.', null], [{ ended: 0, left: '0' }, 'We can’t tell whether a helper is still working.', null], [{ ended: 3 }, null, null]]) {
      m.hers.is(TITLE, 'stopped', { helpers, allowed: null }); await look(d, tab); assert.equal(line(), says, JSON.stringify(helpers)); assert.ok(!d.q('[data-task-stop]'), 'there is nothing he could stop');
      m.line.cut = 'before'; await d.act(async () => { await m.later(); }); await settle(d); assert.equal(line(), away, `out of reach: ${JSON.stringify(helpers)}`); m.line.cut = null; await look(d, tab);
    }
    tab.close();
  });
});

test('stopped, and a helper she sent goes on: that is said beside "Stopped", together with what he had allowed, and not when nobody knows', async () => {
  await withDom(server, {}, async (d) => {
    const m = madeUp(), { task: id } = m.its.add(TITLE), at = Date.now(); m.hers.is(TITLE, 'stopped', { why: 'helpers' }); const tab = await show(d, m, 'NovieTask', { id }), line = () => d.q('[data-task-line]')?.textContent ?? null;
    assert.match(d.q('[data-task-stands]').textContent, /Stopped/); assert.equal(line(), 'A helper she sent is still at it.'); assert.ok(!d.q('[data-task-stop]')); assert.ok(!d.q('[data-task-chat-waits]'));
    m.hers.is(TITLE, 'stopped', { why: 'helpers', allowed: at }); await look(d, tab); assert.match(line(), /^A helper she sent is still at it\. What you allowed at .+ may already have run\.$/); const away = async () => { m.line.cut = 'before'; await d.act(async () => { await m.later(); }); await settle(d); };
    // What he had allowed is a fact and stays true out of reach. Of the helper nobody knows then.
    await away(); assert.match(line(), /^What you allowed at .+ may already have run\.$/); m.line.cut = null; m.hers.is(TITLE, 'stopped', { why: 'helpers', allowed: null }); await look(d, tab); assert.equal(line(), 'A helper she sent is still at it.');
    await away(); assert.equal(line(), null, 'out of reach nobody knows'); m.line.cut = null;
    m.hers.is(TITLE, 'stopped'); await look(d, tab); assert.equal(line(), null); tab.close();
  });
});

test('F: the line above every page leads to where she asks, and is not there on that very page', async () => {
  await withDom(server, {}, async (d) => {
    const { WaitingLine } = await d.ssr('/src/v2/components/WaitingLine.tsx'), { ActiveTasksProvider } = await d.ssr('/src/v2/data/active-tasks.tsx'), { tellHer } = await d.ssr('/src/v2/data/novie-mood.ts'), at = async (hash, asksIn) => { d.w.location.hash = hash; tellHer({ at: 'open', mood: 'awake', working: false, running: true, asleepOver: false, wrote: false, stop: null, asksUntil: Date.now() + 60_000, asksIn }); await d.mount(d.React.createElement(ActiveTasksProvider, null, d.React.createElement(WaitingLine, { only: 'hers' }))); await settle(d); return d.q('[data-waiting-line=hers]')?.getAttribute('href') ?? null; };
    assert.equal(await at('#/chat', null), '#/agents'); assert.equal(await at('#/agents', null), null); assert.equal(await at('#/chat', 'a1'), '#/agents/our-tasks/a1'); assert.equal(await at('#/agents', 'a1'), '#/agents/our-tasks/a1', 'her open talk doesn\'t show it'); assert.equal(await at('#/agents/our-tasks', 'a1'), '#/agents/our-tasks/a1'); assert.equal(await at('#/agents/our-tasks/b2', 'a1'), '#/agents/our-tasks/a1'); assert.equal(await at('#/agents/our-tasks/a1', 'a1'), null); tellHer(null);
  });
});

test('on every page the menu knows how many wait for him, though her page was never opened here; locked, switched off or without tasks it says no number', async () => {
  for (const [said, on, want] of [[{ unlocked: true, tasks: 7, tasks_need_him: 2 }, 'true', { on: true, count: 2 }], [{ unlocked: true, tasks: 7 }, 'true', { on: true, count: null }], [{ unlocked: true, tasks: 7, tasks_need_him: 2 }, 'false', { on: false, count: null }], [{ unlocked: true }, 'true', { on: false, count: null }], [{ unlocked: false }, 'true', { on: false, count: null }]]) await withDom(server, { handler: (p) => (p === '/api/features' ? { flags: { tryNew: true }, features: [] } : p === '/api/novie-tab/status' ? { ...said, approval: null } : undefined) }, async (d) => {
    (await d.ssr('/src/shared/request-cache.ts')).clearRequestCache(); d.w.localStorage.setItem('noevia.v2.tryNew.tasks.u1', on); const { useTrying } = await d.ssr('/src/v2/data/try-new.ts'), { useNovieAsks, ASKS_MS } = await d.ssr('/src/v2/data/novie-asks.ts'), { useNavTasks, tellNavTasks } = await d.ssr('/src/v2/shell/nav-tasks.ts'); tellNavTasks(null); const was = { ...ASKS_MS }; Object.assign(ASKS_MS, { open: 40, shut: 40 }); let now;
    try { await d.mount(d.React.createElement(function Shell() { useTrying('tasks'); useNovieAsks(true, 'u1'); now = useNavTasks('u1'); return null; })); await d.settle(300); assert.deepEqual(now, want, JSON.stringify([said, on])); } finally { Object.assign(ASKS_MS, was); tellNavTasks(null); }
  });
});

test('words that aren\'t written down: a question from memory looks like any other, and after a restart it says that it stands in the talk', async () => {
  await withDom(server, {}, async (d) => {
    const m = madeUp(), { task: id } = m.its.add(TITLE); m.hers.asks(TITLE, 'Cold or warm?', ['Cold'], 'Hm.'); Object.assign(m.tasks()[0], { kept: false }); const tab = await show(d, m, 'NovieTask', { id }); assert.equal(d.qa('[data-task-choice]').length, 1);
    Object.assign(m.tasks()[0], { question: null, choices: [], result: null }); m.its.changed(m.tasks()[0]); await look(d, tab);
    assert.match(d.q('[data-task-question]').textContent, /Her question is in the talk of this task/); assert.equal(d.qa('[data-task-choice]').length, 0); assert.match(d.q('.nk-record').textContent, /Cold or warm\?/, 'and there it is'); await send(d, 'Cold'); assert.equal(m.writes('answer')[0].text, 'Cold');
    // Her talk can't be read just now: said so, and never as if there were none.
    m.its.reads = false; m.hers.ends(TITLE, 'x', { result: null }); const again = await show(d, m, 'NovieTask', { id }, await hersTab(d, m)); assert.ok(d.q('[data-task-no-talk]')); again.close(); tab.close();
  });
});

test('one at a time, not saved, too long: each says why, and his words stay in the box', async () => {
  await withDom(server, {}, async (d) => {
    const m = madeUp(); m.its.add(TITLE); const tab = await show(d, m, 'NovieTasks'); await send(d, 'A second one'); assert.match(d.q('[data-task-why]').textContent, /on another task/); assert.equal(box(d).value, 'A second one'); assert.equal(m.tasks().length, 1);
    m.hers.ends(TITLE, 'x'); m.line.refuse = { code: 'not_kept' }; await press(d, d.q('[data-task-send]')); assert.match(d.q('[data-task-why]').textContent, /couldn’t be saved/); assert.equal(box(d).value, 'A second one');
    await d.setValue(box(d), 'ü'.repeat(8 * 1024 + 1)); await settle(d); assert.match(d.q('[data-task-why]').textContent, /too long/); assert.equal(d.q('[data-task-send]').disabled, true); tab.close();
  });
});

test('a state this page doesn\'t know keeps its place, says so, and offers nothing', async () => {
  await withDom(server, {}, async (d) => {
    const m = madeUp(), { task: id } = m.its.add(TITLE); m.hers.is(TITLE, 'dreaming', { can: { reply: true, stop: true, retry: true, done: true } }); await show(d, m, 'NovieTasks'); assert.equal(d.q('[data-task-group=unknown] [data-task]').dataset.state, 'unknown');
    await show(d, m, 'NovieTask', { id }); assert.match(d.q('[data-task-stands]').textContent, /doesn’t know how it stands/); assert.equal(d.qa('[data-task-stop], [data-task-retry], [data-task-done], [data-task-box]').length, 0);
  });
});

test('out of reach, locked, a side without tasks, a list that breaks off, really none: each its own sentence, and never "no tasks" for another', async () => {
  await withDom(server, {}, async (d) => {
    const m = madeUp(); m.its.add(TITLE); const tab = await show(d, m, 'OurTasks'); assert.equal(d.qa('[data-task]').length, 1); assert.ok(d.q('[data-turns]'));
    m.line.cut = 'before'; await d.act(async () => { await m.later(); }); await settle(d); assert.match(d.q('[data-task-lost]').textContent, /Can’t reach Novie right now\. This is from/); assert.ok(!d.q('[data-turns]')); assert.doesNotMatch(d.q('[data-task]').textContent, /just now|\dmin/); assert.deepEqual(m.told.at(-1), { on: true, count: null }, 'no number, and never a 0'); assert.ok(!d.q('[data-task-none]'));
    m.line.cut = null; await look(d, tab); m.lock(); await look(d, tab); assert.equal(tab.snapshot().at, 'locked'); assert.equal(tab.tasks.snapshot().list, null); assert.ok(!d.q('[data-task]'), 'locked it is her lock'); m.unlock(); await look(d, tab); assert.equal(d.qa('[data-task]').length, 1);
    m.its.on = false; await look(d, tab); assert.match(d.q('[data-task-off]').textContent, /aren’t available/); assert.deepEqual(m.told.at(-1), { on: false, count: null }); tab.close(); assert.equal(m.told.at(-1), null);
  });
  await withDom(server, {}, async (d) => { const m = madeUp(); m.line.cut = 'before'; const tab = await show(d, m, 'OurTasks'); assert.ok(d.q('[data-task-unreached]')); assert.ok(!d.q('[data-task-none]')); tab.close(); });
  await withDom(server, {}, async (d) => { const m = madeUp(), { fetch } = m.deps; m.deps.fetch = async (u, i) => (u.endsWith('/tasks') ? new Response('{"tasks":[{"task":"x"}],"needs_you":0,"number":1}') : fetch(u, i)); const tab = await show(d, m, 'OurTasks'); assert.match(d.q('[data-task-unreached]').textContent, /can’t be loaded/); assert.ok(!d.q('[data-task-none]')); tab.close(); });
});

/** The browser's locks: which tabs are open, and one page after the other. `null`: a browser without them. */
async function withLocks(d, open, fn) {
  const was = Object.getOwnPropertyDescriptor(d.w.navigator, 'locks'); let last = Promise.resolve();
  Object.defineProperty(d.w.navigator, 'locks', { configurable: true, value: open && { request: (name, cb) => { if (!name.endsWith('take')) return Promise.resolve(); const next = last.then(cb); last = next.catch(() => {}); return next; }, query: async () => ({ held: open.map((x) => ({ name: `noevia.v2.novieTab.draft:${x}` })) }) } });
  try { return await fn(); } finally { if (was) Object.defineProperty(d.w.navigator, 'locks', was); else delete d.w.navigator.locks; }
}
/** One write that has arrived, and nobody here heard it. */
async function halfSent(d, m, tab, words) { m.line.cut = 'after'; await d.act(async () => { tab.tasks.add(words); await tick(30); }); m.line.cut = null; assert.equal(m.tasks().length, 1); }
const ids = (m, act) => new Set(m.writes(act).map((b) => b.write));

test('each thing he does counts once: over a broken line, and over a reload, after which it is only asked about', async () => {
  await withDom(server, {}, async (d) => {
    const m = madeUp(); let tab = await show(d, m, 'NovieTasks');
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
    const m = madeUp(); let now = Date.now(); m.deps.now = () => now;
    const tab = await show(d, m, 'NovieTasks');
    m.line.cut = 'before'; await d.setValue(d.q('[data-task-box] textarea'), 'Buy soil'); await press(d, d.q('[data-task-send]'));
    now += 700_000; await d.act(async () => { await m.later(); });
    assert.match(d.q('[data-task-box]').textContent, /isn’t clear whether that arrived/); assert.equal(m.writes('add').length, 1, 'not for ever');
    assert.equal(d.q('[data-task-again]').disabled, tab.tasks.snapshot().lost); m.line.cut = null; await d.act(async () => { await tab.open(); await tick(30); }); await press(d, d.q('[data-task-again]')); assert.equal(new Set(m.writes('add').map((b) => b.write)).size, 1); assert.equal(m.tasks().length, 1); assert.ok(!d.q('[data-task-again]'));
    m.hers.ends('Buy soil', 'x'); m.line.refuse = { code: 'bad_request' }; await d.act(async () => { tab.tasks.add('One more'); await tick(30); });
    assert.equal(d.q('[data-task-box] textarea').value, 'One more'); assert.match(d.q('[data-task-why]').textContent, /didn’t work/);
  });
});

test('A1: it arrived, its answer was lost, and the next try is refused as busy or locked before her door looks: the words don\'t come back under a new id, and it counts once', async () => {
  for (const no of [{ code: 'too_many', retry_after: 5 }, { code: 'busy', retry_after: 2 }, 'locked']) await withDom(server, {}, async (d) => {
    const m = madeUp(); let tab = await show(d, m, 'NovieTasks'); await halfSent(d, m, tab, 'Will it freeze?');
    if (typeof no === 'string') m.lock(); else m.line.refuse = no;
    await d.act(async () => { await m.later(); });
    const s = tab.tasks.snapshot(); assert.deepEqual([s.drafts, s.tries.length, s.why], [{}, 1, {}], `${JSON.stringify(no)}: nothing in the box, nothing called refused`);
    m.unlock(); await d.act(async () => { await tab.open(); await tick(40); await m.later(); await m.later(); });
    assert.equal(tab.tasks.snapshot().tries.length, 0); assert.equal(ids(m, 'add').size, 1); assert.equal(m.tasks().length, 1, JSON.stringify(no)); tab.close();
  });
  // Refused at its very first try nothing has counted: then the words are his again.
  await withDom(server, {}, async (d) => { const m = madeUp(); const tab = await show(d, m, 'NovieTasks'); m.line.refuse = { code: 'locked' }; await d.act(async () => { tab.tasks.add('x'); await tick(30); }); assert.deepEqual(tab.tasks.snapshot().drafts, { '': 'x' }); assert.equal(tab.tasks.snapshot().tries.length, 0); tab.close(); });
});

test('after a reload: arrived, not arrived, or nobody can say; "not arrived" only when nothing can be on its way any more', async () => {
  await withDom(server, {}, async (d) => {
    const m = madeUp(); let now = Date.now(); m.deps.now = () => now; const write = crypto.randomUUID();
    d.w.localStorage.setItem('noevia.v2.novieTasks.u1:t1', JSON.stringify([{ write, act: 'add', at: now }])); const tab = await show(d, m, 'NovieTasks'), says = () => d.q('[data-task-left]')?.dataset.taskLeft, look = async () => { await d.act(async () => { await tab.open(); await tick(40); }); };
    assert.equal(says(), 'asking', 'it may still be on its way'); m.line.cut = 'before'; await look(); assert.equal(says(), 'unknown'); m.line.cut = null; await look(); assert.equal(says(), 'asking'); m.line.stuck = true; await look(); assert.equal(says(), 'unknown', 'she is there, and only this gets no answer: nobody can say'); assert.match(d.q('[data-task-left]').textContent, /Nobody can say right now/); assert.ok(d.q('[data-task-left-read]'), 'he can put it away'); m.line.stuck = false; now += 60_000; await look(); assert.equal(says(), 'asking', 'a Stop can take longer'); now += 20_000; await look(); assert.equal(says(), 'not'); assert.match(d.q('[data-task-left]').textContent, /your new task\. That didn’t arrive/);
    assert.equal(m.posts.filter((x) => x.p === '/task').length, 0, 'nothing is sent by itself'); assert.equal(m.tasks().length, 0);
    // He hasn't read it yet, and loads the page once more: it is still said, until he has.
    const next = await show(d, m, 'NovieTasks', {}, await hersTab(d, m)); assert.equal(says(), 'not'); await press(d, d.q('[data-task-left-read]')); assert.equal(says(), undefined); assert.equal(d.w.localStorage.getItem('noevia.v2.novieTasks.u1:t1'), null); tab.close(); next.close();
  });
  // Asked too early, and the answer comes late: that says nothing. And one that is refused holds up no other.
  await withDom(server, {}, async (d) => {
    const m = madeUp(); let now = Date.now(), hold = null; m.deps.now = () => now; const { fetch } = m.deps, [a, b] = [crypto.randomUUID(), crypto.randomUUID()];
    m.deps.fetch = async (url, init) => { if (url.includes(a)) return new Response(JSON.stringify({ event: 'error', code: 'bad_request' }), { status: 400 }); const res = await fetch(url, init); if (url.includes(b) && hold) await hold; return res; };
    d.w.localStorage.setItem('noevia.v2.novieTasks.u1:t1', JSON.stringify([{ write: a, act: 'stop', at: now }, { write: b, act: 'add', at: now }])); let go; hold = new Promise((r) => { go = r; }); const tab = await show(d, m, 'NovieTasks'), says = () => d.qa('[data-task-left]').map((x) => x.dataset.taskLeft);
    now += 100_000; hold = null; await d.act(async () => { go(); await tick(40); }); assert.deepEqual(says(), ['unknown', 'asking'], 'the question was from before'); await d.act(async () => { await tab.open(); await tick(40); }); assert.deepEqual(says(), ['unknown', 'not']); tab.close();
  });
  // A tab he has duplicated has a copy. While the first one is open, that one tells.
  for (const [open, there] of [[['other'], 0], [[], 1], [null, 0]]) await withDom(server, {}, (d) => withLocks(d, open, async () => {
    const m = madeUp(), other = JSON.stringify([{ write: crypto.randomUUID(), act: 'add', at: Date.now() }]); d.w.localStorage.setItem('noevia.v2.novieTasks.u1:other', other); const tab = await show(d, m, 'NovieTasks'); await settle(d);
    assert.equal(d.qa('[data-task-left]').length, there, JSON.stringify(open)); assert.equal(d.w.localStorage.getItem('noevia.v2.novieTasks.u1:other'), there ? null : other, 'taken over, or left alone'); tab.close();
  }));
  // Two pages that open at the same moment after the app was shut: one of them says it. Each has its own lock by then (`thisTab`).
  await withDom(server, {}, (d) => withLocks(d, ['a1', 'b1'], async () => {
    const m = madeUp(), n = madeUp(); m.deps.tab = () => 'a1'; n.deps.tab = () => 'b1'; d.w.localStorage.setItem('noevia.v2.novieTasks.u1:gone', JSON.stringify([{ write: crypto.randomUUID(), act: 'add', at: Date.now() }]));
    const [a, b] = await Promise.all([hersTab(d, m), hersTab(d, n)]); await tick(60); assert.equal(a.tasks.snapshot().left.length + b.tasks.snapshot().left.length, 1); a.close(); b.close();
  }));
  // What an older version of this page wrote there, words and all, goes at once.
  await withDom(server, {}, async (d) => { const m = madeUp(); const { claimNovieHints } = await d.ssr('/src/shared/novie-hints.ts'); d.w.sessionStorage.setItem('noevia.v2.novieTasks.u1', JSON.stringify({ drafts: { '': 'old words' }, tries: [] })); claimNovieHints('u1'); assert.equal(d.w.sessionStorage.getItem('noevia.v2.novieTasks.u1'), null); });
});

test('unclear, then refused, although the first one arrived: her door is asked before his words come back, and it is one task', async () => {
  for (const code of ['bad_request', 'not_found', 'too_many', 'moved_on']) await withDom(server, {}, async (d) => {
    const m = madeUp(); const tab = await show(d, m, 'NovieTasks'); await halfSent(d, m, tab, 'A packing list'); m.line.refuse = { code }; await d.act(async () => { await m.later(); });
    const s = tab.tasks.snapshot(); assert.deepEqual([s.drafts, s.tries.length, s.why], [{}, 0, {}], code); assert.equal(m.tasks().length, 1); assert.equal(d.qa('[data-task]').length, 1, 'and there it is'); tab.close();
  });
  // It didn't arrive, and is refused: his words come back, but not while the first one may still be on its way. And while nobody can say, they don't.
  await withDom(server, {}, async (d) => {
    const m = madeUp(); let now = Date.now(); m.deps.now = () => now; const tab = await show(d, m, 'NovieTasks'), s = () => tab.tasks.snapshot();
    m.line.cut = 'before'; await d.act(async () => { tab.tasks.add('A packing list'); await tick(20); }); m.line.cut = null; m.line.refuse = { code: 'not_found' }; await d.act(async () => { await m.later(); }); assert.deepEqual([s().drafts, s().tries.length], [{}, 1], 'too early to say');
    now += 80_000; m.line.stuck = true; m.line.refuse = { code: 'not_found' }; await d.act(async () => { await m.later(); }); assert.deepEqual([s().drafts, s().tries.length], [{}, 1], 'nobody can say');
    m.line.stuck = false; m.line.refuse = { code: 'not_found' }; await d.act(async () => { await m.later(); }); assert.deepEqual([s().drafts, s().tries.length, s().why], [{ '': 'A packing list' }, 0, { '': 'wrong' }]); assert.equal(m.tasks().length, 0); assert.doesNotMatch(d.q('.nk').textContent, /This task isn’t there/); tab.close();
  });
});

test('what the browser keeps of writes doesn\'t pile up: a handful for each tab, and none older than a day, whichever tab it is from', async () => {
  const DAY = 24 * 3_600_000, name = (x) => `noevia.v2.novieTasks.u1:${x}`;
  await withDom(server, {}, (d) => withLocks(d, ['t1', 'other'], async () => {
    const m = madeUp(); const { claimNovieHints, trimTasks, keptTasks } = await d.ssr('/src/shared/novie-hints.ts'), at = Date.now(), put = (tab, ...all) => d.w.localStorage.setItem(name(tab), JSON.stringify(all)), there = (tab) => JSON.parse(d.w.localStorage.getItem(name(tab)) ?? 'null')?.map((x) => x.write) ?? null;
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
    const m = madeUp(); let now = Date.now(); m.deps.now = () => now; const gone = await hersTab(d, m); m.line.cut = 'before'; gone.tasks.add('A quince list'); await tick(20); gone.closed = true; // shut: nothing of it runs any more, and nothing is tidied up
    assert.doesNotMatch(JSON.stringify([{ ...d.w.localStorage }, { ...d.w.sessionStorage }]), /quince/i); d.w.sessionStorage.clear(); m.line.cut = null; m.deps.tab = () => 't2'; now += 3_600_000;
    const tab = await show(d, m, 'NovieTasks'), says = () => d.q('[data-task-left]')?.dataset.taskLeft; assert.equal(says(), 'asking'); now += 80_000; await d.act(async () => { await tab.open(); await tick(40); });
    assert.equal(says(), 'not'); assert.match(d.q('[data-task-left]').textContent, /Earlier: your new task\. That didn’t arrive\. Please do it once more\./); assert.equal(m.posts.filter((x) => x.p === '/task' && m.tasks().length).length, 0); assert.equal(d.w.localStorage.getItem('noevia.v2.novieTasks.u1:t1'), null, 'taken over, and said once'); tab.close();
  }));
});

test('PRIVACY: after typing, sending and answering no word of a task is in the browser or a log, only ids, kinds and times; and nothing stays for somebody else', async () => {
  await withDom(server, {}, async (d) => {
    const m = madeUp(), logs = [], was = {}; for (const k of ['log', 'warn', 'error', 'info']) { was[k] = console[k]; console[k] = (...a) => { logs.push(a.join(' ')); }; }
    try {
      const none = (when) => assert.doesNotMatch(JSON.stringify([{ ...d.w.localStorage }, { ...d.w.sessionStorage }, d.w.location.href, d.w.document.title, logs]), /quince|Which one|Lemon|kettle|made-up/i, when);
      const tab = await show(d, m, 'NovieTasks'); await d.setValue(box(d), 'half a quince'); none('typed'); await d.setValue(box(d), ''); m.line.cut = 'after'; await send(d, 'Plan the quince marmalade'); none('under way'); assert.ok(store(d)); m.line.cut = null; await d.act(async () => { await m.later(); }); assert.equal(store(d), null, 'gone once it is known');
      const { task: id } = m.tasks()[0]; m.hers.asks(id, 'Which one?', ['Lemon']); await show(d, m, 'NovieTask', { id }, tab); none('asked'); m.line.cut = 'after'; await press(d, d.q('[data-task-choice="0"]')); none('answered'); m.line.cut = null; await d.act(async () => { await m.later(); });
      m.hers.wantsToRun(id); m.ask(COMMAND(id)); await look(d, tab); none('a command'); m.ask(null); m.hers.is(id, 'stopped', { allowed: Date.now() }); await look(d, tab); none('stopped'); m.hers.ends(id, 'A jar of quince.'); await look(d, tab); none('ready');
      tab.tasks.type(id, 'the kettle'); m.lock(); await look(d, tab); none('locked'); assert.equal(tab.tasks.snapshot().list, null); assert.deepEqual(tab.tasks.snapshot().tasks, {}); assert.equal(tab.tasks.snapshot().drafts[id], 'the kettle', 'his own words stay in the page'); tab.close(); assert.deepEqual(tab.tasks.snapshot().drafts, {});
    } finally { Object.assign(console, was); }
    const { claimNovieHints, clearNovieHints } = await d.ssr('/src/shared/novie-hints.ts'), one = JSON.stringify([{ write: 'w', act: 'add', at: Date.now() }]), put = (...all) => all.forEach((x) => d.w.localStorage.setItem(`noevia.v2.novieTasks.${x}`, one)), all = () => Object.keys(d.w.localStorage).filter((k) => k.startsWith('noevia.v2.novieTasks.'));
    put('u1:t1', 'u1:t2', 'u2:t9'); claimNovieHints('u2'); assert.deepEqual(all(), ['noevia.v2.novieTasks.u2:t9'], 'every tab of the account before'); put('u2:t8'); clearNovieHints(); assert.deepEqual(all(), [], 'a sign-out, every tab');
  });
});

test('Stop: out of reach it can be pressed, says that it didn\'t get through, never goes out by itself, and nothing is "stopped" before the server says so', async () => {
  await withDom(server, {}, async (d) => {
    const m = madeUp(), { task: id } = m.its.add(TITLE), tab = await show(d, m, 'NovieTask', { id }), stop = () => d.q('[data-task-stop]'), state = () => d.q('[data-novie-task]').dataset.state;
    m.line.cut = 'before'; await d.act(async () => { await m.later(); }); await settle(d); assert.equal(stop().disabled, false); await press(d, stop()); assert.match(d.q('[data-task-why]').textContent, /Couldn’t reach Novie\. She may still be working on this\./); const n = m.writes('stop').length;
    m.line.cut = null; for (let i = 0; i < 4; i += 1) await d.act(async () => { await m.later(); }); assert.equal(m.writes('stop').length, n, 'never by itself'); assert.equal(m.tasks()[0].stopping, false);
    await press(d, stop()); assert.match(stop().textContent, /Stopping/); assert.equal(stop().disabled, true); assert.equal(state(), 'working'); m.hers.is(TITLE, 'stopped'); await look(d, tab); assert.equal(state(), 'stopped'); assert.ok(!d.q('[data-task-why]:not(:empty)')); tab.close();
  });
});

test('both switches: off on this device, or not offered to this account, nothing is fetched and what was there goes', async () => {
  await withDom(server, {}, async (d) => {
    const m = madeUp(); m.its.add(TITLE); const tab = await show(d, m, 'NovieTasks'); assert.equal(d.qa('[data-task]').length, 1); m.line.tries = false; m.its.asked.length = 0; await look(d, tab); assert.equal(tab.tasks.snapshot().list, null); assert.deepEqual(m.its.asked, []); m.line.tries = true; await look(d, tab); assert.equal(d.qa('[data-task]').length, 1); tab.close();
  });
  for (const [offered, on, want] of [[true, 'true', true], [false, 'true', false], [true, 'false', false], [true, '"yes"', false], [null, 'true', false]]) await withDom(server, { handler: (p) => (p === '/api/features' ? (offered === null ? new Response('{}', { status: 502 }) : { flags: { tryNew: offered }, features: [] }) : undefined) }, async (d) => {
    (await d.ssr('/src/shared/request-cache.ts')).clearRequestCache(); d.w.localStorage.setItem('noevia.v2.tryNew.tasks.u1', on); const { switchedOn, useTrying } = await d.ssr('/src/v2/data/try-new.ts'), user = offered === null ? 'u7' : 'u1';
    if (offered !== null) { await d.mount(d.React.createElement(function Asks() { useTrying('tasks'); return null; })); await d.settle(60); } assert.equal(switchedOn('tasks', user), want, `${offered} ${on}`); assert.equal(switchedOn('tasks', 'u2'), false, 'somebody else');
  });
});

// ── Each of these was found by a planted fault that nothing else noticed ──

/** `status` as it comes, changed on the way. */
const statusWith = (m, change, tasksAnswer = null) => { const { fetch } = m.deps; m.deps.fetch = async (u, i) => { if (tasksAnswer && u.endsWith('/tasks')) return tasksAnswer(); const res = await fetch(u, i); if (!u.endsWith('/status')) return res; return new Response(JSON.stringify(change(await res.json())), { status: 200, headers: { date: new Date().toUTCString() } }); }; };

test('a write is kept before it goes out, holds only what her door takes, and one that never comes back is sent again as the same', async () => {
  await withDom(server, {}, async (d) => {
    const m = madeUp(), tab = await show(d, m, 'NovieTasks'); m.line.hangs = true; await d.act(async () => { tab.tasks.add('Water\f the\r\n\u0007 basil'); await tick(30); });
    const [{ write, text }] = m.writes('add'), kept = JSON.parse(d.w.localStorage.getItem('noevia.v2.novieTasks.u1:t1')); assert.deepEqual(kept.map((x) => x.write), [write], 'nothing has come back yet'); assert.equal(text, 'Water\n the\n basil');
    for (let i = 0; i < 3 && tab.tasks.snapshot().tries.length; i += 1) await d.act(async () => { await m.later(); }); assert.ok(m.writes('add').length > 1, 'not "Sending" for ever'); assert.equal(ids(m, 'add').size, 1); assert.equal(m.tasks().length, 1); assert.equal(tab.tasks.snapshot().tries.length, 0); tab.close();
  });
  await withDom(server, {}, async (d) => { const m = madeUp(), { task: id } = m.its.add(TITLE); m.hers.ends(TITLE, 'x'); const tab = await show(d, m, 'NovieTask', { id }); m.line.hangs = true; await d.act(async () => { tab.tasks.done(id); tab.tasks.done(id); await tick(30); }); assert.equal(m.writes('done').length, 1, 'a second press is the same press'); tab.close(); });
});

test('two of his texts under way: the second takes nothing from the first; a session that ends keeps both what he typed and that nobody knows of the one under way', async () => {
  await withDom(server, {}, async (d) => {
    const m = madeUp(); let now = Date.now(); m.deps.now = () => now; const tab = await show(d, m, 'NovieTasks'); m.line.cut = 'before'; await d.act(async () => { tab.tasks.add('Buy soil'); await tick(30); }); now += 700_000; await d.act(async () => { await m.later(); }); assert.equal(tab.tasks.snapshot().tries[0].how, 'lost');
    await d.act(async () => { tab.tasks.add('Buy pots'); await tick(30); }); assert.deepEqual(tab.tasks.snapshot().tries.map((x) => x.body.text), ['Buy soil', 'Buy pots']); tab.close();
  });
  await withDom(server, {}, async (d) => {
    const m = madeUp(), tab = await show(d, m, 'NovieTasks'), { NovieTab } = await d.ssr('/src/v2/data/novie-tab.ts'); tab.tasks.type('', 'Half a thou'); m.line.hangs = true; await d.act(async () => { tab.tasks.add('Will it freeze?'); await tick(30); });
    await d.act(async () => { tab.tasks.type('', 'Half a thought'); }); const left = tab.unsent(); assert.equal(left.tasks.tries.length, 1); assert.deepEqual(left.tasks.drafts, { '': 'Half a thought' });
    // He signs in again. Its first try had arrived; the next one is refused, and still his words don't come back as if nothing had counted.
    tab.close(); m.line.refuse = { code: 'bad_request' }; const again = new NovieTab('u1', m.deps, left); await again.open(); await tick(60); for (let i = 0; i < 3; i += 1) await m.later();
    const s = again.tasks.snapshot(); assert.deepEqual(s.drafts, { '': 'Half a thought' }); assert.equal(s.tries.length, 0); assert.equal(m.tasks().length, 1); again.close();
  });
});

test('a lock and an unlock send no Stop again; a refusal as locked shows the lock at once; one that got through after all is no "may still be working"', async () => {
  await withDom(server, {}, async (d) => {
    const m = madeUp(), { task: id } = m.its.add(TITLE), tab = await show(d, m, 'NovieTask', { id }); m.line.hangs = true; await d.act(async () => { tab.tasks.stop(id); await tick(20); }); assert.equal(m.writes('stop').length, 1);
    m.lock(); await look(d, tab); m.unlock(); await look(d, tab); assert.equal(m.writes('stop').length, 1); tab.close();
  });
  await withDom(server, {}, async (d) => {
    const m = madeUp(), tab = await show(d, m, 'NovieTasks'); await halfSent(d, m, tab, 'Will it freeze?'); m.line.refuse = { code: 'locked' }; m.its.asked.length = 0;
    for (let i = 0; i < 3 && tab.snapshot().at !== 'locked' && !m.posts.filter((x) => x.p === '/task')[1]; i += 1) await d.act(async () => { await m.later(); }); assert.equal(tab.snapshot().at, 'locked', 'the second try went out, and its answer locks'); assert.ok(!m.its.asked.includes('GET /task-write'), 'locked: nothing more is asked'); assert.equal(tab.tasks.snapshot().tries.length, 1); tab.close();
  });
  await withDom(server, {}, async (d) => {
    const m = madeUp(), { task: id } = m.its.add(TITLE), tab = await show(d, m, 'NovieTask', { id }); m.line.cut = 'before'; await press(d, d.q('[data-task-stop]')); assert.match(d.q('[data-task-why]').textContent, /may still be working/); m.line.cut = null;
    m.tasks()[0].stopping = true; m.its.changed(m.tasks()[0]); await look(d, tab); assert.ok(!d.q('[data-task-why]')); assert.match(d.q('[data-task-stands]').textContent, /Stopping/, 'not "Working" while a Stop is under way'); tab.close();
  });
});

test('an answer nobody can read: how the task stands is asked at once, before anything is said of it', async () => {
  await withDom(server, {}, async (d) => { const m = madeUp(), { task: id } = m.its.add(TITLE); m.hers.ends(TITLE, 'x'); const tab = await show(d, m, 'NovieTask', { id }); m.its.asked.length = 0; m.line.refuse = { code: 'door_failed' }; await d.act(async () => { tab.tasks.done(id); await tick(30); }); assert.ok(m.its.asked.includes('GET /tasks') && m.its.asked.includes('GET /task'), m.its.asked.join()); tab.close(); });
});

test('nobody can say: tasks that can\'t be read are not "none", what hasn\'t been said yet is not either, and out of reach an empty list says nothing and takes no press', async () => {
  const noTasks = ({ tasks: _, ...s }) => s;
  await withDom(server, {}, async (d) => { const m = madeUp(); statusWith(m, noTasks, () => new Response(JSON.stringify({ event: 'error', code: 'door_failed' }), { status: 503 })); const tab = await show(d, m, 'OurTasks'); assert.ok(d.q('[data-task-unreached]')); assert.ok(!d.q('[data-task-off]')); tab.close(); });
  await withDom(server, {}, async (d) => { const m = madeUp(); statusWith(m, noTasks, () => new Promise(() => {})); const tab = await show(d, m, 'OurTasks'); assert.ok(d.q('[data-task-soon]')); assert.ok(!d.q('[data-task-off]')); tab.close(); });
  await withDom(server, {}, async (d) => {
    const m = madeUp(), tab = await show(d, m, 'NovieTasks'); assert.ok(d.q('[data-task-none]')); await d.setValue(box(d), 'Buy soil'); assert.equal(d.q('[data-task-send]').disabled, false);
    m.line.cut = 'before'; await d.act(async () => { await m.later(); }); await settle(d); assert.ok(!d.q('[data-task-none]')); assert.equal(d.q('[data-task-send]').disabled, true); assert.equal(box(d).value, 'Buy soil'); tab.close();
  });
  await withDom(server, {}, async (d) => { const m = madeUp(), tab = await show(d, m, 'NovieTasks'); m.line.tries = false; m.its.asked.length = 0; await d.act(async () => { await tab.tasks.load(); }); assert.deepEqual(m.its.asked, [], 'switched off: not even when it is asked to'); tab.close(); });
  await withDom(server, {}, async (d) => { const m = madeUp(); m.lock(); const tab = await show(d, m, 'OurTasks'); assert.ok(d.q('[data-novie-unlock]'), 'locked, her lock stands here'); tab.close(); });
});

test('only the buttons the server gives; while he writes and she asks no more it says so; a device that asks is said above his tasks', async () => {
  await withDom(server, {}, async (d) => {
    const m = madeUp(), { task: id } = m.its.add(TITLE), tab = await show(d, m, 'NovieTask', { id }); assert.ok(!d.q('[data-task-retry]')); m.hers.asks(TITLE, 'Which one?', ['Lemon']); await look(d, tab); await d.setValue(box(d), 'The le'); assert.ok(!d.q('[data-task-meant]'));
    m.hers.ends(TITLE, 'The lemon tree.'); await look(d, tab); assert.ok(d.q('[data-task-done]')); assert.ok(!d.q('[data-task-retry]')); assert.ok(d.q('[data-task-meant]').textContent.trim()); assert.equal(box(d).value, 'The le'); tab.close();
  });
  await withDom(server, {}, async (d) => {
    const m = madeUp(), at = new Date().toISOString(); statusWith(m, (s) => ({ ...s, keys: { most: 8, asking: { ask: `n_${'a'.repeat(22)}`, name: 'Edge, Windows', from: 'home', at, until: new Date(Date.now() + 300_000).toISOString() }, list: [{ ask: null, name: null, at: null, noted: true }] } }));
    const tab = await show(d, m, 'OurTasks'); assert.ok(tab.keys.snapshot().asking, 'the made-up device is a good one'); assert.ok(d.q('[data-novie-behind=device]')); tab.close();
  });
});

test('F: the same words under the same number in another task are another question', async () => {
  await withDom(server, {}, async (d) => {
    const m = madeUp(), one = m.its.add(TITLE), two = m.its.add('Water plan'); m.hers.wantsToRun(TITLE); m.ask(COMMAND(one.task)); const tab = await show(d, m, 'NovieTask', { id: one.task }); await d.waitFor(() => !d.q('[data-novie-deny]').disabled, { what: 'Deny' }); await press(d, d.q('[data-novie-deny]')); assert.equal(tab.snapshot().card, null);
    m.hers.is(TITLE, 'working'); m.hers.wantsToRun('Water plan'); m.ask(COMMAND(two.task)); await look(d, tab); assert.equal(tab.snapshot().card?.task, two.task); tab.close();
  });
});

test('an answer of hers is called an answer and nothing more: it may be a "no", and none of the words of a task says "Ready", in no language', async () => {
  const fs = require('node:fs'), dir = path.join(__dirname, '..', '..', 'src', 'v2', 'i18n'), all = { 'en-GB': 'She answered', 'de-DE': 'Sie hat geantwortet', 'fr-FR': 'Elle a répondu', 'es-ES': 'Ella ha respondido', 'it-IT': 'Lei ha risposto', 'nl-NL': 'Ze heeft geantwoord', 'pt-BR': 'Ela respondeu', 'nb-NO': 'Hun har svart', 'sv-SE': 'Hon har svarat' };
  const old = /\bready\b|fertig zum|bereit zum|\bprête? à|\blista para|\bpronta (?:da|para)|\bklaar om|\bklar (?:til|att) /i;
  for (const [l, says] of Object.entries(all)) {
    const said = ['novie', 'nextTasks'].flatMap((area) => { const f = path.join(dir, area, `${l}.ts`); return fs.existsSync(f) ? [...fs.readFileSync(f, 'utf8').matchAll(/^ {2}"((?:novie\.task|nextTasks)\.[^"]+)": "(.*)",$/gm)].map((m) => [m[1], m[2]]) : []; });
    const ready = said.filter(([k]) => /\.ready$/.test(k)); assert.ok(ready.length >= 2, l); for (const [k, v] of ready) assert.equal(v, says, `${l} ${k}`); for (const [k, v] of said) assert.doesNotMatch(v, old, `${l} ${k}`);
  }
  await withDom(server, {}, async (d) => {
    const m = madeUp(), { task: id } = m.its.add(TITLE); m.hers.ends(TITLE, 'I would rather not.'); const tab = await show(d, m, 'NovieTasks'), page = () => d.w.document.body.textContent + d.qa('[aria-label]').map((x) => x.getAttribute('aria-label')).join(' ');
    assert.match(d.q('[data-task-group=ready]').textContent, /She answered/); assert.doesNotMatch(page(), /\bReady\b/i); await show(d, m, 'NovieTask', { id }, tab); assert.match(d.q('[data-task-stands]').textContent, /She answered/); assert.equal(d.q('[data-novie-task]').dataset.state, 'ready', 'its name in the code stays'); assert.doesNotMatch(page(), /\bReady\b/i); tab.close();
  });
});

test('nine languages have all the words, and the sentence with a time keeps its place for it', async () => {
  const fs = require('node:fs'), dir = path.join(__dirname, '..', '..', 'src', 'v2', 'i18n', 'novie'), read = (l) => Object.fromEntries([...fs.readFileSync(path.join(dir, `${l}.ts`), 'utf8').matchAll(/^ {2}"(novie\.task\.[^"]+)": "(.*)",$/gm)].map((x) => [x[1], x[2]]));
  const base = read('en-GB'), holes = (s) => (s.match(/\{\w+\}/g) ?? []).sort().join();
  assert.ok(Object.keys(base).length > 60);
  for (const l of ['de-DE', 'es-ES', 'fr-FR', 'it-IT', 'nb-NO', 'nl-NL', 'pt-BR', 'sv-SE']) { const its = read(l); assert.deepEqual(Object.keys(its).sort(), Object.keys(base).sort(), l); for (const k of Object.keys(base)) { assert.equal(holes(its[k]), holes(base[k]), `${l} ${k}`); assert.doesNotMatch(its[k], /—/); } }
});

test('a task put off by her has no light, no count, keeps her words out of browser storage, and offers Ask again and Done', async () => {
  await withDom(server, {}, async (d) => {
    const m = madeUp(), { task: id } = m.its.add(TITLE), why = 'PUTOFFwords4412 the server is busy';
    m.hers.putsOff(TITLE, why, 'I looked at it.');
    let tab = await show(d, m, 'NovieTasks');
    assert.deepEqual(d.qa('[data-task-group]').map((g) => [g.dataset.taskGroup, g.querySelectorAll('[data-task]').length]), [['put_off', 1]]);
    assert.deepEqual(m.told.at(-1), { on: true, count: 0 }, 'never counted in needs_you');
    assert.equal(d.q('[data-task] .nk-sign').hasAttribute('data-sign'), false, 'no light');
    assert.match(d.q('[data-task]').textContent, /PUTOFFwords4412/);
    assert.ok(!(store(d) ?? '').includes(why), 'never in browser storage');

    await show(d, m, 'NovieTask', { id }, tab);
    assert.equal(d.q('[data-novie-task]').dataset.state, 'put_off');
    assert.match(d.q('[data-task-stands]').textContent, /Put off by Novie/);
    assert.match(d.q('[data-task-line]').textContent, /Put off (at|on) /);
    assert.equal(d.q('[data-task-put-off]').textContent, why);
    assert.doesNotMatch(d.q('.nk-record').textContent, /TASK-NOT-NOW/, 'her words stand once');
    assert.match(d.q('.nk-record').textContent, /I looked at it\./);
    assert.ok(!d.q('[data-task-retry]') && !d.q('[data-task-stop]') && d.q('[data-task-done]') && d.q('[data-task-ask-again]') && box(d));
    assert.ok(!(store(d) ?? '').includes(why), 'never in browser storage');

    await press(d, d.q('[data-task-ask-again]'));
    assert.deepEqual(m.writes('retry').map(({ write: _, ...b }) => b), [{ act: 'retry', task: id }]);
    assert.equal(d.q('[data-novie-task]').dataset.state, 'working');

    // Reply once with second words, she puts it off: Ask again repeats the second words, not the first.
    m.hers.ends(TITLE, 'First reply done.');
    await look(d, tab);
    await send(d, 'Then only the roof');
    m.hers.putsOff(TITLE, why);
    await look(d, tab);
    assert.ok(d.q('[data-task-ask-again]') && !d.q('[data-task-retry]'), 'Ask again replaces Try again on put_off');
    await press(d, d.q('[data-task-ask-again]'));
    assert.equal(m.writes('retry').length, 2);
    assert.equal(m.tasks()[0].talk.findLast((l) => l.who === 'him').text, 'Then only the roof');

    // When can.retry is false (after a restart on a later round), Ask again is hidden and he can still write.
    m.hers.putsOff(TITLE, why);
    m.tasks()[0].can = { reply: true, stop: false, retry: false, done: true };
    m.its.changed(m.tasks()[0]);
    await look(d, tab);
    assert.ok(!d.q('[data-task-ask-again]') && !d.q('[data-task-retry]') && box(d));
    await press(d, d.q('[data-task-done]'));
    assert.equal(d.q('[data-novie-task]').dataset.state, 'done');
    tab.close();
  });
});

test('Stop at a task and her command in it: from the press on nothing is allowed here; refused or unknown, he is not stuck', async () => {
  await withDom(server, {}, async (d) => {
    const { NovieTab } = await d.ssr('/src/v2/data/novie-tab.ts'), start = async () => { const m = madeUp(), one = m.its.add(TITLE); m.hers.wantsToRun(TITLE); m.ask({ run: 'r_1', request: 'a_1', generation: 1, command: 'rm -r made-up', reason: '', choices: ['once', 'deny'], expires: new Date(Date.now() + 200_000).toISOString(), task: one.task }); const tab = new NovieTab('u1', m.deps); await tab.open(); await tick(30); assert.equal(tab.snapshot().card.task, one.task); return { m, tab, id: one.task, said: () => m.posts.filter((x) => x.p === '/approval').map((x) => [x.b.step, x.b.choice].join(' ')) }; };
    { const { m, tab, id, said } = await start(); m.line.hangs = true; tab.tasks.stop(id); assert.equal(tab.halts(tab.snapshot().card), true, 'at once'); await tab.allow(); await tick(20); assert.deepEqual(said(), []); await tab.deny(); assert.deepEqual(said(), ['answer deny']); tab.close(); }
    { const { m, tab, id, said } = await start(); m.line.refuse = { code: 'moved_on' }; tab.tasks.stop(id); await tick(30); assert.equal(tab.halts(tab.snapshot().card), false); await tab.allow(); assert.deepEqual(said(), ['begin once', 'answer once']); tab.close(); }
    { const { m, tab, id, said } = await start(); let go; const finger = new Promise((r) => { go = r; }); m.deps.touch = () => finger; const yes = tab.allow(); await tick(20); m.line.refuse = { code: 'moved_on' }; tab.tasks.stop(id); await tick(30); go({ id: 'k' }); await yes; assert.deepEqual(said(), ['begin once'], 'an older yes stays here'); tab.close(); }
    { const { m, tab, id, said } = await start(); m.line.cut = 'before'; tab.tasks.stop(id); await tick(30); assert.equal(tab.halts(tab.snapshot().card), true); await tab.allow(); assert.deepEqual(said(), []); m.line.cut = null; await tab.status(); assert.equal(tab.halts(tab.snapshot().card), false); tab.close(); }
  });
});
