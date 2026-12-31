'use strict';
// Screen 1: Live `/` main-app cutover switch + "Today's Noevia" 1-tap way back (lib/front-switch.ts,
// TryNext.tsx, SidePlaces.tsx, SettingsPage.tsx, AppShell.tsx, entry-routes.ts). Made-up servers; no network.
if (!globalThis.DOMRect) { globalThis.DOMRect = class { constructor(x = 0, y = 0, w = 0, h = 0) { Object.assign(this, { x, y, width: w, height: h, top: y, left: x, right: x + w, bottom: y + h }); } }; }
if (!globalThis.ResizeObserver) { globalThis.ResizeObserver = class { observe() {} unobserve() {} disconnect() {} }; }
const test = require('node:test');
const assert = require('node:assert/strict');
const { startServer, withDom } = require('./v2-dom-harness.cjs');

let server;
test.before(async () => { server = await startServer(); });
test.after(async () => { await server.close(); });

const { app, BOTH, quiet, moves } = require('./v2-front-app.cjs')(() => server);

function memStore() {
  const m = new Map();
  return {
    get: (k) => (m.has(k) ? m.get(k) : null),
    set: (k, v) => { m.set(k, String(v)); },
    remove: (k) => { m.delete(k); },
    map: m,
  };
}

test('frontSwitchDecision: respects flag gating pre-cutover, honors persisted choice, supports post-cutover /, and guards against bounce loops', async () => {
  const fs = await server.ssrLoadModule('/src/v2/lib/front-switch.ts');

  // Pre-cutover (`/` = Today): zero breaking surprise until explicitly opted in AND server offers nextPage.
  assert.deepEqual(fs.frontSwitchDecision({ pathname: '/', hash: '#/diary', isNextPage: false, nextPageOffered: true, choice: null, recentHop: false }), { action: 'stay' });
  assert.deepEqual(fs.frontSwitchDecision({ pathname: '/', hash: '#/diary', isNextPage: false, nextPageOffered: true, choice: 'today', recentHop: false }), { action: 'stay' });
  assert.deepEqual(fs.frontSwitchDecision({ pathname: '/', hash: '#/diary', isNextPage: false, nextPageOffered: false, choice: 'next', recentHop: false }), { action: 'stay' });
  assert.deepEqual(fs.frontSwitchDecision({ pathname: '/', hash: '#/diary', isNextPage: false, nextPageOffered: true, choice: 'next', recentHop: false }), { action: 'navigate', url: '/next#/diary' });
  assert.deepEqual(fs.frontSwitchDecision({ pathname: '/', hash: '#/chat', isNextPage: false, nextPageOffered: true, choice: 'next', recentHop: false }), { action: 'navigate', url: '/next' });

  // Post-cutover (`/` = Next): defaults cleanly to Next, routes persisted 'today' choice to `/ui-v2.html` keeping valid route.
  assert.deepEqual(fs.frontSwitchDecision({ pathname: '/', hash: '#/diary', isNextPage: true, nextPageOffered: true, choice: null, recentHop: false }), { action: 'stay' });
  assert.deepEqual(fs.frontSwitchDecision({ pathname: '/', hash: '#/diary', isNextPage: true, nextPageOffered: true, choice: 'next', recentHop: false }), { action: 'stay' });
  assert.deepEqual(fs.frontSwitchDecision({ pathname: '/', hash: '#/diary', isNextPage: true, nextPageOffered: false, choice: 'today', recentHop: false }), { action: 'navigate', url: '/ui-v2.html#/diary' });
  assert.deepEqual(fs.frontSwitchDecision({ pathname: '/', hash: '#/agents/more/code', isNextPage: true, nextPageOffered: true, choice: 'today', recentHop: false }), { action: 'navigate', url: '/ui-v2.html#/code' });

  // Non-root paths and recent hops never auto-redirect.
  assert.deepEqual(fs.frontSwitchDecision({ pathname: '/next', hash: '#/diary', isNextPage: true, nextPageOffered: true, choice: 'today', recentHop: false }), { action: 'stay' });
  assert.deepEqual(fs.frontSwitchDecision({ pathname: '/ui-v2.html', hash: '#/diary', isNextPage: false, nextPageOffered: true, choice: 'next', recentHop: false }), { action: 'stay' });
  assert.deepEqual(fs.frontSwitchDecision({ pathname: '/', hash: '#/diary', isNextPage: false, nextPageOffered: true, choice: 'next', recentHop: true }), { action: 'stay' });
  assert.deepEqual(fs.frontSwitchDecision({ pathname: '/', hash: '#/diary', isNextPage: true, nextPageOffered: true, choice: 'today', recentHop: true }), { action: 'stay' });
});

