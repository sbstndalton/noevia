'use strict';
// The moon that sits down on the message box when a talk rests (src/v2/dust/shapes/seat.ts). Nothing draws it at the moment; the file says why. These hold it together until it is
// wanted again.
const test = require('node:test');
const assert = require('node:assert/strict');
const { startServer } = require('./v2-dom-harness.cjs');

let server, seat, world;
test.before(async () => {
  server = await startServer();
  [seat, world] = await Promise.all(['shapes/seat', 'dust-world'].map((f) => server.ssrLoadModule(`/src/v2/dust/${f}.ts`)));
});
test.after(async () => { await server.close(); });
const CALM = { chat: 1, waiting: 0, error: 0 };
const local = (...a) => new Date(...a).getTime();
const PAGE = { width: 393, height: 760, top: 56, foot: 620, floor: 740, words: [] };
/** Pages as they are on a phone and on computers, with their writing box. */
const PAGES = [[320, 16, 304], [393, 16, 377], [820, 50, 770], [1160, 200, 960], [1600, 420, 1180]].map(([width, left, right]) => ({ page: { ...PAGE, width }, box: { left, right, top: 620 } }));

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
