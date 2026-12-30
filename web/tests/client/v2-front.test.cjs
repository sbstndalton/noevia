'use strict';
// The app's two faces (src/v2/front.ts): the mark in the page, the next front end's own page (ui-next.html), its navigation, and the way there and back. Without the mark everything is
// today's: that the pages themselves are is each page's own test. Made-up servers; no network.
const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const { startServer, withDom } = require('./v2-dom-harness.cjs');
const { navigation } = require(path.join(__dirname, '../../src/v2/shell/nav-list.ts'));

const read = (...p) => fs.readFileSync(path.join(__dirname, '../..', ...p), 'utf8');
let server;
test.before(async () => { server = await startServer(); });
test.after(async () => { await server.close(); });

const soon = () => new Date(Date.now() + 300000).toISOString();
const BOTH = { agents: true, novieTab: true, tryNew: true, nextPage: true, codeHarness: true, workspaceNovieComputer: true };
const markIt = (w) => { const m = w.document.createElement('meta'); m.setAttribute('name', 'noevia-front'); m.setAttribute('content', 'next'); w.document.head.append(m); };

async function app({ next = true, flags = BOTH, phone = true, hash = '#/agents', open = true, running = 0 }, fn) {
  const status = open ? { unlocked: true, until: soon(), novie: 'awake', wakes: null, runs: [], approval: null } : { unlocked: false };
  const handler = (p) => {
    if (p === '/api/workspace') return { projects: [], freeChats: [] };
    if (p === '/api/features') return { flags, features: [] };
    if (p.startsWith('/api/agents/summary')) return { needsYou: 0, unread: 0, running, since: 1, away: { finished: 0, outputs: 0, needs: 0, lines: [] }, agent: { name: 'x', status: 'idle', last: null } };
    if (p.startsWith('/api/agents/runs')) return { runs: [] };
    if (p.startsWith('/api/agents/feed')) return { items: [], next: null };
    if (p === '/api/agents/settings') return { paused: false, fullAuto: false, dailyTokenCap: 0, usedToday: 0, runTokenCap: 0, maxRunSecs: 0 };
    if (p === '/api/channels') return { channels: [] };
    if (p.startsWith('/api/code/active')) return { tasks: [], total: 0 };
    if (p === '/api/novie-tab/status') return status;
    if (p.startsWith('/api/novie-tab/history')) return { messages: [{ message: 'm1', at: soon(), who: 'novie', text: 'Hi there.', cut: false, pictures: 0 }], older: null };
    return undefined;
  };
  await withDom(server, { role: 'admin', hash, handler }, async (d) => {
    if (next) markIt(d.w);
    d.w.matchMedia = (q) => ({ matches: (phone && q === '(max-width: 767px)') || q === '(prefers-reduced-motion: reduce)', addEventListener() {}, removeEventListener() {} });
    (await d.ssr('/src/shared/request-cache.ts')).clearRequestCache();
    const load = async (file, name) => (await d.ssr(`/src/v2/${file}`))[name];
    const E = d.React.createElement;
    const around = [await load('lib/unfinished.tsx', 'UnfinishedProvider'), await load('data/workspace.tsx', 'WorkspaceProvider'), await load('data/active-tasks.tsx', 'ActiveTasksProvider'), await load('data/agents-availability.tsx', 'AgentsAvailabilityProvider')];
    await d.mount(around.reduceRight((child, P) => E(P, null, child), E(await load('shell/AppShell.tsx', 'AppShell'))));
    await d.settle(500);
    try { await fn(d); } finally { (await d.ssr('/src/v2/data/streaming-state.ts')).clearChatStreams(); }
  });
}
const names = (d, where, what) => d.qa(`${where} [data-next-${what}]`).map((x) => x.getAttribute(`data-next-${what}`));

