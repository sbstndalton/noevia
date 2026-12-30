'use strict';
// What isn't everybody's yet (data/try-new.ts, shell/TryNew.tsx): only for an account the server names, only once it is switched on here, each thing by itself. And the first of them, the row
// "Our tasks" in her menu (shell/nav-tasks.ts, Rail.tsx). Made-up servers; no network.
// The older agents' page behind the address has a panel that can be dragged wider.
if (!globalThis.DOMRect) { globalThis.DOMRect = class { constructor(x = 0, y = 0, w = 0, h = 0) { Object.assign(this, { x, y, width: w, height: h, top: y, left: x, right: x + w, bottom: y + h }); } }; }
if (!globalThis.ResizeObserver) { globalThis.ResizeObserver = class { observe() {} unobserve() {} disconnect() {} }; }
const test = require('node:test');
const assert = require('node:assert/strict');
const { startServer, withDom } = require('./v2-dom-harness.cjs');

let server;
test.before(async () => { server = await startServer(); });
test.after(async () => { await server.close(); });

const TASKS = 'noevia.v2.tryNew.tasks.u1', NAV = 'noevia.v2.tryNew.nav.u1', HAS = 'noevia.v2.hasTasks.u1';
const soon = () => new Date(Date.now() + 300000).toISOString();
const HERS = { agents: true, novieTab: true, tryNew: true };

/** `flags`: the server's switches; a promise: not answered yet; 'none': no answer at all. */
const features = (flags) => (flags === 'none' ? new Response('{}', { status: 502 }) : Promise.resolve(flags).then((f) => ({ flags: f, features: [] })));
const put = (d, store) => { for (const [k, v] of Object.entries(store)) d.w.localStorage.setItem(k, JSON.stringify(v)); };

async function list(flags, store, things, fn) {
  await withDom(server, { handler: (p) => (p === '/api/features' ? features(flags) : undefined) }, async (d) => {
    put(d, store); (await d.ssr('/src/shared/request-cache.ts')).clearRequestCache();
    const { TryNew } = await d.ssr('/src/v2/shell/TryNew.tsx');
    await d.mount(d.React.createElement(TryNew, things ? { things } : {})); await d.settle(60);
    await fn(d, () => d.qa('[data-try-new]').map((x) => `${x.dataset.tryNew} ${x.querySelector('[role="switch"]').getAttribute('aria-checked')}`));
  });
}

test('in Settings: nothing for anybody the server doesn\'t name, nothing while there is nothing to try, and her tasks only with her', async () => {
  const both = ['tasks', 'nav'];
  for (const [flags, want] of [[{ novieTab: true }, []], [{}, []], ['none', []], [HERS, ['tasks false', 'nav false']], [{ tryNew: true }, ['nav false']]]) await list(flags, {}, both, async (d, rows) => assert.deepEqual(rows(), want, JSON.stringify(flags)));
  await list(HERS, {}, [], async (d) => assert.equal(d.q('[data-try-new-list]'), null, 'no heading over nothing'));
});

test('one press on and one press off, each thing by itself, kept on this device; something odd in the browser is no yes', async () => {
  await list(HERS, {}, ['tasks', 'nav'], async (d, rows) => {
    const stored = () => [TASKS, NAV].map((k) => JSON.parse(d.w.localStorage.getItem(k)));
    await d.click(d.q('[data-try-new="tasks"] [role="switch"]')); assert.deepEqual([rows(), stored()], [['tasks true', 'nav false'], [true, null]]);
    await d.click(d.q('[data-try-new="tasks"] [role="switch"]')); assert.deepEqual([rows(), stored()], [['tasks false', 'nav false'], [false, null]]);
  });
  for (const odd of ['yes', 1, { on: true }]) await list(HERS, { [TASKS]: odd }, ['tasks'], async (d, rows) => assert.deepEqual(rows(), ['tasks false'], JSON.stringify(odd)));
});

test('what is offered in Settings has something behind it', async () => {
  await withDom(server, {}, async (d) => {
    const { TRYABLE } = await d.ssr('/src/v2/data/try-new.ts');
    const shell = require('node:fs').readFileSync(require('node:path').join(__dirname, '../../src/v2/shell/AppShell.tsx'), 'utf8');
    for (const thing of TRYABLE) assert.match(shell, new RegExp(`useTrying\\('${thing}'\\)`), `"${thing}" stands in Settings, and AppShell never asks whether it is on`);
  });
});

