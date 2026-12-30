'use strict';
// Drawing from untrusted data (src/v2/lib/dots/draw.ts): strict own-property validation returning null on anything wrong,
// 1,600 finite dots inside the frame for valid blocks and outlines, deterministic output, solid occlusion, and no DOM or network use.
const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const { startServer } = require('./v2-dom-harness.cjs');

const V2 = path.join(__dirname, '..', '..', 'src', 'v2');
const read = (f) => fs.readFileSync(path.join(V2, f), 'utf8');
let server, draw, parts, engine;
const PAINT = { ink: 'ink', dust: 'dust', yellow: 'yellow' };
const made = { raf: null, turned: null, hidden: false };
const canvas = () => {
  const p = { setTransform() {}, clearRect() {}, beginPath() {}, arc() {}, rect() {}, fill() {}, drawImage() {}, globalAlpha: 1, fillStyle: '' };
  return { style: {}, width: 0, height: 0, getContext: () => p };
};
const had = {};

test.before(async () => {
  server = await startServer();
  draw = await server.ssrLoadModule('/src/v2/lib/dots/draw.ts');
  parts = await server.ssrLoadModule('/src/v2/lib/dots/pictures.ts');
  engine = await server.ssrLoadModule('/src/v2/lib/dots/engine.ts');
  for (const k of ['document', 'window', 'requestAnimationFrame', 'cancelAnimationFrame']) had[k] = Object.getOwnPropertyDescriptor(global, k);
  global.document = {
    get hidden() { return made.hidden; },
    addEventListener: (_n, f) => { made.turned = f; },
    removeEventListener: (_n, f) => { if (made.turned === f) made.turned = null; },
    createElement: canvas,
  };
  global.window = { devicePixelRatio: 2 };
  global.requestAnimationFrame = (f) => { made.raf = f; return 1; };
  global.cancelAnimationFrame = () => { made.raf = null; };
});

test.after(async () => {
  await server.close();
  for (const [k, d] of Object.entries(had)) {
    if (d) Object.defineProperty(global, k, d);
    else delete global[k];
  }
});

const STAGE = { x: 0, y: 54, w: 390, h: 194 };
function makeEngine() {
  made.raf = null;
  const e = new engine.NoeviaDots({ back: canvas() });
  e.paint(PAINT);
  e.place(390, 720, STAGE, 504);
  e.working = true;
  let now = 1000;
  const run = (frames) => {
    for (let i = 0; i < frames; i++) {
      now += 33;
      const f = made.raf;
      made.raf = null;
      if (f) f(now);
    }
  };
  return { e, run };
}

function assertInFrame(pic, label) {
  assert.ok(pic, `${label}: expected a picture`);
  assert.equal(pic.dots.length, parts.PICTURE, `${label}: dot count`);
  assert.ok(parts.sound(pic), `${label}: sound picture`);
  for (let i = 0; i < pic.dots.length; i++) {
    const d = pic.dots[i];
    assert.ok(Number.isFinite(d.u) && Number.isFinite(d.v) && Number.isFinite(d.s) && Number.isFinite(d.a), `${label}[${i}]: finite`);
    assert.ok(Math.abs(d.u) <= 1.85, `${label}[${i}]: u=${d.u} outside frame`);
    assert.ok(d.v >= -1.05 && d.v <= 1.45, `${label}[${i}]: v=${d.v} outside frame`);
    assert.ok(d.a >= 0 && d.a <= 1, `${label}[${i}]: alpha=${d.a} out of range`);
  }
}

const SNAIL = {
  name: 'A snail',
  turn: 'sway',
  parts: [
    { s: 'ball', at: [-2, 1.5, 0], size: [3.6, 3.6, 2.2], tone: 'mid' },
    { s: 'ring', at: [-2, 1.5, 2.0], r: [1.8, 0.35], face: 'front', tone: 'dark' },
    { s: 'tube', from: [-5.5, -1.8, 0], to: [4.5, -1.5, 0], r: [1.1, 1.3], tone: 'light' },
    { s: 'ball', at: [5.0, -0.5, 0], size: [1.5, 1.4, 1.3], tone: 'light' },
    { s: 'tube', from: [5.5, 0.6, 0.6], to: [6.4, 3.0, 0.8], r: [0.22, 0.16], tone: 'mid' },
    { s: 'tube', from: [5.5, 0.6, -0.6], to: [6.4, 3.0, -0.8], r: [0.22, 0.16], tone: 'mid' },
    { s: 'ball', at: [6.5, 3.3, 0.8], size: [0.42, 0.42, 0.42], tone: 'glow' },
    { s: 'ball', at: [6.5, 3.3, -0.8], size: [0.42, 0.42, 0.42], tone: 'glow' },
  ],
};

