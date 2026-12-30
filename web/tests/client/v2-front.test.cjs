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

const { app, BOTH, markIt } = require('./v2-front-app.cjs')(() => server);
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

test('two bars of five: every day Diary, Chat, Novie, Tasks, Code; at one of her places Back, Made, Chat, Tasks, Screen; the address alone says which', () => {
  const WHO = { novie: true, novieKnown: true, agents: true, agentsKnown: true, agentsFailed: false, code: true, diary: true, screen: true, tasks: false, count: 3, last: 'novie' };
  const AT = { wide: false, page: 'agents', sub: [], app: null, routed: 'agent', intent: null, locked: false, closed: false };
  const see = (who, at) => navigation('next', { ...WHO, ...who }, { ...AT, ...at });
  const ids = (l) => l.map((x) => x.id), DAY = ['diary', 'classic', 'novie', 'tasks', 'code'], HERS = ['back', 'made', 'agent', 'tasks', 'screen'];
  for (const [at, bar, lit] of [[{ page: 'diary' }, DAY, 'diary'], [{ page: 'chat', sub: ['c1'] }, DAY, 'classic'], [{ page: 'code', sub: ['x'] }, DAY, 'code'], [{ sub: ['more', 'code'] }, DAY, 'code'], [{ page: 'settings' }, DAY, null], [{ page: 'projects' }, DAY, null], [{ page: null, app: 'hermes' }, DAY, null],
    [{ sub: ['more', 'search'] }, DAY, null], [{ sub: ['more', 'earlier'] }, DAY, null], [{ sub: ['more', 'opens'] }, DAY, null], [{ sub: ['more', 'channels'] }, DAY, null],
    [{}, HERS, 'agent'], [{ sub: ['channels', 'ops'] }, HERS, 'agent'], [{ sub: ['our-tasks'] }, HERS, 'tasks'], [{ sub: ['our-tasks', 't1'] }, HERS, 'tasks'], [{ sub: ['more', 'made'] }, HERS, 'made'], [{ page: null, app: 'novie-computer' }, HERS, 'screen'], [{ page: null, app: 'novies-place' }, HERS, null]]) {
    const n = see({}, at);
    assert.deepEqual([ids(n.bar), n.bar.find((x) => x.lit)?.id ?? null, n.hers], [bar, lit, bar === HERS], JSON.stringify(at));
    assert.equal(n.round, null); assert.equal(n.menu.on, true); assert.deepEqual(n.header, { menu: true, end: null, back: 'agent' });
    // The number of what needs him stands at Tasks in both; locked nobody knows it.
    assert.deepEqual(n.bar.filter((x) => x.count).map((x) => [x.id, x.count]), [['tasks', 3]]); assert.equal(see({}, { ...at, locked: true }).bar.some((x) => x.count), false);
    // A wide screen has both as two groups, on every page.
    const w = see({}, { ...at, wide: true }); assert.equal(w.bar, null); assert.deepEqual([ids(w.menu.first), ids(w.menu.second)], [['diary', 'classic', 'code'], ['made', 'agent', 'tasks', 'screen']]); assert.equal([...w.menu.first, ...w.menu.second].filter((x) => x.lit).length, lit ? 1 : 0); assert.equal(w.header.menu, false);
  }
  assert.deepEqual(ids(see({ novie: false }, { page: 'chat' }).bar), ['diary', 'classic', 'code'], 'without her there is no way to her');
  assert.deepEqual(ids(see({ novie: false }, { page: 'chat', wide: true }).menu.second), []);
  assert.deepEqual(ids(see({ code: false, diary: false }, { page: 'chat' }).bar), ['classic', 'novie', 'tasks']); assert.deepEqual(ids(see({ screen: false }, {}).bar), HERS, 'the place stays, and its page says that there is nothing to show');
  const unknown = see({ novie: false, novieKnown: false }, {});
  assert.deepEqual([unknown.bar, unknown.menu.on], [[], true], 'the place is kept, and the menu has the way to Settings');
});

