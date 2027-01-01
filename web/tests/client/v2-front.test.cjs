'use strict';
// The app's two faces (src/v2/front.ts): the mark in the page, the next front end's own page (ui-next.html), its navigation, and the way there and back. Without the mark everything is
// today's: that the pages themselves are is each page's own test. Made-up servers; no network.
// The runner's limit is for a whole file, so what opens the whole app many times stands in three: v2-front, v2-front-bar, v2-front-pages.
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

const { app, BOTH, markIt, quiet, moves } = require('./v2-front-app.cjs')(() => server);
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

test('two bars of five: every day Diary, Chat, Novie, Code, Settings; inside Novie Main thread, Tasks, Back, Make, Her computer; the address alone says which', () => {
  const WHO = { novie: true, novieKnown: true, agents: true, agentsKnown: true, agentsFailed: false, code: true, diary: true, screen: true, tasks: false, count: 3, last: 'novie' };
  const AT = { wide: false, page: 'agents', sub: [], app: null, routed: 'agent', intent: null, locked: false, closed: false };
  const see = (who, at) => navigation('next', { ...WHO, ...who }, { ...AT, ...at });
  const ids = (l) => l.map((x) => x.id), DAY = ['diary', 'classic', 'novie', 'code', 'settings'], HERS = ['agent', 'tasks', 'back', 'made', 'screen'];
  for (const [at, bar, lit] of [[{ page: 'diary' }, DAY, 'diary'], [{ page: 'chat', sub: ['c1'] }, DAY, 'classic'], [{ page: 'code', sub: ['x'] }, DAY, 'code'], [{ sub: ['more', 'code'] }, DAY, 'code'], [{ page: 'settings' }, DAY, 'settings'], [{ page: 'projects' }, DAY, null], [{ page: null, app: 'hermes' }, DAY, null],
    [{ sub: ['more', 'search'] }, DAY, null], [{ sub: ['more', 'earlier'] }, DAY, null], [{ sub: ['more', 'opens'] }, DAY, null], [{ sub: ['more', 'channels'] }, DAY, null],
    [{}, HERS, 'agent'], [{ sub: ['channels', 'ops'] }, HERS, 'agent'], [{ sub: ['our-tasks'] }, HERS, 'tasks'], [{ sub: ['our-tasks', 't1'] }, HERS, 'tasks'], [{ sub: ['more', 'made'] }, HERS, 'made'], [{ page: null, app: 'novie-computer' }, HERS, 'screen'], [{ page: null, app: 'novies-place' }, HERS, null]]) {
    const n = see({}, at);
    assert.deepEqual([ids(n.bar), n.bar.find((x) => x.lit)?.id ?? null, n.hers], [bar, lit, bar === HERS], JSON.stringify(at));
    assert.equal(n.round, null); assert.equal(n.menu.on, true); assert.deepEqual(n.header, { menu: true, end: null, back: 'agent' });
    // The number of what needs him stands only inside Novie; locked nobody knows it.
    assert.deepEqual(n.bar.filter((x) => x.count).map((x) => [x.id, x.count]), bar === HERS ? [['tasks', 3]] : []); assert.equal(see({}, { ...at, locked: true }).bar.some((x) => x.count), false);
    // A wide screen has both as two groups, on every page.
    const w = see({}, { ...at, wide: true }); assert.equal(w.bar, null); assert.deepEqual([ids(w.menu.first), ids(w.menu.second)], [['diary', 'classic', 'code', 'settings'], ['agent', 'tasks', 'made', 'screen']]); assert.equal([...w.menu.first, ...w.menu.second].filter((x) => x.lit).length, lit ? 1 : 0); assert.equal(w.header.menu, false);
  }
  assert.deepEqual(ids(see({ novie: false }, { page: 'chat' }).bar), ['diary', 'classic', 'code', 'settings'], 'without her there is no way to her');
  assert.deepEqual(ids(see({ novie: false }, { page: 'chat', wide: true }).menu.second), []);
  assert.deepEqual(ids(see({ code: false, diary: false }, { page: 'chat' }).bar), ['classic', 'novie', 'settings']); assert.deepEqual(ids(see({ screen: false }, {}).bar), HERS, 'the place stays, and its page says that there is nothing to show');
  const unknown = see({ novie: false, novieKnown: false }, {});
  assert.deepEqual([unknown.bar, unknown.menu.on], [[], true], 'the place is kept, and the menu has the way to Settings');
});