const FOX = {
  name: 'A fox',
  turn: 'sway',
  parts: [
    { s: 'ball', at: [-0.5, 0, 0], size: [3.4, 1.8, 1.8], tone: 'mid' },
    { s: 'ball', at: [3.4, 1.8, 0], size: [1.7, 1.5, 1.6], tone: 'light' },
    { s: 'tube', from: [4.6, 1.5, 0], to: [6.6, 1.0, 0], r: [0.75, 0.2], tone: 'light' },
    { s: 'ball', at: [6.7, 1.0, 0], size: [0.3, 0.3, 0.3], tone: 'dark' },
    { s: 'tube', from: [3.2, 2.9, 0.8], to: [3.4, 4.9, 1.0], r: [0.6, 0.08], tone: 'mid' },
    { s: 'tube', from: [3.2, 2.9, -0.8], to: [3.4, 4.9, -1.0], r: [0.6, 0.08], tone: 'mid' },
    { s: 'tube', from: [1.6, -1.1, 0.9], to: [1.8, -4.4, 0.9], r: [0.45, 0.32], tone: 'dark' },
    { s: 'tube', from: [1.6, -1.1, -0.9], to: [1.8, -4.4, -0.9], r: [0.45, 0.32], tone: 'dark' },
    { s: 'tube', from: [-2.4, -1.1, 0.9], to: [-2.8, -4.4, 0.9], r: [0.5, 0.32], tone: 'dark' },
    { s: 'tube', from: [-2.4, -1.1, -0.9], to: [-2.8, -4.4, -0.9], r: [0.5, 0.32], tone: 'dark' },
    { s: 'tube', from: [-3.4, 0.2, 0], to: [-7.2, 2.0, 0], r: [0.95, 0.55], tone: 'mid' },
    { s: 'ball', at: [-7.6, 2.2, 0], size: [0.7, 0.7, 0.7], tone: 'light' },
  ],
};

