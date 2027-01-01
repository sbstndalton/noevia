'use strict';
// The pages of the next front end: what covers hers while she is locked, and what the header says on each. Made-up servers; no network. The rest of that front end: v2-front.test.cjs.
const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const { startServer, withDom } = require('./v2-dom-harness.cjs');

const read = (...p) => fs.readFileSync(path.join(__dirname, '../..', ...p), 'utf8');
let server;
test.before(async () => { server = await startServer(); });
test.after(async () => { await server.close(); });

const { app, BOTH, markIt, quiet, moves } = require('./v2-front-app.cjs')(() => server);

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
    await d.waitFor(() => d.q('.run > [data-nx-locked]'), { what: `the lock at ${hash}` }); await quiet(d);
    assert.equal(d.qa('.run > [data-nx-locked]').length, 1, hash);
    assert.equal(d.qa('main textarea, main iframe, main canvas').length, 0, `${hash}: nothing of the page`);
    assert.equal(d.qa('[data-next-bar] [data-next-place]').length, 5);
  });
  for (const hash of ['#/code', '#/settings', '#/agents/more/earlier']) await app({ hash, open: false }, async (d) => { await quiet(d); assert.equal(d.qa('[data-nx-locked], [data-next-checking]').length, 0, hash); });
  await app({ next: false, hash: '#/diary', open: false }, async (d) => { await quiet(d); assert.equal(d.qa('[data-next-checking], [data-nx-locked]').length, 0, 'today\'s Diary has no cover'); });
  await app({ hash: '#/diary', flags: { ...BOTH, novieTab: false, agents: false } }, async (d) => { await quiet(d); assert.equal(d.qa('[data-next-checking], [data-nx-locked]').length, 0, 'without her there is no lock'); });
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

test('her screen has its place also where there is none to show, and says so there', async () => {
  await app({ hash: '#/diary', flags: { ...BOTH, workspaceNovieComputer: undefined } }, async (d) => {
    await moves(d, '#/agents', () => d.click(d.q('[data-next-place="novie"]'))); await moves(d, '#/workspace/novie-computer', () => d.click(d.q('[data-next-place="screen"]')));
    await d.waitFor(() => d.q('[data-next-no-screen]'), { what: 'the sentence' });
    assert.equal(d.w.location.hash, '#/workspace/novie-computer'); assert.equal(d.q('[data-next-no-screen]')?.textContent, 'Her screen can’t be shown right now.'); assert.equal(d.q('[data-next-place="screen"]').getAttribute('aria-current'), 'page');
  });
});

test('a large title is drawn again alongside the header name; one heading of the first level either way', async () => {
  await withDom(server, {}, async (d) => {
    markIt(d.w);
    const E = d.React.createElement, load = async (file, name) => (await d.ssr(`/src/v2/${file}`))[name], Tasks = await load('data/active-tasks.tsx', 'ActiveTasksProvider'), Shell = await load('shell/shell-context.tsx', 'ShellContext'), Layout = await load('shell/SurfaceLayout.tsx', 'SurfaceLayout');
    const shell = { isMobile: true, isTablet: false, inspectorOpen: false, setInspectorOpen() {}, openSettings() {}, layout: {}, setLayout() {}, one: { end: null, back: 'agent', onEnd() {} } };
    const draw = async (title, ...inside) => { await d.mount(E(Tasks, null, E(Shell.Provider, { value: shell }, E(Layout, { title }, ...inside)))); await quiet(d); };
    const firsts = () => [...d.qa('h1'), ...d.qa('[role="heading"][aria-level="1"]')].map((x) => x.textContent.replace(/\s+/g, ' ').trim());
    await draw('What she made', E('h1', { key: 1 }, 'What  she made'), E('p', { key: 2 }, 'x')); assert.equal(d.qa('h1[data-said]').length, 0); assert.deepEqual(firsts(), ['What she made']);
    await draw('Tasks', E('h1', { key: 1 }, '2 need you')); assert.equal(d.qa('h1[data-said]').length, 0); assert.deepEqual(firsts(), ['2 need you']);
    await draw('Tasks', E('h1', { key: 1 }, 'Tasks')); assert.deepEqual(firsts(), ['Tasks']);
    await draw('Tasks', E('p', { key: 1 }, 'x')); assert.deepEqual(firsts(), ['Tasks']);
  });
});

