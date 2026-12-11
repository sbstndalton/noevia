'use strict';
// The Engine page's model placement, pure part (src/v2/data/engine-placement-parse.ts): what GET /api/engine/placement says (the Backend plan's #9) turned into what
// the layer strip draws. Honesty: a model whose per-layer list is missing or cannot be trusted has no list (no strip, never a guess), unknown fields are ignored, and a
// bad list is "no strip", not a crash. Synthetic names only.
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
const P = load('src/v2/data/engine-placement-parse.ts');
/** Values built inside the loader's vm context have another Array prototype: compare through JSON. */
const plain = (v) => JSON.parse(JSON.stringify(v));

const layer = (i, deviceId) => ({ i, deviceId, expertsDeviceId: null });
const split = (...counts) => counts.flatMap((n, k) => Array.from({ length: n }, (_, j) => layer(counts.slice(0, k).reduce((a, b) => a + b, 0) + j, `dev${k}`)));
// The Backend plan's #9 answer, with synthetic names.
const FULL = () => ({
  version: 'pl-3f9a',
  models: [{
    model: 'synth-chat-big', machineId: 'local', roles: ['smart'],
    parts: [{ deviceId: 'dev0', weightsBytes: 9.1e9, kvBytes: 1.8e9, computeBytes: 3e8 }, { deviceId: 'dev1', weightsBytes: 4.5e9, kvBytes: 9e8, computeBytes: 3e8 }],
    spill: { ramBytes: 0, ssdBytes: 0 }, ctx: 32768, kvType: 'q8_0', splitMode: 'layer', source: 'measured',
    layers: split(32, 16), layersSource: 'measured',
  }],
});

test('the full answer: models, parts, source and the per-layer list in order', () => {
  const r = P.parsePlacement(FULL());
  assert.equal(r.version, 'pl-3f9a');
  assert.equal(r.models.length, 1);
  const m = r.models[0];
  assert.deepEqual([m.model, m.machineId, m.source, m.layersSource], ['synth-chat-big', 'local', 'measured', 'measured']);
  assert.equal(m.parts.length, 2);
  assert.deepEqual(plain(m.parts[0]), { deviceId: 'dev0', weightsBytes: 9.1e9, kvBytes: 1.8e9, computeBytes: 3e8 });
  assert.equal(m.layers.length, 48);
  assert.deepEqual(plain(m.layers.slice(0, 2)), ['dev0', 'dev0']);
  assert.equal(m.layers[31], 'dev0');
  assert.equal(m.layers[32], 'dev1');
});

test('layers are optional: a model without them has none (the strip is hidden, never faked)', () => {
  const raw = FULL();
  delete raw.models[0].layers;
  delete raw.models[0].layersSource;
  const m = P.parsePlacement(raw).models[0];
  assert.equal(m.layers, null);
  assert.equal(m.layersSource, null);
  assert.equal(P.stripMode(m.layers), null);
  assert.equal(m.parts.length, 2, 'the rest of the model is still read');
});

test('layers come in any order and are sorted by i; the list may start at layer 0 or 1', () => {
  const shuffled = split(3, 2).reverse();
  assert.deepEqual(plain(P.parseLayers(shuffled)), ['dev0', 'dev0', 'dev0', 'dev1', 'dev1']);
  assert.deepEqual(plain(P.parseLayers([layer(1, 'a'), layer(2, 'b')])), ['a', 'b']);
  assert.equal(P.parseLayers([layer(2, 'a'), layer(3, 'b')]), null, 'a list that starts at layer 2 is missing the first ones');
});

test('a bad list is no strip, not a crash: gaps, conflicting repeats, NaN, negative, fractional, no device, not an array, empty, too long', () => {
  const bad = {
    gap: [layer(0, 'a'), layer(1, 'a'), layer(3, 'b')],
    conflict: [layer(0, 'a'), layer(1, 'a'), layer(1, 'b')],
    nan: [layer(0, 'a'), { i: NaN, deviceId: 'a' }],
    infinite: [layer(0, 'a'), { i: Infinity, deviceId: 'a' }],
    negative: [layer(-1, 'a'), layer(0, 'a')],
    fractional: [layer(0, 'a'), layer(0.5, 'a')],
    text: [layer(0, 'a'), { i: '1', deviceId: 'a' }],
    noDevice: [layer(0, 'a'), { i: 1 }],
    emptyDevice: [layer(0, 'a'), { i: 1, deviceId: '  ' }],
    numberDevice: [layer(0, 'a'), { i: 1, deviceId: 7 }],
    notObjects: [null, 4, 'x'],
    empty: [],
    notArray: { 0: layer(0, 'a') },
    tooLong: Array.from({ length: P.MAX_LAYERS + 1 }, (_, i) => layer(i, 'a')),
  };
  for (const [name, list] of Object.entries(bad)) assert.equal(P.parseLayers(list), null, name);
  assert.equal(P.parseLayers(undefined), null);
  assert.equal(P.parseLayers(null), null);
  // Through the whole answer: the model is still there, only its list is dropped.
  const raw = FULL();
  raw.models[0].layers = bad.gap;
  const m = P.parsePlacement(raw).models[0];
  assert.equal(m.layers, null);
  assert.equal(m.model, 'synth-chat-big');
});

