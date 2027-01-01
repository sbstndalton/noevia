#!/usr/bin/env node
// Stage 2 SB-1 / SB-2 / SB-3 tests:
// - Channel-per-type grouping (explicit H30 metadata, name segments, topic tags, alphabetical ordering, no empty groups)
// - Hard sealed-Diary wall (diary-typed and diary-named channels strictly excluded)
// - Locked Novie renders 0 channel names, 0 channel groups, 0 mood/state foot (+ planted faults)
// - CSS hygiene (0 literal hex/rgb, 0 !important, 0 z-index, 0 backdrop-filter, Paper light 0 glow, forced-colors & reduced-motion)
// - Ghost-gutter elimination, 264 px width, compact switcher/foot structure, Today's Noevia way back preserved
'use strict';

const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const esbuild = require('esbuild');

const SIDE_DIR = path.resolve(__dirname, '../../src/v2/next/side');
const MODEL_PATH = path.join(SIDE_DIR, 'model.ts');
const compiled = esbuild.buildSync({
  entryPoints: [MODEL_PATH],
  bundle: true,
  platform: 'node',
  format: 'cjs',
  write: false,
});
const mod = {};
const m = { exports: mod };
new Function('require', 'module', 'exports', compiled.outputFiles[0].text)(require, m, mod);
const model = m.exports;