test('route context preservation: valid routes survive both directions, /next-only routes map safely, invalid/hostile hashes are dropped', async () => {
  const fs = await server.ssrLoadModule('/src/v2/lib/front-switch.ts');

  // Bare homes stay clean.
  for (const bare of ['', '#', '#/', '#/chat', '#/chat/', '#/agents', '#/agents/', '#/settings', '#/settings/']) {
    assert.equal(fs.preserveHashForNext(bare), '', `next ${bare}`);
    assert.equal(fs.preserveHashForToday(bare), '', `today ${bare}`);
  }

  // Active routes preserved verbatim in both directions.
  for (const route of ['#/diary', '#/diary/2026-12-30', '#/chat/c42', '#/code', '#/code/p1', '#/projects/p1', '#/spaces/s1', '#/assistants/a1', '#/workspace/novies-place', '#/settings/appearance']) {
    assert.equal(fs.nextFrontUrl(route), `/next${route}`);
    assert.equal(fs.nextFrontUrl(route, { cutoverAtRoot: true }), `/${route}`);
    assert.equal(fs.todayFrontUrl(route), `/${route}`);
    assert.equal(fs.todayFrontUrl(route, { cutoverAtRoot: true }), `/ui-v2.html${route}`);
  }

  // Retired / next-only routes map cleanly without empty screens.
  assert.equal(fs.nextFrontUrl('#/settings/mods'), '/next#/settings/appearance');
  assert.equal(fs.todayFrontUrl('#/agents/more/code'), '/#/code');
  assert.equal(fs.todayFrontUrl('#/agents/more/earlier'), '/#/chat');
  assert.equal(fs.todayFrontUrl('#/agents/more/channels'), '/#/agents');
  assert.equal(fs.todayFrontUrl('#/agents/more/made'), '/');
  assert.equal(fs.todayFrontUrl('#/agents/more/search'), '/');
  assert.equal(fs.todayFrontUrl('#/agents/more/opens'), '/');
  assert.equal(fs.todayFrontUrl('#/agents/our-tasks'), '/');
  assert.equal(fs.todayFrontUrl('#/agents/our-tasks/t1', { tasksEnabledOnToday: true }), '/#/agents/our-tasks/t1');

  // Settings carries underlying working room beneath it.
  assert.equal(fs.activeRouteForSwitch('#/settings/providers', '#/diary'), '#/diary');
  assert.equal(fs.activeRouteForSwitch('#/settings', '#/chat/c9'), '#/chat/c9');
  assert.equal(fs.activeRouteForSwitch('#/diary', '#/chat/c9'), '#/diary');

  // Unknown or hostile hashes are dropped.
  for (const bad of ['#/vault', '/diary', 'javascript:alert(1)', '#/diary\nfoo', '#/chat/' + 'x'.repeat(600)]) {
    assert.equal(fs.preserveHashForNext(bad), '', `bad next: ${bad}`);
    assert.equal(fs.preserveHashForToday(bad), '', `bad today: ${bad}`);
  }
});

test('persistence & hop guard: per-account isolation, root cutover flag, junk ignored, hop window enforced', async () => {
  const fs = await server.ssrLoadModule('/src/v2/lib/front-switch.ts');
  const local = memStore(), session = memStore();

  assert.equal(fs.readFrontChoice('u1', local), null);
  assert.equal(fs.wasFromRootCutover('u1', local), false);

  // Record explicit 'today' from root cutover.
  fs.markFrontHop(1000, session);
  assert.equal(fs.wasRecentFrontHop(1500, session), true);
  assert.equal(fs.wasRecentFrontHop(1000 + fs.FRONT_HOP_WINDOW_MS + 1, session), false);

  fs.recordFrontChoice('u1', 'today', { fromRootCutover: true, store: local, session });
  assert.equal(fs.readFrontChoice('u1', local), 'today');
  assert.equal(fs.readFrontChoice('u2', local), null, 'isolated per account');
  assert.equal(fs.wasFromRootCutover('u1', local), true);
  assert.equal(fs.wasFromRootCutover('u2', local), false, 'root cutover isolated per account');
  assert.equal(fs.wasRecentFrontHop(1500, session), false, 'explicit click clears hop guard');

  // Switching back to 'next' clears root cutover flag.
  fs.recordFrontChoice('u1', 'next', { store: local, session });
  assert.equal(fs.readFrontChoice('u1', local), 'next');
  assert.equal(fs.wasFromRootCutover('u1', local), false);

  // Junk values are ignored.
  local.set(`${fs.FRONT_CHOICE_PREFIX}u1`, 'banana');
  assert.equal(fs.readFrontChoice('u1', local), null);
});