test('at her tasks the header is hers, and a screen reader hears "Tasks"; made, her screen and the everyday pages name themselves', async () => {
  for (const [hash, word] of [['#/agents', 'Novie'], ['#/agents/our-tasks', 'Novie'], ['#/agents/our-tasks/t1', 'Novie'], ['#/agents/more/made', 'Novie'], ['#/diary', 'Diary'], ['#/code', 'Code']]) await app({ hash, flags: { ...BOTH } }, async (d) => {
    await d.waitFor(() => d.q('main .nx-word')?.textContent === word, { what: `${word} at ${hash}` }); await quiet(d); assert.equal(d.q('main .nx-word')?.textContent, word, hash);
    if (hash.endsWith('our-tasks')) { assert.equal(d.q('main .nx-name h1')?.textContent, 'Tasks'); assert.equal(d.qa('main [role="heading"][aria-level="1"]').length, 0); }
    if (hash.endsWith('/t1')) assert.equal(d.q('main .nx-name h1'), null, 'inside a task its own name is the heading');
    if (hash === '#/diary') assert.equal(d.q('[data-next-her]').textContent, 'Private');
  });
});

test('the chip in the header shows Earlier only on everyday/desktop pages, keeps Code on phone at her own places, and Code shows its count in the bar', async () => {
  const code = [{ id: 't1', projectId: 'p1', projectName: 'Kitchen', title: 'x', status: 'waiting_approval', stage: null, updatedAt: 1, approvalAction: 'execute_command' }];
  const runs = [1, 2].map((n) => ({ id: `r${n}`, title: 'x', channel: 'tasks', state: 'needs-input', bucket: 'needs-you', elapsedMs: 5, createdAt: n, trigger: 'manual', kind: 'task', archived: false }));
  for (const [waits, said, flags] of [[{}, undefined, BOTH], [{ code }, undefined, BOTH], [{ runs }, 'Earlier 2', BOTH], [{ code, runs }, 'Earlier 2', BOTH], [{ runs }, 'Agents 2', { ...BOTH, novieTab: false }]]) await app({ waits, flags, hash: '#/diary' }, async (d) => {
    if (said) await d.waitFor(() => d.q('main .nx-waits a')?.textContent === said, { what: said }); await quiet(d); const chip = d.q('main .nx-waits a'); assert.equal(chip?.textContent, said, JSON.stringify(said));
    if (chip) { assert.equal(chip.getAttribute('href'), '#/waiting'); assert.ok(chip.getAttribute('aria-label').startsWith(`${said}. `), 'its name begins with what is seen'); assert.match(chip.getAttribute('aria-label'), /wait/); }
  });
  const { navigation } = await server.ssrLoadModule('/src/v2/shell/nav-list.ts');
  const who = { novie: true, novieKnown: true, agents: true, agentsKnown: true, agentsFailed: false, code: true, diary: true, screen: false, tasks: true, count: 0, codeCount: 2, codeUnknown: false, last: 'novie' };
  const phoneNav = navigation('next', who, { wide: false, page: 'diary', sub: [], app: null, routed: 'diary', intent: 'diary', locked: false, closed: false });
  assert.equal(phoneNav.bar.find((p) => p.id === 'code').count, 2);
  const sideNav = navigation('next', who, { wide: true, page: 'diary', sub: [], app: null, routed: 'diary', intent: 'diary', locked: false, closed: false });
  assert.equal(sideNav.menu.first.find((p) => p.id === 'code').count, 2);
  const unknownNav = navigation('next', { ...who, codeCount: null, codeUnknown: true }, { wide: false, page: 'diary', sub: [], app: null, routed: 'diary', intent: 'diary', locked: false, closed: false });
  assert.equal(unknownNav.bar.find((p) => p.id === 'code').unknown, true);
});

