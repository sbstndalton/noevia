'use strict';
// Chat in the new front end (src/v2/next/chat): under the box he chooses when she gets it, what waits stands in the talk, a tap on a message opens Copy, Quote and "Make it a task". It only draws:
// what each does is today's (data/novie-tab.ts, data/novie-tasks.ts), and without the mark of that front end nothing of it shows. A made-up server; no network.
const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const { startServer, withDom } = require('./v2-dom-harness.cjs');

let server;
test.before(async () => { server = await startServer(); });
test.after(async () => { await server.close(); });
const tick = async (n = 10) => { for (let i = 0; i < n; i += 1) await new Promise((r) => { setImmediate(r); }); };
const AT = '2026-12-28T18:05:00Z', line = (id, who, text) => ({ message: id, at: AT, who, text, cut: false, pictures: 0 });

/** Her page with a made-up server. `next`: with the mark of the new front end. */
async function chat(d, { next = true, runs = [], waiting = [], steer = true, tasks = false, she = {}, at = 'open', foot = false } = {}) {
  if (next) { const m = d.w.document.createElement('meta'); m.name = 'noevia-front'; m.content = 'next'; d.w.document.head.append(m); }
  d.w.IntersectionObserver = global.IntersectionObserver = class { observe() {} unobserve() {} disconnect() {} };
  const copies = []; Object.defineProperty(d.w.navigator, 'clipboard', { configurable: true, value: { writeText: async (x) => { copies.push(x); } } });
  if (globalThis.navigator !== d.w.navigator) Object.defineProperty(globalThis.navigator, 'clipboard', { configurable: true, value: d.w.navigator.clipboard });
  const asked = [], until = new Date(Date.now() + 300000).toISOString(), ok = (v) => new Response(JSON.stringify(v), { status: 200 });
  const deps = {
    fetch: async (url, init = {}) => {
      const p = url.replace('/api/novie-tab', ''), body = init.body ? JSON.parse(init.body) : undefined; asked.push({ p, body });
      if (p === '/status') return ok({ unlocked: true, until, novie: runs.length ? 'answering' : 'awake', wakes: null, runs, waiting, steer, approval: null, ...she });
      if (p.startsWith('/history')) return ok({ messages: [line('m_1', 'him', 'Water the fern on Friday'), line('m_2', 'novie', 'I will remind you.')], older: null });
      return new Response('{}', { status: 404 });
    },
    touch: async () => ({}), make: async () => ({}), uuid: () => 'u', tab: () => 't1', now: () => Date.now(), later: () => () => {}, visible: () => true, opening: { take: () => false, still: () => false },
  };
  const { NovieTab } = await d.ssr('/src/v2/data/novie-tab.ts'), NovieChat = foot ? (await d.ssr('/src/v2/next/chat/HerFoot.tsx')).HerFoot : (await d.ssr('/src/v2/surfaces/NovieChat.tsx')).NovieChat, tab = new NovieTab('u1', deps);
  const added = [], did = [];
  if (tasks) { const was = tab.tasks.snapshot(); tab.tasks.snapshot = () => tab.tasks.fake ?? (tab.tasks.fake = { ...was, on: true }); tab.tasks.add = (text) => { added.push(text); tab.tasks.fake = { ...tab.tasks.fake, tries: [{ write: 'w_1', act: 'add', task: null, body: { text }, at: 1, how: 'going' }] }; for (const fn of [...tab.tasks.listeners]) fn(); }; }
  const { ActiveTasksProvider } = await d.ssr('/src/v2/data/active-tasks.tsx'); // the header of the new front end counts what waits
  await d.mount(d.React.createElement(ActiveTasksProvider, null, d.React.createElement(NovieChat, { tab }))); await d.waitFor(() => (foot ? tab.snapshot().at : d.q('[data-novie-tab]')?.dataset.novieTab) === at, { what: 'the talk' });
  for (const name of ['send', 'tellNow', 'stop', 'takeBack', 'allow', 'deny']) tab[name] = async (...a) => { did.push([name, ...a]); };
  const type = (words) => d.act(async () => { tab.type(words); await tick(2); }), enter = () => d.act(async () => { d.q('[data-novie-box]').dispatchEvent(new d.w.KeyboardEvent('keydown', { key: 'Enter', bubbles: true, cancelable: true })); });
  const click = (el) => d.act(async () => { for (const name of ['pointerdown', 'click']) { const e = new d.w.Event(name, { bubbles: true, cancelable: true }); Object.assign(e, { pointerType: 'mouse' }); el.dispatchEvent(e); } await tick(2); });
  return { tab, asked, did, added, copies, type, enter, click, when: (w) => d.q(`[data-novie-when="${w}"]`), of: (id) => d.q(`[data-novie-message=${id}]`) };
}
const RUN = [{ id: 'r_1' }].map((r) => r.id);