const SHAPES = {
  rocket: {
    name: 'A toy rocket',
    turn: 'spin',
    parts: [
      { s: 'tube', from: [0, -5, 0], to: [0, 3, 0], r: [2.6, 2.3] },
      { s: 'tube', from: [0, 3, 0], to: [0, 8, 0], r: [2.3, 0], tone: 'mid' },
      { s: 'ring', at: [0, 1.4, 2.3], r: [1, 0.3], face: 'front' },
      { s: 'ball', at: [0, 1.4, 2], size: [0.8, 0.8, 0.6], tone: 'dark' },
      { s: 'tube', from: [0, -5, 0], to: [0, -6.4, 0], r: [1.3, 1.9], tone: 'dark' },
      { s: 'box', at: [3.6, -4.6, 0], size: [2.6, 3.2, 0.5], lean: -28 },
      { s: 'box', at: [-3.6, -4.6, 0], size: [2.6, 3.2, 0.5], lean: 28 },
      { s: 'box', at: [0, -4.6, 3.2], size: [0.5, 3.2, 2.2] },
    ],
  },
  teapot: {
    name: 'A teapot',
    turn: 'sway',
    parts: [
      { s: 'ball', at: [0, 0, 0], size: [5, 4, 5] },
      { s: 'tube', from: [4, -0.6, 0], to: [8, 2.8, 0], r: [1.4, 0.7] },
      { s: 'ring', at: [-5.4, 0.4, 0], r: [2.3, 0.45], face: 'front', tone: 'mid' },
      { s: 'ball', at: [0, 3.7, 0], size: [2.4, 0.7, 2.4], tone: 'mid' },
      { s: 'ball', at: [0, 4.8, 0], size: [0.7, 0.7, 0.7] },
      { s: 'tube', from: [0, -4.2, 0], to: [0, -3.4, 0], r: [3, 3.2], tone: 'dark' },
    ],
  },
  robot: {
    name: 'A small robot',
    turn: 'sway',
    parts: [
      { s: 'box', at: [0, -1, 0], size: [5.4, 5.4, 3.6] },
      { s: 'box', at: [0, 4.4, 0], size: [6.4, 4.2, 4] },
      { s: 'ball', at: [-1.5, 4.6, 2], size: [0.85, 0.85, 0.5], tone: 'glow' },
      { s: 'ball', at: [1.5, 4.6, 2], size: [0.85, 0.85, 0.5], tone: 'glow' },
      { s: 'tube', from: [0, 6.5, 0], to: [0, 8.2, 0], r: [0.18, 0.18] },
      { s: 'ball', at: [0, 8.6, 0], size: [0.6, 0.6, 0.6], tone: 'glow' },
      { s: 'tube', from: [-3.2, 0.6, 0], to: [-5, -2.6, 1.2], r: [0.75, 0.7], tone: 'mid' },
      { s: 'tube', from: [3.2, 0.6, 0], to: [5.4, 3.4, 1], r: [0.75, 0.7], tone: 'mid' },
      { s: 'tube', from: [-1.4, -3.7, 0], to: [-1.4, -6.6, 0], r: [0.9, 1.1], tone: 'mid' },
      { s: 'tube', from: [1.4, -3.7, 0], to: [1.4, -6.6, 0], r: [0.9, 1.1], tone: 'mid' },
    ],
  },
  boat: {
    name: 'A sailing boat',
    turn: 'sway',
    parts: [
      { s: 'ball', at: [0, -3.6, 0], size: [7, 3.4, 2.6], half: 'down' },
      { s: 'tube', from: [0, -4, 0], to: [0, 7, 0], r: [0.25, 0.18] },
      { s: 'tube', from: [2.7, -2, 0], to: [0.4, 6.4, 0], r: [2.2, 0.1] },
      { s: 'tube', from: [-2, -2, 0], to: [-0.4, 4.6, 0], r: [1.6, 0.1], tone: 'mid' },
      { s: 'box', at: [0.8, 7.2, 0], size: [1.6, 0.8, 0.2], tone: 'dark' },
    ],
  },
};

const HOUSE = {
  name: 'A lighthouse',
  parts: [
    { p: [[-15, 60], [-12, 20], [-10, -34], [10, -34], [12, 20], [15, 60], [0, 63]], close: true, solid: true, fill: 0.5 },
    { p: [[-12, 34], [12, 34]], a: 0.6 },
    { p: [[-11, 6], [11, 6]], a: 0.6 },
    { p: [[-12, -34], [12, -34]] },
    { p: [[-7, -36], [-7, -50], [7, -50], [7, -36]], close: true, solid: true, fill: 1 },
    { p: [[-10, -50], [0, -62], [10, -50]], close: true, fill: 0.6 },
    { p: [[9, -46], [130, -74], [130, -20]], close: true, fill: 0.22, a: 0.6, move: 'sway', at: [0, -43] },
    { o: [-105, -58, 11, 11], fill: 0.8 },
    { p: [[-120, 64], [-80, 56], [-46, 63], [-14, 58], [20, 62], [60, 56], [100, 64], [130, 60]], curve: true },
    { p: [[-130, 78], [-90, 71], [-50, 79], [-6, 72], [40, 79], [84, 72], [128, 78]], curve: true, a: 0.6, move: 'bob' },
  ],
};

