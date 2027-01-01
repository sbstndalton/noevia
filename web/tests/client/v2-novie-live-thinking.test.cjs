'use strict';
// NV-1, NV-2, NV-3: Novie's honest live status line, thinking pictures on her page & Tasks/task pages,
// and strict data-only agent-pushed outlines with full privacy/charter & adversarial security coverage.
const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const { startServer, withDom } = require('./v2-dom-harness.cjs');

let server;
test.before(async () => { server = await startServer(); });
test.after(async () => { await server?.close(); });

const baseState = (over = {}) => ({
  at: 'open',
  why: null,
  mood: 'awake',
  wakes: null,
  hourSaid: null,
  awayUntil: null,
  lines: [],
  older: null,
  loadingOlder: false,
  begins: true,
  doing: null,
  talk: 't1',
  opening: false,
  moved: null,
  switching: false,
  live: null,
  card: null,
  cardEnds: 0,
  waiting: [],
  told: [],
  ...over,
});

const baseDoing = (over = {}) => ({
  kind: 'elsewhere',
  words: null,
  done: null,
  of: null,
  since: null,
  step: null,
  where: null,
  thread: null,
  ...over,
});

const baseLive = (over = {}) => ({
  run: 'r1',
  text: '',
  aside: '',
  steps: [],
  left: null,
  since: null,
  woke: null,
  quiet: 0,
  asleepUntil: null,
  began: true,
  stopping: false,
  attached: true,
  lost: false,
  ...over,
});

const baseLog = (over = {}) => ({
  able: true,
  open: false,
  running: 0,
  rows: [],
  older: null,
  loadingOlder: false,
  full: false,
  lost: false,
  seenAt: null,
  ...over,
});

const SAMPLE_OUTLINE = {
  parts: [
    {
      p: [[-40, -20], [40, -20], [40, 20], [-40, 20]],
      close: true,
      a: 0.9,
      move: 'bob',
    },
  ],
};

test('NV-1: live line formats real working start time + her words, localizes across locales, and never fabricates a clock', async () => {
  const { resolveNovieLiveLine } = await server.ssrLoadModule('/src/v2/next/chat/NovieLiveLine.tsx');
  await server.ssrLoadModule('/src/v2/i18n/nextChat/index.ts');
  const reg = await server.ssrLoadModule('/src/v2/i18n/registry.ts');
  await reg.whenReady('de-DE', 8000);
  await reg.whenReady('fr-FR', 8000);
  const start = new Date(2026, 11, 31, 9, 5, 0).getTime();

  const withTimeAndWords = resolveNovieLiveLine(
    baseState({ live: baseLive({ since: start }) }),
    { doing: baseDoing({ kind: 'here', words: 'Reading your notes', since: start }), away: null, sure: true, locale: 'en-GB' },
  );
  assert.ok(withTimeAndWords);
  assert.equal(withTimeAndWords.mode, 'working');
  assert.equal(withTimeAndWords.text, 'Novie is working, since 09:05 · Reading your notes');
  assert.equal(withTimeAndWords.since, start);

  // German localization (no hardcoded English!)
  const germanWorking = resolveNovieLiveLine(
    baseState({ live: baseLive({ since: start }) }),
    { doing: baseDoing({ kind: 'here', words: 'Notizen lesen', since: start }), away: null, sure: true, locale: 'de-DE' },
  );
  assert.ok(germanWorking);
  assert.equal(germanWorking.text, 'Novie arbeitet seit 09:05 · Notizen lesen');
  assert.doesNotMatch(germanWorking.text, /Novie is working/);

  // French localization (with and without timestamp)
  const frenchWorkingSince = resolveNovieLiveLine(
    baseState({ live: baseLive({ since: start }) }),
    { doing: null, away: null, sure: true, locale: 'fr-FR' },
  );
  assert.ok(frenchWorkingSince);
  assert.equal(frenchWorkingSince.text, 'Novie travaille depuis 09:05');
  const frenchWorking = resolveNovieLiveLine(
    baseState({ live: baseLive({ since: null }) }),
    { doing: null, away: null, sure: true, locale: 'fr-FR' },
  );
  assert.ok(frenchWorking);
  assert.equal(frenchWorking.text, 'Novie travaille');

  // No real timestamp: MUST NOT fabricate HH:MM!
  const noTime = resolveNovieLiveLine(
    baseState({ live: baseLive({ since: null }) }),
    { doing: null, away: null, sure: true, locale: 'en-GB' },
  );
  assert.ok(noTime);
  assert.equal(noTime.mode, 'working');
  assert.equal(noTime.text, 'Novie is working');
  assert.equal(noTime.since, null);
  assert.doesNotMatch(noTime.text, /\d{2}:\d{2}/);

  // Working elsewhere with real start time and her words.
  const elsewhere = resolveNovieLiveLine(
    baseState(),
    { doing: baseDoing({ kind: 'elsewhere', words: 'Comparing drafts', since: start }), away: null, sure: true, locale: 'en-GB' },
  );
  assert.ok(elsewhere);
  assert.equal(elsewhere.text, 'Novie is working, since 09:05 · Comparing drafts');

  // Running non-private log entry when no live object is attached.
  const logIso = new Date(2026, 11, 31, 14, 22, 0).toISOString();
  const fromLog = resolveNovieLiveLine(
    baseState(),
    {
      doing: null,
      away: null,
      sure: true,
      locale: 'en-GB',
      log: baseLog({ running: 1, rows: [{ entry: 'e_aaaaaaaaaa', kind: 'chat', at: logIso, line: 'Checking links' }] }),
    },
  );
  assert.ok(fromLog);
  assert.equal(fromLog.text, 'Novie is working, since 14:22 · Checking links');
});