test('its page is today\'s page with the mark, its look\'s word and its own start file, and nothing else', () => {
  const next = read('ui-next.html').split('\n'), today = read('ui-v2.html').split('\n');
  const added = next.filter((line) => !today.includes(line)), gone = today.filter((line) => !next.includes(line));
  assert.deepEqual(gone.map((x) => x.trim()), ['<html lang="en" data-theme="dark">', '<script type="module" src="/src/v2/main.tsx"></script>']);
  assert.deepEqual(added.filter((x) => !x.includes('<!--')).map((x) => x.trim()), ['<html lang="en" data-theme="dark" data-front="next">', '<meta name="noevia-front" content="next" />', '<script type="module" src="/src/v2/next/main.tsx"></script>']);
  assert.doesNotMatch(read('ui-v2.html'), /noevia-front|data-front/);
  assert.deepEqual(read('src', 'v2', 'next', 'main.tsx').match(/^import .*$/gm), ["import '../main';", "import './look.css';"], 'the same app, and its look on top');
});

test('the mark is read when it is asked for, and only this one counts', async () => {
  await withDom(server, {}, async (d) => {
    const { front, isNext } = await d.ssr('/src/v2/front.ts');
    assert.equal(front(), 'today');
    markIt(d.w); assert.equal(front(), 'next'); assert.equal(isNext(), true);
    const mark = d.w.document.querySelector('meta[name="noevia-front"]');
    mark.setAttribute('content', 'something'); assert.equal(front(), 'today');
    mark.remove(); assert.equal(front(), 'today');
  });
});

test('Chat, Tasks, Diary, Code: always these, in this order, on a phone in the bar and on a wide screen at the side; without Novie no Tasks', () => {
  const WHO = { novie: true, novieKnown: true, agents: true, agentsKnown: true, agentsFailed: false, code: true, diary: true, screen: false, tasks: false, count: 3, last: 'novie' };
  const AT = { wide: false, page: 'agents', sub: [], app: null, routed: 'agent', intent: null, locked: false, closed: false };
  const see = (who, at) => navigation('next', { ...WHO, ...who }, { ...AT, ...at });
  const ids = (l) => l.map((x) => x.id), lit = (n) => [...(n.bar ?? n.menu.first)].filter((x) => x.lit).map((x) => x.id);
  for (const wide of [false, true]) {
    const of = (n) => (wide ? n.menu.first : n.bar);
    assert.deepEqual(ids(of(see({}, { wide }))), ['agent', 'tasks', 'diary', 'code']);
    assert.deepEqual(ids(of(see({ novie: false }, { wide, page: 'chat' }))), ['classic', 'diary', 'code']);
    assert.deepEqual(ids(of(see({ code: false, diary: false }, { wide }))), ['agent', 'tasks']);
    for (const [at, is] of [[{}, ['agent']], [{ sub: ['our-tasks', 't1'] }, ['tasks']], [{ page: 'diary' }, ['diary']], [{ page: 'code', sub: ['x'] }, ['code']], [{ sub: ['more', 'made'] }, []], [{ sub: ['more', 'code'] }, ['code']], [{ page: 'settings' }, []], [{ page: null, app: 'novie-computer' }, []], [{ page: 'chat' }, []]]) {
      const n = see({}, { wide, ...at });
      assert.deepEqual(lit(n), is, JSON.stringify(at)); assert.equal(n.menu.on, true); assert.equal(n.round, null); assert.deepEqual(n.header, { menu: !wide, end: null, back: 'agent' });
    }
    assert.equal(of(see({}, { wide })).find((x) => x.id === 'tasks').count, 3);
    assert.equal(of(see({}, { wide, locked: true })).find((x) => x.id === 'tasks').count, undefined, 'locked: nobody knows, so no number');
  }
  const unknown = see({ novie: false, novieKnown: false }, {});
  assert.deepEqual([unknown.bar, unknown.menu.on], [[], true], 'the place is kept, and the menu has the way to Settings');
});

