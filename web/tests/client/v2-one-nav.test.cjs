'use strict';
// The one navigation in the whole app (shell/OneNav.tsx, HeaderEnd.tsx, nav-look.ts): who is offered it, what a press does, and that today's look is there without it.
// What stands where is v2-nav-list's. Made-up servers; no network.
const test = require('node:test');
const assert = require('node:assert/strict');
const { startServer, withDom } = require('./v2-dom-harness.cjs');

let server;
test.before(async () => { server = await startServer(); });
test.after(async () => { await server.close(); });

const WANTED = 'noevia.v2.tryNew.nav.u1', PAGE = 'noevia.v2.lastPage.u1', TASKS = 'noevia.v2.tryNew.tasks.u1';
const soon = () => new Date(Date.now() + 300000).toISOString();
const BOTH = { agents: true, novieTab: true, tryNew: true, codeHarness: true, workspaceNovieComputer: true };

/** The whole app. `flags`: the server's switches (a promise: not answered yet; 'none': no answer at all). */
async function app({ flags = BOTH, phone = true, hash = '', store = { [WANTED]: true }, open = true, role = 'admin', summary }, fn) {
  const status = open ? { unlocked: true, until: soon(), novie: 'awake', wakes: null, runs: [], approval: null } : { unlocked: false };
  const handler = (p) => {
    if (p === '/api/workspace') return { projects: [], freeChats: [] };
    if (p === '/api/features') return flags === 'none' ? new Response('{}', { status: 502 }) : Promise.resolve(flags).then((f) => ({ flags: f, features: [] }));
    if (p.startsWith('/api/agents/summary')) return summary ? summary() : { needsYou: 0, unread: 0, running: 0, since: 1, away: { finished: 0, outputs: 0, needs: 0, lines: [] }, agent: { name: 'x', status: 'idle', last: null } };
    if (p.startsWith('/api/agents/runs')) return { runs: [] };
    if (p.startsWith('/api/agents/feed')) return { items: [], next: null };
    if (p === '/api/agents/settings') return { paused: false, fullAuto: false, dailyTokenCap: 0, usedToday: 0, runTokenCap: 0, maxRunSecs: 0 };
    if (p === '/api/channels') return { channels: [] };
    if (p.startsWith('/api/code/active')) return { tasks: [], total: 0 };
    if (p === '/api/novie-tab/status') return status;
    if (p.startsWith('/api/novie-tab/history')) return { messages: [{ message: 'm1', at: soon(), who: 'novie', text: 'Hi there.', cut: false, pictures: 0 }], older: null };
    return undefined;
  };
  await withDom(server, { role, hash, handler }, async (d) => {
    d.w.matchMedia = (q) => ({ matches: (phone && q === '(max-width: 767px)') || q === '(prefers-reduced-motion: reduce)', addEventListener() {}, removeEventListener() {} });
    for (const [k, v] of Object.entries(store)) d.w.localStorage.setItem(k, typeof v === 'string' && v.startsWith('raw:') ? v.slice(4) : JSON.stringify(v));
    (await d.ssr('/src/shared/request-cache.ts')).clearRequestCache();
    const load = async (file, name) => (await d.ssr(`/src/v2/${file}`))[name];
    const E = d.React.createElement;
    const around = [await load('lib/unfinished.tsx', 'UnfinishedProvider'), await load('data/workspace.tsx', 'WorkspaceProvider'), await load('data/active-tasks.tsx', 'ActiveTasksProvider'), await load('data/agents-availability.tsx', 'AgentsAvailabilityProvider')];
    await d.mount(around.reduceRight((child, P) => E(P, null, child), E(await load('shell/AppShell.tsx', 'AppShell'))));
    await d.settle(500);
    try { await fn(d); } finally { (await d.ssr('/src/v2/data/streaming-state.ts')).clearChatStreams(); }
  });
}
const bar = (d) => d.qa('[data-one-bar] [data-phone-tab]').map((b) => b.dataset.phoneTab);
const rows = (d, where) => d.qa(`${where} [data-one-place]`).map((b) => b.dataset.onePlace);
const old = (d) => d.qa('[data-slim-menu], .second-menu, nav.tabbar:not(.one-bar), [data-phone-tab="settings"]').length;
const at = (d) => d.w.location.hash;

