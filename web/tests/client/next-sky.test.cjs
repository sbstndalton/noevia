'use strict';
// The sky behind all pages of the next front end (src/v2/next/Sky.tsx, SkyBehind.tsx, lib/dots/*):
// always 2,400 dots, still stops only the two clocks so in-flight dots arrive and then stay put,
// Diary clears tasks quietly without a wave, moonForDay stays identical during one local day and refreshes after midnight,
// one shared switch in lib/moving-background.ts defaults on for next and off for today, and Sky.tsx loads SkyBehind lazily.
const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const { startServer } = require('./v2-dom-harness.cjs');

const V2 = path.join(__dirname, '..', '..', 'src', 'v2');
const read = (f) => fs.readFileSync(path.join(V2, f), 'utf8');

let server, engine, parts, words, skyBehind, moonMod, room, mb, finger;
const PAINT = {
  ink: 'ink',
  accent: 'accent',
  dust: 'dust',
  yellow: 'yellow',
  green: 'green',
  flow: Array.from({ length: 12 }, (_, i) => `flow${i}`),
  greenFlow: Array.from({ length: 12 }, (_, i) => `gflow${i}`),
};
const made = { drawn: [], stroke: [], raf: null, turned: null, hidden: false };
const canvas = () => {
  const c = { style: {}, paint: '' };
  const p = {
    setTransform() {},
    clearRect() {},
    beginPath() {},
    arc() {},
    fillRect(x, y, w) { made.drawn.push({ paint: p.fillStyle, x: x + w / 2, y: y + w / 2, s: w, a: p.globalAlpha }); },
    rect(x, y, w) { made.stroke.push({ paint: 'quiet', x: x + w / 2, y: y + w / 2, s: w / 0.89, a: p.globalAlpha }); },
    fill() { c.paint = p.fillStyle; for (const d of made.stroke.splice(0)) made.drawn.push({ ...d, paint: p.fillStyle, a: p.globalAlpha }); },
    drawImage(stamp, x, y, s) { made.drawn.push({ paint: stamp.paint, x: x + s / 2, y: y + s / 2, s, a: p.globalAlpha }); },
    globalAlpha: 1,
    fillStyle: '',
  };
  c.getContext = () => p;
  return c;
};
const had = {};
const store = new Map();
test.before(async () => {
  server = await startServer();
  engine = await server.ssrLoadModule('/src/v2/lib/dots/engine.ts');
  parts = await server.ssrLoadModule('/src/v2/lib/dots/pictures.ts');
  words = await server.ssrLoadModule('/src/v2/lib/dots/words.ts');
  moonMod = await server.ssrLoadModule('/src/v2/lib/dots/moon.ts');
  room = await server.ssrLoadModule('/src/v2/lib/dots/room.ts');
  finger = await server.ssrLoadModule('/src/v2/lib/dots/finger.ts');
  mb = await server.ssrLoadModule('/src/v2/lib/moving-background.ts');
  skyBehind = await server.ssrLoadModule('/src/v2/next/SkyBehind.tsx');
  for (const k of ['document', 'window', 'requestAnimationFrame', 'cancelAnimationFrame', 'localStorage']) had[k] = Object.getOwnPropertyDescriptor(global, k);
  global.localStorage = {
    getItem: (k) => (store.has(k) ? store.get(k) : null),
    setItem: (k, v) => { store.set(k, String(v)); },
    removeItem: (k) => { store.delete(k); },
  };
  global.document = { get hidden() { return made.hidden; }, addEventListener: (_n, f) => { made.turned = f; }, removeEventListener: (_n, f) => { if (made.turned === f) made.turned = null; }, createElement: canvas };
  global.window = { devicePixelRatio: 2, addEventListener() {}, removeEventListener() {} };
  global.requestAnimationFrame = (f) => { made.raf = f; return 1; };
  global.cancelAnimationFrame = () => { made.raf = null; };
});
test.after(async () => { await server.close(); for (const [k, d] of Object.entries(had)) if (d) Object.defineProperty(global, k, d); else delete global[k]; });

const STAGE = { x: 0, y: 54, w: 390, h: 194 };
const LINES = { at: -1000, still: [[90, 20, 300, 38]], talk: Array.from({ length: 30 }, (_, i) => [16, 170 + i * 24, 16 + 120 + (i * 71) % 230, 188 + i * 24]) };
const word = (x, y, near = 0) => { const at = ([l, t, r, b], up) => x >= l - near && x <= r + near && y >= t - up - near && y <= b - up + near; return LINES.still.some((b) => at(b, 0)) || (y >= 54 && y <= 500 && LINES.talk.some((b) => at(b, LINES.at))); };
function start(more = {}) {
  made.raf = null; made.drawn = [];
  const e = new engine.NoeviaDots({ back: canvas(), ...more });
  let now = 1000, h = 720, stage = STAGE;
  e.words = new words.Words(() => LINES.at);
  e.words.set(LINES.still, LINES.talk, { top: 54, bottom: 500 });
  e.paint(PAINT);
  e.asks(null);
  e.tasks([]);
  const it = {
    e,
    run: (ms, fps = 60, each = () => {}) => {
      let n = 0;
      for (const end = now + ms; now < end;) {
        now += 1000 / fps;
        const f = made.raf;
        made.raf = null;
        if (!f) break;
        made.drawn = [];
        f(now);
        if (made.drawn.length) { n++; each(made.drawn, stage, h); }
      }
      return n;
    },
  };
  e.place(390, h, stage, h * 0.7);
  return it;
}

test('still (known=false) stops both clocks, lets in-flight dots arrive, and once stopped nothing moves', () => {
  const { e, run } = start();
  e.show(parts.PICTURES.planet);
  e.working = true;
  e.tasks([{ id: 'w1', state: 'working' }, { id: 'n1', state: 'needs' }]);
  run(500, 60);
  // Start a page change right as state turns unknown: dots must still finish arriving.
  e.show(parts.PICTURES.code);
  const beforeClock = e.clock, beforeSky = e.sky;
  e.still = true;
  e.go();
  run(4000, 60, (drawn) => assert.equal(drawn.length, engine.COUNT));
  assert.equal(made.raf, null, 'loop stops once in-flight dots settle');
  assert.equal(e.clock, beforeClock, 'planet clock does not advance');
  assert.equal(e.sky, beforeSky, 'sky/moon clock does not advance');
  const settledX = e.x.slice(), settledY = e.y.slice();
  for (let i = 0; i < parts.PICTURE; i++) {
    assert.ok(Math.hypot(e.x[i] - e.tx[i], e.y[i] - e.ty[i]) < 2, `picture dot ${i} arrived`);
  }
  run(2000, 60);
  for (let i = 0; i < engine.COUNT; i++) {
    assert.equal(e.x[i], settledX[i], `dot ${i} stayed put after stop`);
    assert.equal(e.y[i], settledY[i], `dot ${i} stayed put after stop`);
  }
  assert.equal(skyBehind.resolveSkyPicture('planet', parts.PICTURES.code, false), parts.PICTURES.code);
  assert.equal(skyBehind.resolveSkyPicture('planet', null, false), parts.PICTURES.rest);
  const kept = [{ id: 'w1', state: 'working' }];
  assert.equal(skyBehind.resolveSkyTasks('planet', [], kept, false), kept);
});

