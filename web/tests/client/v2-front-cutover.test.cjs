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
  assert.equal(fs.wasFromRootCutover(local), false);

  // Record explicit 'today' from root cutover.
  fs.markFrontHop(1000, session);
  assert.equal(fs.wasRecentFrontHop(1500, session), true);
  assert.equal(fs.wasRecentFrontHop(1000 + fs.FRONT_HOP_WINDOW_MS + 1, session), false);

  fs.recordFrontChoice('u1', 'today', { fromRootCutover: true, store: local, session });
  assert.equal(fs.readFrontChoice('u1', local), 'today');
  assert.equal(fs.readFrontChoice('u2', local), null, 'isolated per account');
  assert.equal(fs.wasFromRootCutover(local), true);
  assert.equal(fs.wasRecentFrontHop(1500, session), false, 'explicit click clears hop guard');

  // Switching back to 'next' clears root cutover flag.
  fs.recordFrontChoice('u1', 'next', { store: local, session });
  assert.equal(fs.readFrontChoice('u1', local), 'next');
  assert.equal(fs.wasFromRootCutover(local), false);

  // Junk values are ignored.
  local.set(`${fs.FRONT_CHOICE_PREFIX}u1`, 'banana');
  assert.equal(fs.readFrontChoice('u1', local), null);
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