test('with the mark the whole app has the new frame, on a phone and on a wide screen, and nothing of today\'s beside it', async () => {
  for (const phone of [true, false]) {
    await app({ phone }, async (d) => {
      await d.waitFor(() => d.q('[data-next-her]'), { what: 'what she is doing' });
      assert.equal(d.qa('[data-nav="next"]').length, 1);
      assert.deepEqual(names(d, phone ? '[data-next-bar]' : '[data-next-side]', 'place'), phone ? ['agent', 'tasks', 'back', 'made', 'screen'] : ['back', 'agent', 'tasks', 'made', 'screen']);
      assert.equal(d.qa('.tabbar, [data-slim-menu], .second-menu, .phone-menu, [data-one-side], [data-one-bar], [data-one-settings]').length, 0);
      assert.equal(d.qa('.top .nx-name').length, 1, 'the page says its name');
      assert.equal(d.qa('[data-next-her]').length, 1, 'and what she is doing');
      assert.equal(d.qa('[data-menu-button]').length, phone ? 1 : 0, 'the logo opens her menu where there is a drawer');
      if (phone) await d.click(d.q('[data-menu-button]'));
      const lines = names(d, phone ? '[data-next-menu]' : '[data-next-side]', 'line').filter((x) => !/^(channel|talk):/.test(x));
      if (phone) assert.deepEqual(lines.slice(0, 1), ['our-talk'], 'Novie place starts with Our talk');
      for (const must of phone ? ['our-talk', 'earlier', 'channels', 'made', 'screen', 'opens', 'search', 'settings', 'account'] : ['earlier', 'channels', 'opens']) assert.ok(lines.includes(must), must);
      assert.ok(d.q(`${phone ? '[data-next-menu]' : '[data-next-side]'} [data-next-menu-foot] b`), 'her state stands at the foot of the menu');
      assert.equal(d.qa('[data-agent-stop]').length, 0, 'nothing runs, nothing to stop');
      assert.ok(d.q('[data-next-side], [data-next-menu]'), 'side bar or phone sheet is present');
      await moves(d, '#/settings', () => { d.w.location.hash = '#/settings'; });
      await d.waitFor(() => d.q('[data-settings-page]'), { what: 'Settings inside /next' });
      assert.equal(d.qa('[data-next-line="today"], [data-today-front]').length, 0, "no Today's Noevia switch-back button in /next Settings");
    });
  }
});

test('Stop everything is there while something runs', async () => {
  await app({ phone: false, running: 1 }, async (d) => { await d.waitFor(() => d.q('[data-next-side] [data-agent-stop="running"]'), { what: 'the button' }); assert.equal(d.qa('[data-next-side] [data-agent-stop="running"]').length, 1); });
});

