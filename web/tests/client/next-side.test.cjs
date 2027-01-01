#!/usr/bin/env node
// Pure unit tests for next/side/model.ts + static checks against SIDE-LINES.md rules and planted faults.
'use strict';

const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const esbuild = require('esbuild');

const MODEL_PATH = path.resolve(__dirname, '../../src/v2/next/side/model.ts');
const compiled = esbuild.buildSync({
  entryPoints: [MODEL_PATH],
  bundle: true,
  platform: 'node',
  format: 'cjs',
  write: false,
});
const mod = {};
const fn = new Function('require', 'module', 'exports', compiled.outputFiles[0].text);
const m = { exports: mod };
fn(require, m, mod);
const model = m.exports;

test('sidePlaceOf maps every route to its exact place', () => {
  assert.equal(model.sidePlaceOf('diary', [], null, true), 'diary');
  assert.equal(model.sidePlaceOf('diary', ['files'], null, true), 'diary');
  assert.equal(model.sidePlaceOf('chat', [], null, true), 'chat');
  assert.equal(model.sidePlaceOf('chat', ['c1'], null, true), 'chat');
  assert.equal(model.sidePlaceOf('projects', [], null, true), 'chat');
  assert.equal(model.sidePlaceOf('spaces', [], null, true), 'chat');
  assert.equal(model.sidePlaceOf('assistants', [], null, true), 'chat');
  assert.equal(model.sidePlaceOf('engine', [], null, true), 'chat');
  assert.equal(model.sidePlaceOf('agents', [], null, true), 'novie');
  assert.equal(model.sidePlaceOf('agents', ['channels', 'ops'], null, true), 'novie');
  assert.equal(model.sidePlaceOf('agents', ['more', 'made'], null, true), 'novie');
  assert.equal(model.sidePlaceOf('agents', ['more', 'opens'], null, true), 'novie');
  assert.equal(model.sidePlaceOf('agents', ['more', 'earlier'], null, true), 'novie');
  assert.equal(model.sidePlaceOf('agents', ['more', 'search'], null, true), 'search');
  assert.equal(model.sidePlaceOf('agents', ['more', 'search'], null, false), 'search');
  assert.equal(model.sidePlaceOf('agents', ['tasks'], null, true), 'novie');
  assert.equal(model.sidePlaceOf(null, [], 'novie-computer', true), 'novie');
  assert.equal(model.sidePlaceOf(null, [], 'novies-place', true), 'novie');
  assert.equal(model.sidePlaceOf('agents', ['our-tasks'], null, true), 'tasks');
  assert.equal(model.sidePlaceOf('agents', ['our-tasks', 't1'], null, true), 'tasks');
  assert.equal(model.sidePlaceOf('code', [], null, true), 'code');
  assert.equal(model.sidePlaceOf('agents', ['more', 'code'], null, true), 'code');
  assert.equal(model.sidePlaceOf('settings', [], null, true), 'settings');
  assert.equal(model.sidePlaceOf('settings', ['appearance'], null, true), 'settings');
});