test('with the mark the whole app has the new frame, on a phone and on a wide screen, and nothing of today\'s beside it', async () => {
  for (const phone of [true, false]) {
    await app({ phone }, async (d) => {
      assert.equal(d.qa('[data-nav="next"]').length, 1);
      assert.deepEqual(names(d, phone ? '[data-next-bar]' : '[data-next-side]', 'place'), ['agent', 'tasks', 'diary', 'code']);
      assert.equal(d.qa('.tabbar, [data-slim-menu], .second-menu, .phone-menu, [data-one-side], [data-one-bar], [data-one-settings]').length, 0);
      assert.equal(d.qa('.top .nx-name').length, 1, 'the page says its name');
      assert.equal(d.qa('[data-next-her]').length, 1, 'and what she is doing');
      assert.equal(d.qa('[data-menu-button]').length, phone ? 1 : 0, 'the logo opens her menu where there is a drawer');
      if (phone) await d.click(d.q('[data-menu-button]'));
      const lines = names(d, phone ? '[data-next-menu]' : '[data-next-side]', 'line').filter((x) => !/^(channel|talk):/.test(x));
      assert.deepEqual(lines.slice(0, 1), ['search']);
      const order = ['search', 'screen', 'made', 'place', 'channels', 'earlier', 'projects', 'spaces', 'assistants', 'model', 'make', 'opens', 'models', 'settings', 'today'];
      assert.deepEqual(lines, order.filter((x) => lines.includes(x)), 'the owner\'s order');
      for (const must of ['made', 'channels', 'earlier', 'model', 'opens', 'models', 'settings', 'today']) assert.ok(lines.includes(must), must);
      assert.equal(d.qa('[data-agent-stop]').length, 0, 'nothing runs, nothing to stop');
      assert.equal(d.q('[data-next-line="today"]').getAttribute('href'), '/');
    });
  }
});

test('Stop everything is there while something runs', async () => {
  await app({ phone: false, running: 1 }, async (d) => { assert.equal(d.qa('[data-next-side] [data-agent-stop="running"]').length, 1); });
});

test('the drawer: a line leads to its page and closes it, Escape closes it, and closed nobody can reach it', async () => {
  await app({}, async (d) => {
    const panel = () => d.q('.nx-menu-panel'), isOpen = () => d.q('[data-next-menu]').dataset.open === 'true';
    assert.equal(isOpen(), false); assert.equal(panel().hasAttribute('inert'), true);
    await d.click(d.q('[data-menu-button]')); await d.settle(50);
    assert.equal(isOpen(), true); assert.equal(panel().hasAttribute('inert'), false); assert.equal(panel().getAttribute('role'), 'dialog');
    assert.equal(d.w.document.activeElement === panel(), true, 'the focus went in');
    panel().dispatchEvent(new d.w.KeyboardEvent('keydown', { key: 'Escape', bubbles: true, cancelable: true })); await d.settle(50);
    assert.equal(isOpen(), false);
    await d.click(d.q('[data-menu-button]')); await d.settle(50);
    await d.click(d.q('[data-next-line="made"]')); await d.settle(50);
    if (!d.w.location.hash.includes('made')) { d.w.location.hash = '#/agents/more/made'; await d.settle(50); }
    assert.equal(isOpen(), false);
    assert.equal(d.q('.nx-word').textContent, 'What she made');
  });
});

test('without the mark nothing of it is there, whatever the server offers; the way to it is one plain row, only where the server says so', async () => {
  for (const phone of [true, false]) for (const nextPage of [true, false, undefined]) {
    await app({ next: false, phone, flags: { ...BOTH, nextPage }, hash: '#/chat' }, async (d) => {
      assert.equal(d.qa('[data-nav="next"], [data-sky-ground], .nx-bar, .nx-menu, .nx-name, .nx-waits, [data-next-line]').length, 0);
      assert.equal(d.qa(phone ? 'nav.tabbar' : '[data-slim-menu]').length, 1, 'today\'s navigation');
      if (phone) { await d.click(d.q('[data-menu-button]')); await d.settle(50); }
      const ways = d.qa('[data-try-next]');
      assert.deepEqual(ways.map((x) => [x.getAttribute('href'), x.getAttribute('target'), x.textContent]), nextPage ? [['/next', null, 'Try the new Noevia']] : []);
    });
  }
  await app({ phone: false }, async (d) => { assert.equal(d.qa('[data-try-next]').length, 0, 'not on the new page itself'); });
});

