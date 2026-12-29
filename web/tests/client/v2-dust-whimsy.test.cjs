'use strict';
// Two small surprises behind Chat (src/v2/dust/shapes): a lit window after midnight, and the moon that sits down on the writing box when a talk rests.
//
// For the dust builder, to plug them in (nothing of this is done here):
// 1. dust-facts.ts: `last`, `opened`, `writing`, `error` beside `messages` and `waiting`. Numbers only; `last` and `opened` by this device's clock (Date.now()), when
//    a message is sent or its answer has ended, and when the chat came on the page. Not the server's times: two clocks may differ. `number()` keeps them as they are.
// 2. DustLayer.tsx: one createWake for both. Its `look` calls windowAt(now, …, colors.day) and seatAt(now, …), hands `lit` and `sits` to the engine and returns the
//    earlier `next`. Call `again` when a fact, the page or the theme changes, `stop` at the end. `chat` is 1 on Chat only: 0 on the Diary and everywhere else.
// 3. Page: the writing box's left, right and top as they are now (`Bench`). `foot` won't do, it keeps its place while a draft grows.
// 4. dust-engine.ts: one grain more, placed by windowPlace, with WINDOW's size and tint. Through the same steps as the others, so it is dimmed under words too.
// 5. dust-engine.ts: a Way `seat` with goal 1 when `sits`, pull about 1.6, in walk, arrived, arrive and moving() like `rise`; seatPlace(g, i, s, seat.now, box, spot)
//    instead of chatPlace. settle() already covers "reduce motion": it then sits at once. On a change of chat it is at 0 without a way.
// 6. The list of allowed imports in v2-dust.test.cjs looks at dust/ only; for shapes/ it is held below. If the moon's path in dust-world.ts changes, the test
//    "at home it is chatPlace's moon" fails: seat.ts has the same numbers.
const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const { startServer } = require('./v2-dom-harness.cjs');