test('diaryDatesOnly strictly keeps valid ISO dates and SidePlaces never renders Diary text + planted fault', () => {
  const input = [
    '2026-12-30',
    '2026-12-29',
    '2026-12-30', // duplicate
    'Secret Diary Title',
    '2026-12-28 (42 words)',
    '2026-13-01', // invalid month
    '2026-02-30', // invalid day
    '',
    '  2026-12-25  ',
  ];
  assert.deepEqual(model.diaryDatesOnly(input), ['2026-12-30', '2026-12-29', '2026-12-25']);
  const src = fs.readFileSync(path.resolve(__dirname, '../../src/v2/next/side/SidePlaces.tsx'), 'utf8');
  const diarySlice = src.slice(src.indexOf('function DiaryRecentDays'), src.indexOf('/** Chat (a model)'));
  const stripComments = (code) => code.replace(/\/\*[\s\S]*?\*\/|\/\/.*$/gm, '');
  const noDiaryText = (code) => {
    const clean = stripComments(code);
    const loop = clean.match(/for\s*\([^)]*newestMonths\)\s*\{([\s\S]*?)\}/)?.[1] ?? '';
    return !/Object\.values\s*\(/.test(clean) &&
      !/corpus\.todayLog(?!\s*\?\?\s*''\s*\))/.test(clean) &&
      /if\s*\(!live\)\s*return;[\s\S]*fetchDiaryMonth[\s\S]*if\s*\(!live\)\s*return;/.test(loop);
  };
  assert.equal(noDiaryText(diarySlice), true, 'DiaryRecentDays extracts only date keys and checks live inside the loop');
  // Real planted fault against the actual SidePlaces.tsx source: rendering Object.values(splitDays(...)) must fail.
  assert.equal(noDiaryText(diarySlice.replace('Object.keys(splitDays(', 'Object.values(splitDays(')), false);
  // Real planted fault: dropping live check inside loop must fail.
  assert.equal(noDiaryText(diarySlice.replace('if (!live) return;\n          const corpus = await fetchDiaryMonth', 'const corpus = await fetchDiaryMonth')), false);
});

test('taskCountsOf returns null whenever state is unknown or locked', () => {
  const rows = [
    { state: 'needs_you' },
    { state: 'working' },
    { state: 'checking' },
    { state: 'waiting' },
    { state: 'ready' },
    { state: 'done' },
  ];
  assert.equal(model.taskCountsOf({ locked: true, on: true, lost: false, unloaded: false, rows }), null);
  assert.equal(model.taskCountsOf({ locked: false, on: false, lost: false, unloaded: false, rows }), null);
  assert.equal(model.taskCountsOf({ locked: false, on: true, lost: true, unloaded: false, rows }), null);
  assert.equal(model.taskCountsOf({ locked: false, on: true, lost: false, unloaded: true, rows }), null);
  assert.equal(model.taskCountsOf({ locked: false, on: true, lost: false, unloaded: false, rows: null }), null);
  assert.deepEqual(
    model.taskCountsOf({ locked: false, on: true, lost: false, unloaded: false, rows }),
    { needsYou: 1, working: 2, waiting: 1, ready: 1, done: 1 },
  );
});

test('groupChatsByDay puts pinned first and splits by calendar day without archived', () => {
  const now = new Date('2026-12-30T15:00:00').getTime();
  const chats = [
    { id: 'pin', pinned: true, updatedAt: now - 10 * 86_400_000 },
    { id: 'tod', updatedAt: new Date('2026-12-30T09:00:00').getTime() },
    { id: 'yes', updatedAt: new Date('2026-12-29T18:00:00').getTime() },
    { id: 'old', updatedAt: new Date('2026-12-20T12:00:00').getTime() },
    { id: 'arc', archived: true, updatedAt: now },
  ];
  const g = model.groupChatsByDay(chats, now);
  assert.deepEqual(g.pinned.map((c) => c.id), ['pin']);
  assert.deepEqual(g.today.map((c) => c.id), ['tod']);
  assert.deepEqual(g.yesterday.map((c) => c.id), ['yes']);
  assert.deepEqual(g.earlier.map((c) => c.id), ['old']);
});

test('scroll position and Settings back hash memory work per place', () => {
  model.resetSideScroll();
  model.setSideScroll('chat', 180);
  model.setSideScroll('code', 420);
  model.setSideScroll('diary', -10);
  assert.equal(model.getSideScroll('chat'), 180);
  assert.equal(model.getSideScroll('code'), 420);
  assert.equal(model.getSideScroll('diary'), 0);
  assert.equal(model.getSideScroll('tasks'), 0);

  model.resetSettingsBackHash('#/chat');
  model.rememberNonSettingsHash('#/agents/our-tasks');
  model.rememberNonSettingsHash('#/settings/appearance');
  assert.equal(model.getSettingsBackHash(), '#/agents/our-tasks');
});