test('NV-1: idle live line shows last non-private finished item (localized) or nothing', async () => {
  const { resolveNovieLiveLine } = await server.ssrLoadModule('/src/v2/next/chat/NovieLiveLine.tsx');
  await server.ssrLoadModule('/src/v2/i18n/nextChat/index.ts');
  const reg = await server.ssrLoadModule('/src/v2/i18n/registry.ts');
  await reg.whenReady('de-DE', 8000);
  const doneIso = new Date(2026, 11, 31, 11, 30, 0).toISOString();

  // Idle with no log entries -> null (nothing).
  assert.equal(
    resolveNovieLiveLine(baseState(), { doing: null, away: null, sure: true, log: baseLog({ rows: [] }) }),
    null,
  );

  // Idle with last non-private finished item.
  const idle = resolveNovieLiveLine(
    baseState(),
    {
      doing: null,
      away: null,
      sure: true,
      locale: 'en-GB',
      log: baseLog({
        rows: [
          { entry: 'e_bbbbbbbbbb', kind: 'job', at: doneIso, end: 'done', line: 'Updated garden notes' },
          { entry: 'e_aaaaaaaaaa', kind: 'chat', at: doneIso, end: 'done', line: 'Older entry' },
        ],
      }),
    },
  );
  assert.ok(idle);
  assert.equal(idle.mode, 'idle');
  assert.equal(idle.text, 'Last finished 11:30: Updated garden notes');

  const idleDe = resolveNovieLiveLine(
    baseState(),
    {
      doing: null,
      away: null,
      sure: true,
      locale: 'de-DE',
      log: baseLog({
        rows: [{ entry: 'e_bbbbbbbbbb', kind: 'job', at: doneIso, end: 'done', line: 'Gartennotizen' }],
      }),
    },
  );
  assert.ok(idleDe);
  assert.equal(idleDe.text, 'Zuletzt beendet 11:30: Gartennotizen');

  // Latest entry was stopped -> null (Stop border).
  assert.equal(
    resolveNovieLiveLine(
      baseState(),
      {
        doing: null,
        away: null,
        sure: true,
        log: baseLog({
          rows: [
            { entry: 'e_cccccccccc', kind: 'chat', at: doneIso, end: 'stopped', line: 'Stopped task' },
            { entry: 'e_bbbbbbbbbb', kind: 'job', at: doneIso, end: 'done', line: 'Updated garden notes' },
          ],
        }),
      },
    ),
    null,
  );
});

