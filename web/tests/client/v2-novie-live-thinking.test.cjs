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

test('NV-1: live line formats real working start time + her words, never fabricates a clock', async () => {
  const { resolveNovieLiveLine } = await server.ssrLoadModule('/src/v2/next/chat/NovieLiveLine.tsx');
  const start = new Date(2026, 11, 31, 9, 5, 0).getTime();

  const withTimeAndWords = resolveNovieLiveLine(
    baseState({ live: baseLive({ since: start }) }),
    { doing: baseDoing({ kind: 'here', words: 'Reading your notes', since: start }), away: null, sure: true, locale: 'en-GB' },
  );
  assert.ok(withTimeAndWords);
  assert.equal(withTimeAndWords.mode, 'working');
  assert.equal(withTimeAndWords.text, 'Novie is working, since 09:05 · Reading your notes');
  assert.equal(withTimeAndWords.since, start);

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

test('NV-1: idle live line shows last non-private finished item or nothing', async () => {
  const { resolveNovieLiveLine } = await server.ssrLoadModule('/src/v2/next/chat/NovieLiveLine.tsx');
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

  // CSS contract: zero animation, zero transition, readable token color, zero Paper-light glow, clean forced-colors.
  const css = fs.readFileSync(path.resolve(__dirname, '../../src/v2/next/chat/novie-live-line.css'), 'utf8');
  assert.match(css, /animation:\s*none/);
  assert.match(css, /transition:\s*none/);
  assert.match(css, /color:\s*var\(--text\)/);
  assert.match(css, /\[data-theme="light"\][\s\S]*text-shadow:\s*none/);
  assert.match(css, /@media\s*\(forced-colors:\s*active\)/);

  // Hook clears outline immediately when blocked (private / sleep / Stop / locked / Diary / asks).
  await withDom(server, {}, async (d) => {
    const { useAgentOutline } = await d.ssr('/src/v2/lib/dots/agent-outline-hook.ts');
    outlines.clearAllAgentOutlines();
    assert.equal(outlines.pushAgentOutline('novie', SAMPLE_OUTLINE), true);
    assert.ok(outlines.getAgentOutline('novie'));

    let seen = 'unset';
    const Probe = ({ blocked }) => { seen = useAgentOutline('novie', blocked); return null; };
    await d.mount(d.React.createElement(Probe, { blocked: false }));
    await d.settle();
    assert.ok(seen && seen.dots.length === 1600, 'active outline shown when unblocked');

    await d.mount(d.React.createElement(Probe, { blocked: true }));
    await d.settle();
    assert.equal(seen, null, 'blocked drops outline to null');
    assert.equal(outlines.getAgentOutline('novie'), null, 'blocked clears stored outline');
  });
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

  // Valid task outline field reader
  const fromTask = readTaskOutline({ task: 't1', outline: SAMPLE_OUTLINE });
  assert.ok(fromTask && fromTask.dots.length === 1600);

  clearAllAgentOutlines();
});