test('while she answers he chooses under the box when she gets it, and Send and Enter do that; Stop stands beside it', () => withDom(server, {}, async (d) => {
  const p = await chat(d, { runs: RUN });
  assert.deepEqual([p.when('now').textContent, p.when('after').textContent, d.q('.nxc-tools [data-novie-stop]').textContent], ['Tell her now', 'After this', 'Stop']);
  assert.deepEqual([p.when('now').getAttribute('aria-pressed'), p.when('after').getAttribute('aria-pressed')], ['false', 'true'], 'she is not interrupted unless he says so');
  await p.type('And the lemon tree'); await p.enter(); assert.deepEqual(p.did, [['send']]);
  await d.click(p.when('now')); assert.equal(p.when('now').getAttribute('aria-pressed'), 'true'); await p.enter(); assert.deepEqual(p.did.at(-1), ['tellNow']);
  await d.act(async () => { d.q('.nt-box form').dispatchEvent(new d.w.Event('submit', { bubbles: true, cancelable: true })); }); assert.deepEqual(p.did.map((x) => x[0]), ['send', 'tellNow', 'tellNow']);
  await d.click(d.q('.nxc-tools [data-novie-stop]')); assert.deepEqual(p.did.at(-1), ['stop']);
  assert.ok(d.q('.nt-box form [data-novie-stop], [data-novie-tell]') === null, 'each once');
}));

test('where she can’t be told now, that is off and says why, and what he sends waits', () => withDom(server, {}, async (d) => {
  const p = await chat(d, { runs: RUN, steer: false });
  assert.equal(p.when('now').disabled, true); assert.equal(d.w.document.getElementById(p.when('now').getAttribute('aria-describedby')).textContent, 'This one waits until she is done.');
  await p.type('Later then'); await p.enter(); assert.deepEqual(p.did, [['send']]);
}));

test('nothing is under the box while she isn’t answering', () => withDom(server, {}, async (d) => { await chat(d); assert.ok(d.q('.nxc-tools') === null); }));

test('her name and what she is doing stand in the frame’s header, so the page doesn’t say it once more; until when she sleeps stands below', () => withDom(server, {}, async (d) => {
  await chat(d); assert.ok(d.q('header.nt-bar, .nt-bar') === null); assert.equal(d.qa('h1').filter((h) => h.textContent === 'Novie').length, 1); assert.ok(d.q('[data-next-until]') === null);
  assert.equal(d.q('.nt-box').classList.contains('nx-box') && !!d.q('.nx-box .composer'), true, 'one panel');
}));

test('she sleeps: until when is said on her page, in words', () => withDom(server, {}, async (d) => {
  await chat(d, { she: { novie: 'asleep', wakes: new Date(Date.now() + 3 * 3600_000).toISOString() } }); assert.match(d.q('[data-next-until]').textContent, /^Asleep until \d/);
}));

test('what waits stands in the talk, and under it he changes it or takes it back', () => withDom(server, {}, async (d) => {
  const p = await chat(d, { runs: ['r_1', 'r_2'], waiting: [{ run: 'r_2', message_id: 'w_1', since: Date.now(), why: 'behind', text: 'And the letters', cut: false, files: [] }] }), li = d.q('.nt-scroll [data-novie-waits]');
  assert.equal(!!li && !d.q('.nt-queue') && !d.q('[data-novie-waits-line]'), true, 'in the talk, and nowhere else'); assert.match(li.textContent, /And the letters/);
  await d.click(li.querySelector('[data-novie-change]')); await d.click(li.querySelector('[data-novie-take-back]'));
  assert.deepEqual(p.did.map((x) => [x[0], x.length]), [['takeBack', 2], ['takeBack', 3]]); assert.equal(p.did[1][2], false);
}));

