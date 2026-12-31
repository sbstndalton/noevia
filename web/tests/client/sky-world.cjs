'use strict';
// What the tests of the sky share (next-sky.test.cjs, next-sky-lights.test.cjs): the engine and its parts, a screen clock and a canvas of their own that write down every dot.
const { startServer } = require('./v2-dom-harness.cjs');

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
async function open() {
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
  return { server, engine, parts, words, skyBehind, moonMod, room, mb, finger };
}
async function close() { await server.close(); for (const [k, d] of Object.entries(had)) if (d) Object.defineProperty(global, k, d); else delete global[k]; }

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

module.exports = { open, close, start, canvas, made, store, word, PAINT, STAGE, LINES };
