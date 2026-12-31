'use strict';
const test = require('node:test');
const assert = require('node:assert/strict');
const { startServer } = require('./v2-dom-harness.cjs');

test('palette frames recolour the existing planet synchronously, even at rest', async (t) => {
  const server = await startServer();
  t.after(() => server.close());
  const { NoeviaDots } = await server.ssrLoadModule('/src/v2/lib/dots/engine.ts');
  const { PICTURES } = await server.ssrLoadModule('/src/v2/lib/dots/pictures.ts');
  const drawn = new Set(); let canvases = 0;
  function canvas() {
    canvases++;
    const c = { style: {} };
    const ctx = {
      setTransform() {}, beginPath() {}, arc() {}, rect() {}, clearRect() {},
      fill() { c.colour = this.fillStyle; },
      fillRect() { c.colour = this.fillStyle; },
      drawImage(source) { drawn.add(source.colour); },
    };
    return Object.assign(c, { getContext: () => ctx });
  }
  for (const key of ['document', 'window', 'requestAnimationFrame', 'cancelAnimationFrame']) {
    const old = Object.getOwnPropertyDescriptor(global, key);
    t.after(() => { if (old) Object.defineProperty(global, key, old); else delete global[key]; });
  }
  global.document = { hidden: false, createElement: canvas, addEventListener() {}, querySelector: () => null };
  global.window = { devicePixelRatio: 1 };
  let pending;
  global.requestAnimationFrame = (fn) => { pending = fn; return 1; };
  global.cancelAnimationFrame = () => { pending = null; };
  const dots = new NoeviaDots({ back: canvas(), reduced: true });
  const paint = (accent) => dots.paint({ ink: '#eeeeee', accent, yellow: '#ffff00', dust: null, flow: [] }, true);
  dots.concept = true;
  dots.show(PICTURES.planet);
  paint('#e0b39b');
  assert.equal(drawn.size, 0, 'no paint before placement');
  dots.place(390, 844, { x: 0, y: 54, w: 390, h: 240 });
  assert.ok(drawn.has('#e0b39b'), 'initial placement has accent');
  const x = dots.x.slice(), y = dots.y.slice(), scheduled = pending;
  const initialCount = canvases;
  for (const colour of ['#b7df7e', '#ffa8d0', '#eeeeee', '#e0b39b']) {
    drawn.clear();
    paint(colour);
    assert.ok(drawn.has(colour), 'new accent without running a queued callback');
    assert.deepEqual(dots.x, x);
    assert.deepEqual(dots.y, y);
    assert.equal(pending, scheduled);
    assert.equal(canvases, initialCount, 'reuses stamps and sprites');
  }
  dots.leaveOff();
  drawn.clear();
  paint('#ffa8d0');
  assert.equal(drawn.size, 0, 'no repaint after leaving');
  assert.equal(pending, null);
});