/** The whole app, her talk open. */
async function app({ flags = HERS, store = {}, phone = true, tasks }, fn) {
  const handler = (p) => {
    if (tasks && p === '/api/novie-tab/tasks') return tasks(p);
    if (p === '/api/workspace') return { projects: [], freeChats: [] };
    if (p === '/api/features') return features(flags);
    if (p.startsWith('/api/agents/summary')) return { needsYou: 0, unread: 0, running: 0, since: 1, away: { finished: 0, outputs: 0, needs: 0, lines: [] }, agent: { name: 'x', status: 'idle', last: null } };
    if (p.startsWith('/api/agents/runs')) return { runs: [] };
    if (p.startsWith('/api/agents/feed')) return { items: [], next: null };
    if (p === '/api/agents/settings') return { paused: false, fullAuto: false, dailyTokenCap: 0, usedToday: 0, runTokenCap: 0, maxRunSecs: 0 };
    if (p === '/api/channels') return { channels: [] };
    if (p === '/api/novie-tab/status') return { unlocked: true, until: soon(), novie: 'awake', wakes: null, runs: [], approval: null };
    if (p.startsWith('/api/novie-tab/history')) return { messages: [{ message: 'm1', at: soon(), who: 'novie', text: 'Hi there.', cut: false, pictures: 0 }], older: null };
    return undefined;
  };
  await withDom(server, { role: 'admin', hash: '#/agents', handler }, async (d) => {
    d.w.matchMedia = (q) => ({ matches: (phone && q === '(max-width: 767px)') || q === '(prefers-reduced-motion: reduce)', addEventListener() {}, removeEventListener() {} });
    d.w.DOMRect = globalThis.DOMRect; d.w.ResizeObserver = globalThis.ResizeObserver;
    put(d, store); (await d.ssr('/src/shared/request-cache.ts')).clearRequestCache();
    const load = async (file, name) => (await d.ssr(`/src/v2/${file}`))[name], E = d.React.createElement;
    const around = [await load('lib/unfinished.tsx', 'UnfinishedProvider'), await load('data/workspace.tsx', 'WorkspaceProvider'), await load('data/active-tasks.tsx', 'ActiveTasksProvider'), await load('data/agents-availability.tsx', 'AgentsAvailabilityProvider')];
    await d.mount(around.reduceRight((child, P) => E(P, null, child), E(await load('shell/AppShell.tsx', 'AppShell')))); await d.settle(500);
    const { tellNavTasks } = await d.ssr('/src/v2/shell/nav-tasks.ts');
    const tell = (what) => d.act(async () => { tellNavTasks(what); });
    if (phone) { await d.click(await d.waitFor(() => d.q('main [data-menu-button]'), { what: 'the menu button' })); await d.settle(300); }
    const row = () => [...d.w.document.querySelectorAll('.nav-i')].find((x) => /^Our tasks/.test(x.textContent)) ?? null;
    try { await fn({ ...d, tell, row, count: () => row()?.querySelector('[data-task-count]')?.textContent ?? null }); } finally { await tell(null); (await d.ssr('/src/v2/data/streaming-state.ts')).clearChatStreams(); }
  });
}

test('"Our tasks" in her menu: under "Our talk", with the number that waits, and it leads to them', async () => {
  for (const phone of [true, false]) await app({ phone, store: { [TASKS]: true } }, async (d) => {
    assert.equal(d.row(), null, 'her door has not said that there are any');
    await d.tell({ on: true, count: 3 });
    assert.deepEqual([d.row()?.firstElementChild.nextElementSibling.textContent, d.count()], ['Our tasks', '3']);
    const talk = [...d.w.document.querySelectorAll('.nav-i')].find((x) => /^Our talk/.test(x.textContent));
    assert.ok(talk.compareDocumentPosition(d.row()) & 4, 'under the talk');
    for (const none of [0, null]) { await d.tell({ on: true, count: none }); assert.equal(d.count(), null, `${none}: no number`); assert.ok(d.row()); }
    await d.click(d.row()); await d.settle(60);
    assert.equal(d.w.location.hash, '#/agents/our-tasks');
    await d.tell({ on: false, count: null }); assert.equal(d.row(), null, 'a door without tasks');
  });
});

test('no row for anybody who has not switched it on, or whom the server doesn\'t name; what was there last time is there again without a number', async () => {
  for (const [what, given] of [['not switched on', {}], ['switched on, not named', { flags: { agents: true, novieTab: true }, store: { [TASKS]: true } }], ['only the navigation', { store: { [NAV]: true } }]]) {
    await app(given, async (d) => { await d.tell({ on: true, count: 3 }); assert.equal(d.row(), null, what); });
  }
  await app({ flags: { ...HERS, novieTasks: true }, store: { [TASKS]: true, [HAS]: true } }, async (d) => { assert.ok(d.row()); assert.equal(d.count(), null); });
  await app({ store: { [TASKS]: true, [HAS]: true } }, async (d) => assert.equal(d.row(), null, 'the server keeps none any more'));
});

test('her tasks, switched on: the number comes from the server, and the row opens the page; without the switch nothing is asked', async () => {
  const task = (id, state) => ({ id, request: `Task ${id}`, state, why: null, question: state === 'needs_you' ? 'Which?' : null, choices: [], result: null, cut: false, stopping: false, answer: null, changed: 1 });
  for (const on of [true, false]) {
    const asked = [];
    await app({ flags: { ...HERS, novieTasks: true }, store: { [TASKS]: on }, tasks: (p) => { asked.push(p); return { tasks: [task('a', 'needs_you'), task('b', 'working')], reached: true }; } }, async (d) => {
      if (!on) { assert.equal(d.row(), null); assert.deepEqual(asked, []); return; }
      await d.waitFor(() => d.count() === '1', { what: 'the number that waits' });
      await d.click(d.row()); await d.settle(200);
      assert.equal(d.w.location.hash, '#/agents/our-tasks');
      assert.match(d.q('main').textContent, /Task a[\s\S]*Task b/);
    });
  }
});