test('the lights of her tasks are kept for every page, without a question to her door, and only in the next front end', async () => {
  for (const [next, hash, flags, kept] of [[true, '#/code', BOTH, true], [true, '#/chat', { ...BOTH, novieTab: false, agents: false }, false], [false, '#/code', BOTH, false]]) await app({ next, hash, flags, open: false }, async (d) => {
    await quiet(d);
    const asked = JSON.stringify(d.requests).match(/novie-tab\/\w+/g) ?? [];
    if (kept) assert.deepEqual(asked.filter((u) => !/status/.test(u)), [], 'the page asks whether she wants something, as today; nothing more for the lights');
  });
  const shell = read('src', 'v2', 'shell', 'AppShell.tsx'); assert.match(shell, /\{next && novie\.on && <Later fallback=\{null\}><KeepsLights userId=\{userId\} \/><\/Later>\}/); assert.equal(shell.match(/<KeepsLights/g).length, 1);
  assert.doesNotMatch(read('src', 'v2', 'next', 'KeepsLights.tsx'), /\.open\(|useNovieTab/, 'it does not open her tab');
});

test('her place has the header of every page: her name for it, what she is doing, the menu once, and no line of today\'s above it', async () => {
  const code = [{ id: 't1', projectId: 'p1', projectName: 'Kitchen', title: 'x', status: 'waiting_approval', stage: null, updatedAt: 1, approvalAction: 'execute_command' }];
  for (const phone of [true, false]) await app({ phone, place: 'ok', waits: { code }, flags: { ...BOTH, workspaceNoviesPlace: true } }, async (d) => {
    // From the talk, which is what knows how she is. Straight to this address nobody has asked her yet, and nothing is said.
    await d.waitFor(() => d.q('main [data-next-her]'), { what: 'the talk' }); await moves(d, '#/workspace/novies-place', () => { d.w.location.hash = '#/workspace/novies-place'; });
    await d.waitFor(() => d.q('iframe[data-workspace-frame="novies-place"]') && d.q('main .nx-word')?.textContent === 'Her place', { what: 'her page' });
    assert.equal(d.q('main .nx-word').textContent, 'Her place'); assert.equal(d.qa('main [data-next-her]').length, 1); assert.equal(d.qa('main [data-menu-button]').length, phone ? 1 : 0);
    assert.ok(d.q('.nxm-ground [data-sky-stage]') && d.q('.nxm-ground [data-sky-scroll]'), 'sky stage on her place');
    assert.equal(d.q('.nx-place-head h1.nx-title')?.textContent, 'Her place');
    assert.equal(d.q('.nx-place-head .nx-subtitle')?.textContent, 'What Novie keeps on her own page.');
    assert.equal(d.qa('main h1, main [role="heading"][aria-level="1"]').length, 1);
    assert.equal(d.qa('main [data-workspace-head], main .waiting-line').length, 0); assert.equal(d.q('main .nx-waits a')?.textContent ?? null, phone ? 'Code 1' : null); assert.match(d.q('[data-novies-place-caption]').textContent, /Morning walk/);
  });
});

test('Projects, Spaces and Assistants share the sky ground and unified main New button style in /next', async () => {
  await app({ hash: '#/projects' }, async (d) => {
    await d.waitFor(() => d.q('.nxm-ground [data-sky-stage]'), { what: 'sky stage at #/projects' });
    assert.ok(d.q('.nxm-ground [data-column="page"] h1'), 'visible title at #/projects');
    assert.equal(d.q('.nxm-ground [data-column="page"] .nx-subtitle')?.textContent, 'Folders for work that belongs together.');
    assert.ok(d.q('.nxm-ground [data-projects-new]'));
  });
  const shell = read('src', 'v2', 'shell', 'AppShell.tsx');
  for (const [k, comp] of [['projects', 'ProjectsSurface'], ['spaces', 'SpacesSurface'], ['assistants', 'AssistantsSurface']]) {
    assert.match(shell, new RegExp(`case '${k}': return isNext\\(\\) \\? <NextGround><${comp} \\/></NextGround> : <${comp} \\/>;`));
  }
  const css = read('src', 'v2', 'next', 'menu', 'menu.css');
  assert.match(css, /:is\(\[data-projects-new\],\s*\[data-spaces-new\],\s*\[data-assistants-new\]\)/);
});

test('her screen that can\'t be shown says so, with the way back to her', async () => {
  await app({ hash: '#/workspace/novie-computer', flags: { ...BOTH, workspaceNovieComputer: undefined } }, async (d) => {
    await d.waitFor(() => d.q('[data-next-no-screen]'), { what: 'the sentence' }); const back = d.q('[data-next-screen-back]'); assert.deepEqual([back.getAttribute('href'), back.textContent], ['#/agents', 'Back to our talk']);
    assert.equal(d.q('main .nx-word').textContent, 'Her computer'); assert.equal(d.qa('main h1, main [role="heading"][aria-level="1"]').length, 1);
  });
});

test('her screen while he watches: under her picture stand the two ways on, to take over and back to the talk', async () => {
  const css = read('src', 'v2', 'next', 'menu', 'hers.css'); assert.match(css, /\.her-screen\[data-framed\]:not\(\[data-full\]\) \.her-screen-room \{ order: -1 \}/);
  await app({ hash: '#/workspace/novie-computer' }, async (d) => {
    const back = await d.waitFor(() => d.q('.her-screen[data-framed] [data-next-screen-back]'), { what: 'the way back' }); assert.deepEqual([back.getAttribute('href'), back.textContent], ['#/agents', 'Back to our talk']);
    assert.ok(d.q('.nxm-ground .nx-screen-scroll[data-sky-scroll] > [data-sky-stage]'), 'picture stage sits above her screen');
  });
  await app({ next: false, hash: '#/workspace/novie-computer' }, async (d) => { await quiet(d); assert.equal(d.qa('[data-next-screen-back], [data-framed]').length, 0, 'today\'s page has neither'); });
});

test('the message box stands on Her screen and What she made, and on no other page of the menu; never in today\'s', async () => {
  for (const hash of ['#/workspace/novie-computer', '#/agents/more/made']) await app({ hash }, async (d) => { await d.waitFor(() => d.q('[data-next-foot] [data-novie-box]'), { what: `the box at ${hash}` }); assert.equal(d.qa('[data-novie-box]').length, 1); });
  for (const hash of ['#/agents/more/search', '#/agents/more/opens', '#/agents/more/earlier']) await app({ hash }, async (d) => { await quiet(d); assert.equal(d.q('[data-next-foot]'), null, hash); });
  await app({ next: false, hash: '#/workspace/novie-computer' }, async (d) => { await quiet(d); assert.equal(d.q('[data-next-foot]'), null); });
});

test('behind the pages of her menu the picture says what the header says', async () => {
  await withDom(server, {}, async (d) => {
    const { herState } = await d.ssr('/src/v2/next/Frame.tsx'), { behindHer } = await d.ssr('/src/v2/lib/dots/steps.ts'), lights = (known, state) => ({ known, tasks: state ? [{ id: 'a', state }] : [] });
    const HER = { at: 'open', mood: 'awake', asks: false, working: false, asleepOver: false, step: null }, both = (her, at = lights(true)) => [herState({ ...HER, ...her }, at), behindHer({ ...HER, ...her }, at)?.picture ?? null];
    assert.deepEqual([both({}), both({ mood: 'asleep' }), both({ working: true }), both({ step: 'reading' }), both({ step: 'terminal', working: true }), both({ asks: true, step: 'reading' }), both({ at: 'unreachable', mood: null }), both({ mood: null }), both({}, lights(true, 'working')), both({}, lights(false, 'working')), both({}, lights(true, 'ready'))],
      [['next.her.awake', 'planet'], ['next.her.asleep', 'sleep'], ['next.her.working', 'weigh'], ['next.step.reading', 'read'], ['next.step.terminal', 'code'], ['next.her.asks', 'planet'], ['next.her.away', null], ['next.unknown', null], ['next.her.onTask', 'planet'], ['next.unknown', null], ['next.her.awake', 'planet']]);
  });
});

test('behind the pages of her menu and her screen: their own picture, or what she is doing; the planet stays with his tasks', async () => {
  await withDom(server, {}, async (d) => {
    const { useMenuSky } = await d.ssr('/src/v2/next/menu/sky.ts'), { tellHer } = await d.ssr('/src/v2/data/novie-mood.ts'), { setTaskLights } = await d.ssr('/src/v2/lib/dots/task-lights.ts');
    let got, n = 0; const See = ({ own }) => { got = useMenuSky(own); return null; };
    // Each is a page that has just been opened: one that is open already goes on with its last picture for a moment.
    const sky = async (own, her = {}, tasks = []) => { tellHer({ at: 'open', mood: 'awake', working: false, running: false, asleepOver: false, wrote: false, stop: null, step: null, ...her }); setTaskLights(tasks, true); await d.mount(d.React.createElement(See, { key: n += 1, own })); return [got.picture, got.works, !!got.calm]; };
    const busy = [{ id: 'a', state: 'working' }];
    try {
      assert.deepEqual(await sky(null), ['planet', true, false]); assert.deepEqual(await sky(null, {}, busy), ['planet', true, false], 'living Saturn when quiet or working');
      assert.deepEqual(await sky(null, { step: 'reading' }, busy), ['read', true, false]); assert.deepEqual(await sky(null, { working: true }), ['weigh', true, true], 'she answers'); assert.deepEqual(await sky(null, { mood: 'asleep' }), ['sleep', true, true]);
      for (const her of [{}, { step: 'reading' }, { working: true }, { mood: 'asleep' }]) { assert.deepEqual(await sky('look', her, busy), ['look', false, false], 'Search: the glass, still'); assert.deepEqual(await sky('boat', her, busy), ['boat', false, false]); assert.deepEqual(await sky('code', her, busy), ['code', false, false]); }
      assert.deepEqual(await sky('look', { step: 'searching' }), ['look', true, false], 'it moves while she really looks');
    } finally { tellHer(null); setTaskLights([], false); }
  });
});