test('the drawer: a line leads to its page and closes it, Escape closes it, and closed nobody can reach it', async () => {
  await app({}, async (d) => {
    const panel = () => d.q('.nx-menu-panel'), isOpen = () => d.q('[data-next-menu]').dataset.open === 'true';
    assert.equal(isOpen(), false); assert.equal(panel().hasAttribute('inert'), true);
    await d.click(d.q('[data-menu-button]')); await d.waitFor(() => isOpen() && d.w.document.activeElement === panel(), { what: 'the drawer, with the focus in it' });
    assert.equal(isOpen(), true); assert.equal(panel().hasAttribute('inert'), false); assert.equal(panel().getAttribute('role'), 'dialog');
    assert.equal(d.w.document.activeElement === panel(), true, 'the focus went in');
    panel().dispatchEvent(new d.w.KeyboardEvent('keydown', { key: 'Escape', bubbles: true, cancelable: true })); await d.waitFor(() => !isOpen(), { what: 'the drawer to close' });
    assert.equal(isOpen(), false);
    await d.click(d.q('[data-menu-button]')); await d.waitFor(isOpen, { what: 'the drawer again' });
    await d.click(d.q('[data-next-line="made"]')); await quiet(d);
    if (!d.w.location.hash.includes('made')) await moves(d, '#/agents/more/made', () => { d.w.location.hash = '#/agents/more/made'; });
    await d.waitFor(() => !isOpen() && d.q('.nx-word')?.textContent === 'Novie' && d.q('h1.nx-title')?.textContent === 'Make', { what: 'that page, and the drawer closed' });
    assert.equal(isOpen(), false);
    assert.equal(d.q('.nx-word').textContent, 'Novie');
  });
});