test('2,400 dots in every drawing across planet, moon, code, rest with 0, 1, and 8 tasks, asks, and reduced motion', () => {
  const pics = [parts.PICTURES.planet, skyBehind.moonForDay(new Date('2025-03-14T06:55:00Z')), parts.PICTURES.code, parts.PICTURES.rest];
  for (const reduced of [false, true]) {
    const { e, run } = start({ reduced });
    for (const pic of pics) {
      e.show(pic);
      for (const n of [0, 1, 8]) {
        const list = Array.from({ length: n }, (_, i) => ({ id: `t${i}`, state: i % 3 === 0 ? 'working' : i % 3 === 1 ? 'needs' : 'ready' }));
        e.tasks(list);
        e.asks(n === 1 ? 'q1' : null);
        run(300, 60, (drawn) => {
          assert.equal(drawn.length, engine.COUNT);
          for (const d of drawn) {
            assert.ok(d.x >= 0 && d.x <= 390 && d.y >= 0 && d.y <= 720);
            if (word(d.x, d.y)) assert.equal(d.paint, 'dust');
          }
        });
      }
    }
    e.asks(null);
    e.tasks([], [], true);
    run(500, 60, (drawn) => assert.equal(drawn.length, engine.COUNT));
    assert.ok(e.check().pass, JSON.stringify(e.check()));
  }
});

test('Diary moon gets no tasks, enters and leaves quietly without waves, and caches one Picture per local day', () => {
  const { e, run } = start();
  const tasks = [{ id: 'a', state: 'ready' }, { id: 'b', state: 'working' }];
  e.tasks(tasks);
  run(1500, 60);
  e.waves = [];
  assert.deepEqual(skyBehind.resolveSkyTasks('moon', tasks, tasks, true), []);
  e.tasks([], [], true);
  assert.equal(e.waves.length, 0, 'no wave on entering Diary');
  assert.equal([...e.lent].filter(Boolean).length, 0, 'all dust returned');
  e.tasks(tasks, [], true);
  assert.equal(e.waves.length, 0, 'no wave on leaving Diary');
  assert.ok([...e.lent].filter(Boolean).length > 0);
  const d1 = new Date(2025, 2, 14, 8, 0, 0);
  const d1Later = new Date(2025, 2, 14, 23, 59, 0);
  const d2 = new Date(2025, 2, 15, 0, 1, 0);
  const p1 = skyBehind.moonForDay(d1);
  const p1b = skyBehind.moonForDay(d1Later);
  const p2 = skyBehind.moonForDay(d2);
  assert.equal(p1, p1b, 'same local day reuses the exact same Picture instance');
  assert.notEqual(p1, p2, 'midnight rollover refreshes the moon picture');
});

test('moon never moves and lit fraction is within 2 % at the quarters', () => {
  const m = parts.moonPicture(new Date('2025-03-14T06:55:00Z'));
  assert.equal(m.move, undefined);
  const { e, run } = start();
  e.show(m);
  e.working = true;
  run(3000, 60);
  assert.equal(made.raf, null, 'moon stands still even when working is true');
  const disc = Array.from({ length: 400 }, (_, i) => {
    const r = 0.95 * Math.sqrt((i + 0.5) / 400), th = i * 2.399963;
    return { u: r * Math.cos(th), v: r * Math.sin(th), s: 1.7, a: 0.8 };
  });
  for (const phase of [0.25, 0.75]) {
    const lit = moonMod.litMoon(disc, phase).filter((d) => d.a > 0.13).length / disc.length;
    assert.ok(Math.abs(lit - 0.5) <= 0.02, `phase ${phase}: lit ${lit}`);
  }
});

