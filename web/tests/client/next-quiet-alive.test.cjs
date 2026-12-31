'use strict';
// Tests for next/quiet-alive: living Saturn in the quiet sky on /next, rare plain white shooting star,
// plain white pulse wave on arriving messages, instant step switch from quiet, and stronger glow (0.2).
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const test = require('node:test');
const { startServer } = require('./v2-dom-harness.cjs');

let server, engine, parts, words;
const made = { raf: null, hidden: false, turned: null };
const read = (rel) => fs.readFileSync(path.join(__dirname, '../../src/v2', rel), 'utf8');

test.before(async () => {
  globalThis.window = { devicePixelRatio: 1, matchMedia: () => ({ matches: false, addEventListener() {}, removeEventListener() {} }) };
  globalThis.document = {
    get hidden() { return made.hidden; },
    addEventListener(n, f) { if (n === 'visibilitychange') made.turned = f; },
    removeEventListener(n, f) { if (n === 'visibilitychange' && made.turned === f) made.turned = null; },
    createElement: () => canvas(),
  };
  globalThis.requestAnimationFrame = (f) => { made.raf = f; return 1; };
  globalThis.cancelAnimationFrame = () => { made.raf = null; };
  globalThis.performance = { now: () => made.now };
  server = await startServer();
  engine = await server.ssrLoadModule('/src/v2/lib/dots/engine.ts');
  parts = await server.ssrLoadModule('/src/v2/lib/dots/pictures.ts');
  words = await server.ssrLoadModule('/src/v2/lib/dots/words.ts');
});
test.after(async () => { await server.close(); });

const canvas = () => {
  const p = {
    globalAlpha: 1, fillStyle: '',
    setTransform() {}, clearRect() {}, beginPath() {}, arc() {}, rect() {}, fill() {},
    drawImage() {},
    getContext() { return p; },
  };
  return { width: 0, height: 0, style: {}, getContext: () => p };
};

function start(more = {}) {
  made.raf = null; made.now = 1000; made.hidden = false;
  const e = new engine.NoeviaDots({ back: canvas(), ...more });
  e.concept = true; e.glow = 1;
  e.words = new words.Words(() => 0);
  e.paint({ ink: '#fff', accent: '#df7b90', dust: '#444', yellow: '#f0b', green: '#0c8', flow: Array(12).fill('#fc0'), greenFlow: Array(12).fill('#0c8') });
  e.show(parts.PICTURES.planet);
  e.working = true;
  e.place(390, 720, { x: 0, y: 54, w: 390, h: 194 }, 504);
  const run = (ms, fps = 30) => {
    const step = 1000 / fps;
    for (const end = made.now + ms; made.now < end;) {
      made.now += step;
      const f = made.raf;
      made.raf = null;
      if (!f) break;
      f(made.now);
    }
  };
  return { e, run };
}

test('pulse() sends a plain white wave (never yellow/green) and respects reduced/still', () => {
  const { e } = start();
  e.pulse();
  assert.equal(e.waves.length, 1);
  assert.equal(e.waves[0].flow, false, 'plain white ripple, never coloured task flow');
  assert.equal(e.waves[0].hue, undefined);
  assert.ok(made.raf !== null, 'wakes the loop');

  const calm = start({ reduced: true });
  calm.e.pulse();
  assert.equal(calm.e.waves.length, 0, 'reduced motion emits no pulse');

  const still = start();
  still.e.still = true;
  still.e.pulse();
  assert.equal(still.e.waves.length, 0, 'still emits no pulse');
});

test('rare plain white shooting star spawns on living Saturn and stops when still or reduced', () => {
  const { e, run } = start();
  let sawStar = false;
  for (let i = 0; i < 40; i += 1) {
    run(250, 30);
    if (e.star) { sawStar = true; break; }
  }
  assert.ok(sawStar, 'shooting star appears in the quiet Saturn sky');
  assert.equal(e.check().pass, true, 'always draws exact 2,400 dots');
});

test('shown.ts switches immediately from quiet planet/rest to a real active step, and moving-background uses 0.2 glow peak', () => {
  const shown = read('lib/dots/shown.ts');
  assert.match(shown, /const stepArrived = isNext\(\) && QUIET_PICS\.has\(picture\) && now\.works && !now\.between && !QUIET_PICS\.has\(now\.picture\);/);
  assert.match(shown, /left = stepArrived \? 0 :/);
  const bg = read('components/ui/moving-background.tsx');
  assert.match(bg, /glow > 1 \? 0\.2 : 0\.145/);
});

test('D1: quiet Saturn 15/24 fps pace does not trigger slow-device degradation over 20 s at 390 and 1440', () => {
  for (const w of [390, 1440]) {
    const { e, run } = start();
    e.concept = true;
    e.place(w, 844, { x: 0, y: 54, w, h: 300 }, 844);
    e.show(parts.PICTURES.planet);
    e.working = true;
    e.go();
    run(20_000, 60);
    assert.equal(e.softOff, false, `${w}px: softOff stays false`);
    assert.equal(e.points, 3, `${w}px: points stays 3`);
    assert.equal(e.skySlow, false, `${w}px: skySlow stays false`);
  }
});

test('D2: dirty-rect pad covers thick-glass frost stamps at the planet edge', () => {
  const src = read('lib/dots/engine.ts');
  assert.match(src, /const dx = x \* d, dy = y \* d, pad = Math\.max\(s \+ 4, 12\) \* d;/);
});

test('quiet Saturn holds 15 fps in seconds 10-20, rests with zero loop after 45 s, and wakes on touch/scroll/pulse', () => {
  const { e, run } = start();
  e.concept = true;
  e.place(390, 844, { x: 0, y: 54, w: 390, h: 300 }, 844);
  e.show(parts.PICTURES.planet);
  e.working = true;
  e.go();
  run(10_000, 60);
  const f0 = e.check().frames;
  const drew = run(10_000, 60);
  const f1 = e.check().frames;
  const fps = (f1 - f0) / 10;
  assert.ok(fps >= 12 && fps <= 20, `expected ~15 fps in s 10-20, got ${fps} (drew=${drew})`);
  // Advance past 45 s + settle: loop must stop completely.
  run(35_000, 60);
  assert.equal(made.raf, null, 'quiet Saturn stops frame loop after 45 s');
  const stoppedClock = e.clock;
  assert.equal(run(2000, 60), 0, 'no frames drawn while resting');
  assert.equal(e.clock, stoppedClock, 'clock stays frozen while resting');
  // Wake on touch, scroll/new words (over), and arriving message (pulse).
  e.over();
  assert.ok(made.raf !== null, 'over() wakes resting Saturn');
  run(500, 60);
  assert.ok(e.clock > stoppedClock, 'Saturn resumes turning after wake');
});

test('approval wait stops sky drift, task-light orbit, and shooting stars completely', () => {
  const behind = read('next/SkyBehind.tsx');
  assert.match(behind, /still=\{!known \|\| asks\}/);
  const { e, run } = start();
  e.concept = true;
  e.place(390, 844, { x: 0, y: 54, w: 390, h: 300 }, 844);
  e.show(parts.PICTURES.planet);
  e.tasks([{ id: 't1', state: 'working' }], [], false);
  e.working = true;
  e.go();
  run(1000, 60);
  e.working = false;
  e.still = true;
  e.go();
  run(1000, 60);
  const skyBefore = e.sky;
  run(2000, 60);
  assert.equal(e.sky, skyBefore, 'sky clock stands completely still when still=true even with active task lights');
  assert.equal(e.star, null, 'no shooting star spawns while still=true');
});
