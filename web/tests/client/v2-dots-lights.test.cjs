'use strict';
// Task lights in the dot engine (src/v2/lib/dots/engine.ts, lights.ts): always 2,400 dots, lent from dust and returned, never lent twice even alongside asks(); white swarms, yellow meteors, green comets, quiet leave vs done wave, and nothing travels with reduced motion.
const test = require('node:test');
const assert = require('node:assert/strict');
const { startServer } = require('./v2-dom-harness.cjs');

let server, engine, parts, words;
const PAINT = {
  ink: 'ink',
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
test.before(async () => {
  server = await startServer();
  engine = await server.ssrLoadModule('/src/v2/lib/dots/engine.ts');
  parts = await server.ssrLoadModule('/src/v2/lib/dots/pictures.ts');
  words = await server.ssrLoadModule('/src/v2/lib/dots/words.ts');
  for (const k of ['document', 'window', 'requestAnimationFrame', 'cancelAnimationFrame']) had[k] = Object.getOwnPropertyDescriptor(global, k);
  global.document = { get hidden() { return made.hidden; }, addEventListener: (_n, f) => { made.turned = f; }, removeEventListener: (_n, f) => { if (made.turned === f) made.turned = null; }, createElement: canvas };
  global.window = { devicePixelRatio: 2 };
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

/** Ensures no dot index is owned twice across asks(), active tasks, and fading dots, and only dust is ever lent. */
function assertNoDoubleLend(e, label) {
  const seen = new Set();
  const take = (i, who) => {
    assert.ok(i >= parts.PICTURE + parts.HORIZON && i < engine.COUNT, `${label}: ${who} took non-dust ${i}`);
    assert.ok(!seen.has(i), `${label}: ${who} double-lent ${i}`);
    assert.equal(e.lent[i], 1, `${label}: ${who} dot ${i} not marked lent`);
    seen.add(i);
  };
  if (e.waits) for (const i of e.waits.crew) take(i, 'asks');
  for (const k of e.taskList) for (const i of k.crew) take(i, `task:${k.id}`);
  for (const g of e.going) take(g.i, 'going');
  const marked = [...e.lent].filter(Boolean).length;
  assert.equal(marked, seen.size, `${label}: lent count mismatch (${marked} vs ${seen.size})`);
}

const lentCount = (e) => [...e.lent].filter(Boolean).length;

test('each state change at 24, 60 and 120 fps keeps 2,400 dots, borrows only dust, and returns everything', () => {
  const sequence = [
    [[{ id: 't1', state: 'working' }], []],
    [[{ id: 't1', state: 'needs' }], []],
    [[{ id: 't1', state: 'working' }], []],
    [[{ id: 't1', state: 'ready' }], []],
    [[], ['t1']],
    [[{ id: 't2', state: 'ready' }], []],
    [[{ id: 't2', state: 'needs' }], []],
    [[{ id: 't2', state: 'ready' }], []],
    [[], []], // left without done
  ];
  for (const fps of [24, 60, 120]) {
    const { e, run } = start();
    for (let s = 0; s < sequence.length; s++) {
      const [list, done] = sequence[s];
      e.tasks(list, done);
      assertNoDoubleLend(e, `fps=${fps} step=${s}`);
      run(1400, fps, (drawn) => {
        assert.equal(drawn.length, engine.COUNT, `fps=${fps} step=${s}`);
        assertNoDoubleLend(e, `fps=${fps} step=${s} frame`);
        const faint = drawn.filter((d) => d.a < 0.12 - 1e-6).length;
        assert.ok(faint <= e.going.length, `fps=${fps} step=${s}: ${faint} faint`);
      });
    }
    run(4000, fps);
    assert.equal(lentCount(e), 0, `fps=${fps}: all returned`);
    assert.equal(made.raf, null, `fps=${fps}: loop stopped`);
    assert.ok(e.check().pass, `fps=${fps}: ${JSON.stringify(e.check())}`);
  }
});

test('8 tasks changing at random 1,000 times alongside asks(): always 2,400, nothing lent twice, everything returned', () => {
  const r = parts.rng(42);
  const states = ['working', 'needs', 'ready'];
  const { e, run } = start();
  const active = new Map();
  let nextId = 0;
  for (let step = 0; step < 1000; step++) {
    const done = [];
    const pick = Math.floor(r() * 4);
    if (pick === 0 && active.size < 8) {
      active.set(`k${nextId++}`, states[Math.floor(r() * 3)]);
    } else if (pick === 1 && active.size > 0) {
      const keys = [...active.keys()];
      const id = keys[Math.floor(r() * keys.length)];
      if (active.get(id) === 'ready' && r() < 0.5) done.push(id);
      active.delete(id);
    } else if (pick === 2 && active.size > 0) {
      const keys = [...active.keys()];
      const id = keys[Math.floor(r() * keys.length)];
      active.set(id, states[Math.floor(r() * 3)]);
    }
    if (step % 17 === 0) e.asks(step % 34 === 0 ? `q${step}` : null);
    e.tasks([...active.entries()].map(([id, state]) => ({ id, state })), done);
    assertNoDoubleLend(e, `rand ${step}`);
    if (step % 5 === 0) {
      run(80, 60, (drawn) => {
        assert.equal(drawn.length, engine.COUNT, `rand ${step} drawn`);
        assertNoDoubleLend(e, `rand ${step} frame`);
      });
    }
  }
  e.asks(null);
  e.tasks([]);
  run(5000, 60, (drawn) => assert.equal(drawn.length, engine.COUNT));
  assert.equal(lentCount(e), 0, 'all dust returned after 1,000 changes');
  assert.equal(made.raf, null, 'loop stops when nothing remains');
  assert.ok(e.check().pass, JSON.stringify(e.check()));
});

test('two tasks changing in the same frame stay disjoint and emit only the right waves', () => {
  const { e, run } = start();
  e.tasks([{ id: 'a', state: 'needs' }, { id: 'b', state: 'ready' }]);
  run(2000, 60);
  assert.equal(e.taskList.find((k) => k.id === 'a').crew.length, engine.TAIL.needs);
  assert.equal(e.taskList.find((k) => k.id === 'b').crew.length, engine.TAIL.ready);
  assertNoDoubleLend(e, 'before');
  e.waves = [];
  // Same frame: a answered (needs -> working), b completed (done), c starts working.
  e.tasks([{ id: 'a', state: 'working' }, { id: 'c', state: 'working' }], ['b']);
  assertNoDoubleLend(e, 'same frame');
  const doneWaves = e.waves.filter((w) => w.done);
  assert.equal(doneWaves.length, 1, 'one green done wave for b');
  assert.equal(doneWaves[0].hue, 3);
  assert.equal(e.taskList.find((k) => k.id === 'a').crew.length, engine.SWARM);
  assert.equal(e.taskList.find((k) => k.id === 'c').crew.length, engine.SWARM);
  run(4000, 60, (drawn) => assert.equal(drawn.length, engine.COUNT));
  assert.ok(e.check().pass);
});

test('a 9th task is ignored and nothing breaks', () => {
  const { e, run } = start();
  const nine = Array.from({ length: 9 }, (_, i) => ({ id: `t${i}`, state: 'working' }));
  e.tasks(nine);
  assert.equal(e.taskList.length, engine.MAX_TASKS);
  assert.ok(!e.taskList.some((k) => k.id === 't8'));
  assertNoDoubleLend(e, 'nine');
  run(1000, 60, (drawn) => assert.equal(drawn.length, engine.COUNT));
  assert.equal(lentCount(e), engine.MAX_TASKS * engine.SWARM);
});

test('only a ready task named in done gets the green wave; a task that merely leaves goes out quietly', () => {
  const { e, run } = start();
  e.tasks([{ id: 'r1', state: 'ready' }, { id: 'r2', state: 'ready' }, { id: 'w1', state: 'working' }, { id: 'n1', state: 'needs' }]);
  run(2000, 60);
  e.waves = [];
  // r2 leaves without done; w1 and n1 are in done but are not ready.
  e.tasks([{ id: 'r1', state: 'ready' }], ['w1', 'n1']);
  assert.equal(e.waves.filter((w) => w.done).length, 0, 'no green wave without ready + done');
  // r1 leaves with done -> green wave, and dots move at most 1 px.
  const beforeX = e.x.slice(), beforeY = e.y.slice();
  e.tasks([], ['r1']);
  const doneWaves = e.waves.filter((w) => w.done);
  assert.equal(doneWaves.length, 1);
  assert.equal(doneWaves[0].hue, 3);
  let sawGreen = 0;
  run(2500, 60, (drawn) => {
    for (const d of drawn) if (/^gflow/.test(d.paint)) sawGreen++;
  });
  assert.ok(sawGreen > 100, `saw ${sawGreen} green-tinted dots`);
  for (let i = 0; i < parts.PICTURE; i++) {
    assert.ok(Math.hypot(e.x[i] - beforeX[i], e.y[i] - beforeY[i]) <= 1.05, `picture dot ${i} moved too far`);
  }
  run(2000, 60);
  assert.equal(lentCount(e), 0);
  assert.equal(made.raf, null);
});

test('reduced motion: nothing travels on task changes and the green wave stays in place', () => {
  const { e, run } = start({ reduced: true });
  run(500, 60);
  const homeX = e.x.slice(), homeY = e.y.slice();
  e.tasks([{ id: 'r1', state: 'ready' }]);
  run(2000, 60);
  assert.equal(e.taskList[0].crew.length, engine.TAIL.ready);
  assert.equal(e.taskList[0].merged, true);
  assert.equal(made.raf, null, 'reduced motion stops with no work');
  e.tasks([], ['r1']);
  let near = 0;
  run(4000, 60, (drawn) => {
    near += drawn.filter((d) => /^gflow/.test(d.paint)).length;
    assert.equal(drawn.length, engine.COUNT);
  });
  assert.ok(near > 20, `expected near-spot green tint, got ${near}`);
  for (let i = 0; i < parts.PICTURE; i++) {
    assert.ok(Math.abs(e.x[i] - homeX[i]) < 0.01 && Math.abs(e.y[i] - homeY[i]) < 0.01, `dot ${i} moved`);
  }
  assert.equal(lentCount(e), 0);
  assert.equal(made.raf, null);
});

test('with words over a task light it moves beside them', () => {
  LINES.at = -1000;
  const { e, run } = start();
  e.tasks([{ id: 'm1', state: 'needs' }]);
  run(1500, 60);
  const k = e.taskList[0];
  LINES.at = 110;
  e.over();
  run(3000, 60);
  const head = k.crew[0];
  assert.ok(!word(e.x[head], e.y[head]), 'head stays clear of words');
  if (k.aside) assert.ok(k.crew.every((i) => Math.abs(e.x[i] - e.x[head]) < 3), 'tail runs straight up beside words');
  LINES.at = -1000;
});