test('an exact repeat of an entry is merged; the longest list is kept whole', () => {
  assert.deepEqual(plain(P.parseLayers([layer(0, 'a'), layer(0, 'a'), layer(1, 'b')])), ['a', 'b']);
  assert.equal(P.parseLayers(Array.from({ length: P.MAX_LAYERS }, (_, i) => layer(i, 'a'))).length, P.MAX_LAYERS);
});

test('the answer itself: not the placement shape is null; unknown fields are ignored; a model without a name is dropped; the source is only what the server says', () => {
  assert.equal(P.parsePlacement(null), null);
  assert.equal(P.parsePlacement('x'), null);
  assert.equal(P.parsePlacement({ version: 'v' }), null);
  assert.equal(P.parsePlacement({ models: 'x' }), null);
  const odd = P.parsePlacement({ extra: 1, models: [{ model: '', parts: [] }, 5, { model: 'a', source: 'guessed', surprise: true, parts: [{ deviceId: '' }, { deviceId: 'd', weightsBytes: -1, kvBytes: 'x' }] }] });
  assert.equal(odd.version, null);
  assert.equal(odd.models.length, 1);
  assert.equal(odd.models[0].source, 'unknown');
  assert.equal(odd.models[0].machineId, null);
  assert.deepEqual(plain(odd.models[0].parts), [{ deviceId: 'd', weightsBytes: null, kvBytes: null, computeBytes: null }], 'a negative or non-numeric byte count is not measured');
  assert.equal(P.parsePlacement({ models: [{ model: 'a', source: 'estimated' }] }).models[0].source, 'estimated');
});

test('the layers source is measured, derived or not said', () => {
  const pick = (v) => { const raw = FULL(); raw.models[0].layersSource = v; return P.parsePlacement(raw).models[0].layersSource; };
  assert.equal(pick('measured'), 'measured');
  assert.equal(pick('derived'), 'derived');
  assert.equal(pick(null), null);
  assert.equal(pick('guessed'), null);
});

test('placementFor: the model on its machine; a placement without a machine id is found only by asking for none; another machine does not match', () => {
  const r = P.parsePlacement({ models: [{ model: 'a', machineId: 'local' }, { model: 'b' }] });
  assert.equal(P.placementFor(r, 'local', 'a').model, 'a');
  assert.equal(P.placementFor(r, 'other', 'a'), null);
  assert.equal(P.placementFor(r, 'other', 'b'), null);
  assert.equal(P.placementFor(r, null, 'b').model, 'b');
  assert.equal(P.placementFor(r, 'local', 'c'), null);
  assert.equal(P.placementFor(null, 'local', 'a'), null);
});

test('runs, shares and devices: neighbouring layers on one device group into a run; shares add up; devices keep the order of their first layer', () => {
  const layers = P.parseLayers(split(32, 16));
  assert.deepEqual(plain(P.layerRuns(layers)), [{ device: 'dev0', from: 1, to: 32, count: 32 }, { device: 'dev1', from: 33, to: 48, count: 16 }]);
  assert.deepEqual(plain(P.layerDevices(layers)), ['dev0', 'dev1']);
  const shares = P.deviceShares(layers);
  assert.deepEqual(plain(shares.map((s) => [s.device, s.count])), [['dev0', 32], ['dev1', 16]]);
  assert.ok(Math.abs(shares[0].pct - 66.6667) < 0.001 && Math.abs(shares[0].pct + shares[1].pct - 100) < 1e-9);
  // A device that comes back is one run each time but one device.
  const back = ['a', 'a', 'b', 'a'];
  assert.equal(P.layerRuns(back).length, 3);
  assert.deepEqual(plain(P.layerDevices(back)), ['a', 'b']);
});

test('how the strip is drawn: a cell per layer up to the limit, runs beyond it, words only past six devices (or too many runs), nothing without a list', () => {
  assert.equal(P.stripMode(null), null);
  assert.equal(P.stripMode([]), null);
  assert.equal(P.stripMode(P.parseLayers(split(32, 16))), 'cells');
  assert.equal(P.stripMode(P.parseLayers(split(P.CELL_LIMIT))), 'cells');
  assert.equal(P.stripMode(P.parseLayers(split(P.CELL_LIMIT + 1))), 'runs');
  assert.equal(P.stripMode(P.parseLayers(split(300, 300))), 'runs', 'beyond the render cap the strip is runs, never 600 cells');
  assert.equal(P.stripMode(P.parseLayers(split(1, 1, 1, 1, 1, 1))), 'cells', 'six devices are drawn');
  assert.equal(P.stripMode(P.parseLayers(split(1, 1, 1, 1, 1, 1, 1))), 'text', 'seven are listed');
  const alternating = Array.from({ length: P.RENDER_CAP + 2 }, (_, i) => layer(i, i % 2 ? 'a' : 'b'));
  assert.equal(P.stripMode(P.parseLayers(alternating)), 'text', 'more runs than can be drawn: words only');
});

test('the token flow steps: every layer for a short model, strides for a long one, always ending on the last layer', () => {
  assert.deepEqual(plain(P.flowSteps(0)), { steps: 0, stride: 1 });
  assert.deepEqual(plain(P.flowSteps(6)), { steps: 6, stride: 1 });
  assert.deepEqual(plain(P.flowSteps(48)), { steps: 48, stride: 1 });
  for (const total of [49, 96, 160, 512, 4096]) {
    const { steps, stride } = P.flowSteps(total);
    assert.ok(steps <= 48, `${total}: ${steps} steps`);
    assert.ok((steps - 1) * stride < total && steps * stride >= total, `${total}: the last step reaches the last layer`);
  }
});