test('260 odd answers: every broken one gives null cleanly, and any valid one draws 1,600 finite dots in the engine', () => {
  let z = 7;
  let refused = 0;
  let drawn = 0;
  let slowest = 0;
  const rnd = () => ((z = (z * 1103515245 + 12345) & 0x7fffffff) / 0x7fffffff);
  const pick = (...a) => a[Math.floor(rnd() * a.length)];
  const num = () => pick(rnd() * 20 - 10, Math.round(rnd() * 20 - 10), 0, 1e9, -1e9, NaN, '3', 'x', null, undefined, [1]);
  const v = () => pick([num(), num(), num()], [num()], 'no', null, [num(), num(), num(), num()]);
  const { e, run } = makeEngine();

  for (let i = 0; i < 260; i++) {
    const list = Array.from({ length: Math.floor(rnd() * 16) }, () => pick(
      { s: 'ball', at: v(), size: v(), half: pick('up', 'down', undefined, 3), tone: pick('glow', 'dark', 9) },
      { s: 'box', at: v(), size: v(), lean: num() },
      { s: 'tube', from: v(), to: v(), r: v() },
      { s: 'ring', at: v(), r: v(), face: pick('up', 'side', 'no') },
      { s: 'boat' },
      null,
      7,
    ));
    const raw = { parts: list, turn: pick('spin', 'sway', 1) };
    const start = process.hrtime.bigint();
    const checked = draw.readBlocks(raw);
    const pic = draw.fromBlocks(raw);
    slowest = Math.max(slowest, Number(process.hrtime.bigint() - start) / 1e6);

    if (checked === null) {
      assert.equal(pic, null, `case ${i}: readBlocks rejected but fromBlocks returned a picture`);
      refused++;
      continue;
    }
    drawn++;
    assert.ok(pic, `case ${i}: readBlocks accepted but fromBlocks returned null`);
    assert.ok(parts.sound(pic), `case ${i}: sound picture`);
    assert.equal(pic.dots.length, parts.PICTURE);
    e.show(pic);
    run(4);
    assert.ok([...e.x, ...e.y].every(Number.isFinite), `case ${i}: finite positions`);
    assert.ok(e.check().pass, `case ${i}: ${JSON.stringify(e.check())}`);
  }
  assert.ok(refused > 200, `expected most odd answers to be refused, got ${refused}`);
  assert.equal(refused + drawn, 260);
  assert.ok(slowest < 5000, `slowest case took ${slowest.toFixed(0)} ms`);
});

test('a snail, a fox and four common shapes give 1,600 finite dots inside the frame and run cleanly through the engine', () => {
  const { e, run } = makeEngine();
  for (const [label, spec] of [['snail', SNAIL], ['fox', FOX], ...Object.entries(SHAPES)]) {
    const checked = draw.readBlocks(spec);
    assert.ok(checked, `${label}: readBlocks`);
    const pic = draw.fromBlocks(spec);
    assertInFrame(pic, label);
    // Settled frames stay finite and inside the frame as the shape turns.
    const o = { u: 0, v: 0, s: 1.75, a: 1 };
    let moved = 0;
    for (const t of [2, 4, 8]) {
      for (let k = 0; k < parts.PICTURE; k++) {
        pic.move(k, t, o);
        assert.ok(Number.isFinite(o.u) && Number.isFinite(o.v) && Number.isFinite(o.s) && Number.isFinite(o.a), `${label} t=${t} k=${k}`);
        assert.ok(Math.abs(o.u) <= 1.85 && o.v >= -1.05 && o.v <= 1.45, `${label} t=${t} k=${k}: (${o.u}, ${o.v})`);
        if (t === 4 && Math.hypot(o.u - pic.dots[k].u, o.v - pic.dots[k].v) > 0.01) moved++;
      }
    }
    assert.ok(moved > 50, `${label}: expected shape to turn`);
    e.show(pic);
    run(4);
    assert.ok(e.check().pass, `${label}: ${JSON.stringify(e.check())}`);
  }
});