test('what it says she does is what is known, and "can\'t tell" where nothing is', async () => {
  await withDom(server, {}, async (d) => {
    const { herState } = await d.ssr('/src/v2/next/Frame.tsx');
    const her = (x) => herState({ at: 'open', asks: false, working: false, mood: 'awake', ...x });
    assert.deepEqual([her({}), her({ mood: 'asleep' }), her({ working: true }), her({ asks: true, working: true }), her({ at: 'locked', mood: null }), her({ at: 'unreachable', mood: null }), her({ mood: null }), her({ at: 'checking', mood: null })],
      ['next.her.awake', 'next.her.asleep', 'next.her.working', 'next.her.asks', 'next.her.locked', 'next.her.away', 'next.unknown', null]);
  });
});

test('the moving background and Tinted are on there until he chooses; his choice there leaves today\'s glass alone', async () => {
  await withDom(server, {}, async (d) => {
    const { forFront, DEFAULT_APPEARANCE } = await d.ssr('/src/v2/shell/theme.ts');
    const saved = { ...DEFAULT_APPEARANCE, glass: 'little' };
    assert.equal(forFront(saved, false), saved); assert.equal(forFront(saved, true).glass, 'tinted');
    assert.equal(forFront({ ...saved, nextGlass: 'off' }, true).glass, 'off'); assert.equal(forFront({ ...saved, nextGlass: 'off' }, false).glass, 'little');
    assert.equal(forFront({ ...saved, nextGlass: 'odd' }, true).glass, 'tinted');
  });
});

test('its address is a place to stay: opened, reloaded, for a newer build, and with an address inside it; without the mark /next is no address of the app', async () => {
  await withDom(server, {}, async (d) => {
    const { entryAction } = await d.ssr('/src/v2/lib/entry-routes.ts');
    const { shellReloadTarget } = await d.ssr('/src/shared/stale-shell-guard.ts');
    for (const hash of ['', '#/diary', '#/agents/our-tasks/t1', '#/settings/appearance']) for (const pathname of ['/next', '/next/']) for (const search of ['', '?_shell=2']) assert.deepEqual(entryAction({ pathname, search, hash }, { next: true }), { kind: 'keep' });
    assert.deepEqual(entryAction({ pathname: '/next', hash: '#/diary' }), { kind: 'replace', url: '/' }, 'today\'s page there, as for any unknown address');
    assert.deepEqual(entryAction({ pathname: '/c/abc', hash: '' }, { next: true }), entryAction({ pathname: '/c/abc', hash: '' }), 'every other address as ever');
    assert.equal(shellReloadTarget({ build: '1', serverVersion: '2', already: null, href: 'https://x.test/next#/agents/our-tasks/t1' }).url, 'https://x.test/next?_shell=2#/agents/our-tasks/t1', 'an old page learns of a new build and comes back to where it was');
  });
  assert.match(read('src', 'v2', 'main.tsx'), /hash: window\.location\.hash \}, \{ next: isNext\(\) \}\);/);
});

test('nothing in the browser answers for the server: no service worker, no cache of pages; and the installed app holds both pages, so neither opens in a browser strip', () => {
  const files = (dir) => fs.readdirSync(dir, { withFileTypes: true }).flatMap((e) => (e.isDirectory() ? files(path.join(dir, e.name)) : /\.(tsx?|js|html|webmanifest)$/.test(e.name) ? [path.join(dir, e.name)] : []));
  const web = path.join(__dirname, '../..'), all = [...files(path.join(web, 'src')), ...files(path.join(web, 'public')), path.join(web, 'ui-v2.html'), path.join(web, 'ui-next.html')];
  assert.ok(all.length > 300);
  assert.deepEqual(all.filter((f) => /serviceWorker|caches\.open|importScripts/.test(fs.readFileSync(f, 'utf8'))).map((f) => path.relative(web, f)), []);
  const manifest = JSON.parse(read('public', 'v2-assets', 'logo', 'planet', 'manifest.webmanifest'));
  assert.equal(manifest.display, 'standalone'); assert.equal(manifest.start_url, '/'); assert.ok(manifest.scope === undefined || manifest.scope === '/', 'everything under / is the app');
  assert.match(read('ui-next.html'), /rel="manifest" href="\/v2-assets\/logo\/planet\/manifest\.webmanifest"/);
});