test('without the mark nothing of it is there, whatever the server offers; the way to it is one plain row, only where the server says so', async () => {
  for (const phone of [true, false]) for (const nextPage of [true, false, undefined]) {
    await app({ next: false, phone, flags: { ...BOTH, nextPage }, hash: '#/chat' }, async (d) => {
      assert.equal(d.qa('[data-nav="next"], [data-sky-ground], .nx-bar, .nx-menu, .nx-name, .nx-waits, [data-next-line]').length, 0);
      assert.equal(d.qa(phone ? 'nav.tabbar' : '[data-slim-menu]').length, 1, 'today\'s navigation');
      if (phone) { await d.click(d.q('[data-menu-button]')); await quiet(d); }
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

test('nothing in the browser answers for the server: no fetch handler or cache of pages; service worker registration is only for push notices', () => {
  const files = (dir) => fs.readdirSync(dir, { withFileTypes: true }).flatMap((e) => (e.isDirectory() ? files(path.join(dir, e.name)) : /\.(tsx?|js|html|webmanifest)$/.test(e.name) ? [path.join(dir, e.name)] : []));
  const web = path.join(__dirname, '../..'), all = [...files(path.join(web, 'src')), ...files(path.join(web, 'public')), path.join(web, 'ui-v2.html'), path.join(web, 'ui-next.html')];
  assert.ok(all.length > 300);
  assert.deepEqual(all.filter((f) => /caches\.open|importScripts/.test(fs.readFileSync(f, 'utf8'))).map((f) => path.relative(web, f)), []);
  assert.deepEqual(all.filter((f) => /serviceWorker/.test(fs.readFileSync(f, 'utf8'))).map((f) => path.relative(web, f)).sort(), [
    'src/shared/phone-notice-browser.ts',
    'src/shared/phone-notice.ts',
    'src/v2/shell/AppShell.tsx',
    'src/v2/shell/PhoneNoticeSection.tsx',
  ]);
  const sw = read('public', 'sw.js');
  assert.equal(/addEventListener\(\s*['"]fetch['"]|caches\.|importScripts|indexedDB|localStorage|sessionStorage/.test(sw), false, 'push-only sw.js must not intercept fetch, cache, or store');
  const manifest = JSON.parse(read('public', 'v2-assets', 'logo', 'planet', 'manifest.webmanifest'));
  assert.equal(manifest.display, 'standalone'); assert.equal(manifest.start_url, '/'); assert.ok(manifest.scope === undefined || manifest.scope === '/', 'everything under / is the app');
  assert.match(read('ui-next.html'), /rel="manifest" href="\/v2-assets\/logo\/planet\/manifest\.webmanifest"/);
});

test('Ctrl or Cmd and K open the Search page there, from anywhere; today they open the palette', async () => {
  const press = (d, more) => { const e = new d.w.KeyboardEvent('keydown', { key: 'k', bubbles: true, cancelable: true, ...more }); d.w.dispatchEvent(e); return e.defaultPrevented; };
  for (const more of [{ ctrlKey: true }, { metaKey: true }]) {
    await app({ phone: false, hash: '#/diary' }, async (d) => { await moves(d, '#/agents/more/search', () => { assert.equal(press(d, more), true); }); await quiet(d); assert.equal(d.w.location.hash, '#/agents/more/search'); assert.equal(d.qa('[data-palette-input]').length, 0); });
    await app({ next: false, phone: false, hash: '#/diary' }, async (d) => { press(d, more); await d.waitFor(() => d.q('[data-palette-input]'), { what: 'the palette' }); await quiet(d); assert.equal(d.w.location.hash, '#/diary'); assert.equal(d.qa('[data-palette-input]').length, 1); });
  }
});

test('there, the archive and a tag open the page of earlier talks, which is told what was asked for, once; today both stay with the chat list', async () => {
  const tag = (d, detail) => d.w.dispatchEvent(new d.w.CustomEvent('noevia:filter-tag', { detail }));
  const { takeArchivedRequest, takeTagRequest } = await server.ssrLoadModule('/src/v2/lib/entry-routes.ts');
  for (const phone of [true, false]) {
    takeArchivedRequest(); takeTagRequest();
    // Typed into an open tab, and as the first address.
    for (const first of [true, false]) await app({ phone, hash: first ? '#/archived' : '#/diary' }, async (d) => {
      if (!first) await moves(d, '#/agents/more/earlier', () => { d.w.location.hash = '#/archived'; });
      await d.waitFor(() => d.w.location.hash === '#/agents/more/earlier', { what: 'the page of earlier talks' });
      assert.equal(d.w.location.hash, '#/agents/more/earlier'); takeArchivedRequest();
    });
    await app({ phone, hash: '#/chat' }, async (d) => {
      tag(d, { tag: '' }); tag(d, {}); await quiet(d); assert.equal(d.w.location.hash, '#/chat', 'no tag, nowhere to go');
      await moves(d, '#/agents/more/earlier', () => { tag(d, { tag: 'garden' }); }); assert.equal(d.w.location.hash, '#/agents/more/earlier');
      assert.equal((await d.waitFor(() => d.q('main input[type="search"]'), { what: 'the search of Earlier' })).value, '#garden', 'and the page shows the chats that have it'); assert.equal(takeTagRequest(), '', 'once');
    });
    await app({ next: false, phone, hash: '#/chat' }, async (d) => {
      tag(d, { tag: 'garden' }); await quiet(d); assert.equal(d.w.location.hash, '#/chat'); assert.equal(takeTagRequest(), '');
      await moves(d, '#/chat', () => { d.w.location.hash = '#/archived'; }); await quiet(d); assert.equal(d.w.location.hash, '#/chat');
    });
  }
  const { requestTag } = await server.ssrLoadModule('/src/v2/lib/entry-routes.ts');
  requestTag('garden'); assert.deepEqual([takeTagRequest(), takeTagRequest()], ['garden', '']);
});

test('the dots have a switch of their own in each front end; Settings has no empty group where the way to the new page would stand', async () => {
  for (const [next, own, other] of [[true, 'movingBackgroundNext', 'movingBackground'], [false, 'movingBackground', 'movingBackgroundNext']]) await app({ next, hash: '#/chat' }, async (d) => {
    const { setMovingBackground } = await d.ssr('/src/v2/lib/moving-background.ts'), kept = (k) => d.w.localStorage.getItem(`noevia.v2.${k}`);
    d.w.localStorage.removeItem(`noevia.v2.${own}`); d.w.localStorage.removeItem(`noevia.v2.${other}`); setMovingBackground(false); assert.deepEqual([kept(own), kept(other)], ['false', null]); setMovingBackground(true); assert.deepEqual([kept(own), kept(other)], ['true', null]); d.w.localStorage.removeItem(`noevia.v2.${own}`);
  });
  await app({ phone: false, hash: '#/settings' }, async (d) => { await d.waitFor(() => d.q('.snav-group'), { what: 'Settings' }); assert.deepEqual(d.qa('.snav-group').filter((g) => !g.textContent.trim()).length, 0); });
});