test('valid random block lists all draw 1,600 finite dots', () => {
  let z = 99;
  const rnd = () => ((z = (z * 1103515245 + 12345) & 0x7fffffff) / 0x7fffffff);
  const pick = (...a) => a[Math.floor(rnd() * a.length)];
  const pos = () => Math.round((rnd() * 14 - 7) * 10) / 10;
  const size = () => Math.round((0.4 + rnd() * 3.6) * 10) / 10;
  const { e, run } = makeEngine();
  for (let i = 0; i < 30; i++) {
    const count = 2 + (i % 13);
    const list = Array.from({ length: count }, () => {
      const tone = pick('light', 'mid', 'dark', 'glow');
      const kind = pick('ball', 'box', 'tube', 'ring');
      if (kind === 'ball') return { s: 'ball', at: [pos(), pos(), pos()], size: [size(), size(), size()], ...(rnd() > 0.5 ? { half: pick('up', 'down') } : {}), tone };
      if (kind === 'box') return { s: 'box', at: [pos(), pos(), pos()], size: [size(), size(), size()], lean: Math.round(rnd() * 180 - 90), tone };
      if (kind === 'ring') return { s: 'ring', at: [pos(), pos(), pos()], r: [0.5 + rnd() * 3, 0.2 + rnd() * 0.8], face: pick('front', 'up', 'side'), tone };
      const a = [pos(), pos(), pos()];
      const b = [a[0] + (rnd() > 0.5 ? 1 : -1) * (1 + rnd() * 2), a[1] + (rnd() - 0.5) * 2, a[2] + (rnd() - 0.5) * 2];
      return { s: 'tube', from: a, to: b.map((n) => Math.max(-10, Math.min(10, n))), r: [0.2 + rnd() * 1.5, rnd() * 1.5], tone };
    });
    const raw = { name: `Shape ${i}`, turn: pick('sway', 'spin'), parts: list };
    const pic = draw.fromBlocks(raw);
    assert.ok(pic && parts.sound(pic), `random ${i}`);
    e.show(pic);
    run(4);
    assert.ok(e.check().pass, `random ${i}: ${JSON.stringify(e.check())}`);
  }
});

test('the same input always gives the same places and frames', () => {
  const a = draw.fromBlocks(SNAIL);
  const b = draw.fromBlocks(SNAIL);
  assert.ok(a && b);
  assert.deepEqual(a.dots, b.dots);
  for (const t of [0, 0.8, 2.0, 5.0]) {
    for (let k = 0; k < parts.PICTURE; k += 13) {
      const o1 = { u: 0, v: 0, s: 0, a: 0 };
      const o2 = { u: 0, v: 0, s: 0, a: 0 };
      a.move(k, t, o1);
      b.move(k, t, o2);
      assert.deepEqual(o1, o2, `snail t=${t} k=${k}`);
    }
  }
  const h1 = draw.toPlaces(HOUSE);
  const h2 = draw.toPlaces(HOUSE);
  assert.ok(h1 && h2);
  assert.deepEqual(h1.dots, h2.dots);
});

test('a block behind a solid one is hidden or dimmed, and shines again when turned to the front', () => {
  const wallAndLamp = {
    name: 'Wall and lamp',
    turn: 'spin',
    parts: [
      { s: 'box', at: [0, 0, 2], size: [10, 10, 2], tone: 'dark' },
      { s: 'ball', at: [0, 0, -3], size: [1.6, 1.6, 1.6], tone: 'glow' },
    ],
  };
  const pic = draw.fromBlocks(wallAndLamp);
  assert.ok(pic);
  const hiddenCount = pic.dots.filter((d) => d.a === 0).length;
  assert.ok(hiddenCount > 0, `expected occluded dots at front view, got ${hiddenCount}`);
  const brightCentreFront = pic.dots.filter((d) => Math.abs(d.u) < 0.25 && Math.abs(d.v) < 0.25 && d.a > 0.7).length;
  assert.equal(brightCentreFront, 0, `glow ball should be hidden behind the dark wall, found ${brightCentreFront} bright centre dots`);

  // Turn 180 degrees and advance six distinct frames so every dot refreshes its visibility.
  const backT = Math.PI / 0.45;
  const o = { u: 0, v: 0, s: 1, a: 1 };
  let brightBack = 0;
  for (let step = 0; step < 6; step++) {
    brightBack = 0;
    for (let k = 0; k < parts.PICTURE; k++) {
      pic.move(k, backT + step * 0.001, o);
      if (o.a > 0.9) brightBack++;
    }
  }
  assert.ok(brightBack > 15, `expected glow ball dots to shine from behind, got ${brightBack}`);

  // Control: without the blocking wall, the glow ball shines right at the front.
  const openLamp = draw.fromBlocks({
    name: 'Lamp and post',
    turn: 'spin',
    parts: [
      { s: 'box', at: [-6, 0, 0], size: [1, 1, 1], tone: 'dark' },
      { s: 'ball', at: [0, 0, 0], size: [2, 2, 2], tone: 'glow' },
    ],
  });
  assert.ok(openLamp);
  const brightOpen = openLamp.dots.filter((d) => d.a > 0.9).length;
  assert.ok(brightOpen > 100, `expected open glow ball to shine, got ${brightOpen}`);
});