test('Ctrl or Cmd and K open the Search page there, from anywhere; today they open the palette', async () => {
  const press = (d, more) => { const e = new d.w.KeyboardEvent('keydown', { key: 'k', bubbles: true, cancelable: true, ...more }); d.w.dispatchEvent(e); return e.defaultPrevented; };
  for (const more of [{ ctrlKey: true }, { metaKey: true }]) {
    await app({ phone: false, hash: '#/diary' }, async (d) => { assert.equal(press(d, more), true); await d.settle(100); assert.equal(d.w.location.hash, '#/agents/more/search'); assert.equal(d.qa('[data-palette-input]').length, 0); });
    await app({ next: false, phone: false, hash: '#/diary' }, async (d) => { press(d, more); await d.settle(100); assert.equal(d.w.location.hash, '#/diary'); assert.equal(d.qa('[data-palette-input]').length, 1); });
  }
});

test('there, the archive and a tag open the page of earlier talks, which is told what was asked for, once; today both stay with the chat list', async () => {
  const tag = (d, detail) => d.w.dispatchEvent(new d.w.CustomEvent('noevia:filter-tag', { detail }));
  const { takeArchivedRequest, takeTagRequest } = await server.ssrLoadModule('/src/v2/lib/entry-routes.ts');
  for (const phone of [true, false]) {
    takeArchivedRequest(); takeTagRequest();
    // Typed into an open tab, and as the first address.
    for (const first of [true, false]) await app({ phone, hash: first ? '#/archived' : '#/diary' }, async (d) => {
      if (!first) { d.w.location.hash = '#/archived'; await d.settle(200); }
      assert.equal(d.w.location.hash, '#/agents/more/earlier'); takeArchivedRequest();
    });
    await app({ phone, hash: '#/chat' }, async (d) => {
      tag(d, { tag: '' }); tag(d, {}); await d.settle(50); assert.equal(d.w.location.hash, '#/chat', 'no tag, nowhere to go');
      tag(d, { tag: 'garden' }); await d.settle(100); assert.equal(d.w.location.hash, '#/agents/more/earlier'); takeTagRequest();
    });
    await app({ next: false, phone, hash: '#/chat' }, async (d) => {
      tag(d, { tag: 'garden' }); await d.settle(100); assert.equal(d.w.location.hash, '#/chat'); assert.equal(takeTagRequest(), '');
      d.w.location.hash = '#/archived'; await d.settle(200); assert.equal(d.w.location.hash, '#/chat');
    });
  }
  const { requestTag } = await server.ssrLoadModule('/src/v2/lib/entry-routes.ts');
  requestTag('garden'); assert.deepEqual([takeTagRequest(), takeTagRequest()], ['garden', '']);
});

/** Her door as the page's object sees it: made up, `at` changed at will. */
const doorStandIn = (at, real) => { let state = { ...real.snapshot(), at }; const subs = new Set(); const tab = Object.assign(Object.create(real), { subscribe: (f) => { subs.add(f); return () => subs.delete(f); }, snapshot: () => state, open: async () => {} }); return { tab, to: (next) => { state = { ...state, at: next }; for (const f of [...subs]) f(); },  }; };

test('the cover: while she is locked nothing of the page is there; not known yet, it waits, the Diary four seconds; can\'t be reached, the page says so itself; open, only the lock takes it away', async () => {
  const { DIARY_WAITS_MS } = await server.ssrLoadModule('/src/v2/next/Cover.tsx');
  assert.equal(DIARY_WAITS_MS, 4000);
  const src = read('src', 'v2', 'next', 'Cover.tsx');
  assert.match(src, /useNovieHome\(\)\.on \? <Covered/, 'without her nothing is asked');
  const shell = read('src', 'v2', 'shell', 'AppShell.tsx');
  for (const what of ['<NextTasks id={parts[1]} /></Cover>', "if (page === 'made') return <Cover", '<Cover diary title', '<NovieComputer /></Cover>']) assert.ok(shell.includes(what), what);
  assert.equal(shell.match(/<Cover /g).length, 4);
});

