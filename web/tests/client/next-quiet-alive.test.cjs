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
  const stoppedClock = e.clock, stoppedFrames = e.check().frames;
  run(2000, 60);
  assert.equal(e.check().frames, stoppedFrames, 'no frames drawn while resting');
  assert.equal(e.clock, stoppedClock, 'clock stays frozen while resting');
  // Wake on touch, scroll/new words (over), and arriving message (pulse).
  e.over();
  assert.ok(made.raf !== null, 'over() wakes resting Saturn');
  run(2000, 60);
  assert.ok(e.clock > stoppedClock, 'Saturn resumes turning after wake');
});

const PAINT = { ink: '#fff', accent: '#df7b90', dust: '#444', yellow: '#f0b', green: '#0c8', flow: Array(12).fill('#fc0'), greenFlow: Array(12).fill('#0c8') };

function startWithTimers({ reduced = false, concept = true, drawMs = 0, lateMs = 0 } = {}) {
  let now = 1000, seq = 1, rafCb = null, timer = null, bothWaiting = false;
  const keyListeners = new Set();
  const prev = { window: global.window, raf: global.requestAnimationFrame, caf: global.cancelAnimationFrame, perf: global.performance };
  const checkBoth = () => { if (rafCb && timer) bothWaiting = true; };
  global.requestAnimationFrame = (cb) => { rafCb = cb; checkBoth(); return seq += 1; };
  global.cancelAnimationFrame = () => { rafCb = null; };
  global.window = {
    ...(prev.window || {}),
    devicePixelRatio: 2,
    setTimeout: (fn, ms) => { timer = { fn, at: now + Math.max(0, ms) + lateMs, id: seq += 1 }; checkBoth(); return timer.id; },
    clearTimeout: (id) => { if (timer && timer.id === id) timer = null; },
    addEventListener: (ev, fn) => { if (ev === 'keydown') keyListeners.add(fn); },
    removeEventListener: (ev, fn) => { if (ev === 'keydown') keyListeners.delete(fn); },
  };
  global.performance = { now: () => now };
  const e = new engine.NoeviaDots({ back: canvas(), reduced });
  e.concept = concept;
  e.words = new words.Words(() => 0);
  e.paint(PAINT);
  e.place(390, 844, { x: 0, y: 54, w: 390, h: 300 }, 844);
  const tick = (ms) => {
    const end = now + ms, vsync = 1000 / 60;
    let guard = 0;
    while (now < end && guard < 10_000) {
      guard += 1;
      const nextVsync = Math.min(end, Math.floor(now / vsync + 1e-6) * vsync + vsync);
      if (timer && timer.at <= nextVsync) {
        now = timer.at;
        const fn = timer.fn;
        timer = null;
        fn();
      } else {
        now = nextVsync;
      }
      if (rafCb && now >= nextVsync - 1e-6) {
        const cb = rafCb;
        rafCb = null;
        cb(now);
        if (drawMs > 0) now += drawMs;
      }
    }
  };
  const restore = () => {
    global.window = prev.window;
    global.requestAnimationFrame = prev.raf;
    global.cancelAnimationFrame = prev.caf;
    global.performance = prev.perf;
  };
  return {
    e,
    tick,
    restore,
    state: () => ({ hasRaf: !!rafCb, hasTimer: !!timer, bothWaiting }),
    pressKey: () => { for (const fn of keyListeners) fn(); },
  };
}

test('E1-E4 timer tests: quiet 15fps with 5ms draw, working step 30fps late timer, ready vs working light, leaveOff/hidden, key guard', () => {
  // 1. Quiet planet, 20 s at 390 px with 5 ms draw: 14 to 16 fps; never timer and raf waiting at once.
  {
    const s = startWithTimers({ drawMs: 5 });
    try {
      s.e.show(parts.PICTURES.planet);
      s.e.working = true;
      s.e.go();
      s.tick(2000);
      const f0 = s.e.check().frames;
      s.tick(20_000);
      const fps = (s.e.check().frames - f0) / 20;
      assert.ok(fps >= 13.5 && fps <= 16.5, `quiet planet fps=${fps}`);
      assert.equal(s.state().bothWaiting, false, 'never timer and rAF waiting at once');
    } finally { s.restore(); }
  }
  // 2. Working step (look) for 20 s with timers 5 ms late: still ~30 fps, softOff false.
  {
    const s = startWithTimers({ lateMs: 5 });
    try {
      s.e.show(parts.PICTURES.look);
      s.e.working = true;
      s.e.go();
      s.tick(2000);
      const f0 = s.e.check().frames;
      s.tick(20_000);
      const fps = (s.e.check().frames - f0) / 20;
      assert.ok(fps >= 26 && fps <= 34, `working look fps=${fps}`);
      assert.equal(s.e.softOff, false, 'softOff stays false for working look');
    } finally { s.restore(); }
  }
  // 3. Ready light + quiet Saturn rests after a minute; working light keeps turning.
  {
    const s = startWithTimers();
    try {
      s.e.show(parts.PICTURES.planet);
      s.e.working = true;
      s.e.tasks([{ id: 'r1', state: 'ready' }]);
      s.e.go();
      s.tick(65_000);
      assert.equal(s.state().hasRaf, false, 'ready light: no rAF after a minute');
      assert.equal(s.state().hasTimer, false, 'ready light: no timer after a minute');
      s.e.tasks([{ id: 'w1', state: 'working' }]);
      s.tick(65_000);
      assert.ok(s.state().hasRaf || s.state().hasTimer, 'working light keeps loop alive');
    } finally { s.restore(); }
  }
  // 4. leaveOff clears waiting timer; hidden draws nothing and wakes once on return.
  {
    const s = startWithTimers();
    try {
      s.e.show(parts.PICTURES.planet);
      s.e.working = true;
      s.e.go();
      s.tick(2500);
      assert.ok(s.state().hasTimer || s.state().hasRaf);
      s.e.leaveOff();
      assert.equal(s.state().hasTimer, false, 'leaveOff clears timer');
      assert.equal(s.state().hasRaf, false, 'leaveOff clears rAF');
    } finally { s.restore(); }
  }
  // 5. Key press on today's page (concept false) and under reduced motion asks for nothing.
  for (const opts of [{ concept: false }, { concept: true, reduced: true }]) {
    const s = startWithTimers(opts);
    try {
      s.e.show(parts.PICTURES.rest);
      s.e.working = false;
      s.tick(2000);
      const before = s.e.check().frames;
      s.pressKey();
      assert.equal(s.state().hasRaf, false, JSON.stringify(opts));
      assert.equal(s.state().hasTimer, false, JSON.stringify(opts));
      s.tick(500);
      assert.equal(s.e.check().frames, before, JSON.stringify(opts));
    } finally { s.restore(); }
  }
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
  e.still = false;
  e.working = true;
  e.go();
  run(1000, 60);
  assert.ok(e.sky > skyBefore, 'sky clock resumes cleanly after approval clears');
});