test('NV-1 & NV-2 & NV-3: hard privacy/charter matrix blocks live line, thinking picture, and agent outlines', async () => {
  const { resolveNovieLiveLine } = await server.ssrLoadModule('/src/v2/next/chat/NovieLiveLine.tsx');
  const outlines = await server.ssrLoadModule('/src/v2/lib/dots/agent-outline.ts');

  const workingLog = baseLog({
    running: 1,
    rows: [{ entry: 'e_aaaaaaaaaa', kind: 'chat', at: new Date(2026, 11, 31, 9, 0, 0).toISOString(), line: 'Secret?' }],
  });

  const cases = [
    ['private own', baseState(), { doing: baseDoing({ kind: 'own', words: 'Private thought', since: Date.now() }), away: null, sure: true, log: workingLog }],
    ['private night', baseState(), { doing: baseDoing({ kind: 'night', words: 'Night round', since: Date.now() }), away: null, sure: true, log: workingLog }],
    ['sleep mood', baseState({ mood: 'asleep' }), { doing: null, away: null, sure: true, log: workingLog }],
    ['asleepUntil', baseState({ live: baseLive({ asleepUntil: new Date(Date.now() + 3600_000).toISOString() }) }), { doing: null, away: null, sure: true, log: workingLog }],
    ['away until', baseState(), { doing: null, away: new Date(Date.now() + 3600_000).toISOString(), sure: true, log: workingLog }],
    ['mood away', baseState({ mood: 'away' }), { doing: null, away: null, sure: true, log: workingLog }],
    ['stopping', baseState({ live: baseLive({ stopping: true, since: Date.now() }) }), { doing: null, away: null, sure: true, log: workingLog }],
    ['lost line', baseState({ live: baseLive({ lost: true, since: Date.now() }) }), { doing: null, away: null, sure: true, log: workingLog }],
    ['locked', baseState({ at: 'locked' }), { doing: null, away: null, sure: true, log: workingLog }],
    ['checking', baseState({ at: 'checking' }), { doing: null, away: null, sure: true, log: workingLog }],
    ['unreachable', baseState({ at: 'unreachable' }), { doing: null, away: null, sure: true, log: workingLog }],
    ['unsure', baseState(), { doing: null, away: null, sure: false, log: workingLog }],
    ['diary', baseState({ live: baseLive({ since: Date.now() }) }), { doing: null, away: null, sure: true, log: workingLog, inDiary: true }],
  ];

  for (const [label, st, input] of cases) {
    assert.equal(resolveNovieLiveLine(st, input), null, `live line must be null during ${label}`);
  }

  // CSS contract: zero animation, zero transition, reserved slot min-height (0 px layout shift), readable token color, zero Paper-light glow, clean forced-colors.
  const css = fs.readFileSync(path.resolve(__dirname, '../../src/v2/next/chat/novie-live-line.css'), 'utf8');
  assert.match(css, /\.nv-live-line-slot\s*\{[\s\S]*min-height:\s*2\.75rem/);
  assert.match(css, /animation:\s*none/);
  assert.match(css, /transition:\s*none/);
  assert.match(css, /color:\s*var\(--text\)/);
  assert.match(css, /\[data-theme="light"\][\s\S]*text-shadow:\s*none/);
  assert.match(css, /@media\s*\(forced-colors:\s*active\)/);

  // Hook clears outline immediately when blocked AND drops pushes arriving while blocked so they never surface on reopen.
  await withDom(server, {}, async (d) => {
    const { useAgentOutline } = await d.ssr('/src/v2/lib/dots/agent-outline-hook.ts');
    outlines.clearAllAgentOutlines();
    assert.equal(outlines.pushAgentOutline('novie', SAMPLE_OUTLINE), true);
    assert.ok(outlines.getAgentOutline('novie'));

    let seen = 'unset';
    const Probe = ({ blocked, globalBlock = false }) => {
      seen = useAgentOutline('novie', blocked, globalBlock);
      return null;
    };
    await d.mount(d.React.createElement(Probe, { blocked: false }));
    await d.settle();
    assert.ok(seen && seen.dots.length === 1600, 'active outline shown when unblocked');

    await d.mount(d.React.createElement(Probe, { blocked: true }));
    await d.settle();
    assert.equal(seen, null, 'blocked drops outline to null');
    assert.equal(outlines.getAgentOutline('novie'), null, 'blocked clears stored outline');

    // Push WHILE blocked MUST be rejected and NEVER stored or surfaced upon reopening!
    assert.equal(outlines.pushAgentOutline('novie', SAMPLE_OUTLINE), false, 'push while target blocked must return false');
    assert.equal(outlines.getAgentOutline('novie'), null, 'push while target blocked must not store');

    await d.mount(d.React.createElement(Probe, { blocked: false }));
    await d.settle();
    assert.equal(seen, null, 'reopening must NEVER surface an outline pushed while blocked');
    assert.equal(outlines.getAgentOutline('novie'), null, 'outline map remains empty after reopening');

    // Fresh push AFTER reopening succeeds.
    assert.equal(outlines.pushAgentOutline('novie', SAMPLE_OUTLINE), true, 'push after unblocking succeeds');
    await d.settle();
    assert.ok(seen && seen.dots.length === 1600, 'fresh outline shown after unblocking');

    // Global privacy block drops pushes for ANY target (even unrelated task ids) and clears all stored outlines.
    assert.equal(outlines.pushAgentOutline('task-abc', SAMPLE_OUTLINE), true);
    await d.mount(d.React.createElement(Probe, { blocked: true, globalBlock: true }));
    await d.settle();
    assert.equal(outlines.getAgentOutline('novie'), null);
    assert.equal(outlines.getAgentOutline('task-abc'), null);
    assert.equal(outlines.pushAgentOutline('task-xyz', SAMPLE_OUTLINE), false, 'global privacy block rejects any target');
    await d.mount(d.React.createElement(Probe, { blocked: false, globalBlock: false }));
    await d.settle();
    assert.equal(outlines.getAgentOutline('task-xyz'), null, 'globally blocked push never surfaces on reopen');
  });

  // Bound check: map never exceeds AGENT_OUTLINE_MAX_TARGETS (evicts oldest).
  outlines.clearAllAgentOutlines();
  for (let i = 0; i < outlines.AGENT_OUTLINE_MAX_TARGETS + 12; i += 1) {
    assert.equal(outlines.pushAgentOutline(`t-${i}`, SAMPLE_OUTLINE), true);
  }
  assert.equal(outlines.getAgentOutlineCount(), outlines.AGENT_OUTLINE_MAX_TARGETS, 'outline map strictly capped');
  assert.equal(outlines.getAgentOutline('t-0'), null, 'oldest target evicted');
  assert.ok(outlines.getAgentOutline(`t-${outlines.AGENT_OUTLINE_MAX_TARGETS + 11}`), 'newest target retained');
  outlines.clearAllAgentOutlines();
});

test('NV-2: Tasks & individual task pages show real steps for BOTH Novie and helper/agent tasks, zero fake idle animation', async () => {
  const { behindTask, stepPicture } = await server.ssrLoadModule('/src/v2/lib/dots/steps.ts');
  assert.equal(stepPicture('reading'), 'read');
  assert.equal(stepPicture('thinking'), 'weigh');
  assert.equal(stepPicture('terminal'), 'code');
  assert.equal(stepPicture('unknown'), null);

  // Novie's working task
  assert.deepEqual(behindTask({ state: 'working', why: null, step: 'reading' }, false), { picture: 'read', works: true });
  // Another agent's / helper's working task
  assert.deepEqual(behindTask({ state: 'working', why: 'helpers', step: 'thinking' }, false), { picture: 'weigh', works: true });
  assert.deepEqual(behindTask({ state: 'working', why: 'helpers', step: 'terminal' }, false), { picture: 'code', works: true });
  // Idle / non-working task adds ZERO fake thinking picture or animation
  assert.deepEqual(behindTask(null, false), { picture: 'planet', works: false });
  assert.deepEqual(behindTask({ state: 'ready', why: null, step: 'reading' }, false), { picture: 'planet', works: false });
  assert.deepEqual(behindTask({ state: 'needs_you', why: 'helpers', step: 'terminal' }, false), { picture: 'planet', works: false });
  // Working with no mapped step keeps planet (between), never fabricates a random thinking picture
  assert.deepEqual(behindTask({ state: 'working', why: 'helpers', step: null }, true), { picture: 'planet', works: true, between: true });
});

test('NV-3: outlineOnly in toPlaces enforces strictly outline dots (fill=0, solid=false, no interior dots)', async () => {
  const { toPlaces } = await server.ssrLoadModule('/src/v2/lib/dots/draw-scene.ts');
  const box = {
    parts: [
      {
        p: [[-100, -80], [100, -80], [100, 80], [-100, 80]],
        close: true,
        solid: true,
        fill: 0.9,
      },
    ],
  };

  const outlinePic = toPlaces(box, { outlineOnly: true });
  assert.ok(outlinePic && outlinePic.dots.length === 1600);
  // Every dot on an axis-aligned rectangle outline MUST lie on one of the 4 edges (|u| ≈ maxU or |v| ≈ maxV).
  const maxU = Math.max(...outlinePic.dots.map((d) => Math.abs(d.u)));
  const maxV = Math.max(...outlinePic.dots.map((d) => Math.abs(d.v)));
  const interior = outlinePic.dots.filter((d) => Math.abs(d.u) < maxU - 0.05 && Math.abs(d.v) < maxV - 0.05);
  assert.equal(interior.length, 0, `expected 0 interior fill dots in outlineOnly mode, got ${interior.length}`);
});

test('NV-3: adversarial data-only security suite rejects executable/HTML/SVG/proto/NaN/oversized payloads and strips solid/fill', async () => {
  const { validateAgentOutline, parseAgentOutline, pushAgentOutline, getAgentOutline, clearAllAgentOutlines, readTaskOutline } =
    await server.ssrLoadModule('/src/v2/lib/dots/agent-outline.ts');
  const outlines = await server.ssrLoadModule('/src/v2/lib/dots/agent-outline.ts');

  clearAllAgentOutlines();

  // Source-level safety check: zero DOM injection or eval primitives in agent-outline.ts
  const src = fs.readFileSync(path.resolve(__dirname, '../../src/v2/lib/dots/agent-outline.ts'), 'utf8');
  for (const forbidden of ['innerHTML', 'dangerouslySetInnerHTML', 'new Function', 'eval(', '<svg', '<script']) {
    assert.equal(src.includes(forbidden), false, `agent-outline.ts must never contain ${forbidden}`);
  }

  // Adversarial payloads that MUST be rejected as null
  const protoJson = JSON.parse('{"__proto__":{"polluted":true},"parts":[{"p":[[0,0],[10,10]]}]}');
  const ctorJson = JSON.parse('{"constructor":{"prototype":{"polluted":true}},"parts":[{"p":[[0,0],[10,10]]}]}');
  const badPartProto = JSON.parse('{"parts":[{"__proto__":{"x":1},"p":[[0,0],[10,10]]}]}');

  const badPayloads = [
    '<script>alert(1)</script>',
    '<svg onload=alert(1)></svg>',
    'javascript:alert(1)',
    'eval("alert(1)")',
    null,
    undefined,
    42,
    () => ({ parts: [] }),
    { parts: [{ p: [[0, 0], [10, 10]], move: 'javascript:alert(1)' }] },
    { parts: [{ p: [[0, 0], [10, 10]], move: '<script>alert(1)</script>' }] },
    { parts: [{ p: [[0, 0], [10, 10]], move: 'eval(1)' }] },
    { parts: [{ p: [[0, 0], [10, 10]], onload: 'alert(1)' }] },
    { parts: [{ p: [[0, 0], [10, 10]], solid: '<svg onload=1>' }] },
    { parts: [{ p: [[0, 0], [10, 10]], fill: '0.9' }] },
    { parts: [{ p: [[0, 0], [10, 10]], fn: () => 1 }] },
    { parts: [{ p: [[NaN, 0], [10, 10]] }] },
    { parts: [{ p: [[Infinity, 0], [10, 10]] }] },
    { parts: [{ p: [[-Infinity, 0], [10, 10]] }] },
    { parts: [{ o: [0, 0, NaN, 20] }] },
    { parts: [{ o: [0, 0, Infinity] }] },
    { parts: Array.from({ length: 49 }, () => ({ p: [[0, 0], [10, 10]] })) }, // >48 parts
    { parts: [{ p: Array.from({ length: 81 }, (_, i) => [i, 0]) }] }, // >80 points
    { parts: [] },
    protoJson,
    ctorJson,
    badPartProto,
    new Date(),
    new RegExp('a'),
    Object.assign(Object.create({ inherited: 1 }), { parts: [{ p: [[0, 0], [10, 10]] }] }),
  ];

  for (const [idx, bad] of badPayloads.entries()) {
    assert.equal(validateAgentOutline(bad), null, `bad payload #${idx} must fail validateAgentOutline`);
    assert.equal(parseAgentOutline(bad), null, `bad payload #${idx} must fail parseAgentOutline`);
    if (bad === null) {
      assert.equal(pushAgentOutline('novie', bad), true, 'null is the explicit clear sentinel for pushAgentOutline');
    } else {
      assert.equal(pushAgentOutline('novie', bad), false, `bad payload #${idx} must fail pushAgentOutline`);
    }
    assert.equal(readTaskOutline({ outline: bad }), null, `bad payload #${idx} must fail readTaskOutline`);
  }

  assert.equal(({}).polluted, undefined, 'Object.prototype must never be polluted');
  assert.equal(getAgentOutline('novie'), null, 'rejected payloads must never populate bus');

  // Prototype keys rejected as target names
  for (const badTarget of ['__proto__', 'constructor', 'prototype', '', '../evil', '<script>']) {
    assert.equal(pushAgentOutline(badTarget, SAMPLE_OUTLINE), false, `bad target ${badTarget} rejected`);
  }

  // solid: true & fill: 0.9 MUST be stripped to solid: false & fill: 0, producing outline-only dots!
  const filledAttempt = {
    parts: [
      { p: [[-80, -60], [80, -60], [80, 60], [-80, 60]], close: true, solid: true, fill: 0.9 },
    ],
  };
  const validated = validateAgentOutline(filledAttempt);
  assert.ok(validated);
  assert.equal(validated.parts[0].solid, false, 'solid must be stripped to false');
  assert.equal(validated.parts[0].fill, 0, 'fill must be stripped to 0');

  const pic = parseAgentOutline(filledAttempt);
  assert.ok(pic && pic.dots.length === 1600);
  const maxU = Math.max(...pic.dots.map((d) => Math.abs(d.u)));
  const maxV = Math.max(...pic.dots.map((d) => Math.abs(d.v)));
  assert.equal(
    pic.dots.filter((d) => Math.abs(d.u) < maxU - 0.05 && Math.abs(d.v) < maxV - 0.05).length,
    0,
    'parseAgentOutline must emit strictly outline-only dots',
  );

  // Valid oval with null-prototype plain object works
  const nullProto = Object.create(null);
  nullProto.parts = [Object.assign(Object.create(null), { o: [0, 0, 50, 30], move: 'spin' })];
  const ovalPic = parseAgentOutline(nullProto);
  assert.ok(ovalPic && ovalPic.dots.length === 1600 && typeof ovalPic.move === 'function');

  // Valid task outline field reader + production pushOutlineFromRow helper
  const fromTask = readTaskOutline({ task: 't1', outline: SAMPLE_OUTLINE });
  assert.ok(fromTask && fromTask.dots.length === 1600);
  assert.equal(outlines.pushOutlineFromRow('t1', { task: 't1', outline: SAMPLE_OUTLINE }, { blocked: true }), false);
  assert.equal(outlines.getAgentOutline('t1'), null);
  assert.equal(outlines.pushOutlineFromRow('t1', { task: 't1', outline: SAMPLE_OUTLINE }, { blocked: false }), true);
  assert.ok(outlines.getAgentOutline('t1'));
  assert.equal(outlines.pushOutlineFromRow('t1', { task: 't1', outline: null }, { blocked: false }), true);
  assert.equal(outlines.getAgentOutline('t1'), null);

  clearAllAgentOutlines();
});

test('NV-2 & NV-3: suppression order drops retained action picture immediately, idle/stopped clears outlines, and production stores wire outlines', async () => {
  const outlines = await server.ssrLoadModule('/src/v2/lib/dots/agent-outline.ts');
  outlines.clearAllAgentOutlines();

  // 1) useShown(..., immediate=true) immediately drops a previously retained action picture (no 1.2 s hold leak!).
  await withDom(server, {}, async (d) => {
    const { useShown } = await d.ssr('/src/v2/lib/dots/shown.ts');
    let shown;
    const Probe = ({ behind, immediate }) => { shown = useShown(behind, immediate); return null; };
    await d.mount(d.React.createElement(Probe, { behind: { picture: 'read', works: true }, immediate: false }));
    await d.settle();
    assert.equal(shown.picture, 'read');

    await d.mount(d.React.createElement(Probe, { behind: { picture: 'planet', works: false }, immediate: true }));
    await d.settle();
    assert.equal(shown.picture, 'planet', 'suppressed state must drop retained action picture immediately');
    assert.equal(shown.works, false);

    // Reopening idle stays on planet (never resurrects 'read'!).
    await d.mount(d.React.createElement(Probe, { behind: { picture: 'planet', works: false }, immediate: false }));
    await d.settle();
    assert.equal(shown.picture, 'planet', 'reopening after suppression must not resurrect previous action picture');
  });

  // 2) Real NovieTasksStore pushes valid outline on active working task, clears on stopped/ready, clears all on clear()/close().
  const { NovieTasksStore } = await server.ssrLoadModule('/src/v2/data/novie-tasks.ts');
  const taskId = '11111111-1111-4111-8111-111111111111';
  let serverTask = {
    task: taskId,
    title: 'Active task',
    state: 'working',
    why: null,
    round: 1,
    question: null,
    choices: [],
    put_off: null,
    result: null,
    cut: false,
    kept: true,
    stopping: false,
    since: 100,
    updated: 100,
    step: 'reading',
    outline: SAMPLE_OUTLINE,
    can: { reply: false, stop: true, retry: false, done: false },
  };
  const store = new NovieTasksStore('u1', {
    ask: async (_m, p) => {
      if (p === '/tasks') return { tasks: [serverTask], needs_you: 0, number: 1 };
      if (p.startsWith('/task?task=')) return { task: { ...serverTask, talk: [], older: null } };
      return {};
    },
    look: async () => {},
    tab: () => 't1',
    tries: () => true,
    uuid: () => '00000000-0000-4000-8000-000000000000',
    now: () => 1000,
    clock: () => 1000,
    later: () => () => {},
    visible: () => true,
    locked: () => {},
  });

  await store.load();
  assert.ok(outlines.getAgentOutline(taskId), 'real NovieTasksStore.load pushes valid outline for working task');

  // Malicious outline payload on working task is strictly rejected.
  serverTask = { ...serverTask, updated: 101, outline: '<script>window.__xss=1</script>' };
  outlines.clearAgentOutline(taskId);
  await store.read(taskId);
  assert.equal(outlines.getAgentOutline(taskId), null, 'real NovieTasksStore.read rejects malicious outline');

  // Valid outline pushed, then task finishes/stops -> MUST clear immediately.
  serverTask = { ...serverTask, updated: 102, outline: SAMPLE_OUTLINE };
  await store.read(taskId);
  assert.ok(outlines.getAgentOutline(taskId));
  serverTask = { ...serverTask, updated: 103, state: 'stopped', outline: SAMPLE_OUTLINE };
  await store.load();
  assert.equal(outlines.getAgentOutline(taskId), null, 'stopped task MUST clear/ignore outline even if payload still has one');

  // Lock/clear clears all outlines.
  outlines.pushAgentOutline('novie', SAMPLE_OUTLINE);
  outlines.pushAgentOutline(taskId, SAMPLE_OUTLINE);
  store.clear();
  assert.equal(outlines.getAgentOutline('novie'), null, 'store.clear clears all outlines');
  assert.equal(outlines.getAgentOutline(taskId), null);
  store.close();

  // 3) Source wiring guards for suppression order, inactive outline clearing, and production novie-tab wiring.
  const dotsSrc = fs.readFileSync(path.resolve(__dirname, '../../src/v2/surfaces/NovieDots.tsx'), 'utf8');
  assert.ok(dotsSrc.indexOf('const suppressAction =') < dotsSrc.indexOf('pictureOf('), 'NovieDots must compute suppression BEFORE pictureOf');
  assert.match(dotsSrc, /useShown\(now \?\? \{ picture: told\.current, works: false \}, suppressAction\)/);
  assert.match(dotsSrc, /useAgentOutline\('novie', outlineBlocked, privacyBlocked\)/);
  assert.match(dotsSrc, /const outlineBlocked = hidden \|\| !sure \|\| !novieWorking/);

  const tasksSrc = fs.readFileSync(path.resolve(__dirname, '../../src/v2/next/tasks/NextTasks.tsx'), 'utf8');
  assert.match(tasksSrc, /const outlineKey = activeTask && !tasksQuiet \? activeTask\.task : null;/);
  assert.doesNotMatch(tasksSrc, /const outlineKey = activeTask\?\.task \?\? \(id \? id : 'tasks'\);/);

  const skySrc = fs.readFileSync(path.resolve(__dirname, '../../src/v2/next/SkyBehind.tsx'), 'utf8');
  assert.match(skySrc, /const outlineActive = task !== undefined/);
  assert.match(skySrc, /useAgentOutline\(outlineKey, outlineBlocked, privacyBlocked\)/);

  const tabSrc = fs.readFileSync(path.resolve(__dirname, '../../src/v2/data/novie-tab.ts'), 'utf8');
  assert.match(tabSrc, /pushOutlineFromRow\('novie', e/);
  assert.match(tabSrc, /pushOutlineFromRow\('novie', statusDoing/);
  assert.match(tabSrc, /clearAllAgentOutlines\(\)/);
});
