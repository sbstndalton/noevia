'use strict';
// Verification tests for Fast-Lane E (L27 sweep continuity on resize/finger-lift,
// L44 0.7s/0.9s rest fades & 0.115 dark-only glow peak, L50 Saturn working moon,
// and public NoeviaDots.dispose()).
const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const { createServer } = require('./vite-ssr-server.cjs');

const WEB_ROOT = path.resolve(__dirname, '..', '..');
const PKG_ROOT = path.resolve(__dirname, '..', '..', '..', 'packages', 'noevia-look');
const WEB_DOTS = path.join(WEB_ROOT, 'src', 'v2', 'lib', 'dots');
const PKG_DOTS = path.join(PKG_ROOT, 'src', 'dots');

const PAINT = {
  ink: '#f7f2f3',
  accent: '#df7b90',
  dust: '#8f7d82',
  yellow: '#f0b429',
  green: '#3dd68c',
  flow: Array.from({ length: 12 }, (_, i) => `flow${i}`),
  greenFlow: Array.from({ length: 12 }, (_, i) => `gflow${i}`),
};

function makeHarness() {
  let now = 1000;
  let seq = 1;
  const rafs = new Map();
  const timers = new Map();
  const docListeners = new Map();
  const winListeners = new Map();
  const state = { hidden: false, theme: 'dark', removedNodes: 0 };

  const makeCanvas = (tag = 'tmp') => {
    const c = {
      tag,
      width: 0,
      height: 0,
      style: {},
      dataset: {},
      parentElement: null,
      paint: tag,
      setAttribute() {},
      remove() {
        state.removedNodes += 1;
        this.parentElement = null;
      },
    };
    const ctx = {
      globalAlpha: 1,
      fillStyle: '',
      setTransform() {},
      clearRect() {},
      beginPath() {},
      arc() {},
      rect() {},
      fill() { if (tag === 'tmp' && c.paint === 'tmp') c.paint = this.fillStyle || 'tmp'; },
      fillRect() { if (tag === 'tmp' && c.paint === 'tmp') c.paint = this.fillStyle || 'tmp'; },
      createRadialGradient() { c.paint = 'frost'; return { addColorStop() {} }; },
      drawImage() {},
    };
    c.getContext = () => ctx;
    return c;
  };

  const prev = {};
  for (const k of ['document', 'window', 'requestAnimationFrame', 'cancelAnimationFrame', 'performance']) {
    prev[k] = Object.getOwnPropertyDescriptor(globalThis, k);
  }

  const addTo = (map, ev, fn) => {
    if (!map.has(ev)) map.set(ev, new Set());
    map.get(ev).add(fn);
  };
  const rmFrom = (map, ev, fn) => { map.get(ev)?.delete(fn); };

  globalThis.document = {
    get hidden() { return state.hidden; },
    documentElement: {
      getAttribute: (name) => (name === 'data-theme' ? state.theme : null),
      hasAttribute: () => false,
    },
    activeElement: null,
    elementFromPoint: () => null,
    addEventListener: (ev, fn) => addTo(docListeners, ev, fn),
    removeEventListener: (ev, fn) => rmFrom(docListeners, ev, fn),
    createElement: () => makeCanvas('tmp'),
  };
  globalThis.window = {
    devicePixelRatio: 2,
    addEventListener: (ev, fn) => addTo(winListeners, ev, fn),
    removeEventListener: (ev, fn) => rmFrom(winListeners, ev, fn),
    setTimeout: (fn, ms) => {
      const id = seq++;
      timers.set(id, { fn, at: now + Math.max(0, ms) });
      return id;
    },
    clearTimeout: (id) => { timers.delete(id); },
  };
  globalThis.requestAnimationFrame = (fn) => {
    const id = seq++;
    rafs.set(id, fn);
    return id;
  };
  globalThis.cancelAnimationFrame = (id) => { rafs.delete(id); };
  globalThis.performance = { now: () => now };

  const tick = (ms, fps = 60) => {
    const step = 1000 / fps;
    let frames = 0;
    const end = now + ms;
    while (now < end) {
      const nextNow = Math.min(end, now + step);
      for (const [id, t] of [...timers.entries()]) {
        if (t.at <= nextNow) {
          timers.delete(id);
          now = Math.max(now, t.at);
          t.fn();
        }
      }
      now = nextNow;
      if (rafs.size > 0) {
        const batch = [...rafs.entries()];
        rafs.clear();
        for (const [, fn] of batch) {
          fn(now);
          frames += 1;
        }
      } else if (timers.size === 0) {
        now = end;
        break;
      }
    }
    return frames;
  };

  const restore = () => {
    for (const [k, d] of Object.entries(prev)) {
      if (d) Object.defineProperty(globalThis, k, d);
      else delete globalThis[k];
    }
  };

  return {
    state,
    makeCanvas,
    tick,
    restore,
    now: () => now,
    setNow: (v) => { now = v; },
    rafs,
    timers,
    docListeners,
    winListeners,
  };
}

