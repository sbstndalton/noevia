'use strict';
// Words over the picture, at every place the talk can be scrolled to (src/v2/lib/dots/engine.ts, words.ts): the line under the picture falls apart into dust and never runs through or
// between his lines, and the picture steps back under them. In both faces: today's, where the words begin below the picture, and the next, where they begin over its lowest quarter.
const test = require('node:test');
const assert = require('node:assert/strict');
const { startServer } = require('./v2-dom-harness.cjs');

let server, engine, parts, words, raf = null, drawn = []; const had = {}, line = [];
const canvas = () => {
  const c = { style: {} }, put = (x, y, s, a) => drawn.push({ x, y, s, a });
  const p = { setTransform() {}, clearRect() {}, beginPath() { line.length = 0; }, arc() {}, fill() { for (const r of line.splice(0)) put(...r, p.globalAlpha); }, rect: (x, y, w) => line.push([x + w / 2, y + w / 2, w]), fillRect: (x, y, w) => put(x + w / 2, y + w / 2, w, p.globalAlpha), drawImage: (_i, x, y, s) => put(x + s / 2, y + s / 2, s, p.globalAlpha), globalAlpha: 1 };
  c.getContext = () => p; return c;
};
test.before(async () => {
  server = await startServer(); const load = (f) => server.ssrLoadModule(`/src/v2/lib/dots/${f}.ts`);
  engine = await load('engine'); parts = await load('pictures'); words = await load('words');
  for (const k of ['document', 'window', 'requestAnimationFrame', 'cancelAnimationFrame']) had[k] = Object.getOwnPropertyDescriptor(global, k);
  global.document = { hidden: false, addEventListener() {}, removeEventListener() {}, createElement: canvas }; global.window = { devicePixelRatio: 2 };
  global.requestAnimationFrame = (f) => { raf = f; return 1; }; global.cancelAnimationFrame = () => { raf = null; };
});
test.after(async () => { await server.close(); for (const [k, d] of Object.entries(had)) if (d) Object.defineProperty(global, k, d); else delete global[k]; });

// The phone and the computer, with the place of the picture and where the words begin in each face.
const PLACES = [
  { name: 'phone, next', concept: true, W: 390, H: 844, stage: { x: 0, y: 64, w: 390, h: 329 }, from: 64 + 240, left: 16, wide: 340 },
  { name: 'computer, next', concept: true, W: 930, H: 900, stage: { x: 0, y: 64, w: 930, h: 432 }, from: 64 + 315, left: 120, wide: 690 },
  { name: 'phone, today', concept: false, W: 390, H: 844, stage: { x: 0, y: 64, w: 390, h: 240 }, from: 64 + 240, left: 16, wide: 340 },
  { name: 'computer, today', concept: false, W: 930, H: 900, stage: { x: 0, y: 64, w: 930, h: 315 }, from: 64 + 315, left: 120, wide: 690 },
];
/** A talk: answers of one to four lines, 24 px from line to line, and room between them, as on the page. */
const talk = ({ from, left, wide }) => { const out = []; for (let y = from + 8, n = 0; y < from + 2600; n += 1) { for (let k = 0; k <= n % 4; k += 1, y += 24) out.push([left, y, left + wide * (k === n % 4 ? 0.35 + 0.15 * (n % 3) : 1), y + 19]); y += 26; } return out; };
function start(at, picture = 'rest') {
  raf = null; const e = new engine.NoeviaDots({ back: canvas() }), boxes = talk(at); let now = 1000, scrolled = 0;
  e.concept = at.concept; e.words = new words.Words(() => scrolled); e.words.set([], boxes, { top: at.stage.y, bottom: at.H - 150 });
  e.paint({ ink: '#ffffff', dust: '#777777', yellow: '#ffcc00', flow: Array(12).fill('#ffffff') }); e.asks(null); e.show(parts.PICTURES[picture]); e.place(at.W, at.H, at.stage, at.concept ? at.H : at.H - 150);
  const run = (ms) => { for (const end = now + ms; now < end;) { now += 1000 / 60; const f = raf; raf = null; if (!f) break; drawn = []; f(now); } };
  return { e, run, to: (y, settled = true) => { scrolled = y; if (settled) e.cover = null; e.over(); run(settled ? 60 : 17); }, shown: () => boxes.map(([l, t, r, b]) => [l, t - scrolled, r, b - scrolled]).filter(([, t, , b]) => b > at.stage.y && t < at.H - 150) };
}
/** How much of the page's width a level line of dots fills, where it fills it best: 1 is a line, dust is far below. */
function level({ W, stage }, from, to) {
  let best = 0; const near = drawn.filter((d) => d.y >= from - 2 && d.y <= to + 2 && d.a >= 0.1), cells = Math.floor(stage.w / 6);
  for (let y = from; y <= to; y += 1) { const hit = new Set(); for (const d of near) if (Math.abs(d.y - y) <= 2) hit.add(Math.floor((d.x - stage.x) / 6)); best = Math.max(best, hit.size / cells); }
  void W; return best;
}