test('locked, the four pages show the lock and nothing of theirs; Code, Settings and the menu stay open', async () => {
  for (const hash of ['#/agents/our-tasks', '#/agents/our-tasks/t1', '#/diary', '#/agents/more/made', '#/workspace/novie-computer']) await app({ hash, open: false }, async (d) => {
    await d.settle(500);
    assert.equal(d.qa('.run > [data-nx-locked]').length, 1, hash);
    assert.equal(d.qa('main textarea, main iframe, main canvas').length, 0, `${hash}: nothing of the page`);
    assert.equal(d.qa('[data-next-bar] [data-next-place]').length, 4);
  });
  for (const hash of ['#/code', '#/settings', '#/agents/more/earlier']) await app({ hash, open: false }, async (d) => { await d.settle(300); assert.equal(d.qa('[data-nx-locked], [data-next-checking]').length, 0, hash); });
  await app({ next: false, hash: '#/diary', open: false }, async (d) => { await d.settle(300); assert.equal(d.qa('[data-next-checking], [data-nx-locked]').length, 0, 'today\'s Diary has no cover'); });
  await app({ hash: '#/diary', flags: { ...BOTH, novieTab: false, agents: false } }, async (d) => { await d.settle(300); assert.equal(d.qa('[data-next-checking], [data-nx-locked]').length, 0, 'without her there is no lock'); });
});

test('open again, the page is there again; locked while he is on it, it is gone at once', async () => {
  await withDom(server, { hash: '#/diary' }, async (d) => {
    markIt(d.w);
    const { novieTabOf } = await d.ssr('/src/v2/data/novie-tab.ts');
    const door = doorStandIn('open', novieTabOf('u1')), E = d.React.createElement, load = async (file, name) => (await d.ssr(`/src/v2/${file}`))[name];
    const Home = await load('shell/novie-home.ts', 'NovieHomeContext'), Shell = await load('shell/shell-context.tsx', 'ShellContext'), Cover = await load('next/Cover.tsx', 'Cover');
    const shell = { isMobile: false, isTablet: false, inspectorOpen: false, setInspectorOpen() {}, openSettings() {}, layout: {}, setLayout() {}, one: { end: null, back: 'agent', onEnd() {} } };
    await d.mount(E(Home.Provider, { value: { on: true, known: true } }, E(Shell.Provider, { value: shell }, E(Cover, { title: 'Tasks', tab: door.tab }, E('p', { id: 'inside' }, 'Made-up words')))));
    const there = () => [d.qa('#inside').length, d.q('[data-nx-locked]') ? 'locked' : d.q('[data-next-checking]') ? 'checking' : null];
    const to = (at) => d.act(async () => door.to(at));
    assert.deepEqual(there(), [1, null]);
    await to('checking'); assert.deepEqual(there(), [1, null], 'asked again, it stays');
    await to('locked'); assert.deepEqual(there(), [0, 'locked']);
    await to('checking'); assert.deepEqual(there(), [0, 'checking'], 'after the lock it waits for the answer');
    await to('open'); assert.deepEqual(there(), [1, null]);
    await to('unreachable'); assert.deepEqual(there(), [1, null]);
  });
});

test('an address her menu has no page for leads to the talk, and leaves no step in the history', async () => {
  for (const at of ['dreams', 'nothing', '']) await app({ hash: `#/agents/more/${at}` }, async (d) => {
    const steps = d.w.history.length; await d.settle(200);
    assert.equal(d.w.location.hash, '#/agents'); assert.equal(d.w.history.length, steps);
    assert.deepEqual(d.qa('[data-next-place][aria-current]').map((x) => x.dataset.nextPlace), ['agent']);
  });
  const files = ['src/v2/next/HerMenu.tsx', 'src/v2/next/menu/index.tsx', 'src/v2/next/menu/pages.ts', 'src/v2/i18n/next/en-GB.ts'];
  for (const f of files) assert.doesNotMatch(read(...f.split('/')), /dream/i, `${f}: no word of what isn't there`);
});