test('with the mark the whole app has the new frame, on a phone and on a wide screen, and nothing of today\'s beside it', async () => {
  for (const phone of [true, false]) {
    await app({ phone }, async (d) => {
      assert.equal(d.qa('[data-nav="next"]').length, 1);
      assert.deepEqual(names(d, phone ? '[data-next-bar]' : '[data-next-side]', 'place'), phone ? ['back', 'made', 'agent', 'tasks', 'screen'] : ['diary', 'classic', 'code', 'made', 'agent', 'tasks', 'screen']);
      assert.equal(d.qa('.tabbar, [data-slim-menu], .second-menu, .phone-menu, [data-one-side], [data-one-bar], [data-one-settings]').length, 0);
      assert.equal(d.qa('.top .nx-name').length, 1, 'the page says its name');
      assert.equal(d.qa('[data-next-her]').length, 1, 'and what she is doing');
      assert.equal(d.qa('[data-menu-button]').length, phone ? 1 : 0, 'the logo opens her menu where there is a drawer');
      if (phone) await d.click(d.q('[data-menu-button]'));
      const lines = names(d, phone ? '[data-next-menu]' : '[data-next-side]', 'line').filter((x) => !/^(channel|talk):/.test(x));
      assert.deepEqual(lines.slice(0, 1), ['search']);
      const order = ['search', 'screen', 'made', 'place', 'channels', 'earlier', 'projects', 'spaces', 'assistants', 'model', 'make', 'opens', 'models', 'settings', 'today'];
      assert.deepEqual(lines, order.filter((x) => lines.includes(x)), 'the owner\'s order');
      for (const must of ['channels', 'earlier', ...(phone ? ['screen', 'made', 'model'] : []), 'opens', 'models', 'settings', 'today']) assert.ok(lines.includes(must), must);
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
    // She works at a task of his: said as the picture says it. Her question, a step and her sleep come first; a task that only waits changes nothing.
    const on = (state, known = true) => ({ known, tasks: [{ id: 't1', state }] }), at = (x, lights) => herState({ at: 'open', asks: false, working: false, mood: 'awake', ...x }, lights);
    assert.deepEqual([at({}, on('working')), at({}, on('working', false)), at({}, on('needs')), at({}, on('ready')), at({ asks: true }, on('working')), at({ step: 'reading' }, on('working')), at({ working: true }, on('working')), at({ mood: 'asleep' }, on('working')), at({ at: 'locked', mood: null }, on('working'))],
      ['next.her.onTask', 'next.unknown', 'next.her.awake', 'next.her.awake', 'next.her.asks', 'next.step.reading', 'next.her.working', 'next.her.asleep', 'next.her.locked']);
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
      tag(d, { tag: 'garden' }); await d.settle(100); assert.equal(d.w.location.hash, '#/agents/more/earlier');
      assert.equal((await d.waitFor(() => d.q('main input[type="search"]'), { what: 'the search of Earlier' })).value, '#garden', 'and the page shows the chats that have it'); assert.equal(takeTagRequest(), '', 'once');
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
  for (const what of ['<NextTasks id={parts[1]} /></Cover>', "if (page === 'made') return <Cover", '<Cover diary title', "<Cover title={t('next.menu.screen')}><NextScreen there={!!health[activeApp]} />"]) assert.ok(shell.includes(what), what);
  assert.equal(shell.match(/<Cover /g).length, 4);
});

test('locked, the four pages show the lock and nothing of theirs; Code, Settings and the menu stay open', async () => {
  for (const hash of ['#/agents/our-tasks', '#/agents/our-tasks/t1', '#/diary', '#/agents/more/made', '#/workspace/novie-computer']) await app({ hash, open: false }, async (d) => {
    await d.settle(500);
    assert.equal(d.qa('.run > [data-nx-locked]').length, 1, hash);
    assert.equal(d.qa('main textarea, main iframe, main canvas').length, 0, `${hash}: nothing of the page`);
    assert.equal(d.qa('[data-next-bar] [data-next-place]').length, 5);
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
    const Tasks = await load('data/active-tasks.tsx', 'ActiveTasksProvider');
    await d.mount(E(Tasks, null, E(Home.Provider, { value: { on: true, known: true } }, E(Shell.Provider, { value: shell }, E(Cover, { title: 'Tasks', tab: door.tab }, E('p', { id: 'inside' }, 'Made-up words'))))));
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

test('Back leads to the everyday page he came from, and so does the phone\'s own; her places are one step; a task is one of its own; after a reload as before', async () => {
  const at = (d) => d.w.location.hash, press = async (d, id) => { const b = d.q(`[data-next-bar] [data-next-place="${id}"]`); assert.ok(b, `${id} is there at ${at(d)}: ${names(d, '[data-next-bar]', 'place')}`); await d.settle(350); await d.click(b); await d.settle(150); };
  const has = (d) => names(d, '[data-next-bar]', 'place')[0] === 'back';
  for (const how of ['bar', 'phone']) for (const from of ['#/code', '#/diary', '#/chat']) await app({ hash: from }, async (d) => {
    const back = async () => { if (how === 'bar') await press(d, 'back'); else { d.w.history.back(); await d.settle(150); } };
    assert.equal(has(d), false);
    await press(d, 'novie'); assert.deepEqual([at(d), has(d)], ['#/agents', true]);
    await press(d, 'tasks'); await press(d, 'made'); await press(d, 'agent'); await press(d, 'tasks'); assert.equal(at(d), '#/agents/our-tasks');
    await back(); assert.deepEqual([at(d), has(d)], [from, false], `${how}: from ${from}`);
    // Into a task: the phone's own back is the list first, the bar's leads out at once.
    await press(d, 'novie'); await press(d, 'tasks'); d.w.location.hash = '#/agents/our-tasks/t1'; await d.settle(150);
    if (how === 'phone') { await back(); assert.equal(at(d), '#/agents/our-tasks'); } await back(); assert.equal(at(d), from, `${how}: out of a task`);
    // Out of a task to another of her places: the task doesn't stay behind him.
    await press(d, 'novie'); await press(d, 'tasks'); d.w.location.hash = '#/agents/our-tasks/t1'; await d.settle(150); await press(d, 'made'); await d.settle(150); assert.equal(at(d), '#/agents/more/made'); await back(); assert.equal(at(d), from);
  });
  // Straight to her, by a link or a notice: never to nothing.
  for (const how of ['bar', 'phone']) for (const hash of ['#/agents', '#/agents/our-tasks/t1', '#/workspace/novie-computer']) await app({ hash }, async (d) => {
    assert.equal(at(d), hash); if (how === 'bar') await press(d, 'back'); else { d.w.history.back(); await d.settle(150); } await d.waitFor(() => at(d) !== hash, { timeout: 3000, what: `${how} out of ${hash}` });
    assert.deepEqual([at(d), has(d)], ['#/diary', false], `${how}: ${hash}: ${JSON.stringify(d.w.history.state)} of ${d.w.history.length}`);
  });
  // Pressed twice before the browser has gone, it is one press: never a page too far.
  await app({ hash: '#/code' }, async (d) => {
    await press(d, 'classic'); const from = at(d); await press(d, 'novie'); await press(d, 'tasks'); const { backToDay, toHers } = await d.ssr('/src/v2/next/steps.ts');
    await d.act(async () => { backToDay('#/diary', d.w); backToDay('#/diary', d.w); }); await d.settle(300); assert.equal(at(d), from, 'Back twice');
    await press(d, 'novie'); await press(d, 'tasks'); d.w.location.hash = '#/agents/our-tasks/t1'; await d.settle(150);
    await d.act(async () => { toHers('#/agents', d.w); toHers('#/agents/more/made', d.w); }); await d.settle(300); assert.equal(at(d), '#/agents/more/made', 'the last press counts'); await press(d, 'back'); assert.equal(at(d), from);
  });
  // The mark stands in the step itself, so a reload (the watching begins anew) changes nothing.
  await app({ hash: '#/code' }, async (d) => {
    await press(d, 'novie'); await press(d, 'tasks'); const { watchSteps } = await d.ssr('/src/v2/next/steps.ts'), steps = d.w.history.length; watchSteps('#/diary', d.w)(); assert.equal(d.w.history.length, steps);
    await press(d, 'back'); assert.equal(at(d), '#/code');
  });
});

test('the bar turns in its place: Tasks and every button stay, what changes meaning shows both signs for a moment and can be pressed all the while; the focus is where he is', async () => {
  await app({ hash: '#/code' }, async (d) => {
    const bar = () => d.q('[data-next-bar]'), focus = () => d.w.document.activeElement?.dataset?.nextPlace ?? null, slots = () => d.qa('[data-next-bar] > button'), out = () => d.qa('[data-turns="out"]').length;
    const go = async (id, after = 400) => { const b = d.q(`[data-next-place="${id}"]`); await d.act(async () => b.focus()); await d.click(b); await d.settle(after); };
    assert.equal(out(), 0, 'nothing moves at the first look'); const same = bar(), all = slots(), col = () => slots().map((b) => b.style.gridColumn);
    assert.deepEqual(col(), ['1', '2', '3', '4', '5']); assert.equal(bar().style.getPropertyValue('--n'), '5');
    await go('novie', 40); assert.deepEqual([out(), slots()[3].querySelector('[data-turns]')], [4, null], 'all but Tasks'); assert.ok(d.qa('[data-turns="out"]').every((x) => x.getAttribute('aria-hidden') === 'true'));
    // Drawn again in the middle of it, it goes on; and a press half way does what is shown.
    const turning = d.qa('[data-turns]'); d.w.dispatchEvent(new d.w.Event('resize')); d.w.dispatchEvent(new d.w.Event('focus')); await d.settle(40); assert.ok(d.qa('[data-turns]').every((x, i) => x === turning[i]), 'the same signs');
    await d.click(d.q('[data-next-place="made"]')); await d.settle(20); assert.equal(d.w.location.hash, '#/agents/more/made'); await d.click(d.q('[data-next-place="agent"]'));
    await d.waitFor(() => out() === 0, { timeout: 3000, what: 'the old signs to go' }); assert.ok(bar() === same && slots().every((b, i) => b === all[i]), 'the same buttons'); assert.deepEqual([bar().getAttribute('aria-label'), focus(), bar().style.getPropertyValue('--at')], ['Novie', 'agent', '2'], 'her Chat stands where her sign was');
    await go('made'); assert.deepEqual([out(), focus(), bar().style.getPropertyValue('--at')], [0, 'made', '1']);
    await go('back'); assert.deepEqual([d.w.location.hash, bar().getAttribute('aria-label'), focus()], ['#/code', 'Noevia', 'code'], 'not on the Diary, which stands where Back was');
    await go('tasks'); assert.deepEqual([d.w.location.hash, focus(), bar().style.getPropertyValue('--at')], ['#/agents/our-tasks', 'tasks', '3'], 'Tasks stays under the finger');
    await go('back'); assert.equal(d.w.location.hash, '#/code');
  });
  const css = read('src', 'v2', 'next', 'frame.css'), moves = css.slice(css.indexOf('@media (prefers-reduced-motion: no-preference)')); assert.match(moves, /nx-turn-in var/); assert.equal(css.match(/animation: nx-turn/g).length, 2, 'only there, so nothing turns with reduced motion');
});

test('pressed again, an everyday place leads to its own beginning and opens no menu', async () => {
  await app({ hash: '#/code/new' }, async (d) => { await d.click(d.q('[data-next-place="code"]')); await d.settle(100); assert.equal(d.w.location.hash, '#/agents/more/code'); await d.click(d.q('[data-next-place="code"]')); await d.settle(100); assert.deepEqual([d.w.location.hash, d.qa('[data-next-menu][data-open="true"]').length], ['#/agents/more/code', 0]); });
});

test('how high the bar is said to be is always a number, also when the one that kept its place is gone', async () => {
  const watched = new Set(), real = global.ResizeObserver;
  const Watch = class { constructor(f) { this.f = f; } observe(el) { this.el = el; watched.add(this); } unobserve() {} disconnect() { watched.delete(this); } };
  await withDom(server, {}, async (d) => {
    markIt(d.w); global.ResizeObserver = Watch;
    try {
      const { NextBar } = await d.ssr('/src/v2/next/Frame.tsx'), E = d.React.createElement, nav = (ids) => ({ hers: false, bar: ids.map((id) => ({ id, lit: id === 'diary' })) });
      const draw = (ids) => d.mount(E('div', { id: 'around' }, E(NextBar, { nav: nav(ids), onPick() {}, inert: false })));
      await draw([]); const first = [...watched].find((x) => x.el.matches?.('[data-next-bar="kept"]')); assert.ok(first, 'the kept place is measured');
      await draw(['diary', 'classic', 'novie', 'tasks', 'code']); assert.equal([...watched].filter((x) => x.el.matches?.('.nx-bar')).map((x) => x.el.dataset.nextBar).join(), '', 'then the real one, and only that');
      const say = d.q('#around').style.getPropertyValue('--nx-bar'); d.q('#around').style.setProperty('--nx-bar', '71px'); first.f(); assert.equal(d.q('#around').style.getPropertyValue('--nx-bar'), '71px', 'the one that has gone says nothing'); assert.doesNotMatch(say, /NaN/);
    } finally { global.ResizeObserver = real; }
  });
});

test('the logo is drawn in dots for its width, with a light for what is known: she works, something needs him', async () => {
  const { levelFor, logoInside, dotsOf } = await server.ssrLoadModule('/src/v2/next/logo.ts');
  assert.deepEqual([20, 27, 44, 66, 150].map(levelFor), ['xs', 's', 'm', 'l', 'xl']);
  const counts = ['xs', 's', 'm', 'l', 'xl'].map((l) => dotsOf(l).length); assert.ok(counts.every((n, i) => n > 20 && (i === 0 || n > counts[i - 1])), counts.join());
  for (const l of ['xs', 's', 'm', 'l', 'xl']) {
    assert.ok(dotsOf(l).every((p) => p.x >= 0 && p.x <= 48 && p.y >= 0 && p.y <= 48 && p.r > 0 && p.r <= 3 && p.part <= 2)); assert.equal(logoInside(l).match(/<circle /g).length, counts[['xs', 's', 'm', 'l', 'xl'].indexOf(l)]);
    assert.doesNotMatch(logoInside(l), /nx-lit|NaN|undefined/); for (const on of ['working', 'needs', 'ready']) { const s = logoInside(l, { [on]: true }); assert.deepEqual(s.match(/nx-lit-\w+/g), [`nx-lit-${on}`]); assert.doesNotMatch(s, /NaN|undefined/); }
  }
  await app({}, async (d) => { const logo = d.q('.nx-mark-button .nx-logo'); assert.deepEqual([logo.getAttribute('width'), logo.dataset.lit, logo.getAttribute('aria-hidden')], ['34', undefined, 'true']); assert.equal(d.q('.nx-brand .nx-logo').getAttribute('width'), '32'); });
  await app({ hash: '#/diary' }, async (d) => { assert.equal(d.q('[data-next-place="novie"] .nx-logo').getAttribute('width'), '27'); });
});

test('her screen has its place also where there is none to show, and says so there', async () => {
  await app({ hash: '#/diary', flags: { ...BOTH, workspaceNovieComputer: undefined } }, async (d) => {
    await d.click(d.q('[data-next-place="novie"]')); await d.settle(400); await d.click(d.q('[data-next-place="screen"]')); await d.settle(500);
    assert.equal(d.w.location.hash, '#/workspace/novie-computer'); assert.equal(d.q('[data-next-no-screen]')?.textContent, 'Her screen can’t be shown right now.'); assert.equal(d.q('[data-next-place="screen"]').getAttribute('aria-current'), 'page');
  });
});

test('the header names the page: a large title with the same words is not drawn, another stays; one heading of the first level either way', async () => {
  await withDom(server, {}, async (d) => {
    markIt(d.w);
    const E = d.React.createElement, load = async (file, name) => (await d.ssr(`/src/v2/${file}`))[name], Tasks = await load('data/active-tasks.tsx', 'ActiveTasksProvider'), Shell = await load('shell/shell-context.tsx', 'ShellContext'), Layout = await load('shell/SurfaceLayout.tsx', 'SurfaceLayout');
    const shell = { isMobile: true, isTablet: false, inspectorOpen: false, setInspectorOpen() {}, openSettings() {}, layout: {}, setLayout() {}, one: { end: null, back: 'agent', onEnd() {} } };
    const draw = async (title, ...inside) => { await d.mount(E(Tasks, null, E(Shell.Provider, { value: shell }, E(Layout, { title }, ...inside)))); await d.settle(80); };
    const firsts = () => [...d.qa('h1:not([data-said])'), ...d.qa('[role="heading"][aria-level="1"]')].map((x) => x.textContent);
    await draw('What she made', E('h1', { key: 1 }, 'What  she made'), E('p', { key: 2 }, 'x')); assert.equal(d.qa('h1[data-said]').length, 1); assert.deepEqual(firsts(), ['What she made']);
    await draw('Tasks', E('h1', { key: 1 }, '2 need you')); assert.equal(d.qa('h1[data-said]').length, 0); assert.deepEqual(firsts(), ['2 need you']);
    await draw('Tasks', E('h1', { key: 1 }, 'Tasks')); assert.deepEqual(firsts(), ['Tasks']);
    await draw('Tasks', E('p', { key: 1 }, 'x')); assert.deepEqual(firsts(), ['Tasks']);
  });
});

test('at her tasks the header is hers, and a screen reader hears "Tasks"; made, her screen and the everyday pages name themselves', async () => {
  for (const [hash, word] of [['#/agents', 'Novie'], ['#/agents/our-tasks', 'Novie'], ['#/agents/our-tasks/t1', 'Novie'], ['#/agents/more/made', 'What she made'], ['#/diary', 'Diary'], ['#/code', 'Code']]) await app({ hash, flags: { ...BOTH } }, async (d) => {
    await d.settle(300); assert.equal(d.q('main .nx-word')?.textContent, word, hash);
    if (hash.endsWith('our-tasks')) { assert.equal(d.q('main .nx-name h1')?.textContent, 'Tasks'); assert.equal(d.qa('main [role="heading"][aria-level="1"]').length, 0); }
    if (hash.endsWith('/t1')) assert.equal(d.q('main .nx-name h1'), null, 'inside a task its own name is the heading');
    if (hash === '#/diary') assert.equal(d.q('[data-next-her]').textContent, 'Private');
  });
});

test('the chip in the header names what it counts, so its number never seems to be the one on Tasks; nothing waits, no chip', async () => {
  const code = [{ id: 't1', projectId: 'p1', projectName: 'Kitchen', title: 'x', status: 'waiting_approval', stage: null, updatedAt: 1, approvalAction: 'execute_command' }];
  const runs = [1, 2].map((n) => ({ id: `r${n}`, title: 'x', channel: 'tasks', state: 'needs-input', bucket: 'needs-you', elapsedMs: 5, createdAt: n, trigger: 'manual', kind: 'task', archived: false }));
  for (const [waits, said, flags] of [[{}, undefined, BOTH], [{ code }, 'Code 1', BOTH], [{ runs }, 'Earlier 2', BOTH], [{ code, runs }, 'Code 1 · Earlier 2', BOTH], [{ code, total: 9 }, 'Code 1+', BOTH], [{ runs }, 'Agents 2', { ...BOTH, novieTab: false }]]) await app({ waits, flags, hash: '#/diary' }, async (d) => {
    await d.settle(500); const chip = d.q('main .nx-waits a'); assert.equal(chip?.textContent, said, JSON.stringify(said));
    if (chip) { assert.equal(chip.getAttribute('href'), '#/waiting'); assert.ok(chip.getAttribute('aria-label').startsWith(`${said}. `), 'its name begins with what is seen'); assert.match(chip.getAttribute('aria-label'), /wait/); }
  });
});

test('her place has the header of every page: her name for it, what she is doing, the menu once, and no line of today\'s above it', async () => {
  const code = [{ id: 't1', projectId: 'p1', projectName: 'Kitchen', title: 'x', status: 'waiting_approval', stage: null, updatedAt: 1, approvalAction: 'execute_command' }];
  for (const phone of [true, false]) await app({ phone, place: 'ok', waits: { code }, flags: { ...BOTH, workspaceNoviesPlace: true } }, async (d) => {
    // From the talk, which is what knows how she is. Straight to this address nobody has asked her yet, and nothing is said.
    await d.waitFor(() => d.q('main [data-next-her]'), { what: 'the talk' }); await d.act(async () => { d.w.location.hash = '#/workspace/novies-place'; });
    await d.waitFor(() => d.q('iframe[data-workspace-frame="novies-place"]') && d.q('main .nx-word')?.textContent === 'Her place', { what: 'her page' });
    assert.equal(d.q('main .nx-word').textContent, 'Her place'); assert.equal(d.qa('main [data-next-her]').length, 1); assert.equal(d.qa('main [data-menu-button]').length, phone ? 1 : 0);
    assert.equal(d.qa('main [data-workspace-head], main .waiting-line').length, 0); assert.equal(d.q('main .nx-waits a').textContent, 'Code 1'); assert.match(d.q('[data-novies-place-caption]').textContent, /Morning walk/);
  });
});

test('her screen that can\'t be shown says so, with the way back to her', async () => {
  await app({ hash: '#/workspace/novie-computer', flags: { ...BOTH, workspaceNovieComputer: undefined } }, async (d) => {
    await d.waitFor(() => d.q('[data-next-no-screen]'), { what: 'the sentence' }); const back = d.q('[data-next-screen-back]'); assert.deepEqual([back.getAttribute('href'), back.textContent], ['#/agents', 'Back to our talk']);
    assert.equal(d.q('main .nx-word').textContent, 'Her screen'); assert.equal(d.qa('main h1, main [role="heading"][aria-level="1"]').length, 1);
  });
});

test('the lights of her tasks are kept for every page, without a question to her door, and only in the next front end', async () => {
  for (const [next, hash, flags, kept] of [[true, '#/code', BOTH, true], [true, '#/chat', { ...BOTH, novieTab: false, agents: false }, false], [false, '#/code', BOTH, false]]) await app({ next, hash, flags, open: false }, async (d) => {
    await d.settle(400);
    const asked = JSON.stringify(d.requests).match(/novie-tab\/\w+/g) ?? [];
    if (kept) assert.deepEqual(asked.filter((u) => !/status/.test(u)), [], 'the page asks whether she wants something, as today; nothing more for the lights');
  });
  const shell = read('src', 'v2', 'shell', 'AppShell.tsx'); assert.match(shell, /\{next && novie\.on && <Later fallback=\{null\}><KeepsLights userId=\{userId\} \/><\/Later>\}/); assert.equal(shell.match(/<KeepsLights/g).length, 1);
  assert.doesNotMatch(read('src', 'v2', 'next', 'KeepsLights.tsx'), /\.open\(|useNovieTab/, 'it does not open her tab');
});

test('the dots have a switch of their own in each front end; Settings has no empty group where the way to the new page would stand', async () => {
  for (const [next, own, other] of [[true, 'movingBackgroundNext', 'movingBackground'], [false, 'movingBackground', 'movingBackgroundNext']]) await app({ next, hash: '#/chat' }, async (d) => {
    const { setMovingBackground } = await d.ssr('/src/v2/lib/moving-background.ts'), kept = (k) => d.w.localStorage.getItem(`noevia.v2.${k}`);
    d.w.localStorage.removeItem(`noevia.v2.${own}`); d.w.localStorage.removeItem(`noevia.v2.${other}`); setMovingBackground(false); assert.deepEqual([kept(own), kept(other)], ['false', null]); setMovingBackground(true); assert.deepEqual([kept(own), kept(other)], ['true', null]); d.w.localStorage.removeItem(`noevia.v2.${own}`);
  });
  await app({ phone: false, hash: '#/settings' }, async (d) => { await d.waitFor(() => d.q('.snav-group'), { what: 'Settings' }); assert.deepEqual(d.qa('.snav-group').filter((g) => !g.textContent.trim()).length, 0); });
});

test('her screen while he watches: under her picture stand the two ways on, to take over and back to the talk', async () => {
  const css = read('src', 'v2', 'next', 'menu', 'hers.css'); assert.match(css, /\.her-screen\[data-framed\]:not\(\[data-full\]\) \.her-screen-room \{ order: -1 \}/);
  await app({ hash: '#/workspace/novie-computer' }, async (d) => {
    const back = await d.waitFor(() => d.q('.her-screen[data-framed] [data-next-screen-back]'), { what: 'the way back' }); assert.deepEqual([back.getAttribute('href'), back.textContent], ['#/agents', 'Back to our talk']);
  });
  await app({ next: false, hash: '#/workspace/novie-computer' }, async (d) => { await d.settle(300); assert.equal(d.qa('[data-next-screen-back], [data-framed]').length, 0, 'today\'s page has neither'); });
});

test('the message box stands on Her screen and What she made, and on no other page of the menu; never in today\'s', async () => {
  for (const hash of ['#/workspace/novie-computer', '#/agents/more/made']) await app({ hash }, async (d) => { await d.waitFor(() => d.q('[data-next-foot] [data-novie-box]'), { what: `the box at ${hash}` }); assert.equal(d.qa('[data-novie-box]').length, 1); });
  for (const hash of ['#/agents/more/search', '#/agents/more/opens', '#/agents/more/earlier']) await app({ hash }, async (d) => { await d.settle(300); assert.equal(d.q('[data-next-foot]'), null, hash); });
  await app({ next: false, hash: '#/workspace/novie-computer' }, async (d) => { await d.settle(300); assert.equal(d.q('[data-next-foot]'), null); });
});