const wrapAngleDiff = (a, b) => {
  let d = a - b;
  while (d > Math.PI) d -= Math.PI * 2;
  while (d < -Math.PI) d += Math.PI * 2;
  return Math.abs(d);
};

let server;
let engine;
let pictures;
let glowMod;
let fingerMod;
let wordsMod;
let look;

test.before(async () => {
  server = await createServer({
    configFile: false,
    root: WEB_ROOT,
    server: { fs: { allow: [WEB_ROOT, PKG_ROOT] } },
    appType: 'custom',
    plugins: [(await import('@vitejs/plugin-react')).default()],
  });
  engine = await server.ssrLoadModule('/src/v2/lib/dots/engine.ts');
  pictures = await server.ssrLoadModule('/src/v2/lib/dots/pictures.ts');
  glowMod = await server.ssrLoadModule('/src/v2/lib/dots/glow.ts');
  fingerMod = await server.ssrLoadModule('/src/v2/lib/dots/finger.ts');
  wordsMod = await server.ssrLoadModule('/src/v2/lib/dots/words.ts');
  look = await server.ssrLoadModule(path.join(PKG_ROOT, 'src', 'index.ts'));
});

test.after(async () => {
  await server?.close();
});

test('parity: engine.ts, finger.ts, glow.ts, pictures.ts are 100% byte-identical between web/ and packages/noevia-look/', () => {
  for (const name of ['engine.ts', 'finger.ts', 'glow.ts', 'pictures.ts']) {
    const a = fs.readFileSync(path.join(WEB_DOTS, name));
    const b = fs.readFileSync(path.join(PKG_DOTS, name));
    assert.equal(Buffer.compare(a, b), 0, `${name} must stay byte-identical in @noevia/look`);
  }
  assert.equal(typeof engine.NoeviaDots.prototype.dispose, 'function');
  assert.equal(typeof look.NoeviaDots.prototype.dispose, 'function');
});

test('L27: portrait <-> landscape resize and phone turn preserve angular sweep phase (<= 0.05 rad) and in-flight sweep', () => {
  const h = makeHarness();
  try {
    const back = h.makeCanvas('back');
    const e = new engine.NoeviaDots({ back });
    e.concept = true;
    e.words = new wordsMod.Words(() => 0);
    e.paint(PAINT);
    e.show(pictures.PICTURES.planet);
    e.working = true;
    e.place(390, 844, { x: 0, y: 54, w: 390, h: 329 }, 844);
    h.tick(2200, 60);

    const sampleAngles = () => {
      const geo = e.geometry();
      const out = [];
      for (let i = 0; i < pictures.PICTURE; i += 7) {
        const dx = e.x[i] - geo.cx;
        const dy = e.y[i] - geo.cy;
        if (Math.hypot(dx, dy) > geo.R * 0.25) out.push([i, Math.atan2(dy, dx)]);
      }
      return out;
    };

    const viewports = [
      [844, 390, { x: 0, y: 40, w: 844, h: 170 }, 390],
      [390, 844, { x: 0, y: 54, w: 390, h: 329 }, 844],
      [1440, 900, { x: 236, y: 54, w: 884, h: 432 }, 900],
      [390, 844, { x: 0, y: 54, w: 390, h: 329 }, 844],
    ];

    for (const [W, H, stage, floor] of viewports) {
      const beforeClock = e.clock;
      const beforeSky = e.sky;
      const before = sampleAngles();
      e.place(W, H, stage, floor);
      const geo = e.geometry();
      let maxJump = 0;
      for (const [i, angBefore] of before) {
        const angAfter = Math.atan2(e.y[i] - geo.cy, e.x[i] - geo.cx);
        maxJump = Math.max(maxJump, wrapAngleDiff(angAfter, angBefore));
      }
      assert.ok(maxJump <= 0.05, `resize to ${W}x${H}: max angular jump ${maxJump.toFixed(4)} rad > 0.05 rad`);
      assert.equal(e.clock, beforeClock, `resize to ${W}x${H} preserves clock`);
      assert.equal(e.sky, beforeSky, `resize to ${W}x${H} preserves sky`);
      h.tick(300, 60);
      assert.ok(e.clock > beforeClock, `clock continues advancing after resize to ${W}x${H}`);
    }

    // Active show() morph sweep preserves wait[] stagger across resize without snapping or arc-whipping.
    e.show(pictures.PICTURES.code);
    h.tick(50, 60);
    const stillWaitingBefore = [...e.wait.slice(0, pictures.PICTURE)].filter((w) => w > 0.01).length;
    assert.ok(stillWaitingBefore > 50, `expected in-flight sweep dots waiting (${stillWaitingBefore})`);
    e.place(844, 390, { x: 0, y: 40, w: 844, h: 170 }, 390);
    const stillWaitingAfter = [...e.wait.slice(0, pictures.PICTURE)].filter((w) => w > 0.01).length;
    assert.equal(stillWaitingAfter, stillWaitingBefore, 'resize preserves in-flight sweep stagger');
    assert.equal(e.check().pass, true);
    e.dispose();
  } finally {
    h.restore();
  }
});