test('pre-cutover today -> post-cutover / auto-redirect marks root cutover and TryNext resolves href="/" even with nextPage retired', async () => {
  const fs = await server.ssrLoadModule('/src/v2/lib/front-switch.ts');
  const local = memStore(), session = memStore();

  // Simulate pre-cutover 'today' preference for u1, then post-cutover `/` decision auto-redirecting to /ui-v2.html.
  fs.recordFrontChoice('u1', 'today', { fromRootCutover: false, store: local, session });
  assert.equal(fs.wasFromRootCutover('u1', local), false);

  const decision = fs.frontSwitchDecision({
    pathname: '/',
    hash: '#/chat',
    isNextPage: true,
    nextPageOffered: false,
    choice: fs.readFrontChoice('u1', local),
    recentHop: fs.wasRecentFrontHop(1000, session),
  });
  assert.deepEqual(decision, { action: 'navigate', url: '/ui-v2.html' });

  // AppShell marks root cutover for u1 right before navigating when next === true.
  fs.markRootCutover('u1', local);
  assert.equal(fs.wasFromRootCutover('u1', local), true);

  // Verify real TryNext on /ui-v2.html with nextPage: false renders link back to '/' once root cutover is marked for u1.
  await withDom(server, { hash: '#/chat', handler: (p) => (p === '/api/features' ? { flags: { ...BOTH, nextPage: false }, features: [] } : undefined) }, async (d) => {
    const domFs = await d.ssr('/src/v2/lib/front-switch.ts');
    const { TryNext } = await d.ssr('/src/v2/shell/TryNext.tsx');
    (await d.ssr('/src/shared/request-cache.ts')).clearRequestCache();
    // Without root-cutover marker and nextPage: false, TryNext renders nothing.
    await d.mount(d.React.createElement(TryNext));
    await quiet(d);
    assert.equal(d.q('[data-try-next]'), null, 'hidden without root-cutover marker when nextPage is false');

    // After AppShell marks root cutover for u1, TryNext shows href="/" even with nextPage: false.
    domFs.markRootCutover('u1');
    assert.equal(domFs.wasFromRootCutover('u1'), true);
    assert.equal(d.w.localStorage.getItem(`${domFs.ROOT_CUTOVER_KEY}.u1`), '1');
    await d.mount(d.React.createElement(TryNext, { key: 'after' }));
    await quiet(d);
    const link = d.q('[data-try-next]');
    assert.ok(link, 'TryNext rendered after root-cutover auto-redirect even with nextPage retired');
    assert.equal(link.getAttribute('href'), '/');
  });

  // Also verify AppShell's real useEffect calls markRootCutover(userId) when auto-redirecting post-cutover `/` -> `/ui-v2.html`.
  await withDom(server, { hash: '#/diary', handler: (p) => {
    if (p === '/api/features') return { flags: { ...BOTH, nextPage: false }, features: [] };
    if (p === '/api/workspace') return { projects: [], freeChats: [] };
    if (p.startsWith('/api/agents/summary')) return { needsYou: 0, unread: 0, running: 0, since: 1, away: { finished: 0, outputs: 0, needs: 0, lines: [] }, agent: { name: 'x', status: 'idle', last: null } };
    if (p.startsWith('/api/agents/runs')) return { runs: [] };
    if (p.startsWith('/api/agents/feed')) return { items: [], next: null };
    if (p === '/api/agents/settings') return { paused: false, fullAuto: false, dailyTokenCap: 0, usedToday: 0, runTokenCap: 0, maxRunSecs: 0 };
    if (p === '/api/channels') return { channels: [] };
    if (p.startsWith('/api/code/active')) return { tasks: [], total: 0 };
    if (p === '/api/novie-tab/status') return { unlocked: false };
    return undefined;
  } }, async (d) => {
    const domFs = await d.ssr('/src/v2/lib/front-switch.ts');
    d.w.history.replaceState({}, '', '/#/diary');
    const m = d.w.document.createElement('meta');
    m.setAttribute('name', 'noevia-front');
    m.setAttribute('content', 'next');
    d.w.document.head.append(m);
    d.w.localStorage.setItem(`${domFs.FRONT_CHOICE_PREFIX}u1`, 'today');
    assert.equal(domFs.wasFromRootCutover('u1'), false);
    const load = async (file, name) => (await d.ssr(`/src/v2/${file}`))[name];
    (await d.ssr('/src/shared/request-cache.ts')).clearRequestCache();
    for (const file of ['surfaces/NovieChat.tsx', 'next/chat/Beside.tsx', 'next/tasks/NextTasks.tsx', 'next/diary/index.tsx', 'surfaces/Code.tsx', 'next/menu/index.tsx', 'next/menu/place/index.tsx', 'next/menu/screen/index.tsx', 'next/Cover.tsx', 'next/KeepsLights.tsx', 'next/SkyBehind.tsx']) await d.ssr(`/src/v2/${file}`);
    const E = d.React.createElement;
    const around = [await load('lib/unfinished.tsx', 'UnfinishedProvider'), await load('data/workspace.tsx', 'WorkspaceProvider'), await load('data/active-tasks.tsx', 'ActiveTasksProvider'), await load('data/agents-availability.tsx', 'AgentsAvailabilityProvider')];
    await d.mount(around.reduceRight((child, P) => E(P, null, child), E(await load('shell/AppShell.tsx', 'AppShell'))));
    await quiet(d);
    assert.equal(d.w.localStorage.getItem(`${domFs.ROOT_CUTOVER_KEY}.u1`), '1', 'AppShell auto-redirect marks rootCutover for u1');
    assert.equal(domFs.wasFromRootCutover('u1'), true);
    assert.equal(domFs.wasRecentFrontHop(), true, 'hop guard set by auto-redirect');
    (await d.ssr('/src/v2/data/streaming-state.ts')).clearChatStreams();
    (await d.ssr('/src/v2/data/novie-mood.ts')).tellHer(null);
  });
});