for (const at of PLACES) test(`${at.name}: at every place of the talk no line runs through his words or between them`, () => {
  const free = start(at); free.e.words.set([], [], { top: 0, bottom: 0 }); free.to(0); free.run(3000);
  const y = at.stage.y + at.stage.h - (at.concept ? 6 : 28); const whole = level(at, y - 14, y + 2); assert.ok(whole > 0.6, `without words it is there: ${whole}`);
  const it = start(at); it.run(3000); let worst = [0, 0], places = 0;
  for (let to = 0; to <= 900; to += 3) {
    it.to(to); const above = it.shown().filter(([, t]) => t < y - 14); if (!above.length && !it.shown().some(([, t, , b]) => t < y + 2 && b > y - 14)) continue; // only where words lie over it, or have gone past it
    places += 1; const is = level(at, y - 40, y + 40); if (is > worst[0]) worst = [is, to];
  }
  assert.ok(places > 200, String(places)); assert.ok(worst[0] < whole * 0.6, `scrolled to ${worst[1]} it fills ${worst[0].toFixed(2)} of the width; the line itself ${whole.toFixed(2)}`);
});
for (const at of PLACES) test(`${at.name}: while the talk goes on scrolling, neither`, () => {
  const it = start(at), y = at.stage.y + at.stage.h - (at.concept ? 6 : 28); it.run(3000); let worst = [0, 0];
  const free = start(at); free.e.words.set([], [], { top: 0, bottom: 0 }); free.to(0); free.run(3000); const whole = level(at, y - 14, y + 2);
  for (let to = 0; to <= 900; to += 6) { it.to(to, false); if (to < 60) continue; const is = level(at, y - 40, y + 40); if (is > worst[0]) worst = [is, to]; }
  assert.ok(worst[0] < whole * 0.6, `at ${worst[1]}: ${worst[0].toFixed(2)} of ${whole.toFixed(2)}`);
});
for (const at of PLACES) test(`${at.name}: under his words the sun steps back, and right behind a letter no dot is brighter than 12 %`, () => {
  const light = (rows) => { let sum = 0; for (const d of drawn) if (rows.some(([, t, , b]) => d.y > t && d.y < b)) sum += d.a * d.s * d.s; return sum; };
  const it = start(at), bare = start(at); bare.e.words.set([], [], { top: 0, bottom: 0 }); it.run(3000); bare.run(3000); bare.to(0); const without = drawn; let seen = 0, most = 0;
  for (let to = 0; to <= 900; to += 9) {
    it.to(to); const rows = it.shown(); for (const d of drawn) if (rows.some(([l, t, r, b]) => d.x > l && d.x < r && d.y > t && d.y < b)) assert.ok(d.a <= 0.12 + 1e-6, `${JSON.stringify(d)} at ${to}`);
    const under = rows.filter(([, t, , b]) => t > at.stage.y + at.stage.h * 0.3 && b < at.stage.y + at.stage.h * 0.8); if (!under.length) continue;
    const now = light(under), all = drawn; drawn = without; const was = light(under); drawn = all; if (was < 40) continue; seen += 1; most = Math.max(most, now / was);
  }
  assert.ok(seen > 20, String(seen)); assert.ok(most < 0.6, `at most ${most.toFixed(2)} of the light in the rows of words`);
});