test('L27: finger lift returns dots smoothly without angular snap and reduced motion has 0 movement across resize/lift', () => {
  const h = makeHarness();
  try {
    const back = h.makeCanvas('back');
    const e = new engine.NoeviaDots({ back });
    e.concept = true;
    e.words = new wordsMod.Words(() => 0);
    e.paint(PAINT);
    e.show(pictures.PICTURES.planet);
    e.working = true;
    e.place(390, 844, { x: 0, y: 54, w: 390, h: 329 }, 844);
    h.tick(2000, 60);

    const geo = e.geometry();
    // Touch near left rim of planet, drag slightly, then lift.
    for (let k = 0; k < 6; k++) {
      e.touch(geo.cx - geo.R * 0.9 + k * 4, geo.cy + k * 2);
      h.tick(32, 60);
    }
    // Sample far-side dots (unaffected by local 58 px finger radius) across lift.
    const farBefore = [];
    for (let i = 0; i < pictures.PICTURE; i += 5) {
      if (e.x[i] > geo.cx + 30) farBefore.push([i, Math.atan2(e.y[i] - geo.cy, e.x[i] - geo.cx)]);
    }
    const clockAtLift = e.clock;
    e.lift();
    assert.equal(e.finger, null, 'lift clears finger immediately with no post-lift impulse');
    h.tick(34, 60);
    let maxFarJump = 0;
    for (const [i, ang] of farBefore) {
      const nextAng = Math.atan2(e.y[i] - geo.cy, e.x[i] - geo.cx);
      maxFarJump = Math.max(maxFarJump, wrapAngleDiff(nextAng, ang));
    }
    assert.ok(maxFarJump <= 0.05, `angular jump across finger lift ${maxFarJump.toFixed(4)} rad > 0.05 rad`);
    assert.ok(e.clock >= clockAtLift, 'planet sweep continues smoothly after lift');
    h.tick(1500, 60);
    assert.equal(e.check().pass, true);
    e.dispose();

    // Reduced motion: 0 animation frames across portrait <-> landscape resize and touch/lift.
    const rBack = h.makeCanvas('back');
    const r = new engine.NoeviaDots({ back: rBack, reduced: true });
    r.concept = true;
    r.words = new wordsMod.Words(() => 0);
    r.paint(PAINT);
    r.show(pictures.PICTURES.planet);
    r.working = true;
    r.place(390, 844, { x: 0, y: 54, w: 390, h: 329 }, 844);
    h.tick(200, 60);
    assert.equal(h.rafs.size, 0, 'reduced motion stops immediately');
    const rGeo0 = r.geometry();
    const rBefore = [];
    for (let i = 0; i < pictures.PICTURE; i += 11) {
      const dx = r.x[i] - rGeo0.cx;
      const dy = r.y[i] - rGeo0.cy;
      if (Math.hypot(dx, dy) > rGeo0.R * 0.25) rBefore.push([i, Math.atan2(dy, dx)]);
    }
    r.place(844, 390, { x: 0, y: 40, w: 844, h: 170 }, 390);
    const rGeo1 = r.geometry();
    let rMaxJump = 0;
    for (const [i, ang] of rBefore) {
      rMaxJump = Math.max(rMaxJump, wrapAngleDiff(Math.atan2(r.y[i] - rGeo1.cy, r.x[i] - rGeo1.cx), ang));
    }
    assert.ok(rMaxJump <= 0.05, `reduced resize angular jump ${rMaxJump}`);
    const drawnAfter = h.tick(500, 60);
    assert.equal(drawnAfter <= 1, true, 'reduced motion does not animate after resize');
    assert.equal(h.rafs.size, 0);
    const snapX = r.x.slice();
    r.touch(rGeo1.cx, rGeo1.cy);
    r.lift();
    assert.equal(h.rafs.size, 0, 'reduced motion touch/lift schedules 0 frames');
    assert.deepEqual(r.x, snapX, 'reduced motion touch/lift moves 0 dots');
    assert.equal(r.check().pass, true);
    r.dispose();
  } finally {
    h.restore();
  }
});

