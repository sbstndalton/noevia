'use strict';
// The Engine page's Live section, pure part (src/v2/data/engine-live-parse.ts): what the server's routes say turned into what the screen draws.
// Honesty: a missing number stays null, a number worked out here is marked as an estimate, and a role chip never comes from a model's name.
const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const vm = require('node:vm');
const ts = require('typescript');

function load(rel) {
  const src = fs.readFileSync(path.join(__dirname, '../..', rel), 'utf8');
  const out = ts.transpileModule(src, { compilerOptions: { module: ts.ModuleKind.CommonJS, target: ts.ScriptTarget.ES2022 } }).outputText;
  const exported = {};
  vm.runInNewContext(out, { exports: exported, Number, Array, Math, Set, Map, String, Object });
  return exported;
}
const P = load('src/v2/data/engine-live-parse.ts');
const GIB = 1e9 / 1073741824;
/** Values built inside the loader's vm context have another Array prototype: compare through JSON. */
const plain = (v) => JSON.parse(JSON.stringify(v));

test('stats: missing numbers stay null (never 0), a garbled answer is no reading, GB become GiB', () => {
  assert.equal(P.parseStats(null), null);
  assert.equal(P.parseStats({ tokensPerSecond: 5 }), null, 'no up flag: not a reading');
  const empty = P.parseStats({ up: true, tokensPerSecond: null, timeToFirstToken: 'x', requestCount: undefined, vramGb: NaN });
  assert.deepEqual(plain(empty), { up: true, tokPerSec: null, firstTokenSec: null, requests: null, vramGib: null });
  const full = P.parseStats({ up: false, tokensPerSecond: 41.2, timeToFirstToken: 0.4, requestCount: 7, vramGb: 10 });
  assert.equal(full.up, false);
  assert.equal(full.tokPerSec, 41.2);
  assert.ok(Math.abs(full.vramGib - 10 * GIB) < 1e-9);
});

const WINDOW = 60_000;
const pt = (at, value) => ({ at, value });

test('readings are stamped with their time: the buffer keeps the last window, and the summary counts measured ones only', () => {
  let b = [];
  for (let i = 1; i <= 6; i++) b = P.pushReading(b, i * 20_000, i === 3 ? null : i * 10, WINDOW);
  // At 120 s the window reaches back to 60 s: the readings taken before that are dropped, the newest always stays.
  assert.deepEqual(plain(b.map((p) => p.at)), [60_000, 80_000, 100_000, 120_000]);
  assert.deepEqual(plain(b.map((p) => p.value)), [null, 40, 50, 60]);
  assert.deepEqual(plain(P.summariseReadings(b)), { latest: 60, min: 40, max: 60 });
  assert.equal(P.summariseReadings([pt(0, null), pt(1, null)]), null);
  assert.equal(P.summariseReadings([pt(0, 5), pt(1, null)]).latest, null, 'the newest reading was not measured');
  assert.equal(P.measuredCount(b), 3);
  assert.equal(P.pushReading([], 5, 1, WINDOW).length, 1, 'the first reading is kept');
  assert.equal(P.pushReading([pt(0, 1)], 10 * WINDOW, 2, WINDOW).length, 1, 'a long silence drops everything older than the window');
});