test('Sky.tsx only reads the shared switch and loads SkyBehind lazily; the switch defaults on for next and off for today', () => {
  const skySrc = read('next/Sky.tsx');
  assert.match(skySrc, /const SkyBehind = lazy\(\(\) => import\('\.\/SkyBehind'\)\)/);
  assert.match(skySrc, /useMovingBackground\(\)/);
  const runtimeImports = skySrc.split('\n').filter((l) => /^import (?!type )/.test(l)).join('\n');
  assert.doesNotMatch(runtimeImports, /components\/ui\/moving-background|lib\/dots\//);
  assert.match(read('tokens.css'), /\n\[data-sky-stage\] \{ height: 0; \}\n\[data-sky-on\] \[data-sky-stage\] \{ height: max\(0px, calc\(var\(--start, var\(--sky-h, 0px\)\) - var\(--sky-above, 0px\)\)\); \}/);
  assert.match(read('next/SkyBehind.tsx'), /toggleAttribute\('data-sky-on', startH > 0\)/); assert.match(read('next/SkyBehind.tsx'), /removeAttribute\('data-sky-on'\)/);
  assert.match(read('lib/moving-background.ts'), /readPref<unknown>\(KEY, isNext\(\)\) === true/);
  assert.equal(room.share(393, 852), 243);
  assert.equal(room.share(1440, 900), 315);
  assert.equal(typeof finger.listenFinger, 'function');
  assert.match(read('lib/dots/finger.ts'), /\{ passive: true \}/);
  assert.match(read('lib/dots/finger.ts'), /\[data-sky-solid\]/);
  assert.match(read('lib/dots/words.ts'), /\[data-sky-solid\]/);
});

test('planet scene is still when nobody works, accent dots stay out of words, and working moon orbits behind it', () => {
  LINES.at = 80;
  const { e, run } = start();
  e.show(parts.PICTURES.planet);
  let last;
  run(3000, 60, (d) => { last = d; });
  assert.equal(made.raf, null);
  assert.ok(last.some((d) => d.paint === 'accent'));
  assert.ok(last.every((d) => !word(d.x, d.y) || d.paint === 'dust'));
  LINES.at = -1000;
  e.over();
  e.tasks([{ id: 'm1', state: 'working' }]);
  run(1000, 60);
  const k = e.taskList[0];
  let sawBehind = false;
  for (let i = 0; i < 900; i++) {
    run(100, 60, (drawn) => assert.equal(drawn.length, engine.COUNT));
    if (k.behind) sawBehind = true;
  }
  assert.ok(sawBehind, 'working moon goes behind planet');
});

test('page change sweeps within 1.5 s and jumps after 1.5 s', () => {
  const { e, run } = start();
  e.show(parts.PICTURES.planet);
  run(3000, 60);
  const before = e.x.slice();
  const realNow = performance.now;
  let clock = realNow.call(performance);
  performance.now = () => clock;
  try {
    e.leaveOff();
    clock += 500;
    e.show(parts.PICTURES.code);
    e.place(390, 720, STAGE, 720 * 0.7);
    assert.ok(e.x.every((x, i) => Math.abs(x - before[i]) < 0.01));
    e.leaveOff();
    clock += 2000;
    e.show(parts.PICTURES.rest);
    e.place(390, 720, STAGE, 720 * 0.7);
    assert.ok(e.x.every((x, i) => Math.abs(x - e.tx[i]) < 0.01));
  } finally {
    performance.now = realNow;
  }
});

test('replacing [data-sky-scroll] while Sky stays ignores the old scroller, follows the new one, and re-measures words there', () => {
  const prevRO = global.ResizeObserver, prevMO = global.MutationObserver, prevRAF = global.requestAnimationFrame, prevCAF = global.cancelAnimationFrame;
  const observed = new Set(), rafs = [];
  let onMutate = null, scrollListener = null, scrollOpts = null;
  global.ResizeObserver = class {
    observe(t) { observed.add(t); }
    unobserve(t) { observed.delete(t); }
    disconnect() { observed.clear(); }
  };
  let mutateOpts = null;
  global.MutationObserver = class {
    constructor(cb) { onMutate = cb; }
    observe(_t, opts) { mutateOpts = opts; }
    disconnect() {}
  };
  global.requestAnimationFrame = (cb) => { rafs.push(cb); return rafs.length; };
  global.cancelAnimationFrame = () => {};
  const oldScroll = { scrollTop: 0, clientHeight: 300, getClientRects: () => [1] };
  const newScroll = { scrollTop: 0, clientHeight: 300, getClientRects: () => [1] };
  let activeScroll = oldScroll, overCount = 0, placeCount = 0;
  const measuredIn = [];
  const el = {
    querySelectorAll: (sel) => (sel === '[data-sky-scroll]' ? [activeScroll] : []),
    addEventListener: (name, fn, opts) => { if (name === 'scroll') { scrollListener = fn; scrollOpts = opts; } },
    removeEventListener: (name, fn) => { if (name === 'scroll' && scrollListener === fn) scrollListener = null; },
  };
  try {
    const stop = skyBehind.watchSky(el, {
      words: new words.Words(() => activeScroll.scrollTop),
      measureWords: (_w, _el, sc) => { measuredIn.push(sc); return true; },
      ground: () => ({ el, x: 0, y: 0, width: 390, height: 720 }),
      place: () => { placeCount++; },
      over: () => { overCount++; },
      onScrollAt: () => {},
    });
    assert.deepEqual(scrollOpts, { capture: true, passive: true });
    assert.equal(mutateOpts.attributes, true);
    assert.ok(mutateOpts.attributeFilter.includes('data-sky-scroll'));
    assert.ok(observed.has(oldScroll));
    // Flush initial rAF.
    while (rafs.length) rafs.shift()();
    assert.equal(measuredIn.at(-1), oldScroll);
    // Replace scroller while Sky stays mounted.
    activeScroll = newScroll;
    onMutate();
    while (rafs.length) rafs.shift()();
    assert.ok(!observed.has(oldScroll), 'old scroller unobserved');
    assert.ok(observed.has(newScroll), 'new scroller observed');
    assert.equal(measuredIn.at(-1), newScroll, 'words measured in new scroller');
    assert.ok(placeCount >= 1, 'place called on scroller swap');
    const before = overCount;
    scrollListener({ target: oldScroll });
    assert.equal(overCount, before, 'old scroller scroll ignored');
    scrollListener({ target: newScroll });
    assert.equal(overCount, before + 1, 'new scroller scroll triggers draw');
    stop();
    assert.equal(scrollListener, null);
  } finally {
    global.ResizeObserver = prevRO;
    global.MutationObserver = prevMO;
    global.requestAnimationFrame = prevRAF;
    global.cancelAnimationFrame = prevCAF;
  }
});

test('concept geometry uses stage*0.4 radius, 42 % middle, and 6 px horizon drop', () => {
  const { e } = start();
  e.concept = true;
  e.place(390, 844, { x: 0, y: 0, w: 390, h: 329 }, 844);
  assert.ok(Math.abs(e.R - Math.min(329 * 0.4, 390 / 3.7)) < 0.01, `R=${e.R}`);
  assert.ok(Math.abs(e.cy - 329 * 0.42) < 0.01, `cy=${e.cy}`);
  const mid = 150 + 1600;
  const line = e.picture.line;
  assert.ok(Math.abs(e.ty[mid] - (329 - 6 - line[0])) < 1, `horizon=${e.ty[mid]}`);
  const plain = start().e;
  plain.place(390, 844, { x: 0, y: 0, w: 390, h: 329 }, 844);
  assert.ok(Math.abs(plain.R - Math.min((329 - 34) / 2.14, 390 / 3.7)) < 0.01 && Math.abs(plain.ty[mid] - (329 - 28 - line[0])) < 1, 'today: its own measure and its own line');
});

test('through() draws soft frost stamps behind glass and halo rounds merged heads while keeping 2,400 dots', () => {
  const softCanvas = () => {
    const c = { style: {}, paint: '' };
    const grad = { addColorStop() {} };
    const p = {
      setTransform() {},
      clearRect() {},
      beginPath() {},
      arc() {},
      createRadialGradient: () => grad,
      fillRect(x, y, w) { made.drawn.push({ paint: p.fillStyle, x: x + w / 2, y: y + w / 2, s: w, a: p.globalAlpha }); },
      rect(x, y, w) { made.stroke.push({ paint: 'quiet', x: x + w / 2, y: y + w / 2, s: w / 0.89, a: p.globalAlpha }); },
      fill() { c.paint = p.fillStyle; for (const d of made.stroke.splice(0)) made.drawn.push({ ...d, paint: p.fillStyle, a: p.globalAlpha }); },
      drawImage(stamp, x, y, s) { made.drawn.push({ stamp, x: x + s / 2, y: y + s / 2, s, a: p.globalAlpha }); },
      globalAlpha: 1,
      fillStyle: '',
    };
    c.getContext = () => p;
    return c;
  };
  const prevCreate = global.document.createElement;
  global.document.createElement = softCanvas;
  try {
    const e = new engine.NoeviaDots({ back: softCanvas() });
    e.words = new words.Words(() => 0);
    e.concept = true;
    e.glow = 0.8;
    e.paint({
      ink: '#f0efec',
      accent: '#df7b90',
      dust: '#c3c2b7',
      yellow: '#e0b25c',
      green: '#6cc08b',
      flow: Array.from({ length: 12 }, () => '#e0b25c'),
      greenFlow: Array.from({ length: 12 }, () => '#6cc08b'),
    });
    e.place(390, 844, { x: 0, y: 0, w: 390, h: 329 }, 844);
    e.tasks([{ id: 'n1', state: 'needs' }]);
    e.through([{ x: 0, y: 100, w: 390, h: 80, thick: false }, { x: 0, y: 200, w: 390, h: 60, thick: true }]);
    let now = 2000;
    let last = [];
    for (let i = 0; i < 60; i++) {
      now += 16.7;
      const f = made.raf;
      made.raf = null;
      if (!f) break;
      made.drawn = [];
      f(now);
      if (made.drawn.length) last = made.drawn;
    }
    const frost9 = last.filter((d) => d.s === 9);
    const frost20 = last.filter((d) => d.s === 20);
    const halos = last.filter((d) => Math.abs(d.s - (46 + 22 * 0.8)) < 0.01);
    assert.ok(frost9.length > 0, 'card glass draws 9 px soft dots');
    assert.ok(frost20.length > 0, 'thick glass draws 20 px soft dots');
    assert.ok(halos.length >= 1, 'merged yellow head gets halo');
    assert.equal(e.check().min, engine.COUNT, 'halo is not counted as an extra dot');
    assert.equal(e.check().max, engine.COUNT, 'still exactly 2,400 dots');
  } finally {
    global.document.createElement = prevCreate;
  }
});

test('concept slow-device ladder steps: softness off, then 3 -> 2 points, then 30 -> 15 fps sky', () => {
  const prevDpr = global.window.devicePixelRatio;
  global.window.devicePixelRatio = 3;
  try {
    const { e, run } = start();
    e.concept = true;
    e.glow = 0.8;
    e.place(390, 720, STAGE, 504);
    e.tasks([{ id: 'w1', state: 'working' }]);
    const startR = e.R;
    run(1000, 60);
    assert.equal(e.softOff, false);
    e.span = e.shown = 0; // the first second is drawn faster, right after it was placed
    assert.equal(e.points, 3);
    assert.equal(e.skySlow, false);
    // Step 1: 4 s below 24 fps turns softness (frost + halo) off first.
    run(4500, 18);
    assert.equal(e.softOff, true, 'step 1: softness off');
    assert.equal(e.points, 3, 'points unchanged after step 1');
    assert.equal(e.skySlow, false, 'sky pace unchanged after step 1');
    // Step 2: next 4 s drops 3 points to 2.
    run(4500, 18);
    assert.equal(e.points, 2, 'step 2: 3 -> 2 points');
    assert.equal(e.skySlow, false, 'sky pace unchanged after step 2');
    // Step 3: next 4 s drops sky from 30 to 15 fps.
    run(4500, 18);
    assert.equal(e.skySlow, true, 'step 3: sky 30 -> 15 fps');
    const slowed = run(2000, 60);
    assert.ok(slowed >= 24 && slowed <= 34, `slowed sky runs near 15 fps: ${slowed} in 2 s`);
    assert.equal(e.R, startR, 'picture size never changes');
    assert.equal(e.check().min, engine.COUNT, 'dot count never changes');
    assert.equal(e.check().max, engine.COUNT, 'dot count never changes');
  } finally {
    global.window.devicePixelRatio = prevDpr;
  }
});

test('room sky() and start() match concept dimensions; [data-sky-stage] has room only where dots are', () => {
  assert.equal(room.sky(390, 844), 329);
  assert.equal(room.start(390, 844), 241);
  assert.equal(room.sky(1440, 900), 432);
  assert.equal(room.start(1440, 900), 315);
  assert.equal(room.sky(390, 600), 170);
  assert.equal(room.start(390, 600), 118);
  assert.match(read('tokens.css'), /\n\[data-sky-stage\] \{ height: 0; \}\n\[data-sky-on\] \[data-sky-stage\] \{ height: max\(0px, calc\(var\(--start, var\(--sky-h, 0px\)\) - var\(--sky-above, 0px\)\)\); \}/);
  assert.match(read('next/SkyBehind.tsx'), /toggleAttribute\('data-sky-on', startH > 0\)/); assert.match(read('next/SkyBehind.tsx'), /removeAttribute\('data-sky-on'\)/);
});

test('collectGlass reads [data-sky-glass] and thick flag, clips to viewport, and skips [data-novie-ask]', () => {
  return server.ssrLoadModule('/src/v2/lib/dots/glass.ts').then(({ collectGlass }) => {
    const mk = (rect, attr, inAsk = false) => ({
      getAttribute: (n) => (n === 'data-sky-glass' ? attr : null),
      closest: (s) => (s === '[data-novie-ask]' && inAsk ? {} : null),
      getBoundingClientRect: () => rect,
    });
    const root = {
      querySelectorAll: () => [
        mk({ left: 10, top: 100, width: 200, height: 60, bottom: 160 }, ''),
        mk({ left: 0, top: 700, width: 390, height: 80, bottom: 780 }, 'thick'),
        mk({ left: 20, top: 200, width: 300, height: 120, bottom: 320 }, 'thick', true),
      ],
    };
    const boxes = collectGlass(root, 0, 0, 0, 750);
    assert.deepEqual(boxes, [
      { x: 10, y: 100, w: 200, h: 60 },
      { x: 0, y: 700, w: 390, h: 50, thick: true },
    ]);
  });
});

test('task-lights store defaults empty/unknown and updates subscribers', () => {
  return server.ssrLoadModule('/src/v2/lib/dots/task-lights.ts').then(({ getTaskLights, setTaskLights }) => {
    assert.deepEqual(getTaskLights(), { tasks: [], known: false });
    const list = [{ id: 'a', state: 'working' }];
    setTaskLights(list, true);
    assert.deepEqual(getTaskLights(), { tasks: list, known: true });
    setTaskLights([], false);
    assert.deepEqual(getTaskLights(), { tasks: [], known: false });
  });
});

test('drawGlow draws cosine^1.2 dithered ellipse at 2.5 R by 1.85 R with peak 0.115', () => {
  return server.ssrLoadModule('/src/v2/lib/dots/glow.ts').then(({ drawGlow }) => {
    let written = null;
    const canvas = {
      width: 0,
      height: 0,
      style: {},
      getContext: () => ({
        createImageData: (w, h) => ({ width: w, height: h, data: new Uint8ClampedArray(w * h * 4) }),
        clearRect() {},
        putImageData(im) { written = im; },
      }),
    };
    const h = drawGlow(canvas, { W: 390, cx: 195, cy: 138, R: 105, accent: '#df7b90', peak: 0.115 }, () => 0.5);
    assert.equal(h, Math.round(138 + 105 * 1.85 + 2));
    assert.ok(written);
    const center = (138 * 390 + 195) * 4;
    assert.equal(written.data[center], 0xdf, 'accent red preserved');
    assert.equal(written.data[center + 1], 0x7b, 'accent green preserved');
    assert.equal(written.data[center + 2], 0x90, 'accent blue preserved');
    assert.equal(written.data[center + 3], Math.round(0.115 * 255 + 0.5), 'peak fades through alpha');
    const corner = 0;
    assert.equal(written.data[corner + 3], 0, 'far corner stays transparent');
  });
});

test('MovingBackground sets concept and glow before first place() and re-places when concept changes', () => {
  const mbSrc = read('components/ui/moving-background.tsx');
  assert.match(mbSrc, /it\.dots\.concept = concept;\s*it\.dots\.glow = haloOf\(glow\);[\s\S]*if \(last\.current\) place\(last\.current\);/);
  assert.match(mbSrc, /if \(conceptChanged && last\.current\) \{ was\.current = NOT_YET; place\(last\.current\); \}/);
  assert.match(mbSrc, /setTimeout\(run, 150\)/);
});

test('measure() with separate root keeps talk words out of still boxes while including sibling chrome', () => {
  const prevCreateRange = global.document.createRange;
  const prevCreateTreeWalker = global.document.createTreeWalker;
  const prevNodeFilter = global.NodeFilter;
  const mkNode = (text, rect) => ({
    nodeValue: text,
    parentElement: {
      closest: () => null,
      getBoundingClientRect: () => rect,
    },
  });
  const mkEl = (rect, nodes, children = [], matches = () => false, contains = () => false) => ({
    children,
    firstElementChild: children[0] ?? null,
    getBoundingClientRect: () => rect,
    getClientRects: () => (rect.width > 0 ? [rect] : []),
    querySelectorAll: () => [],
    matches,
    contains,
    _nodes: nodes,
  });
  const talkText = mkNode('talk row', { left: 10, top: 200, right: 120, bottom: 220, width: 110, height: 20 });
  const rowEl = mkEl({ left: 10, top: 200, right: 120, bottom: 220, width: 110, height: 20 }, [talkText]);
  const colEl = mkEl({ left: 10, top: 200, right: 300, bottom: 400, width: 290, height: 200 }, [], [rowEl]);
  const talkEl = Object.assign(mkEl({ left: 0, top: 100, right: 390, bottom: 700, width: 390, height: 600 }, [], [colEl]), { scrollTop: 0 });
  const pageEl = mkEl({ left: 0, top: 0, right: 390, bottom: 700, width: 390, height: 700 }, [], [talkEl], () => false, (x) => x === talkEl);
  const sideText = mkNode('menu item', { left: 410, top: 20, right: 510, bottom: 40, width: 100, height: 20 });
  const sideEl = mkEl({ left: 400, top: 0, right: 600, bottom: 700, width: 200, height: 700 }, [sideText]);
  const rootEl = mkEl({ left: 0, top: 0, right: 600, bottom: 700, width: 600, height: 700 }, [], [pageEl, sideEl]);
  pageEl.parentElement = rootEl;
  const headerText = mkNode('header bar', { left: 10, top: 4, right: 110, bottom: 20, width: 100, height: 16 });
  const headerEl = mkEl({ left: 0, top: 0, right: 390, bottom: 40, width: 390, height: 40 }, [headerText]);
  const wrapEl = mkEl({ left: 0, top: 0, right: 390, bottom: 700, width: 390, height: 700 }, [], [headerEl, pageEl]);
  pageEl.parentElement = wrapEl;
  wrapEl.parentElement = rootEl;
  rootEl.children = [wrapEl, sideEl];
  global.NodeFilter = { SHOW_TEXT: 4 };
  global.document.createRange = () => {
    let cur = null;
    return {
      selectNodeContents: (n) => { cur = n; },
      getClientRects: () => (cur ? [cur.parentElement.getBoundingClientRect()] : []),
    };
  };
  global.document.createTreeWalker = (el) => {
    const list = el._nodes || [];
    let i = -1;
    return {
      get currentNode() { return list[i]; },
      nextNode() { i++; return i < list.length; },
    };
  };
  try {
    const w = new words.Words(() => 0);
    words.measure(w, pageEl, talkEl, 0, 0, rootEl);
    assert.equal(w.behind(50, 210), true, 'talk word is measured');
    assert.equal(w.behind(450, 30), true, 'side chrome word is measured as still');
    assert.equal(w.behind(50, 12), true, 'nested header sibling word is measured as still');
    // Verify with separate root that talk row is NOT duplicated as still when talkEl is inside pageEl.
    assert.equal(w.still.boxes.length, 2, 'header and side chrome in still boxes');
    assert.equal(w.talk.boxes.length, 1, 'talk row counted once in talk boxes');
  } finally {
    global.document.createRange = prevCreateRange;
    global.document.createTreeWalker = prevCreateTreeWalker;
    global.NodeFilter = prevNodeFilter;
  }
});

test('ten small scrolls in ten frames measure words once at most and collect glass ten times at most', () => {
  const prevRO = global.ResizeObserver, prevMO = global.MutationObserver, prevRAF = global.requestAnimationFrame, prevCAF = global.cancelAnimationFrame;
  const rafs = [];
  let scrollListener = null;
  global.ResizeObserver = class { observe() {} unobserve() {} disconnect() {} };
  global.MutationObserver = class { observe() {} disconnect() {} };
  global.requestAnimationFrame = (cb) => { rafs.push(cb); return rafs.length; };
  global.cancelAnimationFrame = () => {};
  const scroller = { scrollTop: 0, clientHeight: 400, getClientRects: () => [1] };
  const el = {
    querySelectorAll: (sel) => (sel === '[data-sky-scroll]' ? [scroller] : []),
    addEventListener: (name, fn) => { if (name === 'scroll') scrollListener = fn; },
    removeEventListener: (name, fn) => { if (name === 'scroll' && scrollListener === fn) scrollListener = null; },
  };
  let measures = 0, glasses = 0;
  try {
    const stop = skyBehind.watchSky(el, {
      words: new words.Words(() => scroller.scrollTop),
      measureWords: () => { measures++; return true; },
      ground: () => ({ el, x: 0, y: 0, width: 390, height: 720 }),
      place: () => {},
      over: () => {},
      onGlass: () => { glasses++; },
      onScrollAt: () => {},
    });
    while (rafs.length) rafs.shift()();
    measures = 0; glasses = 0;
    for (let i = 1; i <= 10; i++) {
      scroller.scrollTop = i * 10; // under half a screen (200 px)
      scrollListener({ target: scroller });
      while (rafs.length) rafs.shift()();
    }
    assert.ok(measures <= 1, `expected at most 1 measure during small scrolls, got ${measures}`);
    assert.equal(measures, 0, 'no word re-measure under half a screen');
    assert.ok(glasses <= 10 && glasses > 0, `expected <= 10 glass collections, got ${glasses}`);
    stop();
  } finally {
    global.ResizeObserver = prevRO;
    global.MutationObserver = prevMO;
    global.requestAnimationFrame = prevRAF;
    global.cancelAnimationFrame = prevCAF;
  }
});

test('with a [data-sky-ground] root, one [data-sky-canvas] host sits as the root first child and is reused across page changes', async () => {
  const { acquireSkyCanvasHost, releaseSkyCanvasHost } = await server.ssrLoadModule('/src/v2/components/ui/moving-background.tsx');
  const prevCreate = global.document.createElement;
  const prevSetTimeout = global.window.setTimeout;
  const prevClearTimeout = global.window.clearTimeout;
  const children = [];
  let timerId = 1, pending = null;
  global.window.setTimeout = (fn) => { pending = fn; return timerId++; };
  global.window.clearTimeout = () => { pending = null; };
  global.document.createElement = (tag) => {
    const attrs = {};
    return {
      tagName: tag.toUpperCase(),
      setAttribute: (k, v) => { attrs[k] = v; },
      getAttribute: (k) => attrs[k],
      removeAttribute: (k) => { delete attrs[k]; },
      remove() { const idx = children.indexOf(this); if (idx >= 0) children.splice(idx, 1); },
    };
  };
  const root = {
    contains: (n) => children.includes(n),
    querySelector: () => null,
    querySelectorAll: () => [],
    prepend(n) { children.unshift(n); },
  };
  try {
    const h1 = acquireSkyCanvasHost(root);
    assert.equal(children.length, 1);
    assert.equal(children[0], h1, 'host is the root first child');
    assert.equal(h1.getAttribute('data-sky-canvas'), '');
    assert.equal(h1.getAttribute('aria-hidden'), 'true');
    // Page change: previous page releases, next page acquires within 1.5 s -> same node.
    releaseSkyCanvasHost();
    assert.equal(children.length, 1, 'host stays during page change');
    assert.equal(h1.getAttribute('data-leaving'), '', 'and fades at once, if no page takes it');
    const h2 = acquireSkyCanvasHost(root);
    assert.equal(h2, h1, 'reuses the exact same host node across page change');
    assert.equal(h2.getAttribute('data-leaving'), undefined, 'and there is nothing of the fading left');
    assert.match(read('tokens.css'), /\[data-sky-canvas\]\[data-leaving\] \{ opacity: 0; transition: opacity 0\.25s 0\.05s; \}/);
    assert.equal(pending, null, 'removal timer cancelled on re-acquire');
    // No page wants dots for 1.5 s -> removed.
    releaseSkyCanvasHost();
    assert.ok(pending);
    pending();
    assert.equal(children.length, 0, 'host removed after 1.5 s idle');
    assert.match(read('tokens.css'), /\[data-sky-ground\]\s*\{\s*position:\s*relative;\s*isolation:\s*isolate;\s*\}/);
    assert.match(read('tokens.css'), /\[data-sky-canvas\]\s*\{\s*position:\s*absolute;\s*inset:\s*0;\s*z-index:\s*-1;\s*overflow:\s*hidden;\s*pointer-events:\s*none;\s*transition:\s*opacity 0\.2s;\s*\}/);
  } finally {
    global.document.createElement = prevCreate;
    global.window.setTimeout = prevSetTimeout;
    global.window.clearTimeout = prevClearTimeout;
  }
});

test('a page can have a scroller of its own inside the frame\'s, and a list put away beside a task: the one round the room for the picture counts, else the innermost he sees', () => {
  const box = (seen, closest) => ({ getClientRects: () => (seen ? [1] : []), closest: () => closest ?? null });
  const outer = box(true), inner = box(true), away = box(false), page = (all) => ({ querySelectorAll: (sel) => all[sel.slice(10, -1)] ?? [] });
  const room = box(true, inner), roomAway = box(false, away);
  assert.equal(skyBehind.skyParts(page({ scroll: [outer, inner], stage: [room] })).scroll, inner);
  assert.equal(skyBehind.skyParts(page({ scroll: [outer, inner, away], stage: [roomAway] })).scroll, inner, 'what is put away counts for nothing');
  assert.equal(skyBehind.skyParts(page({ scroll: [outer], stage: [box(true, outer)] })).scroll, outer);
  assert.deepEqual(skyBehind.skyParts(page({})), { scroll: null, stage: null, floor: null });
});

test('a menu at the left and a list at the right of the picture don\'t make it step back; words over it do', () => {
  const light = (still) => {
    const e = new engine.NoeviaDots({ back: canvas() }); let now = 1000; e.concept = true; e.words = new words.Words(() => 0); e.words.set(still, [], { top: 54, bottom: 800 }); e.paint(PAINT); e.asks(null); e.show(parts.PICTURES.planet);
    e.place(1440, 900, { x: 236, y: 54, w: 884, h: 432 }, 900); for (let i = 0; i < 200; i++) { const f = made.raf; made.raf = null; if (!f) break; made.drawn = []; f(now += 17); }
    return [e.cover, made.drawn.filter((d) => d.a > 0.5).length];
  };
  const bare = light([]), side = light([[30, 70, 200, 90], [30, 110, 200, 130], [1140, 60, 1400, 90], [260, 10, 340, 40]]), over = light([[260, 100, 700, 130]]);
  assert.equal(side[0], bare[0], 'the words begin where they did'); assert.ok(Math.abs(side[1] - bare[1]) < bare[1] * 0.03, `${side[1]} bright dots of ${bare[1]}`);
  assert.equal(over[0], 100); assert.ok(over[1] < bare[1] * 0.7, `${over[1]} of ${bare[1]}`);
  const w = new words.Words(() => 0); w.set([[30, 70, 200, 90]], [], { top: 54, bottom: 800 }); assert.ok(w.inLine(80)); assert.ok(!w.inLine(80, 236, 1120));
  assert.match(read('surfaces/NovieDots.tsx'), /STEP = nextFace \? 0 : ROOM/);
});

test('a page without room for the picture (the Diary with large letters, a phone on its side) has nothing left of the page before, its lights least of all', () => {
  const src = read('components/ui/moving-background.tsx');
  // "No room" is an empty list, and joined it is ''. What says that nothing was placed yet must be something else, or it is never carried out.
  assert.match(src, /const NOT_YET = '-';/); assert.equal(src.match(/useRef\(NOT_YET\)|was\.current = NOT_YET/g).length, 3); assert.doesNotMatch(src, /was\.current = ''/);
  assert.match(src, /if \(!room\) \{ made\.dots\.leaveOff\(\); made\.dots\.wipe\(\); made\.glow\.hidden = true; return; \}/); assert.match(src, /rootHost\.hidden = !room;/);
  const c = canvas(), e = new engine.NoeviaDots({ back: c }), wiped = []; c.getContext().clearRect = (...a) => { wiped.push(a); };
  e.words = new words.Words(() => 0); e.paint(PAINT); e.place(390, 720, STAGE, 504); e.tasks([{ id: 'a', state: 'needs' }]); e.leaveOff(); wiped.length = 0; made.raf = null; e.wipe();
  assert.deepEqual(wiped, [[0, 0, c.width, c.height]]); assert.ok(c.width > 0 && c.height > 0);
  e.tasks([], [], true); e.show(parts.PICTURES.rest); const f = made.raf; if (f) { made.drawn = []; f(5000); assert.equal(made.drawn.length, 0, 'and nothing is drawn there again'); }
});

test('where words begin at the top of a page his lights find free places across the sky: apart, never in a corner, clear of the menu and the words', () => {
  for (const [W, stage, still] of [[390, { x: 0, y: 54, w: 390, h: 329 }, []], [1440, { x: 236, y: 54, w: 884, h: 432 }, [[20, 60, 220, 90], [20, 95, 220, 125], [1140, 60, 1400, 160]]]]) {
    const e = new engine.NoeviaDots({ back: canvas() }), talk = [[stage.x + 16, 62, stage.x + 180, 96], [stage.x + 16, 104, stage.x + 150, 122], [stage.x + 16, 150, stage.x + stage.w - 16, 200]]; let now = 1000; made.raf = null;
    e.concept = true; e.words = new words.Words(() => 0); e.words.set(still, talk, { top: 54, bottom: 800 }); e.paint(PAINT); e.asks(null); e.show(parts.PICTURES.rest); e.place(W, 844, stage, 844);
    e.tasks([{ id: 'a', state: 'needs' }, { id: 'b', state: 'needs' }]);
    for (let i = 0; i < 1500; i++) { const f = made.raf; made.raf = null; if (!f) break; made.drawn = []; f(now += 34); if (i < 200) continue;
      const at = e.taskList.map((k) => [e.x[k.crew[0]], e.y[k.crew[0]]]);
      for (const [x, y] of at) { assert.ok(x > stage.x + 10 && x < stage.x + stage.w - 10, `${W}: at ${x}`); for (const [l, t, r, b] of [...still, ...talk]) assert.ok(!(x > l && x < r && y > t && y < b), `${W}: ${x}, ${y} is behind a word`); }
      assert.ok(Math.hypot(at[0][0] - at[1][0], at[0][1] - at[1][1]) > 24, `${W}: they stand apart: ${JSON.stringify(at)}`);
    }
  }
});

test('no free place in the whole sky (a small phone, the talk at its end, her question in the box): the lights stand at the edge one below the other, never on one spot', () => {
  const e = new engine.NoeviaDots({ back: canvas() }), stage = { x: 0, y: 54, w: 320, h: 250 }, talk = Array.from({ length: 24 }, (_, i) => [16, 58 + i * 22, 304, 77 + i * 22]); let now = 1000; made.raf = null;
  e.concept = true; e.words = new words.Words(() => 0); e.words.set([], talk, { top: 54, bottom: 560 }); e.paint(PAINT); e.asks(null); e.show(parts.PICTURES.rest); e.place(320, 640, stage, 640);
  e.tasks([{ id: 'a', state: 'needs' }, { id: 'b', state: 'needs' }, { id: 'c', state: 'ready' }]);
  for (let i = 0; i < 900; i++) { const f = made.raf; made.raf = null; if (!f) break; made.drawn = []; f(now += 34); if (i < 250) continue;
    const at = e.taskList.map((k) => [e.x[k.crew[0]], e.y[k.crew[0]]]); assert.ok(at.every(([x, y]) => x < 16 && x > 2 && y > 54 && y < 616), JSON.stringify(at));
    for (let a = 0; a < at.length; a++) for (let b = 0; b < a; b++) assert.ok(Math.abs(at[a][1] - at[b][1]) > 24, JSON.stringify(at));
  }
});

test('every light has a place of its own, whatever the words leave: yellow first, then green, and a swarm without a place is none', () => {
  const lines = (W, from, step, to) => Array.from({ length: Math.floor((to - from) / step) }, (_, i) => [W * 0.04, from + i * step, W * 0.96, from + i * step + 18]);
  const VIEWS = {
    'a phone, a little sky': [390, 844, { x: 0, y: 54, w: 390, h: 329 }, [[80, 118, 374, 183], ...lines(390, 200, 23, 430)]], 'a phone, hardly any': [390, 844, { x: 0, y: 54, w: 390, h: 329 }, lines(390, 58, 23, 800)],
    'a small phone': [320, 640, { x: 0, y: 54, w: 320, h: 250 }, lines(320, 58, 22, 560)], 'a computer': [1440, 900, { x: 236, y: 54, w: 884, h: 432 }, [[600, 360, 1100, 400], [260, 430, 900, 450]]], 'no words': [390, 844, { x: 0, y: 54, w: 390, h: 329 }, []],
  };
  for (const [name, [W, H, stage, talk]] of Object.entries(VIEWS)) for (const picture of ['rest', 'look']) for (const asks of [null, 'q']) {
    const e = new engine.NoeviaDots({ back: canvas() }); let now = 1000; made.raf = null; e.concept = true; e.words = new words.Words(() => 0); e.words.set([], talk, { top: 54, bottom: H - 80 }); e.paint(PAINT); e.asks(null); e.show(parts.PICTURES[picture]); e.place(W, H, stage, H);
    e.tasks([['w1', 'working'], ['w2', 'working'], ['r1', 'ready'], ['w3', 'working'], ['n1', 'needs'], ['w4', 'working']].map(([id, state]) => ({ id, state }))); if (asks) e.asks(asks);
    let seen = 0;
    for (let i = 0; i < 1400; i++) { const f = made.raf; made.raf = null; if (!f) break; made.drawn = []; f(now += 34); assert.equal(made.drawn.length, engine.COUNT); if (i < 60 || i % 7) continue; seen++;
      const there = e.taskList.filter((k) => !k.hidden).map((k) => [...k.spot, k.state]); if (e.waits) there.push([e.tx[e.waits.crew[0]], e.ty[e.waits.crew[0]], 'needs']);
      assert.ok(e.taskList.every((k) => k.state === 'working' || !k.hidden), `${name}: what needs him or is ready is always there`);
      for (let a = 0; a < there.length; a++) for (let b = 0; b < a; b++) { const far = Math.hypot(there[a][0] - there[b][0], there[a][1] - there[b][1]); assert.ok(far >= (there[a][2] === 'working' || there[b][2] === 'working' ? 36 : 26.9), `${name}, ${picture}, ${asks}: ${JSON.stringify([there[a], there[b]])} are ${Math.round(far)} px apart`); }
      for (const [x, y] of there) assert.ok(x > 2 && x < W - 2 && y > 40 && y < H - 20, `${name}: ${x}, ${y}`);
    }
    assert.ok(seen > 100, `${name}: ${seen}`); if (name === 'no words') assert.ok(e.taskList.every((k) => !k.hidden), 'with a whole sky each has its place');
  }
});
test('light round a light only in the dark: on paper there is none', () => {
  const src = read('components/ui/moving-background.tsx'); assert.match(src, /haloOf = \(glow: number\): number => \(document\.documentElement\.getAttribute\('data-theme'\) === 'light' \? 0 : glow\)/); assert.equal(src.match(/haloOf\(glow\)/g).length, 3); assert.doesNotMatch(src, /glow = glow;/);
});

// What only waits may wait for days: its lights drift for a minute, then they stand and nothing is drawn (MOTION.drifts).
const HIS = [{ id: 'n', state: 'needs' }, { id: 'r', state: 'ready' }];
function sky(tasks, more = {}) {
  const it = start(more); it.e.concept = true; it.e.glow = 1; it.e.show(parts.PICTURES.rest); it.e.place(390, 720, STAGE, 504); it.e.tasks(tasks);
  it.asleep = () => made.raf === null;
  it.lights = () => it.e.taskList.map((k) => k.crew.map((i) => [it.e.x[i], it.e.y[i], it.e.a[i], it.e.s[i], it.e.dotColour[i]]));
  return it;
}
test('lights that only wait drift for a minute, then stand: an hour costs no more drawings than that minute, and nothing of them is missing', () => {
  for (const [name, tasks, asks] of [['needs him', [HIS[0]], null], ['she answered', [HIS[1]], null], ['both', HIS, null], ['her question', [], 'q']]) {
    const it = sky(tasks); if (asks) it.e.asks(asks);
    it.run(50_000); assert.ok(!it.asleep(), `${name}: it drifts for most of a minute`);
    const before = it.e.sky; it.run(3000); assert.ok(it.e.sky > before, `${name}: and really moves`);
    let last = null, was = null, step = 0;
    it.run(3_547_000, 60, (d) => { const at = it.lights().map((c) => c[0]); if (was) for (let i = 0; i < at.length; i++) step = Math.hypot(at[i][0] - was[i][0], at[i][1] - was[i][1]); was = at; last = d; });
    assert.ok(it.asleep(), `${name}: then nothing is asked for any more`);
    assert.ok(it.e.stats.frames < 2400, `${name}: ${it.e.stats.frames} drawings in an hour`);
    assert.ok(step < 0.05, `${name}: it comes to rest, it doesn't stop dead: ${step} px in the last drawing`);
    assert.equal(last.length - last.filter((d) => d.s > 60).length, engine.COUNT, `${name}: all dots are in the last drawing`);
    for (const k of it.e.taskList) { assert.equal(k.crew.length, k.state === 'needs' ? 9 : 14, `${name}: with its tail`); assert.ok(it.e.s[k.crew[0]] > 3.85, `${name}: as large as a light with a glow`); assert.ok(!k.hidden); }
    for (const [state, paint] of [['needs', 'yellow'], ['ready', 'green']]) if (tasks.some((k) => k.state === state)) assert.ok(last.filter((d) => d.paint === paint).length >= 9, `${name}: ${paint}, tail and all`);
    if (asks) assert.ok(last.filter((d) => d.paint === 'yellow').length >= 9, `${name}: yellow`);
  }
});
test('a finger, another page, another picture or another state wakes them for a minute; the same list again, a word that moves and a scroll don\'t', () => {
  const it = sky(HIS), { e } = it, sleeps = () => { it.run(70_000); assert.ok(it.asleep(), 'they sleep'); };
  const wakes = (name, does) => { sleeps(); const from = e.sky; does(); assert.ok(!it.asleep(), name); it.run(40_000); assert.ok(!it.asleep() && e.sky > from + 5, `${name}: they drift again`); };
  wakes('a finger', () => { e.touch(200, 400); e.lift(); });
  wakes('a tap', () => e.touch(200, 400, true));
  wakes('another page', () => { e.leaveOff(); e.place(390, 720, { ...STAGE, h: 190 }, 504); e.tasks(HIS); });
  wakes('another picture', () => e.show(parts.PICTURES.look));
  wakes('one is ready now', () => e.tasks([{ id: 'n', state: 'ready' }, HIS[1]]));
  wakes('one more', () => e.tasks([...HIS, { id: 'm', state: 'needs' }]));
  wakes('one less', () => e.tasks([HIS[1]], ['n']));
  wakes('her question', () => e.asks('q'));
  wakes('it is answered', () => e.asks(null));
  for (const [name, does] of [['the same list', () => e.tasks([{ id: 'r', state: 'ready' }])], ['no question, as before', () => e.asks(null)], ['a scroll', () => e.over()], ['the page is drawn anew', () => { e.show(e.picture); e.go(); }]]) {
    sleeps(); const from = e.sky, n = e.stats.frames; does(); it.run(5000); assert.ok(it.asleep(), `${name}: they sleep on`); assert.equal(e.sky, from, name); assert.ok(e.stats.frames - n < 60, `${name}: ${e.stats.frames - n} drawings`);
  }
});
test('what is worked at goes on, and when that ends the others have their minute', () => {
  const it = sky([...HIS, { id: 'w', state: 'working' }]), { e } = it; it.run(300_000, 30); assert.ok(!it.asleep(), 'a task that works never sleeps');
  e.tasks(HIS); it.run(40_000); assert.ok(!it.asleep()); it.run(30_000); assert.ok(it.asleep());
  e.show(parts.PICTURES.planet); e.working = true; e.go(); it.run(300_000, 30); assert.ok(!it.asleep(), 'nor the planet while she works');
  e.working = false; e.go(); it.run(40_000); assert.ok(!it.asleep()); it.run(30_000); assert.ok(it.asleep());
});
test('asleep they still get out of the way of words, on their way and not at once; a hidden page doesn\'t use up their minute', () => {
  const it = sky([HIS[0]]), { e } = it; it.run(70_000); assert.ok(it.asleep()); const b = e.taskList[0].crew[0], x = e.x[b], y = e.y[b];
  e.words.set([[x - 40, y - 30, x + 40, y + 20]], [], { top: 54, bottom: 500 }); e.over(); let far = 0, was = [x, y];
  it.run(6000, 60, () => { far = Math.max(far, Math.hypot(e.x[b] - was[0], e.y[b] - was[1])); was = [e.x[b], e.y[b]]; });
  assert.ok(it.asleep()); assert.ok(!e.words.behind(e.x[b], e.y[b]), 'no word stands over it'); assert.ok(Math.hypot(was[0] - x, was[1] - y) > 10 && far < 25, `at most ${far} px at a time`);
  const two = sky([HIS[1]]); two.run(20_000); const left = two.e.drift; made.hidden = true; two.run(1000); assert.ok(two.asleep()); made.hidden = false; made.turned(); two.run(100); assert.ok(left - two.e.drift < 0.5); assert.ok(!two.asleep());
});
test('today\'s page keeps its lights as they were', () => { const it = sky(HIS); it.e.concept = false; it.run(200_000, 30); assert.ok(!it.asleep()); });
test('behind what she made stands the paper boat, still, and it isn\'t the one that says she is asleep', () => {
  const { boat, sleep, rest } = parts.PICTURES; assert.ok(parts.sound(boat)); assert.equal(boat.move, undefined); assert.equal(skyBehind.resolveSkyPicture('boat', rest, true), boat); assert.equal(skyBehind.resolveSkyPicture('boat', rest, false), rest, 'nobody can tell: the last one stays');
  const low = (p) => p.dots.filter((d) => d.v > 0.6).length; assert.ok(low(sleep) > 200, `water under the one asleep: ${low(sleep)}`); assert.ok(low(boat) < 20, `none here: ${low(boat)}`);
  assert.notDeepEqual(boat.dots, rest.dots); assert.ok(boat.dots.every((d) => d.v > -0.75 && Math.abs(d.u) < 1.25), 'it fits');
  assert.match(read('next/menu/index.tsx'), /props\.page === 'made' \? 'boat' : null/);
});
test('behind the other pages of her menu stands what she is doing, as the header says it, else the sun; never the moon, whatever stood there before', async () => {
  const { behindHer } = await server.ssrLoadModule('/src/v2/lib/dots/steps.ts'), { herState } = await server.ssrLoadModule('/src/v2/next/Frame.tsx');
  const none = { tasks: [], known: true }, busy = (known, state = 'working') => ({ known, tasks: [{ id: 'a', state }] }), HER = { at: 'open', mood: 'awake', asks: false, working: false, asleepOver: false, step: null };
  const REST = { picture: 'rest', works: false }, is = (her, lights = none) => behindHer({ ...HER, ...her }, lights), says = (her, lights = none) => herState({ ...HER, ...her }, lights);
  assert.deepEqual(is({}), REST); assert.equal(says({}), 'next.her.awake');
  for (const [step, picture] of [['reading', 'read'], ['searching', 'look'], ['drawing', 'write'], ['planning', 'weigh'], ['terminal', 'code'], ['listening', 'voice']]) { assert.deepEqual(is({ step }), { picture, works: true }, step); assert.equal(says({ step }), `next.step.${step}`); }
  for (const step of [null, 'diary', '__proto__']) { assert.deepEqual(is({ step }), REST, 'a step without a word is none'); assert.deepEqual(is({ step, working: true }), { picture: 'weigh', works: true, between: true }); }
  assert.deepEqual(is({ mood: 'asleep' }, busy(true)), { picture: 'sleep', works: false }); assert.deepEqual(is({ asleepOver: true }), { picture: 'sleep', works: false });
  assert.deepEqual(is({}, busy(true)), { picture: 'planet', works: true }); assert.equal(says({}, busy(true)), 'next.her.onTask'); assert.equal(is({}, busy(false)), null); assert.deepEqual(is({}, busy(true, 'ready')), REST);
  for (const her of [{ asks: true, step: 'reading' }, { at: 'locked', mood: null }, { at: 'checking', mood: null }]) assert.deepEqual(is(her, busy(true)), REST, JSON.stringify(her));
  for (const her of [{ mood: null }, { at: 'unreachable', mood: null }]) assert.equal(is(her), null, 'nobody can tell');
  assert.equal(skyBehind.resolveSkyPicture('rest', skyBehind.moonForDay(), true), parts.PICTURES.rest, 'coming from the Diary');
  const page = read('next/menu/index.tsx'); assert.match(page, /<Sky picture=\{own \?\? her\.picture\} works=\{!own && her\.works\} calm=\{!own && !!her\.between\} \/>/); assert.doesNotMatch(page, /'last'|'moon'/);
  assert.match(read('lib/dots/shown.ts'), /told = useRef<Behind\['picture'\]>\('rest'\);\n {2}if \(now\) told\.current = now\.picture;/);
});