test('L27 finger.ts: cancels queued rAF on lift/cancel/orientationchange so no stale point fires after lift', () => {
  const h = makeHarness();
  try {
    const elListeners = new Map();
    const groundNode = { closest: () => null };
    const el = {
      contains: (n) => n === groundNode,
      addEventListener: (ev, fn) => {
        if (!elListeners.has(ev)) elListeners.set(ev, new Set());
        elListeners.get(ev).add(fn);
      },
      removeEventListener: (ev, fn) => { elListeners.get(ev)?.delete(fn); },
    };
    globalThis.document.elementFromPoint = () => groundNode;
    const events = [];
    const off = fingerMod.listenFinger(el, () => false, (pt) => events.push(pt));
    const emit = (ev, payload) => { for (const fn of elListeners.get(ev) || []) fn(payload); };

    // Drag start + move queues rAF, then touchend arrives before rAF runs -> queued rAF must be cancelled!
    emit('touchstart', { type: 'touchstart', touches: [{ clientX: 100, clientY: 120 }], changedTouches: [{ clientX: 100, clientY: 120 }], timeStamp: 10 });
    emit('touchmove', { type: 'touchmove', touches: [{ clientX: 140, clientY: 130 }], changedTouches: [{ clientX: 140, clientY: 130 }], timeStamp: 20 });
    assert.equal(h.rafs.size, 1, 'move queued one rAF');
    emit('touchend', { type: 'touchend', touches: [], changedTouches: [{ clientX: 140, clientY: 130 }], timeStamp: 30 });
    assert.equal(h.rafs.size, 0, 'touchend cancels queued move rAF');
    assert.deepEqual(events, [null], 'only clean lift emitted (no stale post-lift point)');

    // Short tap still emits tap ring after lift.
    events.length = 0;
    emit('touchstart', { type: 'touchstart', touches: [{ clientX: 100, clientY: 120 }], changedTouches: [{ clientX: 100, clientY: 120 }], timeStamp: 100 });
    emit('touchend', { type: 'touchend', touches: [], changedTouches: [{ clientX: 102, clientY: 121 }], timeStamp: 160 });
    assert.deepEqual(events, [null, { x: 102, y: 121, tap: true }]);

    // orientationchange drops active finger cleanly.
    events.length = 0;
    emit('pointerdown', { type: 'pointerdown', pointerType: 'mouse', clientX: 200, clientY: 200, timeStamp: 200 });
    h.tick(20, 60);
    assert.deepEqual(events, [{ x: 200, y: 200 }]);
    for (const fn of h.winListeners.get('orientationchange') || []) fn();
    assert.deepEqual(events, [{ x: 200, y: 200 }, null]);

    off();
    for (const set of elListeners.values()) assert.equal(set.size, 0, 'element listeners removed');
    assert.equal(h.winListeners.get('blur')?.size ?? 0, 0, 'blur listener removed');
    assert.equal(h.winListeners.get('orientationchange')?.size ?? 0, 0, 'orientationchange listener removed');
  } finally {
    h.restore();
  }
});

