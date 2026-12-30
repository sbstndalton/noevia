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
  const run = (ms) => { for (const end = now + ms; now < end;) { now += 1000 / 60; const f = raf; raf = null; if (!f) break; const was = drawn; drawn = []; f(now); if (!drawn.length) drawn = was; } };
  return { e, run, to: (y, settled = true) => { scrolled = y; if (settled) e.cover = null; e.over(); run(settled ? 60 : 17); }, shown: () => boxes.map(([l, t, r, b]) => [l, t - scrolled, r, b - scrolled]).filter(([, t, , b]) => b > at.stage.y && t < at.H - 150) };
}
/** The most dots that lie along the line's own curve, at whatever height, within 2 px; beside the sun, whose rows are level too. As a part of `whole` it says how much of a line is left. */
function along(e, { stage }) {
  const base = e.horizon(stage.x), ys = drawn.filter((d) => Math.abs(d.x - e.cx) > e.R * 1.05 && d.x > stage.x + 4 && d.x < stage.x + stage.w - 4).map((d) => d.y - (e.horizon(d.x) - base) - base).filter((y) => Math.abs(y) < 70);
  let best = 0; for (let y = -64; y <= 64; y += 1) best = Math.max(best, ys.filter((v) => Math.abs(v - y) <= 2).length); return best;
}
/** The line without any words. */
function bareLine(at) { const free = start(at); free.e.words.set([], [], { top: 0, bottom: 0 }); free.to(0); free.run(3000); return along(free.e, at); }

for (const at of PLACES) test(`${at.name}: at every place of the talk no line runs through his words or between them`, () => {
  const whole = bareLine(at); assert.ok(whole > 100, `without words it is there: ${whole}`);
  const it = start(at); it.run(3000); const y = it.e.horizon(it.e.cx); let worst = [0, 0], places = 0;
  for (let to = 0; to <= 900; to += 3) {
    it.to(to); if (!it.shown().some(([, t]) => t < y + 2)) continue; // only where words lie over it, or have gone past it
    places += 1; const is = along(it.e, at); if (is > worst[0]) worst = [is, to];
  }
  assert.ok(places > 200, String(places)); assert.ok(worst[0] < whole * 0.4, `scrolled to ${worst[1]}: ${worst[0]} of its ${whole} dots still make a line`);
});
for (const at of PLACES) test(`${at.name}: while the talk goes on scrolling, neither`, () => {
  const whole = bareLine(at), it = start(at); it.run(3000); let worst = [0, 0];
  for (let to = 0; to <= 900; to += 6) { it.to(to, false); if (to < 90) continue; const is = along(it.e, at); if (is > worst[0]) worst = [is, to]; }
  assert.ok(worst[0] < whole * 0.45, `at ${worst[1]}: ${worst[0]} of ${whole}`);
});
for (const at of PLACES) test(`${at.name}: under his words the sun steps back, and right behind a letter no dot is brighter than 12 %`, () => {
  // Beside the letters, in their rows and between them: right behind one each dot is faint anyway, and would hide it if the picture itself didn't step back.
  const light = (rows) => { const first = Math.min(...rows.map(([, t]) => t)), last = Math.max(...rows.map(([, , , b]) => b)); let sum = 0; for (const d of drawn) if (d.y > first + 45 && d.y < last && !rows.some(([l, t, r, b]) => d.x > l - 6 && d.x < r + 6 && d.y > t - 5 && d.y < b + 5)) sum += d.a * d.s * d.s; return sum; };
  const bare = start(at); bare.e.words.set([], [], { top: 0, bottom: 0 }); bare.to(0); bare.run(3000); const without = drawn, it = start(at); it.run(3000); let seen = 0, most = 0; // one after the other: they share the screen's clock
  for (let to = 0; to <= 900; to += 9) {
    it.to(to); const rows = it.shown(); for (const d of drawn) if (d.y > at.stage.y && d.y < at.H - 150 && rows.some(([l, t, r, b]) => d.x > l && d.x < r && d.y > t && d.y < b)) assert.ok(d.a <= 0.12 + 1e-6, `${JSON.stringify(d)} at ${to}`);
    const under = rows.filter(([, t, , b]) => t > at.stage.y + 10 && b < at.stage.y + at.stage.h * 0.9); if (!under.length) continue;
    const now = light(under), all = drawn; drawn = without; const was = light(under); drawn = all; if (was < 40) continue; seen += 1; most = Math.max(most, now / was);
  }
  assert.ok(seen > 20, String(seen)); assert.ok(most < 0.7, `up to ${most.toFixed(2)} of its light is left beside the words`);
});