test('a tap on a message opens Copy and Quote, and on his own "Make it a task"', () => withDom(server, {}, async (d) => {
  const p = await chat(d, { tasks: true }), his = p.of('m_1'), hers = p.of('m_2');
  await p.click(his.querySelector('[data-novie-him]')); assert.equal(his.hasAttribute('data-open'), true, 'the mouse too'); assert.equal(hers.hasAttribute('data-open'), false);
  await d.click(his.querySelector('[data-novie-copy]')); assert.deepEqual(p.copies, ['Water the fern on Friday']);
  await d.click(hers.querySelector('[data-next-quote]')); assert.match(p.tab.snapshot().draft, /I will remind you\./);
  assert.ok(hers.querySelector('[data-next-task]') === null, 'her words are no task of his');
  const task = his.querySelector('button[data-next-task]'); assert.equal(task.textContent, 'Make it a task'); await d.click(task); assert.deepEqual(p.added, ['Water the fern on Friday']); assert.ok(his.querySelector('button[data-next-task]') === null, 'one press, one task');
}));

test('without tasks on her side that is said, and there is nothing to press', () => withDom(server, {}, async (d) => {
  const p = await chat(d), it = p.of('m_1').querySelector('[data-next-task]'); assert.equal(it.nodeName, 'SPAN'); assert.equal(it.textContent, 'Make it a task: not there yet');
}));

test('"Talk" says that it isn’t there where it isn’t switched on', () => withDom(server, {}, async (d) => {
  await chat(d); await d.click(d.q('[data-novie-speak]')); assert.equal(d.q('.nxc-told').textContent, 'Not there yet: talking isn’t switched on here.');
}));

