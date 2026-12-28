'use strict';
// A jump to a part of a page that is still loading: it glides there once, and as the parts above it grow it stays the one in view, until he moves the page himself.
const test = require('node:test');
const assert = require('node:assert/strict');
const { startServer, withDom } = require('./v2-dom-harness.cjs');

let server;
test.before(async () => { server = await startServer(); });
test.after(async () => { await server.close(); });

test('a glide is aimed again when the page above grows, and his own move ends that', async () => {
  await withDom(server, { hash: '#/chat', handler: () => undefined }, async (d) => {
    const { holdInView } = await d.ssr('/src/v2/lib/hold-in-view.ts');
    const doc = d.w.document, pane = doc.createElement('div'), part = doc.createElement('section'); pane.id = 'made-up-page'; part.id = 'made-up-part'; pane.style.overflowY = 'auto'; pane.append(part); doc.body.append(pane);
    let at = 1000, looking = null, watched = 0; const glides = [];
    pane.getBoundingClientRect = () => ({ top: 0, height: at + 500 }); part.getBoundingClientRect = () => ({ top: at - pane.scrollTop }); pane.scrollBy = (to) => { glides.push(to); };
    const real = global.ResizeObserver; global.ResizeObserver = class { constructor(f) { looking = f; } observe() { watched += 1; } disconnect() { watched -= 1; } };
    try {
      for (const first of ['smooth', 'auto']) {
        at = 1000; pane.scrollTop = 0; glides.length = 0;
        holdInView('#made-up-part', '#made-up-page', 4000, first); assert.equal(watched, 1);
        looking(); // an observer always speaks once at the beginning
        if (first === 'smooth') { holdInView('#made-up-part', '#made-up-page', 4000, first); at = 1600; looking(); assert.equal(pane.scrollTop, 1600, 'it grew before the observer spoke at all'); d.w.dispatchEvent(new d.w.Event('wheel')); at = 1000; pane.scrollTop = 0; glides.length = 0; holdInView('#made-up-part', '#made-up-page', 4000, first); looking(); }
        assert.deepEqual([glides.length, pane.scrollTop], first === 'smooth' ? [1, 0] : [0, 1000], `${first}: on its way, and the first word of the observer ends no glide`);
        at = 3100; looking(); assert.equal(pane.scrollTop, 3100, `${first}: THE PART IS LOST WHEN THE PAGE ABOVE IT GROWS`);
        d.w.dispatchEvent(new d.w.Event('wheel')); assert.equal(watched, 0, `${first}: he moves the page himself`);
      }
    } finally { global.ResizeObserver = real; pane.remove(); }
  });
});