test('hostile inputs (huge numbers, NaN, __proto__, 10,000 blocks, deep nesting, unknown fields) fail fast with null', () => {
  const validBall = { s: 'ball', at: [0, 0, 0], size: [2, 2, 2] };
  const validPair = [validBall, { s: 'box', at: [2, 0, 0], size: [2, 2, 2] }];
  const withPart = (bad) => ({ name: 'x', turn: 'sway', parts: [validBall, bad] });

  const mustNull = [
    ['null', null],
    ['undefined', undefined],
    ['string', '{"parts":[]}'],
    ['array', []],
    ['one block', { turn: 'sway', parts: [validBall] }],
    ['fifteen blocks', { turn: 'sway', parts: Array.from({ length: 15 }, () => validBall) }],
    ['huge number', withPart({ s: 'ball', at: [1e9, 0, 0], size: [2, 2, 2] })],
    ['max value', withPart({ s: 'ball', at: [Number.MAX_VALUE, 0, 0], size: [2, 2, 2] })],
    ['negative huge', withPart({ s: 'box', at: [0, -1e308, 0], size: [2, 2, 2] })],
    ['NaN', withPart({ s: 'ball', at: [NaN, 0, 0], size: [2, 2, 2] })],
    ['Infinity', withPart({ s: 'ball', at: [0, Infinity, 0], size: [2, 2, 2] })],
    ['-Infinity', withPart({ s: 'box', at: [0, 0, 0], size: [2, 2, 2], lean: -Infinity })],
    ['numeric string', withPart({ s: 'ball', at: ['0', 0, 0], size: [2, 2, 2] })],
    ['valueOf trap', withPart({ s: 'ball', at: [{ valueOf: () => 0 }, 0, 0], size: [2, 2, 2] })],
    ['zero-length tube', withPart({ s: 'tube', from: [1, 1, 1], to: [1, 1, 1], r: [1, 1] })],
    ['bad tone prototype key', withPart({ s: 'ball', at: [0, 0, 0], size: [2, 2, 2], tone: '__proto__' })],
    ['bad tone constructor', withPart({ s: 'ball', at: [0, 0, 0], size: [2, 2, 2], tone: 'constructor' })],
    ['bad face toString', withPart({ s: 'ring', at: [0, 0, 0], r: [1, 0.3], face: 'toString' })],
    ['bad turn value', { turn: 'constructor', parts: validPair }],
    ['name too long', { name: 'a'.repeat(61), turn: 'sway', parts: validPair }],
    ['name not string', { name: 42, turn: 'sway', parts: validPair }],
    ['proto own key on root', JSON.parse('{"__proto__":{"polluted":1},"turn":"sway","parts":[{"s":"ball","at":[0,0,0],"size":[2,2,2]},{"s":"box","at":[2,0,0],"size":[2,2,2]}]}')],
    ['proto own key on part', { turn: 'sway', parts: [validBall, JSON.parse('{"__proto__":{"polluted":1},"s":"ball","at":[0,0,0],"size":[2,2,2]}')] }],
    ['constructor own key', { constructor: 'bad', turn: 'sway', parts: validPair }],
    ['prototype own key', { prototype: {}, turn: 'sway', parts: validPair }],
    ['inherited fields', Object.create({ turn: 'sway', parts: validPair })],
    ['sparse parts', { turn: 'sway', parts: Object.assign(new Array(3), { 0: validBall, 2: validBall }) }],
    ['sparse vec', withPart({ s: 'ball', at: Object.assign(new Array(3), { 0: 0, 2: 0 }), size: [2, 2, 2] })],
    ['ten thousand blocks', { turn: 'sway', parts: Array.from({ length: 10000 }, () => validBall) }],
  ];

  // Deep nesting (5,000 levels) must fail without stack overflow.
  let deep = 1;
  for (let i = 0; i < 5000; i++) deep = { a: deep };
  mustNull.push(['deep object', deep]);
  let deepArr = [1];
  for (let i = 0; i < 5000; i++) deepArr = [deepArr];
  mustNull.push(['deep array in parts', { turn: 'sway', parts: [validBall, { s: 'ball', at: deepArr, size: [2, 2, 2] }] }]);

  for (const [label, bad] of mustNull) {
    const start = process.hrtime.bigint();
    assert.equal(draw.readBlocks(bad), null, `${label}: readBlocks`);
    assert.equal(draw.fromBlocks(bad), null, `${label}: fromBlocks`);
    const ms = Number(process.hrtime.bigint() - start) / 1e6;
    assert.ok(ms < 50, `${label}: took ${ms.toFixed(1)} ms`);
  }
  assert.equal(({}).polluted, undefined, 'prototype must not be polluted');

  // Unknown fields are dropped instead of kept.
  const checked = draw.readBlocks({
    name: 'Extra test',
    turn: 'spin',
    extra: 'drop me',
    parts: [
      { ...validBall, script: 'ignore' },
      { s: 'box', at: [2, 0, 0], size: [2, 2, 2], html: '<b>x</b>' },
    ],
  });
  assert.ok(checked);
  assert.equal('extra' in checked, false);
  assert.equal('script' in checked.parts[0], false);
  assert.equal('html' in checked.parts[1], false);
  assert.equal(checked.turn, 'spin');
  assert.equal(checked.parts[0].tone, 'light');
  assert.equal(checked.parts[1].lean, 0);
});