test('L44: rest light fade timings (0.7s stopped/answered vs 0.9s Done) and dark-only 0.115 glow peak (Paper strictly 0)', () => {
  assert.equal(engine.MOTION.goes, 0.7);
  assert.equal(engine.MOTION.goesDone, 0.9);
  assert.equal(glowMod.GLOW_PEAK, 0.115);

  const h = makeHarness();
  try {
    const back = h.makeCanvas('back');
    const e = new engine.NoeviaDots({ back });
    e.concept = true;
    e.words = new wordsMod.Words(() => 0);
    e.paint(PAINT);
    e.show(pictures.PICTURES.planet);
    e.place(390, 844, { x: 0, y: 54, w: 390, h: 329 }, 844);
    e.tasks([]);
    h.tick(500, 60);

    // 1. Stopped/failed working swarm sinks smoothly into dust in 0.7 s (all 14 dots, no wave).
    e.tasks([{ id: 'w1', state: 'working' }]);
    h.tick(400, 60);
    e.waves = [];
    e.tasks([]);
    assert.equal(e.waves.length, 0, 'stopped swarm emits no coloured wave');
    assert.equal(e.going.length, engine.SWARM, 'all 14 swarm dots sink smoothly instead of snapping');
    h.tick(550, 60);
    assert.ok(e.going.length > 0, 'still fading at 0.55 s (< 0.7 s)');
    h.tick(220, 60);
    assert.equal(e.going.length, 0, 'finished sinking by ~0.77 s (> 0.7 s)');
    assert.ok([...e.lent].every((v) => !v), 'all swarm dots returned to dust');

    // 2. Done ready task emits green wave and swells + fades in 0.9 s.
    e.tasks([{ id: 'r1', state: 'ready' }]);
    h.tick(1800, 60);
    e.tasks([], ['r1']);
    assert.ok(e.waves.some((w) => w.done && w.hue === 3), 'Done emits green completion wave');
    assert.equal(e.going.length, engine.TAIL.ready);
    h.tick(760, 60);
    assert.ok(e.going.length > 0, 'Done light still softly fading at 0.76 s (< 0.9 s)');
    h.tick(220, 60);
    assert.equal(e.going.length, 0, 'Done light finished fading by ~0.98 s (> 0.9 s)');
    assert.ok([...e.lent].every((v) => !v), 'all Done dots returned to dust');
    assert.equal(e.check().pass, true);
    e.dispose();

    // 3. Glow peak: capped at 0.115 in dark mode, strictly 0 in Paper light mode.
    let written = null;
    let cleared = 0;
    const glowCanvas = {
      width: 0,
      height: 0,
      style: {},
      getContext: () => ({
        createImageData: (w, ht) => ({ width: w, height: ht, data: new Uint8ClampedArray(w * ht * 4) }),
        clearRect() { cleared += 1; },
        putImageData(im) { written = im; },
      }),
    };
    h.state.theme = 'dark';
    const darkH = glowMod.drawGlow(glowCanvas, { W: 390, cx: 195, cy: 138, R: 105, accent: '#df7b90', peak: 0.145 }, () => 0.5);
    assert.ok(darkH > 0);
    const center = (138 * 390 + 195) * 4;
    assert.equal(written.data[center + 3], Math.round(0.115 * 255 + 0.5), 'dark mode caps glow peak at 0.115');
    let maxDarkAlpha = 0;
    for (let i = 3; i < written.data.length; i += 4) if (written.data[i] > maxDarkAlpha) maxDarkAlpha = written.data[i];
    assert.equal(maxDarkAlpha, Math.round(0.115 * 255 + 0.5), 'max alpha across canvas matches 0.115');

    // Paper light mode: strictly 0 glow even when caller passes peak > 0.
    written = null;
    cleared = 0;
    h.state.theme = 'light';
    const lightH = glowMod.drawGlow(glowCanvas, { W: 390, cx: 195, cy: 138, R: 105, accent: '#6d2336', peak: 0.115 }, () => 0.5);
    assert.equal(lightH, 0, 'Paper light mode returns 0 height');
    assert.equal(written, null, 'Paper light mode draws 0 glow pixels');
    assert.ok(cleared >= 1, 'Paper light mode clears stale glow canvas');
  } finally {
    h.restore();
  }
});