test('multi-account root cutover isolation: Account A choosing next does not clear Account B root cutover marker', async () => {
  const fs = await server.ssrLoadModule('/src/v2/lib/front-switch.ts');
  const local = memStore(), session = memStore();

  // Account B arrived at Today's Noevia from cutover root (via explicit click or auto-redirect).
  fs.recordFrontChoice('acct-b', 'today', { fromRootCutover: true, store: local, session });
  assert.equal(fs.wasFromRootCutover('acct-b', local), true);

  // Account A switches back to 'next' on the same browser.
  fs.recordFrontChoice('acct-a', 'today', { fromRootCutover: true, store: local, session });
  assert.equal(fs.wasFromRootCutover('acct-a', local), true);
  fs.recordFrontChoice('acct-a', 'next', { store: local, session });

  assert.equal(fs.readFrontChoice('acct-a', local), 'next');
  assert.equal(fs.wasFromRootCutover('acct-a', local), false, 'Account A marker cleared');
  assert.equal(fs.readFrontChoice('acct-b', local), 'today', 'Account B choice untouched');
  assert.equal(fs.wasFromRootCutover('acct-b', local), true, 'Account B root-cutover marker MUST stay intact');

  // Verify TryNext for Account B on /ui-v2.html with nextPage: false still links back to '/'.
  await withDom(server, { hash: '#/diary', handler: (p) => (p === '/api/features' ? { flags: { ...BOTH, nextPage: false }, features: [] } : undefined) }, async (d) => {
    const domFs = await d.ssr('/src/v2/lib/front-switch.ts');
    const { SessionContext } = await d.ssr('/src/v2/data/session.tsx');
    const { TryNext } = await d.ssr('/src/v2/shell/TryNext.tsx');
    (await d.ssr('/src/shared/request-cache.ts')).clearRequestCache();
    domFs.markRootCutover('acct-b');
    domFs.markRootCutover('acct-a');
    domFs.recordFrontChoice('acct-a', 'next');
    assert.equal(domFs.wasFromRootCutover('acct-a'), false);
    assert.equal(domFs.wasFromRootCutover('acct-b'), true);
    const acctB = { user: { id: 'acct-b', username: 'b', displayName: 'B', role: 'user' }, signOut: async () => {}, setDiaryEnabled() {} };
    await d.mount(d.React.createElement(SessionContext.Provider, { value: acctB }, d.React.createElement(TryNext)));
    await quiet(d);
    const link = d.q('[data-try-next]');
    assert.ok(link, 'Account B still sees TryNext even after Account A chose next');
    assert.equal(link.getAttribute('href'), '/#/diary');
  });
});