test('sparkline: a missing number or a stretch with no readings breaks the line; a young buffer grows in from the right (R2)', () => {
  assert.deepEqual(plain(P.sparkRuns([], WINDOW, 5000, 100, 20)), []);
  // Fewer than four measured readings draw nothing: a lone sliver says nothing.
  assert.equal(P.SPARK_MIN_POINTS, 4);
  assert.deepEqual(plain(P.sparkRuns([pt(0, 1), pt(2000, 2), pt(4000, 3)], WINDOW, 5000, 100, 20)), [], 'three readings: still collecting');
  assert.deepEqual(plain(P.sparkRuns([pt(0, 1), pt(2000, null), pt(4000, 3), pt(6000, 4)], WINDOW, 5000, 100, 20)), [], 'null is not a reading');
  // A null breaks the line.
  const withNull = P.sparkRuns([pt(0, 1), pt(2000, 2), pt(4000, 3), pt(6000, null), pt(8000, 5), pt(10000, 6), pt(12000, 7), pt(14000, 8)], WINDOW, 5000, 100, 20);
  assert.equal(withNull.length, 2, 'two unbroken runs');
  assert.equal(withNull[0].split(' ').length, 3);
  assert.equal(withNull[1].split(' ').length, 4);
  // A failed read or a hidden tab adds no point: the time between two readings is the gap (more than gapMs apart = not joined).
  const timed = P.sparkRuns([pt(0, 1), pt(2000, 2), pt(4000, 3), pt(6000, 4), pt(40_000, 5), pt(42_000, 6)], WINDOW, 5000, 100, 20);
  assert.equal(timed.length, 2, 'the 34 s without readings is a gap, not a line');
  assert.equal(timed[0].split(' ').length, 4);
  assert.equal(timed[1].split(' ').length, 2);
  // The newest reading sits at the right edge and the time scale is the window: 4 readings over 6 s of a 60 s window start well right of the left edge.
  const young = P.sparkRuns([pt(0, 1), pt(2000, 2), pt(4000, 3), pt(6000, 4)], WINDOW, 5000, 100, 20);
  const xs = young[0].split(' ').map((p) => Number(p.split(',')[0]));
  assert.ok(Math.abs(xs[xs.length - 1] - 98) < 0.01, 'newest at the right edge');
  assert.ok(xs[0] > 80, `a young buffer grows in from the right (first x ${xs[0]})`);
  const flat = P.sparkRuns([pt(0, 5), pt(1000, 5), pt(2000, 5), pt(3000, 5)], WINDOW, 5000, 100, 20);
  assert.equal(flat[0].split(' ')[0].split(',')[1], '10.0', 'a flat line sits mid-height');
  // Four readings a few seconds apart are a blip at the edge of the chart: a minimum span keeps the "collecting" words up until there is a line worth drawing.
  const four = [pt(0, 1), pt(2000, 2), pt(4000, 3), pt(6000, 4)];
  assert.equal(P.sparkReady(four), true);
  assert.equal(P.sparkReady(four, 4, 20_000), false, 'only 6 s of readings');
  assert.equal(P.sparkReady([...four, pt(24_000, 5)], 4, 20_000), true, '24 s of readings');
  assert.deepEqual(plain(P.sparkRuns(four, WINDOW, 5000, 100, 20, 2, 4, 20_000)), []);
  assert.equal(P.sparkRuns([...four, pt(8000, 5), pt(10_000, 6), pt(12_000, 7), pt(24_000, 8)], WINDOW, 20_000, 100, 20, 2, 4, 20_000).length, 1);
  // A reading on its own between two gaps is a dot (one point run), still counted once there are enough measured readings.
  const dot = P.sparkRuns([pt(0, 1), pt(1000, 2), pt(2000, 3), pt(30_000, 9), pt(60_000, 4), pt(61_000, 5)], WINDOW, 5000, 100, 20);
  assert.ok(dot.some((r) => !r.includes(' ')), 'a single reading between gaps is a point');
});

const models = (...rows) => rows.map((r) => ({ sizeGB: 1, resident: true, system: false, ...r }));