const readSide = (name) => fs.readFileSync(path.join(SIDE_DIR, name), 'utf8');
const stripCssComments = (css) => css.replace(/\/\*[\s\S]*?\*\//g, '');

test('SB-3: groupChannelsByType categorizes code, tasks, chat, novie, general and strictly excludes Diary channels', () => {
  const input = [
    { id: 'c1', name: 'misc-notes' }, // -> general? wait: 'notes' is chat! Let's check exact mapping
    { id: 'c2', name: 'sandbox' }, // -> general
    { id: 'c3', name: 'backend-api' }, // -> code
    { id: 'c4', name: 'workbench', kind: 'code' }, // explicit H30 kind -> code
    { id: 'c5', name: 'deploy-queue', type: 'tasks' }, // explicit H30 type -> tasks
    { id: 'c6', name: 'alpha-ops' }, // segment ops -> tasks
    { id: 'c7', name: 'brainstorm' }, // segment brainstorm -> chat
    { id: 'c8', name: 'novie-home' }, // segment novie -> novie
    { id: 'c9', name: 'device-capital' }, // must NOT falsely match 'dev' or 'api' -> general
    { id: 'c10', name: 'project-first', channelType: 'general' }, // explicit general
    { id: 'c11', name: 'topic-tagged', topic: '[tasks] Nightly checks' }, // tag -> tasks
    { id: 'c12', name: 'diary' }, // SEALED
    { id: 'c13', name: 'daily-diary' }, // SEALED
    { id: 'c14', name: 'my_diary_notes' }, // SEALED
    { id: 'c15', name: 'private-reflections', type: 'diary' }, // SEALED by explicit type
    { id: 'c16', name: 'evening-log', kind: 'diary' }, // SEALED by explicit kind
    { id: 'c17', name: 'secret-entry', channelType: 'diary' }, // SEALED by explicit channelType
  ];

  const groups = model.groupChannelsByType(input);
  assert.deepEqual(
    groups.map((g) => ({ type: g.type, names: g.channels.map((c) => c.name) })),
    [
      { type: 'code', names: ['backend-api', 'workbench'] },
      { type: 'tasks', names: ['alpha-ops', 'deploy-queue', 'topic-tagged'] },
      { type: 'chat', names: ['brainstorm', 'misc-notes'] },
      { type: 'novie', names: ['novie-home'] },
      { type: 'general', names: ['device-capital', 'project-first', 'sandbox'] },
    ],
  );

  // Confirm ZERO Diary channels slipped through under any group.
  const allNames = groups.flatMap((g) => g.channels.map((c) => c.name));
  for (const forbidden of ['diary', 'daily-diary', 'my_diary_notes', 'private-reflections', 'evening-log', 'secret-entry']) {
    assert.ok(!allNames.includes(forbidden), `Diary channel leaked: ${forbidden}`);
  }
  assert.equal(model.isDiaryChannel({ name: 'diary' }), true);
  assert.equal(model.isDiaryChannel({ name: 'harmless', channelType: 'DIARY' }), true);
  assert.equal(model.isDiaryChannel({ name: 'private-notes', personaPrompt: 'type: diary\nPrivate' }), true);
  assert.equal(model.isDiaryChannel({ name: 'quiet-log', personaPrompt: '[diary] Evening' }), true);
  assert.equal(model.isDiaryChannel({ name: 'quiet-log', personaPrompt: 'Personal [diary] notes' }), true);
  assert.equal(model.isDiaryChannel({ name: 'engineering-journal' }), false);

  // Empty input yields zero groups (never invents fake channels).
  assert.deepEqual(model.groupChannelsByType([]), []);
  // Only-diary input yields zero groups.
  assert.deepEqual(model.groupChannelsByType([{ name: 'diary' }, { name: 'x', kind: 'diary' }]), []);
});

test('SB-3: explicit H30 channelType beats name segment heuristic', () => {
  assert.equal(model.classifyChannelType({ name: 'code-chat', channelType: 'tasks' }), 'tasks');
  assert.equal(model.classifyChannelType({ name: 'ops-box', type: 'chat' }), 'chat');
  assert.equal(model.classifyChannelType({ name: 'random-room', kind: 'novie' }), 'novie');
  assert.equal(model.classifyChannelType({ name: 'tasks-log', personaPrompt: 'type: code\nReview diffs' }), 'tasks'); // name beats personaPrompt
  assert.equal(model.classifyChannelType({ name: 'quiet-corner', personaPrompt: '[novie] Evening tea' }), 'novie');
});

test('SB-2 / SB-3: locked Novie renders 0 channel names, 0 channel groups, 0 mood footer + planted faults', () => {
  const placesSrc = readSide('SidePlaces.tsx');
  const guard = (src) =>
    /\{!locked && <UnlockedChannels\b/.test(src) &&
    /\{!locked && <UnlockedHerFoot\s*\/>/.test(src) &&
    /\{!locked && <NovieThingsRailRows\b/.test(src) &&
    /\{!locked && <DiaryRecentDays\b/.test(src) &&
    /groupChannelsByType\(matched\)/.test(src) &&
    !/<UnlockedEarlierTalks\b/.test(src);

  assert.equal(guard(placesSrc), true, 'UnlockedChannels, foot, things, diary dates gated on !locked; no generic chat dump in Novie');
  // Planted faults must fail immediately.
  assert.equal(guard(placesSrc.replace('{!locked && <UnlockedChannels', '{<UnlockedChannels')), false);
  assert.equal(guard(placesSrc.replaceAll('{!locked && <UnlockedHerFoot />', '{<UnlockedHerFoot />')), false);
  assert.equal(guard(placesSrc.replace('groupChannelsByType(matched)', 'matched')), false);
});

test('SB-1 / SB-2: side.css hygiene — 0 literal hex/rgb, 0 !important, 0 z-index, 0 backdrop-filter, Paper light 0 glow, forced-colors & reduced-motion', () => {
  const raw = readSide('side.css');
  const css = stripCssComments(raw);

  assert.equal((css.match(/#[0-9a-f]{3,8}\b/gi) || []).length, 0, 'zero literal hex colors in side.css');
  assert.equal((css.match(/\brgba?\s*\(|\bhsla?\s*\(/gi) || []).length, 0, 'zero literal rgb/hsl colors in side.css');
  assert.equal((css.match(/!important\b/gi) || []).length, 0, 'zero !important in side.css');
  assert.equal((css.match(/\bz-index\s*:/gi) || []).length, 0, 'zero z-index in side.css');
  // Custom property --nx-side-blur is allowed (consumed by tokens.css); actual backdrop-filter property declarations are not.
  assert.equal((css.match(/(?:^|[;{\s])(?:-webkit-)?backdrop-filter\s*:/gim) || []).length, 0, 'zero backdrop-filter declarations in side.css');

  // Paper light block has zero box-shadow / text-shadow glow.
  const lightBlocks = [...css.matchAll(/\[data-theme="light"\][^{]*\{([^}]*)\}/g)].map((x) => x[1]).join('\n');
  assert.doesNotMatch(lightBlocks, /box-shadow|text-shadow/i, 'Paper light has 0 glow in side.css');

  // Accessibility guards present.
  assert.match(css, /@media\s*\(forced-colors:\s*active\)/, 'forced-colors: active rule present');
  assert.match(css, /@media\s*\(prefers-reduced-motion:\s*reduce\)/, 'prefers-reduced-motion: reduce rule present');
  assert.match(css, /\[data-motion="reduce"\]/, 'in-app data-motion="reduce" rule present');

  // 252 px default desktop sidebar width + 72 px slim rail defined cleanly.
  assert.match(css, /--nx-side-w:\s*252px;/, 'desktop sidebar default width is 252px');
  assert.match(css, /--nx-vrail-w:\s*72px;/, 'desktop slim icon-rail width is 72px');

  // current mode chooser, flat channel accent bar, resizer, Settings modal & micro-press present.
  assert.match(css, /\.nx-side-choice\b/, 'mode menu choice rule present');
  assert.match(css, /\.nx-side-places\b/, 'place nav rule present');
  assert.match(css, /\.nx-side-place-label\b/, 'place nav visible label rule present');
  assert.match(css, /\.nx-side-foot-utils\b/, 'compact desktop utility footer rule present');
  assert.match(css, /\.nx-ch-group-label\b/, 'channel-type group header rule present');
  assert.match(css, /\.nx-ch-group-list > \.nx-line\[aria-current="page"\]::before/, 'active channel 4x18px left accent bar rule present');
  assert.match(css, /width:\s*4px;\s*height:\s*18px;/, 'active channel accent bar is 4x18px');
  assert.match(css, /\.nx-side-resizer\b/, 'drag-resize handle rule present');
  assert.match(css, /max-width:\s*1040px;/, 'desktop Settings modal widens to 1040px at >= 1300px');
  assert.match(css, /scale\(0\.97\)/, 'tactile micro-press scale(0.97) present');
});

test('SB-1 / v44: clampSideWidth, slim rail toggle, mode chooser, resizer, zero ghost gutters, Settings chevrons, and Today\'s Noevia removed from /next', () => {
  const barSrc = readSide('NextSideBar.tsx');
  const placesSrc = readSide('SidePlaces.tsx');

  // Pure clampSideWidth bounds (216–360 px, default 252 px).
  assert.equal(model.SIDE_WIDTH_DEFAULT, 252);
  assert.equal(model.SIDE_SLIM_WIDTH, 72);
  assert.equal(model.clampSideWidth(120), 216);
  assert.equal(model.clampSideWidth(500), 360);
  assert.equal(model.clampSideWidth(284.4), 284);
  assert.equal(model.clampSideWidth(Number.NaN), 252);

  // No empty ghost leading slots left anywhere in SidePlaces.tsx.
  assert.equal(/<span className="nx-side-lead" aria-hidden="true"\s*\/>/.test(placesSrc), false, 'no empty ghost nx-side-lead spans');
  assert.match(placesSrc, /data-no-icon=\{hasLead \? undefined : ''\}/, 'Row marks iconless rows with data-no-icon');
  assert.doesNotMatch(placesSrc, /todayFrontUrl\(/, "Today's Noevia way back removed from /next SidePlaces");
  assert.doesNotMatch(placesSrc, /data-next-line="today"/, "Today's Noevia selector removed from /next SidePlaces");
  assert.match(placesSrc, /ChevronRight/, 'Settings rows include subtle trailing chevron');
  assert.match(placesSrc, /GROUP_SUB\[group\.id\]/, 'Settings groups show quiet muted subtitles');

  // Brand row uses new beaded-Saturn NextLogo, fold toggle, current mode chooser, and resizer.
  assert.match(barSrc, /<NextLogo size=\{24\}/, 'brand row renders new beaded-Saturn NextLogo (24px)');
  assert.match(barSrc, /data-side-fold=""/, 'collapse/fold sidebar button present');
  assert.match(barSrc, /aria-expanded=\{!slim\}/, 'fold button exposes aria-expanded');
  assert.match(barSrc, /data-next-place=\{id\}/, 'rail targets');
  assert.doesNotMatch(barSrc, /DropdownMenuTrigger/, 'no second place menu');
  assert.doesNotMatch(barSrc, /nx-side-(nav|modes)"/, 'no permanent stack of modes');
  assert.match(barSrc, /data-side-resizer=""/, 'desktop drag-resize edge present');

  // Place nav stands above search box so nav Y never shifts across all 7 places.
  const placesIdx = barSrc.indexOf('className="vrail"');
  const searchIdx = barSrc.indexOf('data-side-search=""');
  assert.ok(placesIdx > 0 && searchIdx > placesIdx, 'nav renders above search box for 0px shift');

  // Visible labels inside nav rows.
  assert.match(barSrc, /className="v-lbl"/, 'desktop mode chooser includes readable labels');

  // Compact footer preserves all required selectors.
  for (const id of ['account', 'search', 'settings']) {
    assert.ok(barSrc.includes(`data-next-line="${id}"`), `footer keeps data-next-line="${id}"`);
  }
  assert.match(barSrc, /className="nx-side-foot-utils"/, 'compact desktop utility footer group present');
});