test('it is there only for an account the server names, and only once it is switched on; no answer is today\'s look', async () => {
  for (const phone of [true, false]) {
    for (const [what, given] of [['not named', { flags: { ...BOTH, tryNew: undefined } }], ['named, not switched on', { store: {} }], ['named, something odd stored', { store: { [WANTED]: 'yes' } }], ['no answer', { flags: 'none' }]]) {
      await app({ phone, ...given }, async (d) => {
        assert.equal(d.q('[data-nav="one"], [data-one-bar], [data-one-side], [data-one-settings]'), null, what);
        assert.ok(old(d) > 0, `${what}: today's navigation`);
      });
    }
    await app({ phone }, async (d) => { assert.ok(d.q('[data-nav="one"]')); assert.equal(old(d), 0, 'nothing of the old one beside it'); });
  }
});

test('her tasks: their place and number as they are told, the place again before anybody has told it, and no number then', async () => {
  const badge = (d) => d.q('[data-phone-tab="tasks"] .one-badge')?.textContent ?? null;
  const tell = async (d, what) => { const { tellNavTasks } = await d.ssr('/src/v2/shell/nav-tasks.ts'); await d.act(async () => { tellNavTasks(what); }); };
  await app({ hash: '#/agents', store: { [WANTED]: true, [TASKS]: true } }, async (d) => {
    await d.waitFor(() => d.q('[data-novie-tab="open"]'), { what: 'her talk' });
    assert.ok(!bar(d).includes('tasks'), 'nobody has said that there are any');
    await tell(d, { on: true, count: 2 });
    assert.deepEqual([bar(d).slice(0, 3), badge(d)], [['agent', 'tasks', 'screen'], '2']);
    assert.match(d.q('[data-phone-tab="tasks"] .sr-only').textContent, /2/, 'and it is said');
    await tell(d, { on: true, count: 0 }); assert.equal(badge(d), null, 'nothing waits: no number');
    await tell(d, { on: true, count: null }); assert.deepEqual([bar(d).includes('tasks'), badge(d)], [true, null], 'not known: no number');
    assert.equal(JSON.parse(d.w.localStorage.getItem('noevia.v2.hasTasks.u1')), true);
    await tell(d, { on: false, count: null }); assert.ok(!bar(d).includes('tasks'), 'a door without them');
    assert.equal(JSON.parse(d.w.localStorage.getItem('noevia.v2.hasTasks.u1')), false);
    await tell(d, null);
  });
  await app({ hash: '#/diary', store: { [WANTED]: true, [TASKS]: true, 'noevia.v2.hasTasks.u1': true } }, async (d) => {
    assert.deepEqual([bar(d).includes('tasks'), badge(d)], [true, null], 'there before he has unlocked her, without a number');
  });
  await app({ hash: '#/diary', flags: { tryNew: true }, store: { [WANTED]: true, [TASKS]: true, 'noevia.v2.hasTasks.u1': true } }, async (d) => assert.ok(!bar(d).includes('tasks'), 'without Novie never'));
  await app({ hash: '#/diary', store: { [WANTED]: true, 'noevia.v2.hasTasks.u1': true } }, async (d) => assert.ok(!bar(d).includes('tasks'), 'the tasks have a switch of their own'));
});

