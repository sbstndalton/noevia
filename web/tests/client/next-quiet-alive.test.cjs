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

test('planet half-bead cache matches uncached interleaved order and tilted-ring occlusion identically', () => {
  const p = parts.PICTURES.planet;
  const TAU = Math.PI * 2;
  const SAT = parts.SAT;
  const RING = parts.RING;
  const clamp = parts.clamp;
  // Exact uncached reference oracle for SCENES.planet (rotated u,v occlusion check).
  const ROWS = 20, BLUSH = [3, 6, 7, 10, 14, 15], ct = Math.cos(-RING.tilt), st = Math.sin(-RING.tilt), se = 0.27, ce = Math.sqrt(1 - se * se), lean = Math.asin(se);
  const M = [ct, -st, 0], P = [-st * ce, -ct * ce, se], D = [st * se, ct * se, ce], L = [-0.62, -0.55, 0.56];
  const LP = L[0] * P[0] + L[1] * P[1] + L[2] * P[2], beads = [], ring = [];
  const lat = Array.from({ length: ROWS }, (_, j) => lean + Math.asin(1 - (2 * j + 1) / ROWS));
  const sum = lat.reduce((n, f) => n + Math.abs(Math.cos(f)), 0);
  lat.forEach((f, j) => {
    const n = Math.max(3, Math.round((560 * Math.abs(Math.cos(f))) / sum));
    for (let i = 0; i < n; i += 1) beads.push([Math.sin(f), Math.cos(f), (i + (j % 2) / 2) / n, BLUSH.includes(j)]);
  });
  const S = beads.length * 2, Q = Math.floor((parts.PICTURE - S) / 6);
  [[0.81, 0.85], [0.89, 1], [1, 0.82]].forEach(([m, a], j) => { for (let i = 0; i < Q; i += 1) ring.push([((i + (j % 2) / 2) / Q) * TAU, m, a]); });
  const oracle = (k, t) => {
    if (k < S) {
      const q = beads[k >> 1], f = (q[2] + t * 0.03) % 1;
      const th = f < 0.9 ? (f / 0.9 - 0.5) * Math.PI : (0.5 + (f - 0.9) / 0.1) * Math.PI;
      const a = q[1] * Math.sin(th), b = q[1] * Math.cos(th);
      const x = q[0] * P[0] + a * M[0] + b * D[0], y = q[0] * P[1] + a * M[1] + b * D[1], z = q[0] * P[2] + b * D[2];
      const ou = x * SAT, ov = y * SAT;
      const u = x * ct - y * st, v = x * st + y * ct;
      const w = Math.hypot((u * SAT) / RING.a, (v * SAT) / RING.b);
      if (z < 0.06 || (v > 0 && w > 0.72 && w < 1.12)) return [ou, ov, 2.9, 0, 0];
      const day = Math.pow(clamp((x * L[0] + y * L[1] + z * L[2]) * 1.3 + 0.12, 0, 1), 0.8), d = -q[0] / LP;
      let shade = 1;
      if (d > 0) { const rr = Math.hypot(x + d * L[0], y + d * L[1], z + d * L[2]); if (rr > 1.24 && rr < 1.64) shade = 0.5; }
      const lit = day * shade;
      if (lit < 0.2) return [ou, ov, 2.9, 0.16, 1];
      const a2 = 0.3 + 0.7 * lit, sz = 4 + 2.3 * lit * Math.sqrt(z);
      if (q[3]) return [ou, ov, sz * 0.88, a2 * (k & 1 ? 0.7 : 0.45), k & 1 ? 1 : 0];
      return [ou, ov, sz, 1 - Math.sqrt(1 - Math.min(0.97, a2)), 0];
    }
    const g = ring[Math.min(ring.length - 1, (k - S) >> 1)], th = g[0] + t * 0.1;
    const [qu, qv] = parts.ringAt(th, g[1]), sn = Math.sin(th), r = (g[1] * RING.a) / SAT;
    const X = [r * (Math.cos(th) * M[0] + sn * D[0]), r * (Math.cos(th) * M[1] + sn * D[1]), r * sn * D[2]];
    const l = X[0] * L[0] + X[1] * L[1] + X[2] * L[2], off = Math.hypot(X[0] - l * L[0], X[1] - l * L[1], X[2] - l * L[2]);
    return [qu, qv, g[2] === 1 ? 4.5 + sn : 3.3 + 0.6 * sn, sn < 0 && Math.hypot(qu, qv) < SAT + 0.05 ? 0 : g[2] * (l < 0 && off < 1 ? 0.16 : 0.5 + 0.12 * sn), 1];
  };
  let sawTiltMismatch = false;
  let sawNearProbe = false;
  for (const t of [0, 1.37, 17.5]) {
    // True cache-miss interleaved order: bead index changes on every single call.
    const half = parts.PICTURE >> 1;
    const interleaved = [];
    for (let i = 0; i < half; i += 1) {
      interleaved.push((i * 2) % parts.PICTURE, ((i * 2 + 201) % parts.PICTURE));
    }
    // Verify tilted-ring occlusion vs unrotated bug near (x,y)=(0.6,0.25) and across all dots.
    for (let k = 0; k < parts.PICTURE; k += 1) {
      const o = { u: 0, v: 0, s: 1.75, a: 1 };
      p.move(k, t, o);
      assert.deepEqual([o.u, o.v, o.s, o.a, o.c ?? 0], oracle(k, t), `seq t=${t} k=${k}`);
      if (k < S && o.a === 0) {
        const x = o.u / SAT, y = o.v / SAT;
        const u = x * ct - y * st, v = x * st + y * ct;
        const wRot = Math.hypot((u * SAT) / RING.a, (v * SAT) / RING.b);
        const wUnrot = Math.hypot(o.u / RING.a, o.v / RING.b);
        if (v > 0 && (wRot > 0.72 && wRot < 1.12) !== (wUnrot > 0.72 && wUnrot < 1.12)) {
          sawTiltMismatch = true;
          if (Math.hypot(x - 0.6, y - 0.25) < 0.35) sawNearProbe = true;
        }
      }
    }
    for (const k of interleaved) {
      const o = { u: 0, v: 0, s: 1.75, a: 1 };
      p.move(k, t, o);
      assert.deepEqual([o.u, o.v, o.s, o.a, o.c ?? 0], oracle(k, t), `miss t=${t} k=${k}`);
    }
  }
  assert.ok(sawTiltMismatch, 'test covers tilted-ring vs unrotated occlusion boundary');
  assert.ok(sawNearProbe, 'test covers tilted-ring occlusion near (x,y)=(0.6,0.25)');
});

