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
async function chat(d, { next = true, runs = [], waiting = [], steer = true, tasks = false, she = {}, at = 'open' } = {}) {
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
  const { NovieTab } = await d.ssr('/src/v2/data/novie-tab.ts'), { NovieChat } = await d.ssr('/src/v2/surfaces/NovieChat.tsx'), tab = new NovieTab('u1', deps);
  const added = [], did = [];
  if (tasks) { const was = tab.tasks.snapshot(); tab.tasks.snapshot = () => tab.tasks.fake ?? (tab.tasks.fake = { ...was, on: true }); tab.tasks.add = (text) => { added.push(text); }; }
  await d.mount(d.React.createElement(NovieChat, { tab })); await d.waitFor(() => d.q('[data-novie-tab]')?.dataset.novieTab === at, { what: 'the talk' });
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
  assert.equal(d.q('.nt-box form [data-novie-stop], [data-novie-tell]'), null, 'each once');
}));

test('where she can’t be told now, that is off and says why, and what he sends waits', () => withDom(server, {}, async (d) => {
  const p = await chat(d, { runs: RUN, steer: false });
  assert.equal(p.when('now').disabled, true); assert.equal(d.w.document.getElementById(p.when('now').getAttribute('aria-describedby')).textContent, 'This one waits until she is done.');
  await p.type('Later then'); await p.enter(); assert.deepEqual(p.did, [['send']]);
}));

test('nothing is under the box while she isn’t answering', () => withDom(server, {}, async (d) => { await chat(d); assert.equal(d.q('.nxc-tools'), null); }));

test('her name and what she is doing stand in the frame’s header, so the page doesn’t say it once more; until when she sleeps stands below', () => withDom(server, {}, async (d) => {
  await chat(d); assert.equal(d.q('header.nt-bar, .nt-bar'), null); assert.equal(d.qa('h1').filter((h) => h.textContent === 'Novie').length, 1); assert.equal(d.q('[data-next-until]'), null);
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
  assert.equal(hers.querySelector('[data-next-task]'), null, 'her words are no task of his');
  const task = his.querySelector('button[data-next-task]'); assert.equal(task.textContent, 'Make it a task'); await d.click(task); assert.deepEqual(p.added, ['Water the fern on Friday']); assert.equal(his.querySelector('button[data-next-task]'), null, 'one press, one task');
}));

test('without tasks on her side that is said, and there is nothing to press', () => withDom(server, {}, async (d) => {
  const p = await chat(d), it = p.of('m_1').querySelector('[data-next-task]'); assert.equal(it.nodeName, 'SPAN'); assert.equal(it.textContent, 'Make it a task: not there yet');
}));

test('"Talk" says that it isn’t there where it isn’t switched on', () => withDom(server, {}, async (d) => {
  await chat(d); await d.click(d.q('[data-novie-speak]')); assert.equal(d.q('.nxc-told').textContent, 'Not there yet: talking isn’t switched on here.');
}));

test('locked, the page of the new front end stands there and nothing of the talk; "What opens her" leads to its page and opens no window', async () => {
  await withDom(server, {}, async (d) => { await chat(d, { she: { unlocked: false }, at: 'locked' }); assert.deepEqual([d.qa('[data-nx-locked]').length, d.qa('[data-novie-unlock]').length, d.qa('.nt-box, .nt-middle, [data-novie-message]').length], [1, 1, 0]); });
  await withDom(server, {}, async (d) => { const p = await chat(d, { she: { keys: { most: 8, asking: null, list: [{ ask: null, name: null, at: null, noted: true }] } } }); await d.act(async () => { p.tab.keys.show(); await tick(); }); assert.match(d.w.location.hash, /^#\/agents\/more\/opens/); assert.equal(d.q('[data-novie-keys]'), null); });
  await withDom(server, {}, async (d) => { await chat(d, { next: false, she: { unlocked: false }, at: 'locked' }); assert.deepEqual([d.qa('[data-nx-locked]').length, d.qa('.nt-middle [data-novie-unlock]').length], [0, 1], 'today’s page has its own'); });
});

test('without the mark today’s page is what it was: nothing of this shows', () => withDom(server, {}, async (d) => {
  await chat(d, { next: false, runs: ['r_1', 'r_2'], waiting: [{ run: 'r_2', message_id: 'w_1', since: Date.now(), why: 'behind', text: 'And the letters', cut: false, files: [] }] });
  assert.equal(d.qa('[class*="nxc-"], [class*="nx-"]').length, 0); assert.equal(!!d.q('.nt-queue') && !!d.q('.nt-box form [data-novie-stop]') && !!d.q('.nt-row'), true);
}));

test('every rule of its stylesheet stands under the mark of the new front end', () => {
  const css = fs.readFileSync(path.join(__dirname, '../../src/v2/next/chat/chat.css'), 'utf8').replace(/\/\*[\s\S]*?\*\//g, '');
  for (const rule of css.split('}').map((r) => r.split('{')[0].trim()).filter(Boolean)) for (const one of rule.split(/,(?![^(]*\))/)) assert.match(one.trim(), /^html\[data-front="next"\] /, one);
});