test('a phone: her bar with Code beside it, Settings at the end of the header, and every press leads where it says', async () => {
  await app({ hash: '#/agents' }, async (d) => {
    await d.waitFor(() => bar(d).includes('code'), { what: 'Code beside the bar' });
    assert.deepEqual(bar(d), ['agent', 'screen', 'code'], 'no tasks at her door: no place for them');
    assert.equal(d.q('[data-one-bar] [aria-current]').dataset.phoneTab, 'agent');
    await d.click(d.q('main [data-one-settings]'));
    await d.settle(60);
    assert.match(at(d), /^#\/settings/);
    assert.deepEqual([bar(d), d.q('[data-one-bar] [aria-current]')], [['agent', 'screen', 'code'], null], 'the bar stays, nothing in it is lit');
    await d.click(d.q('[data-phone-tab="screen"]'));
    await d.settle(60);
    assert.equal(at(d), '#/workspace/novie-computer');
    await d.click(d.q('[data-phone-tab="agent"]'));
    await d.settle(60);
    assert.equal(at(d), '#/agents');
  });
});

test('in Code there is no bar, but at the header\'s end one way back to her, on the list and in a task', async () => {
  for (const hash of ['#/code', '#/code/p1/t1']) await app({ hash }, async (d) => {
    const back = await d.waitFor(() => d.q('main [data-one-back]'), { what: `the way back on ${hash}` });
    assert.equal(d.q('[data-one-bar]'), null);
    assert.match(back.getAttribute('aria-label'), /^Back: Novie/);
    await d.click(back);
    await d.settle(60);
    assert.equal(at(d), '#/agents');
  });
  await app({ hash: '#/code', phone: false }, async (d) => {
    await d.waitFor(() => d.q('[data-one-side="code"]'), { what: 'Code\'s own list in the menu' });
    assert.deepEqual(rows(d, '.one-first'), ['agent']);
    await d.click(d.q('.one-first [data-one-place="agent"]'));
    await d.settle(60);
    assert.equal(at(d), '#/agents');
  });
});

test('the menu: what is hers, the Diary, and one line to today\'s Chat and Code; locked it opens without a list', async () => {
  const openMenu = async (d) => { await d.click(await d.waitFor(() => d.q('main [data-menu-button]'), { what: 'the menu button' })); await d.settle(300); return d.q('[role="dialog"][data-phone-menu]'); };
  await app({ hash: '#/agents' }, async (d) => {
    const menu = await openMenu(d);
    assert.match(menu.textContent, /Our talk/);
    assert.deepEqual([rows(d, '[data-one-places]'), rows(d, '[data-one-line]')], [['diary'], ['classic', 'code']]);
    await d.click(d.q('[data-one-line] [data-one-place="classic"]'));
    await d.settle(400);
    assert.match(at(d), /^#\/chat/);
    assert.deepEqual(bar(d), ['agent', 'screen', 'code'], 'and from Chat her place is one press away');
    assert.ok((await openMenu(d)).querySelector('[data-rail-list="chat"]'), 'Chat\'s own list, whole');
    assert.deepEqual([rows(d, '[data-one-places]'), rows(d, '[data-one-line]')], [[], ['diary', 'code']], 'however many chats there are, the Diary is in view');
  });
  await app({ hash: '#/agents', open: false }, async (d) => {
    await d.waitFor(() => d.q('[data-novie-tab="locked"]'), { what: 'her lock' });
    const menu = await openMenu(d);
    assert.equal(menu.querySelector('[data-rail-list], .badge, [data-agent-stop]'), null);
    assert.deepEqual([rows(d, '[data-one-places]'), rows(d, '[data-one-line]')], [['diary'], ['classic', 'code']]);
  });
});

test('"Stop earlier tasks" stands there only while there is something to stop, or nobody knows', async () => {
  const says = (more) => ({ needsYou: 0, unread: 0, running: 0, since: 1, away: { finished: 0, outputs: 0, needs: 0, lines: [] }, agent: { name: 'x', status: 'idle', last: null }, ...more });
  const stop = (d) => d.w.document.querySelector('[data-one-side] [data-agent-stop]');
  const look = async (d) => { await d.act(async () => { d.w.dispatchEvent(new d.w.Event('focus')); }); await d.settle(120); };
  let now = says({});
  await app({ hash: '#/agents', phone: false, summary: () => now }, async (d) => {
    await d.waitFor(() => d.q('[data-one-side="hers"]'), { what: 'her menu' }); await look(d);
    assert.equal(stop(d), null, 'nothing runs');
    for (const some of [{ running: 1 }, { needsYou: 1 }]) { now = says(some); await look(d); assert.match(stop(d)?.textContent ?? '', /Stop/, JSON.stringify(some)); }
    now = says({}); await look(d); assert.equal(stop(d), null, 'over');
    now = new Response('{}', { status: 502 }); await look(d); assert.ok(stop(d), 'nobody can say: it stays within reach');
  });
  await app({ hash: '#/agents', phone: false, store: {}, summary: () => says({}) }, async (d) => assert.ok(d.w.document.querySelector('[data-agent-stop]'), 'today\'s look has it at all times'));
});

test('a wide screen: one menu, always open, and no slim menu beside it', async () => {
  await app({ hash: '#/agents', phone: false }, async (d) => {
    await d.waitFor(() => rows(d, '.one-first').includes('code'), { what: 'the first rows' });
    assert.deepEqual([rows(d, '.one-first'), rows(d, '[data-one-places]'), rows(d, '[data-one-line]')], [['agent', 'screen', 'code'], ['diary'], ['classic']]);
    assert.ok(d.q('main [data-one-settings]'), 'Settings at the corner');
    await d.click(d.q('main [data-one-settings]'));
    await d.settle(200);
    assert.equal(d.q('[data-one-place="agent"]').getAttribute('aria-current'), 'page', 'under the dialog he is still with her');
  });
});

test('somebody without Novie has Chat and the Diary in the bar, and nothing says her name', async () => {
  await app({ flags: { tryNew: true }, role: 'member', hash: '#/chat' }, async (d) => {
    assert.deepEqual(bar(d), ['classic', 'diary']);
    assert.doesNotMatch(d.text(), /Novie/);
  });
});

test('not answered yet: the bar\'s place is kept and empty; then it is hers', async () => {
  let say;
  await app({ flags: new Promise((r) => { say = r; }), hash: '#/diary' }, async (d) => {
    assert.equal(d.q('[data-one-bar]').dataset.oneBar, 'kept');
    assert.deepEqual([bar(d), old(d)], [[], 0]);
    assert.doesNotMatch(d.text(), /Novie/);
    say(BOTH);
    await d.waitFor(() => bar(d).includes('agent'), { what: 'her bar' });
  });
});

test('it opens on the last page; of the Diary nothing but that is kept, and what stands in the browser is not believed', async () => {
  await app({ hash: '#/chat' }, async (d) => {
    for (const [hash, kept] of [['#/diary/files/A%20secret%20note', '#/diary'], ['#/settings/account', '#/diary'], ['#/make', '#/diary'], ['#/code/p1/t1', '#/code/p1/t1'], ['#/workspace/novie-computer', '#/workspace/novie-computer']]) {
      await d.act(async () => { d.w.location.hash = hash; await new Promise((r) => setTimeout(r, 60)); });
      assert.equal(JSON.parse(d.w.localStorage.getItem(PAGE)), kept, hash);
    }
  });
  for (const [was, opens] of [['#/diary', '#/diary'], ['#/projects', '#/projects'], [undefined, '#/agents'], ['#/archived', '#/agents'], ['https://elsewhere.invalid/', '#/agents'], ['raw:{', '#/agents'], [{ a: 1 }, '#/agents']]) {
    await app({ store: { [WANTED]: true, ...(was === undefined ? {} : { [PAGE]: was }) }, open: false }, async (d) => assert.equal(at(d), opens, JSON.stringify(was)));
  }
  await app({ store: { [PAGE]: '#/diary' } }, async (d) => assert.equal(at(d), '#/agents', 'today\'s look opens on her, as before'));
});

test('Settings, Appearance: the switch is there only for a named account; one press there and one press back', async () => {
  const at390 = { hash: '#/settings/appearance' };
  await app({ ...at390, flags: { ...BOTH, tryNew: undefined }, store: {} }, async (d) => {
    await d.waitFor(() => d.q('[data-appearance-page]'), { what: 'Appearance' });
    assert.equal(d.q('[data-try-new="nav"]'), null);
  });
  await app({ ...at390, store: {} }, async (d) => {
    const press = async () => { await d.click(await d.waitFor(() => d.q('[data-try-new="nav"] [role="switch"]'), { what: 'the switch' })); await d.settle(100); };
    await press();
    assert.ok(d.q('[data-one-bar]'), 'on at once');
    assert.ok(d.q('[data-appearance-page]'), 'and he is still where he pressed it');
    await press();
    assert.equal(d.q('[data-nav="one"], [data-one-bar]'), null);
    assert.ok(old(d) > 0);
  });
});