test('every line of today\'s menu exists in SidePlaces.tsx or NextSideBar.tsx (0 gone) + planted fault', () => {
  const placesSrc = fs.readFileSync(path.resolve(__dirname, '../../src/v2/next/side/SidePlaces.tsx'), 'utf8');
  const barSrc = fs.readFileSync(path.resolve(__dirname, '../../src/v2/next/side/NextSideBar.tsx'), 'utf8');
  const combined = placesSrc + '\n' + barSrc;

  const missingLines = (src) => model.EVERY_TODAY_LINE.filter((id) => !src.includes(`id="${id}"`) && !src.includes(`id: '${id}'`) && !src.includes(`data-next-line="${id}"`));
  assert.deepEqual(missingLines(combined), [], '0 lines from today\'s menu may be lost');

  // Planted fault: removing a single line must be caught
  const tampered = combined.replace('id="opens"', 'data-removed="opens"').replace("id: 'opens'", "id: 'gone'");
  assert.deepEqual(missingLines(tampered), ['opens']);
  assert.equal(placesSrc.includes('data-next-line="today"'), false, 'Today\'s Noevia switch-back removed from /next SidePlaces');
});

test('locked guard in SidePlaces.tsx never mounts unlocked hooks or DiaryRecentDays when locked + planted faults', () => {
  const src = fs.readFileSync(path.resolve(__dirname, '../../src/v2/next/side/SidePlaces.tsx'), 'utf8');
  const barSrc = fs.readFileSync(path.resolve(__dirname, '../../src/v2/next/side/NextSideBar.tsx'), 'utf8');
  const leakCheck = (code) =>
    !/<UnlockedEarlierTalks/.test(code) &&
    /\{!locked && <UnlockedChannels/.test(code) &&
    /\{!locked && <UnlockedHerFoot/.test(code) &&
    /\{!locked && <DiaryRecentDays/.test(code) &&
    /!locked && userId \? novieTabOf\(userId\) : null/.test(code);
  assert.equal(leakCheck(src), true, 'every unlocked/private reader is gated behind !locked and Novie does not dump Chat threads');
  // Real planted faults against SidePlaces.tsx source.
  assert.equal(leakCheck(src.replace('{!locked && <UnlockedChannels', '{<UnlockedChannels')), false);
  assert.equal(leakCheck(src.replace('{!locked && <DiaryRecentDays', '{<DiaryRecentDays')), false);
  // Single proper Stop control (AgentStopSection), no duplicate data-her-stop button, no misleading #/agents/tasks row.
  assert.ok(!barSrc.includes('data-her-stop'), 'duplicate data-her-stop button must stay removed');
  assert.ok(barSrc.includes('<DiarySideBody locked={hers && locked}'), 'DiarySideBody receives locked={hers && locked}');
  assert.ok(!src.includes('id="activity-log"'), 'untrue #/agents/tasks activity-log row stays out until next/log');
});

test('all 9 languages define every next.side.* key', () => {
  const dir = path.resolve(__dirname, '../../src/v2/i18n/next');
  const en = fs.readFileSync(path.join(dir, 'en-GB.ts'), 'utf8');
  const keys = [...en.matchAll(/"(next\.side\.[^"]+)":/g)].map((x) => x[1]);
  assert.ok(keys.length >= 10);
  for (const file of ['de-DE.ts', 'es-ES.ts', 'fr-FR.ts', 'it-IT.ts', 'nb-NO.ts', 'nl-NL.ts', 'pt-BR.ts', 'sv-SE.ts']) {
    const body = fs.readFileSync(path.join(dir, file), 'utf8');
    for (const k of keys) {
      assert.ok(body.includes(`"${k}":`), `${file} missing ${k}`);
    }
  }
});

test('WCAG contrast math validates >= 7:1 body and >= 4.5:1 notes over brightest dot (with backdrop dimming) across dark & light presets', () => {
  const tokens = fs.readFileSync(path.resolve(__dirname, '../../src/v2/tokens.css'), 'utf8');
  const presets = ['burgundy', 'cobalt', 'terracotta', 'pine', 'slate', 'violet', 'espresso', 'rose', 'graphite', 'matcha'];
  const grab = (mode, preset) => {
    const re = new RegExp(`\\[data-theme="${mode}"\\]\\[data-preset="${preset}"\\]\\s*\\{([^}]+)\\}`);
    const hit = tokens.match(re);
    assert.ok(hit, `palette ${mode}/${preset}`);
    const pick = (name) => hit[1].match(new RegExp(`--${name}:\\s*(#[0-9a-f]{6})`, 'i'))?.[1];
    return { bg: pick('bg'), surface: pick('surface'), elevated: pick('elevated'), text: pick('text'), muted: pick('text-muted') };
  };
  // Matches side.css: brightness(0.42) dims white dot to 107,107,107 under 48% translucent dark tint.
  const dimmedWhiteDot = [107, 107, 107];
  // Matches side.css: contrast(0.55) brightness(1.25) lifts black dot to 72,72,72 under 60% translucent light tint.
  const liftedDarkDot = [72, 72, 72];
  for (const preset of presets) {
    const dark = grab('dark', preset);
    const darkBases = [
      model.blendRgb(model.parseHexRgb(dark.surface), model.parseHexRgb(dark.bg), 0.45),
      model.blendRgb(model.parseHexRgb(dark.surface), model.parseHexRgb(dark.bg), 0.15),
    ];
    for (const darkBase of darkBases) {
      const overWhiteDot = model.blendRgb(darkBase, dimmedWhiteDot, 0.48);
      const bodyRatio = model.contrastRatio(model.parseHexRgb(dark.text), overWhiteDot);
      const noteRgb = model.blendRgb(model.parseHexRgb(dark.text), model.parseHexRgb(dark.muted), 0.85);
      const noteRatio = model.contrastRatio(noteRgb, overWhiteDot);
      assert.ok(bodyRatio >= 7, `dark/${preset} body ${bodyRatio.toFixed(2)} < 7`);
      assert.ok(noteRatio >= 4.5, `dark/${preset} note ${noteRatio.toFixed(2)} < 4.5`);
    }

    const light = grab('light', preset);
    const lightBases = [
      model.parseHexRgb(light.elevated),
      model.blendRgb(model.parseHexRgb(light.surface), model.parseHexRgb(light.elevated), 0.25),
    ];
    for (const lightBase of lightBases) {
      const overDarkDot = model.blendRgb(lightBase, liftedDarkDot, 0.60);
      const lBody = model.contrastRatio(model.parseHexRgb(light.text), overDarkDot);
      const lNoteRgb = model.blendRgb(model.parseHexRgb(light.text), model.parseHexRgb(light.muted), 0.90);
      const lNote = model.contrastRatio(lNoteRgb, overDarkDot);
      assert.ok(lBody >= 7, `light/${preset} body ${lBody.toFixed(2)} < 7`);
      assert.ok(lNote >= 4.5, `light/${preset} note ${lNote.toFixed(2)} < 4.5`);
    }
  }
});

test('a question over Settings lies over the side bar, and her screen keeps the room once he has it', () => {
  const read = (f) => fs.readFileSync(path.resolve(__dirname, '../../src/v2', f), 'utf8').replace(/\/\*[\s\S]*?\*\//g, '');
  const raised = [...read('tokens.css').matchAll(/([^{}]+)\{([^{}]*)\}/g)].filter((r) => /\[data-next-side\]\s*$/.test(r[1]) && /pointer-events: auto|z-index/.test(r[2]));
  assert.ok(raised.length, 'the bar is raised beside Settings');
  for (const r of raised) assert.match(r[1], /:not\(:has\(\[data-slot="alert-dialog-content"\], \[data-slot="dialog-content"\]:not\(\[data-settings-modal\]\)\)\)/, r[1].trim());
  const foot = read('next/chat/foot.css');
  assert.match(foot, /\.nx-screen-scroll:has\(\.her-screen:is\(\[data-full\], \[data-typing\], \[data-has-it="mine"\]\)\)\) ~ \.nx-foot \{ display: none \}/);
  assert.match(foot, /max-height: 480px\) \{ [^{]*\.nx-screen-scroll:has\(\.her-screen\)\) ~ \.nx-foot \{ display: none \}/);
});

test('side-3: search heading has no lit switcher place, code is gated, channels splits All/New, Earlier chats matches in all 9 languages, everyday phone bar shares width without Code', () => {
  const frameSrc = fs.readFileSync(path.resolve(__dirname, '../../src/v2/next/Frame.tsx'), 'utf8');
  const barSrc = fs.readFileSync(path.resolve(__dirname, '../../src/v2/next/side/NextSideBar.tsx'), 'utf8');
  const placesSrc = fs.readFileSync(path.resolve(__dirname, '../../src/v2/next/side/SidePlaces.tsx'), 'utf8');
  const channelsSrc = fs.readFileSync(path.resolve(__dirname, '../../src/v2/next/menu/channels/index.tsx'), 'utf8');

  // 1. Everyday phone bar without Code fills the bar width; her own bar stays 5 slotted.
  assert.match(frameSrc, /isOwn = places\.some\(\(p\) => p\.id === 'back'\)/);
  assert.match(frameSrc, /gridColumn: i \+ 1/);
  assert.match(frameSrc, /n = isOwn \? 5 : places\.length/);

  // 2. Desktop switcher gates Code on account capability.
  assert.match(frameSrc, /hasCode = lines\.places\.code \?\? nav\.menu\.first\.some\(\(p\) => p\.id === 'code'\)/);
  assert.match(frameSrc, /places=\{\{ \.\.\.lines\.places, code: hasCode \}\}/);
  assert.match(barSrc, /const everyday: NavPlace.*nav\?\.menu\.first/);

  // 3. Channels splits "All channels" (lit on list) and "New channel" (opens create form, never lit on list).
  assert.match(placesSrc, /id="channels" lead=\{<Hash[^>]*\/>\} to=\{more\('channels'\)\} lit=\{at === 'channels'\} onGo=\{onGo\}>\{t\('next\.menu\.allChannels'\)\}/);
  assert.match(placesSrc, /data-next-line="channels-new"/);
  assert.match(placesSrc, /requestNewChannel\(\)/);
  assert.match(channelsSrc, /export function requestNewChannel\(\)/);

  // 4. Earlier chats line and page heading match verbatim in all 9 languages, with no "tasks" claim.
  const locales = ['en-GB', 'de-DE', 'es-ES', 'fr-FR', 'it-IT', 'nb-NO', 'nl-NL', 'pt-BR', 'sv-SE'];
  const taskWords = /\b(tasks?|aufgaben|tareas|tâches|attività|oppgaver|taken|tarefas|uppgifter)\b/i;
  for (const loc of locales) {
    const nextFile = fs.readFileSync(path.resolve(__dirname, `../../src/v2/i18n/next/${loc}.ts`), 'utf8');
    const menuFile = fs.readFileSync(path.resolve(__dirname, `../../src/v2/i18n/nextMenu/${loc}.ts`), 'utf8');
    const lineLabel = nextFile.match(/"next\.menu\.earlierTalks":\s*"([^"]+)"/)?.[1];
    const pageTitle = menuFile.match(/"nextMenu\.earlier\.title":\s*"([^"]+)"/)?.[1];
    assert.ok(lineLabel && pageTitle, `${loc} defines both earlier keys`);
    assert.equal(lineLabel, pageTitle, `${loc}: side line and page title must match`);
    assert.doesNotMatch(lineLabel, taskWords, `${loc}: must not claim tasks`);
  }

  // 5. Search everything has its own side place so no switcher place is lit and the heading says Search.
  assert.match(barSrc, /\{!slim && place !== 'search' && place !== 'code' && \(\s*<label className="nx-side-search" data-side-search="">/);
  assert.match(barSrc, /case 'search': return t\('next\.menu\.search'\);/);
  assert.match(barSrc, /\{place === 'search' && <div data-side-body="search" \/>\}/);
});

test('round1 item 1: Code waiting-approval count and unknown (?) propagate from Frame to NextSideBar and WaitingChip + planted faults', () => {
  const frameSrc = fs.readFileSync(path.resolve(__dirname, '../../src/v2/next/Frame.tsx'), 'utf8');
  const barSrc = fs.readFileSync(path.resolve(__dirname, '../../src/v2/next/side/NextSideBar.tsx'), 'utf8');
  const chipSrc = fs.readFileSync(path.resolve(__dirname, '../../src/v2/next/WaitingChip.tsx'), 'utf8');

  const checkFrame = (s) => /codePlace = allPlaces\.find\(\(p\) => p\.id === 'code'\)/.test(s)
    && /codeCount=\{codeCount\}/.test(s)
    && /codeUnknown=\{codeUnknown\}/.test(s);
  const checkBar = (s) => /const codeCountVal = typeof codeCount === 'number' && codeCount > 0/.test(s)
    && /const codeIsUnknown = codeCountVal === null && Boolean\(codeUnknown\)/.test(s)
    && /data-side-wait="code"/.test(s)
    && /data-unknown="true">?<\//.test(s) === false // guard against typo
    && /data-unknown="true">\?<\/em>/.test(s);
  const checkChip = (s) => /const showCode = isMobile && \(!novieHome\.known \|\| \(novie && isHers\(app \? null : surface, parts, app\)\)\);/.test(s);

  assert.equal(checkFrame(frameSrc), true, 'Frame passes codeCount and codeUnknown to HerLines');
  assert.equal(checkBar(barSrc), true, 'NextSideBar renders count and ? for waiting/unknown Code tasks');
  assert.equal(checkChip(chipSrc), true, 'WaitingChip shows Code on phone whenever no Code bar button is visible');

  // Planted faults against the real sources.
  assert.equal(checkFrame(frameSrc.replace('codeUnknown={codeUnknown}', '')), false, 'planted fault: missing codeUnknown prop must fail');
  assert.equal(checkBar(barSrc.replace('data-unknown="true">?</em>', 'data-unknown="true"></em>')), false, 'planted fault: missing ? badge must fail');
  assert.equal(checkChip(chipSrc.replace('!novieHome.known || ', '')), false, 'planted fault: hiding Code before novieHome is known must fail');
});

test('round1 item 5: Tasks side-bar links jump to their real group, Schedules, or Add-a-task box + planted fault', () => {
  const navPath = path.resolve(__dirname, '../../src/v2/next/side/tasks-nav.ts');
  const compiledNav = esbuild.buildSync({
    entryPoints: [navPath],
    bundle: true,
    platform: 'node',
    format: 'cjs',
    write: false,
  });
  const navMod = {};
  const navFn = new Function('require', 'module', 'exports', compiledNav.outputFiles[0].text);
  const nm = { exports: navMod };
  navFn((id) => (id === '../../shell/routes' ? { goPath() {} } : id === '../../shell/nav-list' ? { TASKS_SUB: 'our-tasks' } : require(id)), nm, navMod);
  const tasksNav = nm.exports;

  for (const g of ['needs_you', 'working', 'waiting', 'ready', 'done']) {
    assert.equal(tasksNav.tasksTargetSelector(g), `[data-task-group="${g}"]`);
  }
  assert.equal(tasksNav.tasksTargetSelector('schedule'), '[data-task-schedules]');
  assert.equal(tasksNav.tasksTargetSelector('add'), '[data-next-tasks] .nt-foot-run textarea');

  // Verify applyTasksTarget scrolls and focuses without throwing.
  let scrolled = null;
  let focused = false;
  const fakeFocus = { tagName: 'BUTTON', focus() { focused = true; }, hasAttribute: () => true, setAttribute() {} };
  const fakeEl = { scrollIntoView(opts) { scrolled = opts; }, querySelector: () => fakeFocus, focus() { focused = true; } };
  const fakeDoc = { documentElement: { dataset: { motion: 'reduce' } }, querySelector: (sel) => (sel === '[data-task-group="ready"]' ? fakeEl : null) };
  assert.equal(tasksNav.applyTasksTarget('ready', fakeDoc), true);
  assert.equal(scrolled?.behavior, 'auto');
  assert.equal(focused, true);
  assert.equal(tasksNav.applyTasksTarget('done', fakeDoc), false);

  const placesSrc = fs.readFileSync(path.resolve(__dirname, '../../src/v2/next/side/SidePlaces.tsx'), 'utf8');
  const checkWired = (s) => /onPress=\{jump\(r\.target\)\}/.test(s)
    && /openTasksTarget\(target\)/.test(s)
    && /target: 'needs_you'/.test(s)
    && /target: 'schedule'/.test(s)
    && /target: 'add'/.test(s);
  assert.equal(checkWired(placesSrc), true, 'every Tasks side-bar row calls openTasksTarget');
  // Planted fault: dropping onPress={jump(r.target)} must fail.
  assert.equal(checkWired(placesSrc.replace('onPress={jump(r.target)}', '')), true); // two occurrences (visible + extra)
  assert.equal(checkWired(placesSrc.replaceAll('onPress={jump(r.target)}', '')), false, 'planted fault: dead Tasks side-bar links must fail');
});

test('round1 items 4 & 17: Chat side bar paginates projects/buckets, links Earlier & Archived, and never double-lights Projects + planted faults', () => {
  const placesSrc = fs.readFileSync(path.resolve(__dirname, '../../src/v2/next/side/SidePlaces.tsx'), 'utf8');
  const checkItem17 = (s) => /id="projects" lead=\{<Folder[^>]*\/>\} to="#\/projects" lit=\{on\('projects'\) && !sub\[0\]\}/.test(s);
  const checkItem4 = (s) => /data-next-line=\{`chat-more:\$\{key\}`\}/.test(s)
    && /data-next-line="projects-more"/.test(s)
    && /id="chat-earlier"/.test(s)
    && /id="chat-archived"/.test(s)
    && /requestArchivedList\(\)/.test(s);

  assert.equal(checkItem17(placesSrc), true, 'Projects row is unlit inside a specific project');
  assert.equal(checkItem4(placesSrc), true, 'Chat side bar has Show more toggles and links to Earlier & Archived');
  // Planted faults against the real source.
  assert.equal(checkItem17(placesSrc.replace("lit={on('projects') && !sub[0]}", "lit={on('projects')}")), false, 'planted fault: double-lit Projects must fail');
  assert.equal(checkItem4(placesSrc.replace('data-next-line="projects-more"', 'data-removed="projects-more"')), false, 'planted fault: dropped projects Show more must fail');
});

test('round1 item 7: CodeSideBody reuses the shared CodeList without duplicate search + planted fault', () => {
  const placesSrc = fs.readFileSync(path.resolve(__dirname, '../../src/v2/next/side/SidePlaces.tsx'), 'utf8');
  const barSrc = fs.readFileSync(path.resolve(__dirname, '../../src/v2/next/side/NextSideBar.tsx'), 'utf8');
  const checkCode = (ps, bs) => /<CodeList surface=\{page\} onNavigate=\{onGo\} member=\{!isAdmin\} \/>/.test(ps)
    && /place !== 'search' && place !== 'code'/.test(bs);
  assert.equal(checkCode(placesSrc, barSrc), true, 'CodeSideBody renders shared CodeList and hides duplicate outer search');
  assert.equal(checkCode(placesSrc.replace('<CodeList surface={page}', '<div'), barSrc), false, 'planted fault: removing CodeList must fail');
  assert.equal(checkCode(placesSrc, barSrc.replace(" && place !== 'code'", '')), false, 'planted fault: duplicate outer search must fail');
});

test('round1 items 3 & 11: SettingsSideBody searches keywords & admin switches, Back calls closeSettingsPage(), Close stays visible + planted faults', () => {
  const placesSrc = fs.readFileSync(path.resolve(__dirname, '../../src/v2/next/side/SidePlaces.tsx'), 'utf8');
  const barSrc = fs.readFileSync(path.resolve(__dirname, '../../src/v2/next/side/NextSideBar.tsx'), 'utf8');
  const cssSrc = fs.readFileSync(path.resolve(__dirname, '../../src/v2/next/side/side.css'), 'utf8');

  const checkItem3 = (s) => /searchSettingsPages\(sidebarPages, query, pageLabel, keywords\)/.test(s)
    && /adminKeywords\(/.test(s)
    && /useServerSwitches\(isAdmin\)/.test(s)
    && /rail\.matchesWord/.test(s);
  const checkItem11 = (bs, cs) => /const handleBack = \(\) => \{\s*closeSettingsPage\(\);\s*\};/.test(bs)
    && /\[data-settings-modal\] > \[data-slot="dialog-close"\]\s*\{\s*display: inline-flex;/.test(cs)
    && /\[data-settings-modal\] \[data-lazy-loading\]\s*\{\s*display: flex;/.test(cs);

  assert.equal(checkItem3(placesSrc), true, 'SettingsSideBody reuses keyword and admin switch search');
  assert.equal(checkItem11(barSrc, cssSrc), true, 'Settings Back uses closeSettingsPage() and Close/loading stay visible');
  assert.equal(checkItem3(placesSrc.replace('useServerSwitches(isAdmin)', '{ list: [] }')), false, 'planted fault: missing admin switch search must fail');
  assert.equal(checkItem11(barSrc.replace('closeSettingsPage();', "window.location.hash = '#/chat';"), cssSrc), false, 'planted fault: history-pushing Back must fail');
});

test('round1 items 10 & 6: NovieThingsRailRows gated on !locked; non-Novie agents accounts keep Agents, Tasks, Channels, Sessions + planted faults', () => {
  const placesSrc = fs.readFileSync(path.resolve(__dirname, '../../src/v2/next/side/SidePlaces.tsx'), 'utf8');
  const barSrc = fs.readFileSync(path.resolve(__dirname, '../../src/v2/next/side/NextSideBar.tsx'), 'utf8');

  const checkItem10 = (s) => /\{!locked && <NovieThingsRailRows onNavigate=\{\(\) => onGo\?\.\(\)\} \/>\}/.test(s);
  const checkItem6 = (ps, bs) => /id="agents" lead=\{<Sparkles[^>]*\/>\} to="#\/agents"/.test(ps)
    && /id="agents-tasks" icon="tasks" to="#\/agents\/tasks"/.test(ps)
    && /<AgentsRecentSessions/.test(ps)
    && /if \(hers \|\| places\.agents\) everyday\.splice/.test(bs)
    && /case 'novie': return hers \? t\('shell\.mode\.novie'\) : surfaceLabel\(t, 'agents'\);/.test(bs);

  assert.equal(checkItem10(placesSrc), true, 'NovieThingsRailRows renders only while unlocked');
  assert.equal(checkItem6(placesSrc, barSrc), true, 'Non-Novie agents accounts retain Agents, Tasks, Channels, Sessions');
  assert.equal(checkItem10(placesSrc.replace('{!locked && <NovieThingsRailRows', '{<NovieThingsRailRows')), false, 'planted fault: ungated NovieThingsRailRows must fail');
  assert.equal(checkItem6(placesSrc, barSrc.replace("if (hers || places.agents) everyday.splice", ' : []')), false, 'planted fault: hiding Agents switcher icon must fail');
});