let server, win, seat, whimsy, world;
test.before(async () => {
  server = await startServer();
  [win, seat, whimsy, world] = await Promise.all(['shapes/window', 'shapes/seat', 'shapes/whimsy', 'dust-world'].map((f) => server.ssrLoadModule(`/src/v2/dust/${f}.ts`)));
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

test('neither of them outside Chat, while something waits for him, or beside an error; and no moment to wait for', () => {
  const talk = { ...CALM, messages: 4, last: 1, opened: 1, writing: 0 }, night = local(2026, 11, 24, 2);
  assert.ok(win.windowAt(night, CALM, false).lit && seat.seatAt(night, talk).sits);
  for (const not of NOT_CALM) {
    assert.deepEqual(win.windowAt(night, { ...CALM, ...not }, false), { lit: null, next: null });
    assert.deepEqual(seat.seatAt(night, { ...talk, ...not }), { sits: false, next: null });
  }
  assert.deepEqual(win.windowAt(night, CALM, true), { lit: null, next: null }, 'by day the dust is ink');
});

test('the moon sits after ten minutes of rest with the page open, and gets up with the next message', () => {
  const MIN = 60_000, at = 1_800_000_000_000, talk = { ...CALM, messages: 4, last: at, opened: at - 5 * MIN, writing: 0 };
  assert.deepEqual(seat.seatAt(at, talk), { sits: false, next: at + 10 * MIN });
  assert.equal(seat.seatAt(at + 10 * MIN - 1, talk).sits, false);
  assert.deepEqual(seat.seatAt(at + 10 * MIN, talk), { sits: true, next: null });
  assert.deepEqual(seat.seatAt(at + 12 * MIN, { ...talk, messages: 5, last: at + 12 * MIN }), { sits: false, next: at + 22 * MIN });
  assert.deepEqual(seat.seatAt(at, { ...talk, last: at - 9000 * MIN, opened: at }), { sits: false, next: at + 10 * MIN }, 'an old talk, just opened');
  assert.deepEqual(seat.seatAt(at + 30 * MIN, { ...talk, writing: 1 }), { sits: false, next: null }, 'a long answer is not rest');
  assert.deepEqual(seat.seatAt(at + 30 * MIN, { ...talk, messages: 0 }), { sits: false, next: null }, 'no talk yet');
});

test('at home it is chatPlace\'s moon, and nothing but the moon ever moves', () => {
  const a = new Float32Array(3), b = new Float32Array(3);
  for (const { page, box } of PAGES) for (const n of [1, 3, 40]) for (const day of [false, true]) {
    const g = world.grains(day), s = world.sky(page, world.riseOf(n));
    for (let i = 0; i < g.n; i += 1) {
      world.chatPlace(g, i, s, a);
      if (g.kind[i] === 1) {
        // A hair's breadth on its way: still home. This is what holds the two copies of the path together.
        seat.seatPlace(g, i, s, 1e-6, { ...box, top: 9999 }, b);
        assert.ok(Math.hypot(a[0] - b[0], a[1] - b[1]) < 0.02 && a[2] === b[2], `${page.width} wide, ${n} messages: ${a} and ${b}`);
        seat.seatPlace(g, i, s, 0, box, b);
      } else seat.seatPlace(g, i, s, 0.6, box, b);
      assert.ok(a[0] === b[0] && a[1] === b[1] && a[2] === b[2], `${page.width} wide, grain ${i}`);
    }
  }
});

test('it sits on the edge of the box, not in it, and moves up with a long draft', () => {
  const out = new Float32Array(3);
  for (const { page, box: low } of PAGES) for (const top of [620, 480]) {
    const box = { ...low, top }, g = world.grains(false), s = world.sky(page, world.riseOf(6));
    let bottom = 0, left = Infinity, seen = 0;
    for (let i = 0; i < g.n; i += 1) if (g.kind[i] === 1) { seat.seatPlace(g, i, s, 1, box, out); if (out[2] > 0) seen += 1; bottom = Math.max(bottom, out[1]); left = Math.min(left, out[0]); }
    assert.equal(seen, 260);
    assert.ok(bottom <= top && bottom > top - 2.5, `${page.width} wide: ${bottom} on ${top}`);
    assert.ok(left > box.left + 20, 'past the round corner');
  }
});

test('on its way: never before the planet, no jump, and down onto the box from above', () => {
  const out = new Float32Array(3), STEPS = 400;
  for (const { page, box } of PAGES) for (const n of [1, 2, 4, 40]) {
    const g = world.grains(false), s = world.sky(page, world.riseOf(n)), where = `${page.width} wide, ${n} messages`;
    const moon = [...g.kind.keys()].filter((i) => g.kind[i] === 1).filter((_, i) => i % 8 === 0);
    const way = Array.from({ length: STEPS + 1 }, (_, i) => seat.moonOnWay(i / STEPS, box, s));
    const long = way.slice(1).reduce((sum, p, i) => sum + Math.hypot(p.x - way[i].x, p.y - way[i].y), 0);
    way.forEach((p, i) => {
      if (i) assert.ok(Math.hypot(p.x - way[i - 1].x, p.y - way[i - 1].y) < (long / STEPS) * 4, `${where}: a jump at ${i}`);
      if (i > STEPS * 0.97) assert.ok(p.y <= way[STEPS].y + 0.01 && p.y >= way[i - 1].y, `${where}: from above at ${i}`);
      for (const m of moon) { seat.seatPlace(g, m, s, i / STEPS, box, out); if (out[2] > 0) assert.ok(Math.hypot(out[0] - s.x, out[1] - s.y) >= s.r - 0.01, `${where}: before the planet at ${i}`); }
    });
  }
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
  for (const f of ['whimsy.ts', 'window.ts', 'seat.ts']) {
    const src = fs.readFileSync(path.join(dir, f), 'utf8').replace(/\/\*[^]*?\*\//g, '').replace(/\/\/.*$/gm, '');
    assert.doesNotMatch(src, /Math\.random|setInterval|requestAnimationFrame|textContent|innerText|innerHTML|nodeValue|querySelector|: string|fetch\(|WebSocket|localStorage|sessionStorage/, f);
    assert.equal((src.match(/setTimeout/g) ?? []).length, f === 'whimsy.ts' ? 1 : 0, f);
    for (const [, from] of src.matchAll(/from '([^']+)'/g)) assert.match(from, /^(\.\.\/dust-world|\.\/whimsy)$/, f);
  }
});