test('role chips come from what the server reports for a role, never from a model name', () => {
  const cards = P.buildCards({
    machines: [{ id: 'local', builtIn: true, name: null }, { id: 'm2', name: 'Box', builtIn: false }],
    services: [
      { id: 'chatFast', machine: 'local' }, { id: 'chatSmart', machine: 'local' }, { id: 'embedding', machine: 'm2', model: 'remote-embed' }, { id: 'vision', machine: 'm2', model: 'remote-vision' },
      { id: 'ocr', machine: 'local' },
    ],
    health: { local: 'up', m2: 'unreachable' },
    roles: { fast: 'fast-9b', smart: 'big-27b', code: 'coder-7b', creative: null },
    assigned: { decision: 'plain-router', reranker: 'rank-1' },
    installed: models({ name: 'big-27b', sizeGB: 17 }, { name: 'fast-9b', resident: false }, { name: 'coder-7b' }, { name: 'plain-router', system: true }, { name: 'System-One-Looking-Name' }, { name: 'rank-1' }),
  });
  const local = cards[0];
  const chips = (name) => local.entries.find((e) => e.name === name)?.chips;
  assert.deepEqual(plain(chips('big-27b')), ['smart']);
  assert.deepEqual(plain(chips('fast-9b')), ['fast'], 'a role model that is not loaded still shows its chip');
  assert.deepEqual(plain(chips('coder-7b')), ['code'], 'Code appears because that role is set');
  assert.deepEqual(plain(chips('plain-router')), ['decision', 'system'], 'the server flag, not the name, adds System one');
  assert.deepEqual(plain(chips('rank-1')), ['reranker']);
  assert.deepEqual(plain(chips('System-One-Looking-Name')), [], 'a system-sounding name without the flag gets no chip');
  assert.equal(local.entries.some((e) => e.chips.includes('creative')), false, 'Creative is absent when that role is not set');
  assert.equal(local.health, 'up');
  const remote = cards[1];
  assert.equal(remote.health, 'unreachable');
  assert.deepEqual(plain(remote.entries.map((e) => [e.name, e.chips, e.resident])), [['remote-embed', ['embedding'], null], ['remote-vision', ['vision'], null]], 'a model on another machine is not "not loaded": that is not known here');
});

test('a flagged system model keeps its chip wherever it is named; unknown health is "unknown", not up', () => {
  const [c] = P.buildCards({ machines: [{ id: 'm9', name: 'X' }], services: [{ id: 'decision', machine: 'm9', model: 'sys-model' }], health: {}, roles: null, assigned: {}, installed: models({ name: 'sys-model', system: true, resident: false }) });
  assert.deepEqual(plain(c.entries[0].chips), ['decision', 'system']);
  assert.equal(c.health, 'unknown');
});

test('memory bar: model files are an estimate, other use is measured minus files, the bar never overflows, nothing known draws nothing', () => {
  assert.equal(P.memoryBar({ resident: [], vramGib: null, budgetGib: 24 }), null);
  const bar = P.memoryBar({ resident: [{ sizeGB: 10 }, { sizeGB: null }], vramGib: 12, budgetGib: 24 });
  assert.ok(Math.abs(bar.filesGib - 10 * GIB) < 1e-9);
  assert.ok(Math.abs(bar.otherGib - (12 - 10 * GIB)) < 1e-9);
  assert.equal(bar.totalGib, 24);
  const w = P.segmentWidths(bar);
  assert.ok(w.files + w.other <= 100 && w.files > 0 && w.other > 0);
  const noReading = P.memoryBar({ resident: [{ sizeGB: 10 }], vramGib: null, budgetGib: null });
  assert.equal(noReading.otherGib, null, 'no measured use: no "other" number at all');
  assert.equal(noReading.measuredGib, null);
  assert.ok(Math.abs(noReading.totalGib - 10 * GIB) < 1e-9, 'without a budget the bar is scaled to what is known');
  const over = P.memoryBar({ resident: [{ sizeGB: 100 }], vramGib: 200, budgetGib: 24 });
  const ow = P.segmentWidths(over);
  assert.ok(ow.files <= 100 && ow.files + ow.other <= 100);
  assert.equal(P.memoryBar({ resident: [{ sizeGB: 5 }], vramGib: 1, budgetGib: 0 }).budgetGib, null, 'a zero budget is no budget');
});