test('L50: Saturn working moon distinguishes "she is here" vs "she works for you" 10/10, strictly 2,400 dots, 0 in Diary/still/sleep/reduced-anim', () => {
  const h = makeHarness();
  try {
    const back = h.makeCanvas('back');
    const e = new engine.NoeviaDots({ back });
    e.concept = true;
    e.words = new wordsMod.Words(() => 0);
    e.paint(PAINT);
    e.show(pictures.PICTURES.planet);
    e.working = false;
    e.place(390, 844, { x: 0, y: 54, w: 390, h: 329 }, 844);
    h.tick(600, 60);

    // Blind judge function: inspects ONLY rendered picture dot coordinates (0..1599), never e.working.
    // Excludes Saturn's sphere (r <= SAT + 0.05) and projects remaining dots into Saturn's -20 deg / 0.27 tilted ring plane:
    // ring dots lie strictly in w <= 1.02, while the working moon orbits cleanly outside at w ~= 1.28.
    const cInv = Math.cos(-pictures.RING.tilt);
    const sInv = Math.sin(-pictures.RING.tilt);
    const blindDetectMoon = () => {
      const geo = e.geometry();
      let outerMoon = 0;
      let sx = 0, sy = 0;
      for (let i = 0; i < pictures.PICTURE; i++) {
        const u = (e.x[i] - geo.cx) / geo.R;
        const v = (e.y[i] - geo.cy) / geo.R;
        if (Math.hypot(u, v) <= pictures.SAT + 0.06) continue;
        const ur = u * cInv - v * sInv;
        const vr = u * sInv + v * cInv;
        const w = Math.hypot(ur / pictures.RING.a, vr / pictures.RING.b);
        if (w > 1.12) {
          outerMoon += 1;
          sx += e.x[i];
          sy += e.y[i];
        }
      }
      return { present: outerMoon >= 10, count: outerMoon, cx: outerMoon ? sx / outerMoon : null, cy: outerMoon ? sy / outerMoon : null };
    };

    // 1. Idle ("she is here"): 0 moon outside the ring ellipse.
    const idleRes = blindDetectMoon();
    assert.equal(idleRes.present, false, `idle Saturn must show no working moon (${JSON.stringify(idleRes)})`);
    assert.equal(e.check().pass, true);
    assert.ok([...e.lent].every((v) => !v), 'no lent dust when idle');

    // 2. Working ("she works for you"): moon emerges on Saturn's -20 deg / 0.27 tilted ring plane and orbits!
    e.working = true;
    e.go();
    h.tick(1200, 60);
    const work1 = blindDetectMoon();
    assert.equal(work1.present, true, `working Saturn must show distinct orbiting moon (${JSON.stringify(work1)})`);
    assert.equal(work1.count, pictures.WORKING_MOON_DOTS, 'exact 14 dots lent from fixed 2,400');
    assert.equal(e.check().pass, true, 'total dot count stays strictly 2,400');
    assert.ok([...e.lent].every((v) => !v), 'working moon borrows ring slots cleanly without polluting task lent flags');

    // Confirm moon moves along the tilted ring orbit over time.
    h.tick(1800, 60);
    const work2 = blindDetectMoon();
    assert.ok(work2.cx !== null && work1.cx !== null, `moon stayed detectable across orbit: ${JSON.stringify([work1, work2])}`);
    assert.ok(Math.hypot(work2.cx - work1.cx, work2.cy - work1.cy) > 10, 'working moon orbits Saturn over time');

    // 3. Blind 10/10 distinguishability test across 10 independent trials (5 idle, 5 working).
    let correct = 0;
    const phases = [0.0, 0.8, 1.6, 12.2, 14.0];
    for (let k = 0; k < 5; k++) {
      // Idle trial
      e.clock = phases[k];
      e.working = false;
      e.go();
      h.tick(1200, 60);
      if (blindDetectMoon().present === false) correct += 1;

      // Working trial
      e.clock = phases[k];
      e.working = true;
      e.go();
      h.tick(1200, 60);
      if (blindDetectMoon().present === true) correct += 1;
    }
    assert.equal(correct, 10, `expected 10/10 blind distinguishability, got ${correct}/10`);

    // 4. Negative control: still === true (asking/approval) -> 0 moon and 0 animation!
    e.working = true;
    e.still = true;
    e.go();
    h.tick(300, 60);
    assert.equal(blindDetectMoon().present, false, '0 moon while still=true (asking/approval)');
    assert.equal(h.rafs.size, 0, 'still=true runs 0 animation frames');
    e.still = false;

    // 5. Negative control: asks('q1') -> 0 moon!
    e.asks('q1');
    h.tick(1200, 60);
    assert.equal(blindDetectMoon().present, false, '0 moon while asks() is active');
    e.asks(null);
    h.tick(1200, 60);

    // 6. Negative control: Diary (moonPicture()) -> 0 working moon!
    e.show(pictures.moonPicture(new Date('2026-12-31T05:00:00Z')));
    e.working = true;
    e.go();
    h.tick(1200, 60);
    assert.equal(e.workMoonOn, false, '0 working moon in Diary moon scene');
    assert.equal(e.check().pass, true);

    // 7. Negative control: Sleep / private scene -> 0 working moon!
    e.show(pictures.PICTURES.sleep);
    e.working = true;
    e.go();
    h.tick(1200, 60);
    assert.equal(e.workMoonOn, false, '0 working moon in sleep/private scene');
    assert.equal(e.check().pass, true);

    // 8. Reduced motion: still picture of working moon with 0 animation frames, vanishes cleanly when idle.
    const r = new engine.NoeviaDots({ back: h.makeCanvas('back'), reduced: true });
    r.concept = true;
    r.words = new wordsMod.Words(() => 0);
    r.paint(PAINT);
    r.show(pictures.PICTURES.planet);
    r.working = true;
    r.place(390, 844, { x: 0, y: 54, w: 390, h: 329 }, 844);
    h.tick(100, 60);
    assert.equal(h.rafs.size, 0, 'reduced motion working moon draws still picture with 0 animation loop');
    assert.equal(r.workMoonOn, true);
    r.working = false;
    r.go();
    h.tick(100, 60);
    assert.equal(r.workMoonOn, false);
    assert.equal(h.rafs.size, 0, 'reduced motion idle transition schedules 0 animation');
    assert.equal(r.check().pass, true);

    e.dispose();
    r.dispose();
  } finally {
    h.restore();
  }
});