test('entryAction keeps /ui-v2.html when keepLegacy is true even if servedAtRoot is true', async () => {
  const { entryAction } = await server.ssrLoadModule('/src/v2/lib/entry-routes.ts');
  assert.deepEqual(entryAction({ pathname: '/ui-v2.html', hash: '#/diary' }, { servedAtRoot: true }), { kind: 'replace', url: '/#/diary' });
  assert.deepEqual(entryAction({ pathname: '/ui-v2.html', hash: '#/diary' }, { servedAtRoot: true, keepLegacy: true }), { kind: 'keep' });
});

test('DOM integration: TryNext preserves active route and persists choice; Today\'s Noevia is 1-tap reachable on phone & desktop Settings and persists choice', async () => {
  // Today's app on #/diary: TryNext preserves #/diary and persists 'next' on click.
  await app({ next: false, phone: false, flags: { ...BOTH, nextPage: true }, hash: '#/diary' }, async (d) => {
    const link = d.q('[data-try-next]');
    assert.ok(link, 'TryNext rendered');
    assert.equal(link.getAttribute('href'), '/next#/diary');
    link.addEventListener('click', (e) => e.preventDefault());
    await d.click(link);
    assert.equal(d.w.localStorage.getItem('noevia.v2.frontChoice.u1'), 'next');
  });

  // Desktop /next: visiting #/diary then opening Settings renders [data-next-line="today"] with href="/#/diary" and persists 'today'.
  await app({ next: true, phone: false, flags: { ...BOTH, nextPage: true }, hash: '#/diary' }, async (d) => {
    await moves(d, '#/settings', () => { d.w.location.hash = '#/settings'; });
    const today = await d.waitFor(() => d.q('[data-next-line="today"]'), { what: "Today's Noevia in desktop Settings" });
    assert.equal(today.getAttribute('href'), '/#/diary');
    today.addEventListener('click', (e) => e.preventDefault());
    await d.click(today);
    assert.equal(d.w.localStorage.getItem('noevia.v2.frontChoice.u1'), 'today');
  });

  // Phone /next: visiting #/diary then opening Settings renders 1-tap [data-today-front] directly on phone Settings list!
  await app({ next: true, phone: true, flags: { ...BOTH, nextPage: true }, hash: '#/diary' }, async (d) => {
    await moves(d, '#/settings', () => { d.w.location.hash = '#/settings'; });
    const today = await d.waitFor(() => d.q('[data-today-front]'), { what: "1-tap Today's Noevia on phone Settings list" });
    assert.equal(today.getAttribute('href'), '/#/diary');
    assert.match(today.textContent, /Today.*Noevia/);
    // Searching "Today" in phone Settings keeps it visible with no "No page matches" message.
    const search = d.q('[data-settings-search]');
    await d.setValue(search, 'Today');
    await quiet(d);
    assert.ok(d.q('[data-today-front]'), 'searchable in phone Settings');
    assert.equal(d.q('[data-testid="settings-no-match"]'), null, 'not treated as no-match');
    today.addEventListener('click', (e) => e.preventDefault());
    await d.click(today);
    assert.equal(d.w.localStorage.getItem('noevia.v2.frontChoice.u1'), 'today');
  });
});

test('DOM integration: root cutover (/ with data-front="next") points Today\'s Noevia to /ui-v2.html with route preserved and sets root-cutover marker', async () => {
  await withDom(server, { hash: '#/diary' }, async (d) => {
    const fs = await d.ssr('/src/v2/lib/front-switch.ts');
    const m = d.w.document.createElement('meta');
    m.setAttribute('name', 'noevia-front');
    m.setAttribute('content', 'next');
    d.w.document.head.append(m);
    assert.equal(fs.isCutoverAtRoot({ pathname: '/' }, true), true);
    assert.equal(fs.isCutoverAtRoot({ pathname: '/next' }, true), false);
    assert.equal(fs.isCutoverAtRoot({ pathname: '/' }, false), false);
    assert.equal(fs.todayFrontUrl('#/diary', { cutoverAtRoot: true }), '/ui-v2.html#/diary');
  });
});