test('toPlaces builds 1,600 finite dots, hides lines behind solid shapes, and refuses bad input quickly', () => {
  const pic = draw.toPlaces(HOUSE);
  assertInFrame(pic, 'house');
  const { e, run } = makeEngine();
  e.show(pic);
  run(4);
  assert.ok(e.check().pass, JSON.stringify(e.check()));

  // A solid square drawn after a horizontal line hides the line points inside it.
  const covered = draw.toPlaces({
    name: 'Covered line',
    parts: [
      { p: [[-60, 0], [60, 0]] },
      { p: [[-20, -20], [20, -20], [20, 20], [-20, 20]], close: true, solid: true, fill: 0 },
    ],
  });
  assert.ok(covered && parts.sound(covered));
  const insideLine = covered.dots.filter((d) => Math.abs(d.v) < 0.01 && Math.abs(d.u) < 0.45 && d.s >= 1.74);
  assert.equal(insideLine.length, 0, 'outline points behind the solid square should be removed');

  // Strict validation on outlines.
  const badOutlines = [
    null,
    { parts: [] },
    { parts: [{ p: [[0, 0]] }] },
    { parts: [{ p: [[NaN, 0], [10, 0]] }] },
    { parts: [{ p: [[1e9, 0], [10, 0]] }] },
    { parts: [{ p: [[0, 0], [10, 0]], move: '__proto__' }] },
    { parts: [{ p: [[0, 0], [10, 0]], solid: 'yes' }] },
    { parts: Array.from({ length: 10000 }, () => ({ p: [[0, 0], [10, 0]] })) },
    JSON.parse('{"__proto__":{"polluted":1},"parts":[{"p":[[0,0],[10,0]]}]}'),
  ];
  for (const bad of badOutlines) {
    const start = process.hrtime.bigint();
    assert.equal(draw.readDrawing(bad), null);
    assert.equal(draw.toPlaces(bad), null);
    assert.ok(Number(process.hrtime.bigint() - start) / 1e6 < 50);
  }
  assert.equal(({}).polluted, undefined);
});

test('draw.ts stays pure: no DOM, canvas, fetch, eval or prompt texts', () => {
  const src = read('lib/dots/draw.ts');
  for (const banned of ['document', 'window', 'getContext', 'fetch(', 'eval(', 'new Function', 'innerHTML', 'dangerouslySetInnerHTML', 'fromImage', 'PROMPT', 'SMALL', 'SCHEMA']) {
    assert.equal(src.includes(banned), false, `draw.ts must not mention ${banned}`);
  }
  assert.match(src, /from '\.\/pictures'/);
});