test('public dispose(): removes visibilitychange & keydown listeners, cancels rAF/timers, removes dust layer, and is idempotent', () => {
  const h = makeHarness();
  try {
    const parent = { insertBefore(child) { child.parentElement = parent; } };
    const back = h.makeCanvas('back');
    back.parentElement = parent;
    const e = new engine.NoeviaDots({ back });
    assert.equal(h.docListeners.get('visibilitychange')?.size, 1);
    assert.equal(h.winListeners.get('keydown')?.size, 1);

    e.concept = true;
    e.words = new wordsMod.Words(() => 0);
    e.paint(PAINT);
    e.show(pictures.PICTURES.planet);
    e.working = true;
    e.place(390, 844, { x: 0, y: 54, w: 390, h: 329 }, 844);
    h.tick(2500, 60); // creates dustCanvas & schedules waitTimer or rAF
    assert.ok(h.rafs.size > 0 || h.timers.size > 0, 'active loop before dispose');

    e.dispose();
    e.dispose(); // idempotent

    assert.equal(h.docListeners.get('visibilitychange')?.size ?? 0, 0, 'visibilitychange removed');
    assert.equal(h.winListeners.get('keydown')?.size ?? 0, 0, 'keydown removed');
    assert.equal(h.rafs.size, 0, 'rAF cancelled');
    assert.equal(h.timers.size, 0, 'waitTimer cancelled');
    assert.ok(h.state.removedNodes >= 1, 'dustCanvas detached');

    // Subsequent calls on disposed engine schedule nothing.
    e.go();
    e.over();
    e.touch(100, 100, true);
    e.lift();
    e.pulse();
    e.show(pictures.PICTURES.code);
    e.asks('q1');
    e.tasks([{ id: 't1', state: 'working' }]);
    e.place(390, 844, { x: 0, y: 54, w: 390, h: 329 }, 844);
    e.paint(PAINT, true);
    assert.equal(h.rafs.size, 0, '0 rAFs scheduled after dispose');
    assert.equal(h.timers.size, 0, '0 timers scheduled after dispose');
  } finally {
    h.restore();
  }
});
