'use strict';
// A small surprise in the sky of Chat (src/v2/dust/shapes): a lit window after midnight. And the one timer there is.
const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const { startServer } = require('./v2-dom-harness.cjs');

let server, win, whimsy, world;
test.before(async () => {
  server = await startServer();
  [win, whimsy, world] = await Promise.all(['shapes/window', 'shapes/whimsy', 'dust-world'].map((f) => server.ssrLoadModule(`/src/v2/dust/${f}.ts`)));
});
test.after(async () => { await server.close(); });
const CALM = { chat: 1, waiting: 0, error: 0 };
const NOT_CALM = [{ chat: 0 }, { waiting: 1 }, { error: 1 }];
const local = (...a) => new Date(...a).getTime();
const PAGE = { width: 393, height: 760, top: 56, foot: 620, floor: 740, words: [] };
/** Pages as they are on a phone and on computers, with their writing box. */
const PAGES = [[320, 16, 304], [393, 16, 377], [820, 50, 770], [1160, 200, 960], [1600, 420, 1180]].map(([width, left, right]) => ({ page: { ...PAGE, width }, box: { left, right, top: 620 } }));

test('the window: lit from midnight to five on his own clock, dark for the rest of the day', () => {
  for (let h = 0; h < 24; h += 1) for (const m of [0, 59]) assert.equal(!!win.windowAt(local(2026, 11, 24, h, m), CALM, false).lit, h < 5, `${h}:${m}`);
  assert.equal(win.windowAt(local(2026, 11, 24, 23, 0), CALM, false).next, local(2026, 11, 25));
  assert.equal(win.windowAt(local(2026, 11, 25), CALM, false).next, local(2026, 11, 25, 5));
  assert.equal(win.windowAt(local(2026, 11, 31, 5), CALM, false).next, local(2027, 0, 1), 'over the end of a year');
});

test('the window: one place all night, another the next, never the same in a month', () => {
  const places = [];
  for (let d = 1; d <= 400; d += 1) {
    const all = [[0, 0], [2, 30], [4, 59]].map(([h, m]) => win.windowAt(local(2026, 0, d, h, m), CALM, false).lit);
    assert.deepEqual(all[1], all[0]); assert.deepEqual(all[2], all[0]);
    places.push(all[0]);
  }
  const far = (p, q) => Math.hypot(p.a - q.a, p.b - q.b);
  for (let i = 1; i < places.length; i += 1) {
    assert.ok(far(places[i], places[i - 1]) > 0.12, `night ${i}`);
    for (let k = Math.max(0, i - 30); k < i; k += 1) assert.ok(far(places[i], places[k]) > 0.01, `nights ${k} and ${i}`);
  }
});

test('the window: on the dark side, where the planet has no grain, and above the writing box from the start', () => {
  const g = world.grains(false), out = new Float32Array(3);
  for (let d = 1; d <= 400; d += 1) {
    const lit = win.placeOn(2026, 0, d);
    assert.ok(Math.hypot(lit.a, lit.b) < 0.93, 'on the planet');
    if (d <= 40) for (let i = 0; i < g.n; i += 1) if (g.kind[i] === 0) assert.ok(Math.hypot(g.a[i] - lit.a, g.b[i] - lit.b) > 0.07, `night ${d}: a grain beside it`);
    for (const { page } of PAGES) for (const n of [0, 1, 40]) {
      win.windowPlace(lit, world.sky(page, world.riseOf(n)), out);
      assert.ok(out[1] < page.foot - 3 && out[1] > page.top && out[0] > 0 && out[0] < page.width - 20, `${page.width} wide, ${n} messages: ${out}`);
      assert.equal(out[2], 1);
    }
  }
  win.windowPlace(null, world.sky(PAGE, 1), out);
  assert.equal(out[2], 0);
});

test('no window outside Chat, while something waits for him, or beside an error; and no moment to wait for', () => {
  const night = local(2026, 11, 24, 2);
  assert.ok(win.windowAt(night, CALM, false).lit);
  for (const not of NOT_CALM) assert.deepEqual(win.windowAt(night, { ...CALM, ...not }, false), { lit: null, next: null });
  assert.deepEqual(win.windowAt(night, CALM, true), { lit: null, next: null }, 'by day the dust is ink');
});

test('one timer for the next moment, none when there is none, none while the page is hidden', () => {
  const was = [globalThis.window, globalThis.document, Date.now];
  let state = 'visible', now = 1000, heard = null, id = 0, looks = 0, next = 601_000;
  const timers = new Map();
  try {
    globalThis.window = { setTimeout: (f, ms) => { id += 1; timers.set(id, { f, ms }); return id; }, clearTimeout: (i) => timers.delete(i) };
    globalThis.document = { get visibilityState() { return state; }, addEventListener: (_, f) => { heard = f; }, removeEventListener: () => { heard = null; } };
    Date.now = () => now;
    const w = whimsy.createWake((t) => { assert.equal(t, now); looks += 1; return next; });
    const only = () => { assert.equal(timers.size, 1); return [...timers.values()][0]; };
    assert.deepEqual([looks, only().ms], [1, 600_000]);
    w.again(); w.again();
    assert.deepEqual([looks, only().ms], [3, 600_000]);
    state = 'hidden'; heard();
    w.again();
    assert.deepEqual([looks, timers.size], [3, 0], 'hidden');
    now = 301_000; state = 'visible'; heard();
    assert.deepEqual([looks, only().ms], [4, 300_000], 'back again it looks at the clock');
    now = 601_000; next = null; const { f } = only(); timers.clear(); f();
    assert.deepEqual([looks, timers.size], [5, 0], 'nothing more to come');
    next = 700_000; w.again(); w.stop();
    assert.deepEqual([timers.size, heard], [0, null]);
  } finally { [globalThis.window, globalThis.document, Date.now] = was; }
});

test('numbers in, grains out: no chance, no words, no request, no storage, no timer that repeats', () => {
  const dir = path.join(__dirname, '..', '..', 'src', 'v2', 'dust', 'shapes');
  for (const f of ['whimsy.ts', 'window.ts']) {
    const src = fs.readFileSync(path.join(dir, f), 'utf8').replace(/\/\*[^]*?\*\//g, '').replace(/\/\/.*$/gm, '');
    assert.doesNotMatch(src, /Math\.random|setInterval|requestAnimationFrame|textContent|innerText|innerHTML|nodeValue|querySelector|: string|fetch\(|WebSocket|localStorage|sessionStorage/, f);
    assert.equal((src.match(/setTimeout/g) ?? []).length, f === 'whimsy.ts' ? 1 : 0, f);
    for (const [, from] of src.matchAll(/from '([^']+)'/g)) assert.match(from, /^(\.\.\/dust-world|\.\/whimsy)$/, f);
  }
});