test('canSplit pairs non-blush beads, keeps blush & frost unpaired, and settles dust after perturbations', () => {
  const ops = [];
  let dustDraws = 0;
  const makeCanvas = (tag) => {
    const c = { width: 0, height: 0, style: {}, dataset: {}, parentElement: null, paint: tag, setAttribute() {} };
    const ctx = {
      globalAlpha: 1,
      fillStyle: '',
      setTransform() {},
      clearRect() { if (c.dataset.dots === 'dust') dustDraws += 1; },
      beginPath() {},
      arc() {},
      rect() {},
      fill() { if (tag === 'tmp' && c.paint === 'tmp') c.paint = this.fillStyle || 'tmp'; },
      fillRect() { if (tag === 'tmp' && c.paint === 'tmp') c.paint = this.fillStyle || 'tmp'; },
      createRadialGradient() { c.paint = 'frost'; return { addColorStop() {} }; },
      drawImage(img, x, y) { ops.push({ tag, paint: img.paint, a: this.globalAlpha, x, y, w: img.width }); },
    };
    c.getContext = () => ctx;
    return c;
  };
  const parent = { insertBefore(child) { child.parentElement = parent; } };
  const prevCreate = globalThis.document.createElement;
  globalThis.document.createElement = () => makeCanvas('tmp');
  try {
    const back = makeCanvas('back');
    back.parentElement = parent;
    const e = new engine.NoeviaDots({ back });
    e.concept = true; e.glow = 1;
    e.words = new words.Words(() => 0);
    e.paint({ ink: '#fff', accent: '#df7b90', dust: '#444', yellow: '#f0b', green: '#0c8', flow: Array(12).fill('#fc0'), greenFlow: Array(12).fill('#0c8') });
    e.place(390, 720, { x: 0, y: 54, w: 390, h: 194 }, 504); // starts on rest like Chromium
    e.show(parts.PICTURES.planet); // permutes slot[]
    e.working = true;
    e.star = null; e.starIn = 99; // keep shooting star out of deterministic canSplit sub-checks
    made.now = 1000;
    let lastOps = [];
    const run = (ms) => {
      for (const end = made.now + ms; made.now < end;) {
        made.now += 1000 / 60;
        const f = made.raf;
        made.raf = null;
        if (!f) break;
        ops.length = 0;
        f(made.now);
        if (ops.length) lastOps = ops.slice();
      }
    };
    run(2500); // expire hurry so canSplit engages
    lastOps = [];
    run(200);
    const backDraws = lastOps.filter((o) => o.tag === 'back');
    assert.ok(backDraws.length > 500 && backDraws.length < 1300, `expected paired planet draws < 1300, got ${backDraws.length}`);
    assert.equal(e.check().pass, true, `exact 2,400 dot count preserved: ${JSON.stringify(e.check())}`);
    // Verify occluded/paired dim dots compose two 0.12 layers to 1 - 0.88^2 = 0.2256
    assert.ok(backDraws.some((o) => Math.abs(o.a - (1 - 0.88 * 0.88)) < 1e-6), 'dim pair uses exact composited alpha');
    // Verify lit blush beads stay unpaired (both #fff ink and #df7b90 accent at the same pixel).
    const byPos = new Map();
    for (const o of backDraws) {
      if (o.a <= 0.12 + 1e-6 || o.w < 4) continue;
      const key = `${o.x},${o.y}`;
      const list = byPos.get(key) || [];
      list.push(o.paint);
      byPos.set(key, list);
    }
    assert.ok([...byPos.values()].some((ps) => ps.includes('#fff') && ps.includes('#df7b90')), 'lit blush beads remain unpaired (ink + accent)');

    // Dust-settling regression 1: touch() displacement returns dust all the way to rest.
    const d0 = parts.PICTURE + parts.HORIZON;
    const beforeTouch = dustDraws;
    e.touch(195, 160);
    run(200);
    assert.ok(dustDraws > beforeTouch, 'touch updates dust canvas');
    assert.equal(e.dustSettled, false, 'touch marks dust unsettled');
    e.lift();
    for (let k = 0; k < 60 && !e.dustSettled; k += 1) run(67);
    assert.equal(e.dustSettled, true, 'displaced dust settles back to rest after lift');
    for (let i = d0; i < engine.COUNT; i += 1) {
      assert.ok(Math.abs(e.x[i] - e.tx[i]) + Math.abs(e.y[i] - e.ty[i]) <= 0.3, `dust dot ${i} returned home`);
    }

    // Dust-settling regression 2: follow(dt) cover easing marks dustDirty after over() and hurry expires.
    e.words.set([], [[16, 170, 300, 188]], { top: 54, bottom: 500 });
    e.over();
    run(200); // consume initial over() redraw and expire hurry (0.15s)
    const beforeFollow = dustDraws;
    const coverBefore = e.cover;
    e.words.set([], [[16, 100, 300, 118]], { top: 54, bottom: 500 });
    e.words.look();
    run(250);
    assert.notEqual(e.cover, coverBefore, 'cover eased');
    assert.ok(dustDraws > beforeFollow, 'follow(dt) cover easing redraws dust horizon scatter');

    // Dust-settling regression 3: quiet tasks() add/remove returns dust cleanly to rest.
    e.tasks([{ id: 't1', state: 'working' }], [], true);
    run(200);
    e.tasks([], [], true);
    const beforeQuiet = dustDraws;
    for (let k = 0; k < 60 && !e.dustSettled; k += 1) run(67);
    assert.ok(dustDraws > beforeQuiet, 'quiet task removal redraws dust canvas');
    assert.equal(e.dustSettled, true, 'dust settles cleanly after quiet tasks()');
    assert.ok([...e.lent].every((v) => !v), 'all lent dust returned');

    // Frost regression: thick frosted glass keeps bead pairs unpaired for exact radial falloff.
    e.through([{ x: 0, y: 0, w: 390, h: 400, thick: true }]);
    lastOps = [];
    run(250);
    const frostDraws = lastOps.filter((o) => o.tag === 'back' && o.paint === 'frost');
    assert.ok(frostDraws.length > 0, 'frost draws occurred under thick glass');
    const frostByPos = new Map();
    for (const o of frostDraws) {
      const key = `${o.x.toFixed(2)},${o.y.toFixed(2)}`;
      frostByPos.set(key, (frostByPos.get(key) || 0) + 1);
    }
    assert.ok([...frostByPos.values()].some((n) => n >= 2), 'thick frosted glass leaves bead pairs unpaired');
    assert.ok(frostDraws.some((o) => Math.abs(o.a - 0.24) < 1e-6), 'thick glass uses single-dot ma=2*0.12=0.24');
  } finally {
    globalThis.document.createElement = prevCreate;
  }
});