test('locked, the page of the new front end stands there and nothing of the talk; "What opens her" leads to its page and opens no window', async () => {
  await withDom(server, {}, async (d) => { await chat(d, { she: { unlocked: false }, at: 'locked' }); assert.deepEqual([d.qa('[data-nx-locked]').length, d.qa('[data-novie-unlock]').length, d.qa('.nt-box, .nt-middle, [data-novie-message]').length], [1, 1, 0]); });
  await withDom(server, {}, async (d) => { const p = await chat(d, { she: { keys: { most: 8, asking: null, list: [{ ask: null, name: null, at: null, noted: true }] } } }); await d.act(async () => { p.tab.keys.show(); await tick(); }); assert.match(d.w.location.hash, /^#\/agents\/more\/opens/); assert.ok(d.q('[data-novie-keys]') === null); });
  await withDom(server, {}, async (d) => { await chat(d, { next: false, she: { unlocked: false }, at: 'locked' }); assert.deepEqual([d.qa('[data-nx-locked]').length, d.qa('.nt-middle [data-novie-unlock]').length], [0, 1], 'today’s page has its own'); });
});

test('without the mark today’s page is what it was: nothing of this shows', () => withDom(server, {}, async (d) => {
  await chat(d, { next: false, runs: ['r_1', 'r_2'], waiting: [{ run: 'r_2', message_id: 'w_1', since: Date.now(), why: 'behind', text: 'And the letters', cut: false, files: [] }] });
  assert.equal(d.qa('[class*="nxc-"], [class*="nx-"]').length, 0); assert.equal(!!d.q('.nt-queue') && !!d.q('.nt-box form [data-novie-stop]') && !!d.q('.nt-row'), true);
}));

const asksRow = (more = {}) => ({ task: 't_1', title: 'Photos for the first listing', state: 'needs_you', why: null, round: 3, question: 'Which picture should come first?', choices: ['The dark one', 'The bright one'], result: null, cut: false, kept: true, stopping: false, since: 5, updated: 5, can: { reply: true, stop: true, retry: false, done: false }, ...more });
/** Chat with these tasks of hers. What he answers is written down, and nothing is asked of a server. */
async function withRows(d, rows, { gap = 0, ...more } = {}) {
  (await d.ssr('/src/v2/lib/question-room.ts')).GAP.ms = gap;
  const p = await chat(d, more), store = p.tab.tasks, said = []; store.answer = (...a) => { said.push(a); }; store.busy = () => d.busy ?? false;
  const put = (list, over = {}) => d.act(async () => { store.set({ on: true, list: { rows: list, needs: list.length, number: 1, at: 1 }, ...over }); await tick(2); }); await put(rows); if (!gap) await d.waitFor(() => !d.q('[data-next-his]')?.disabled, { what: 'that it takes a press' });
  return { ...p, said, put, ask: () => d.q('[data-next-ask]'), choices: () => d.qa('button[data-next-choice]').map((b) => b.textContent), his: (w) => d.q(`[data-next-his="${w}"]`) };
}

test('her question about a task stands in the box: her choices letter for letter, and a press answers this task and this round', () => withDom(server, {}, async (d) => {
  const odd = ['  The dark one ', 'the BRIGHT one…'], p = await withRows(d, [asksRow({ choices: odd })]);
  assert.equal(d.q('.nx-box').contains(p.ask()) && p.ask().closest('form') === null, true); assert.equal(p.ask().querySelector('b').textContent, 'Which picture should come first?');
  assert.deepEqual(p.choices(), odd); await d.click(d.q('[data-next-choice="1"]')); assert.deepEqual(p.said, [['t_1', 3, { choice: 1 }]]);
}));

test('more than three choices, or one that is no button: all of them are plain text and none is a button, also not the first three', () => withDom(server, {}, async (d) => {
  for (const choices of [['a', 'b', 'c', 'd'], ['a', 'x'.repeat(81)], ['a', 'two\nlines'], ['a', ' ']]) {
    const p = await withRows(d, [asksRow({ choices })]); assert.deepEqual(p.choices(), [], JSON.stringify(choices)); assert.deepEqual(d.qa('[data-next-choices="text"] li').map((l) => l.textContent), choices); assert.equal(!!p.his('notYet'), true, 'he can still answer');
  }
  const p = await withRows(d, [asksRow({ choices: ['a', 'b', 'c'] })]); assert.deepEqual(p.choices(), ['a', 'b', 'c']);
}));

test('"Not yet" and "You find out" are his, apart from her choices, and go as these English words in every language', async () => {
  for (const locale of ['en-GB', 'de-DE']) await withDom(server, {}, async (d) => {
    const { applyPreferencesLocally } = await d.ssr('/src/shared/user-preferences.ts'); applyPreferencesLocally({ locale });
    const p = await withRows(d, [asksRow()]); await d.waitFor(() => p.his('notYet')?.textContent === { 'en-GB': 'Not yet', 'de-DE': 'Noch nicht' }[locale], { what: `the button in ${locale}` }); const group = p.his('notYet').closest('[role=group]');
    assert.equal(group === p.his('findOut').closest('[role=group]') && !group.querySelector('[data-next-choice]'), true); if (locale === 'en-GB') assert.equal(group.getAttribute('aria-label'), 'Your answer');
    await d.click(p.his('notYet')); await d.click(p.his('findOut')); assert.deepEqual(p.said, [['t_1', 3, { text: 'Not yet' }], ['t_1', 3, { text: 'You find out' }]], locale);
    applyPreferencesLocally({ locale: 'en-GB' });
  });
});

test('his own words are always possible: the box stays, and what he writes goes as his words and answers nothing by itself', () => withDom(server, {}, async (d) => {
  const p = await withRows(d, [asksRow()]); await p.type('The dark one'); await p.enter(); assert.deepEqual([p.did, p.said], [[['send']], []]); assert.equal(!!p.ask().querySelector('p > button'), true, 'and the way into the task, where they are the answer');
}));

test('buttons only while the question is open: off while an answer is under way, and gone once it is answered; one question at a time, the oldest first', () => withDom(server, {}, async (d) => {
  const p = await withRows(d, [asksRow({ task: 't_2', since: 9, question: 'Later?' }), asksRow()]); assert.equal(p.ask().dataset.nextAsk, 't_1'); assert.equal(d.qa('[data-next-ask]').length, 1);
  d.busy = true; await p.put([asksRow()]); assert.equal(d.qa('[data-next-ask] .nx-actions button, [data-next-his]').every((b) => b.disabled), true);
  d.busy = false; await p.put([asksRow({ state: 'working' })]); assert.ok(p.ask() === null); await p.put([asksRow({ state: 'needs_you', question: null })]); assert.ok(p.ask() === null);
}));

test('a second tap never answers the next question: one that has just come takes no press, neither on her choices nor on his, and after a moment it does', () => withDom(server, {}, async (d) => {
  const next = asksRow({ task: 't_2', since: 9, question: 'Later?' }), p = await withRows(d, [asksRow(), next], { gap: 250 }), choice = () => d.q('[data-next-choice="0"]');
  await d.click(choice()); await d.click(p.his('notYet')); assert.deepEqual(p.said, [], 'the first one neither, when it comes'); await d.waitFor(() => !choice().disabled, { what: 'that it takes a press' });
  await d.click(choice()); await p.put([next]); assert.equal(p.ask().dataset.nextAsk, 't_2', 'the next one stands in its place'); await d.click(choice()); await d.click(p.his('findOut'));
  assert.deepEqual(p.said, [['t_1', 3, { choice: 0 }]], 'the second tap of a double tap answers nothing');
  await p.put([asksRow({ ...next, round: 4 })]); assert.equal(choice().disabled && p.his('notYet').disabled, true, 'another question about the same task is a new one too');
  await d.waitFor(() => !choice().disabled, { what: 'the second one takes a press' }); await d.click(choice()); assert.deepEqual(p.said.at(-1), ['t_2', 4, { choice: 0 }]);
}));

test('"Make it a task" says what became of it, and goes on saying it: refused, no word he types afterwards makes it a task', () => withDom(server, {}, async (d) => {
  const p = await withRows(d, []), store = p.tab.tasks, at = () => p.of('m_1').querySelector('[data-next-task]').dataset.nextTask, set = (...each) => d.act(async () => { for (const x of each) store.set(x); await tick(2); });
  store.add = (text) => store.set({ tries: [{ write: 'w_1', act: 'add', task: null, body: { text }, at: 1, how: 'going' }], why: {} });
  await d.click(p.of('m_1').querySelector('button[data-next-task]')); assert.equal(at(), 'taskGoing');
  // As the store does it when the server says no: first the try goes, then the reason comes; and typing takes the reason away.
  await set({ tries: [] }, { why: { '': 'limit' } }); assert.equal(at(), 'taskBack'); await d.act(async () => { store.type('', 'Something else'); await tick(2); }); assert.deepEqual([store.snapshot().why, at()], [{}, 'taskBack']);
}));

test('"Make it a task": made, it says so; left while nobody could tell, it says that his words are back', async () => {
  for (const [how, want] of [['going', 'taskMade'], ['lost', 'taskBack']]) await withDom(server, {}, async (d) => {
    const p = await withRows(d, []), store = p.tab.tasks, is = () => p.of('m_1').querySelector('[data-next-task]').dataset.nextTask, it = (text) => ({ write: 'w_1', act: 'add', task: null, body: { text }, at: 1, how });
    store.add = (text) => store.set({ tries: [it(text)], why: {} }); await d.click(p.of('m_1').querySelector('button[data-next-task]')); assert.equal(is(), how === 'lost' ? 'taskLost' : 'taskGoing');
    await d.act(async () => { store.set({ tries: [] }); await tick(2); }); assert.equal(is(), want);
  });
});

test('never for a permission: none of these buttons stands at an Allow, whether a task asks for it or she does in the talk', () => withDom(server, {}, async (d) => {
  const p = await withRows(d, [asksRow({ why: 'approval' })]); assert.ok(p.ask() === null);
  const card = { run: 'r_1', request: 'a_1', generation: 1, command: 'ls', reason: 'looks', choices: ['once', 'deny'], expires: new Date(Date.now() + 300000).toISOString() };
  const q = await withRows(d, [asksRow()], { runs: RUN, she: { approval: card } }); await d.waitFor(() => d.q('[data-novie-ask]'), { what: 'her card' });
  assert.ok(q.ask() === null, 'the permission comes first and alone'); assert.ok(d.q('[data-next-his], [data-next-choice]') === null); assert.equal(d.q('[data-novie-ask]').hasAttribute('data-sky-glass') || !!d.q('[data-novie-ask]').closest('[data-sky-glass]'), false, 'and nothing of the picture is drawn as seen through it');
}));

test('on a computer her tasks stand beside the talk, once; on a phone, on today’s page and while a list of hers is open they don’t', async () => {
  for (const [wide, next, there] of [[true, true, true], [false, true, false], [true, false, false]]) await withDom(server, {}, async (d) => {
    const was = d.w.matchMedia; d.w.matchMedia = (q) => ({ matches: q === '(min-width: 1120px)' ? wide : false, media: q, addEventListener() {}, removeEventListener() {}, addListener() {}, removeListener() {} });
    try { await withRows(d, [asksRow({ state: 'working' })], { next }); if (there) await d.waitFor(() => d.q('.nxc-side [data-next-beside]'), { what: 'the tasks' }); else await d.settle(200); assert.equal(d.qa('[data-next-beside]').length, there ? 1 : 0); } finally { d.w.matchMedia = was; }
  });
});

test('while she asks for a permission the tasks don’t come in beside the talk and push her question aside; those that stand there stay', async () => {
  for (const first of ['asks', 'tasks']) await withDom(server, {}, async (d) => {
    const was = d.w.matchMedia; d.w.matchMedia = (q) => ({ matches: /1120px/.test(q), media: q, addEventListener() {}, removeEventListener() {} });
    try {
      const card = { run: 'r_1', request: 'a_1', generation: 1, command: 'ls', reason: 'looks', choices: ['once', 'deny'], expires: new Date(Date.now() + 300000).toISOString() }, she = first === 'asks' ? { approval: card } : {}, side = () => d.qa('[data-next-beside]').length;
      const p = await withRows(d, [asksRow({ state: 'working' })], { runs: RUN, she });
      if (first === 'asks') { await d.waitFor(() => d.q('[data-novie-ask]'), { what: 'her card' }); await d.settle(200); assert.equal(side(), 0, 'nothing comes in'); return; }
      await d.waitFor(() => side() === 1, { what: 'the tasks' }); await d.act(async () => { p.tab.set({ card, cardEnds: Date.now() + 300000 }); await tick(2); }); await d.waitFor(() => d.q('[data-novie-ask]'), { what: 'her card' }); await d.settle(200); assert.equal(side(), 1, 'and nothing goes');
    } finally { d.w.matchMedia = was; }
  });
});

test('the logo stays, and the page with it, when she begins to ask and when that is over', () => withDom(server, {}, async (d) => {
  const { NextLogo } = await d.ssr('/src/v2/next/NextLogo.tsx'), { SessionContext } = await d.ssr('/src/v2/data/session.tsx'), { tellHer } = await d.ssr('/src/v2/data/novie-mood.ts'), lit = () => d.q('.nx-logo')?.dataset.lit;
  const says = (asksUntil) => d.act(async () => { tellHer({ at: 'open', mood: 'awake', working: false, running: false, asleepOver: false, wrote: false, stop: null, asksUntil }); await tick(2); });
  await says(0); await d.mount(d.React.createElement(SessionContext.Provider, { value: { user: { id: 'u1' }, signOut() {}, setDiaryEnabled() {} } }, d.React.createElement(NextLogo, { size: 34 })));
  assert.equal(lit(), undefined); await says(Date.now() + 60000); assert.equal(lit(), 'needs'); await says(0); assert.equal(lit(), undefined); assert.ok(d.q('.nx-logo') !== null); await d.act(async () => { tellHer(null); });
}));

test('every rule of its stylesheet stands under the mark of the new front end', () => {
  const css = [...['chat/chat', 'chat/box', 'chat/question', 'his-answer']].map((f) => fs.readFileSync(path.join(__dirname, `../../src/v2/next/${f}.css`), 'utf8')).join('\n').replace(/\/\*[\s\S]*?\*\//g, '');
  for (const rule of css.replace(/@(?:media|supports)[^{]*\{/g, '').split('}').map((r) => r.split('{')[0].trim()).filter(Boolean)) for (const one of rule.split(/,(?![^(]*\))/)) assert.match(one.trim(), /^html\[data-front="next"\](\[data-short-viewport\]|\[data-motion="reduce"\])?(:root)? /, one);
});

test('the box on her other pages: the same draft, his words go as in the talk, he stays there and a line leads to it; while she asks to be allowed something there is none, and none while she is locked', () => withDom(server, { hash: '#/agents/more/made' }, async (d) => {
  const p = await chat(d, { foot: true }); assert.equal(d.qa('[data-next-foot] [data-novie-box]').length, 1); assert.equal(d.q('[data-next-foot-talk]'), null);
  await p.enter(); assert.deepEqual(p.did, [['send']], 'the box itself decides about an empty one'); assert.equal(d.q('[data-next-foot-talk]'), null, 'nothing went');
  await p.type('Show me the fern'); await p.enter(); assert.deepEqual(p.did.at(-1), ['send']);
  const way = d.q('.nx-foot-sent[role="status"] > a'); assert.deepEqual([way.getAttribute('href'), way.textContent, d.w.location.hash], ['#/agents', 'Sent. Her answer comes in our talk', '#/agents/more/made']);
  await d.act(async () => { p.tab.set({ note: { code: 'lost', cameBack: true, retryAfter: null } }); }); assert.equal(d.q('[data-next-foot-talk]'), null, 'it came back: the box says why, and nothing claims that it was sent');
  await d.act(async () => { p.tab.set({ card: { request: 'q1' } }); }); assert.equal(d.q('[data-next-foot]'), null);
}));
test('the box on her other pages: not while she is locked', () => withDom(server, {}, async (d) => { await chat(d, { foot: true, at: 'locked', she: { unlocked: false } }); assert.equal(d.q('[data-next-foot]'), null); }));
