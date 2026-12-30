'use strict';
// When his words need a second line beside the buttons they get the whole width, and the buttons go below (src/v2/lib/tall-box.ts). jsdom lays nothing out, so a made-up width does.
const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const { startServer, withDom } = require('./v2-dom-harness.cjs');

let server;
test.before(async () => { server = await startServer(); });
test.after(async () => { await server.close(); });
const LINE = 24, PAD = 20;

/** The form with the box in it: `beside` letters fit on one line next to the buttons, `whole` on one of the whole width. */
async function made(d, { beside = 10, whole = 14 } = {}) {
  const { isTall, useTallBox } = await d.ssr('/src/v2/lib/tall-box.ts'), R = d.React, E = R.createElement, seen = [];
  function Box({ text }) {
    const form = R.useRef(null), box = R.useRef(null); useTallBox(form, box, text);
    R.useLayoutEffect(() => { seen.push(form.current.hasAttribute('data-tall')); });
    return E('form', { ref: (el) => { form.current = el; if (el) Object.defineProperty(el, 'clientWidth', { configurable: true, get: () => 300 }); } }, E('textarea', {
      ref: (el) => { box.current = el; if (el) { el.style.cssText = `line-height:${LINE}px;padding-top:${PAD / 2}px;padding-bottom:${PAD / 2}px`; Object.defineProperty(el, 'scrollHeight', { configurable: true, get: () => PAD + LINE * Math.max(1, Math.ceil(el.value.length / (el.form.hasAttribute('data-tall') ? whole : beside))) }); } },
      value: text, onChange() {},
    }));
  }
  const write = (text) => d.mount(E(Box, { text }));
  return { write, isTall, seen, tall: () => d.q('form').hasAttribute('data-tall') };
}

test('one line stands beside the buttons, and from the second one on the words have the whole width', async () => {
  await withDom(server, {}, async (d) => {
    const b = await made(d);
    for (const [text, tall] of [['', false], ['ten signs.', false], ['eleven sign', true], ['a\nb', true], ['short', false]]) { await b.write(text); assert.equal(b.tall(), tall, JSON.stringify(text)); }
  });
});

test('at the edge it does not jump to and fro: words that fit on one wide line, and not beside the buttons, keep the wide one', async () => {
  await withDom(server, {}, async (d) => {
    const b = await made(d), said = [];
    for (let n = 8; n <= 16; n += 1) { await b.write('x'.repeat(n)); await b.write('x'.repeat(n)); said.push(b.tall()); }
    assert.deepEqual(said, [8, 9, 10, 11, 12, 13, 14, 15, 16].map((n) => n > 10), 'one change on the way there');
    for (let n = 16; n >= 8; n -= 1) { await b.write('x'.repeat(n)); assert.equal(b.tall(), n > 10, `and one on the way back: ${n}`); }
  });
});

test('looking at it changes nothing: where he has scrolled in long words stays', async () => {
  await withDom(server, {}, async (d) => {
    const b = await made(d); await b.write('x'.repeat(400)); const box = d.q('textarea'), form = d.q('form'); box.scrollTop = 120;
    const take = form.removeAttribute.bind(form); form.removeAttribute = (n) => { take(n); box.scrollTop = 0; }; // a browser may move it when the box gets another shape
    assert.equal(b.isTall(form, box), true); assert.equal(box.scrollTop, 120); assert.equal(form.hasAttribute('data-tall'), true);
  });
});

test('a box that gets lower keeps the end of his words in view while he writes there, and moves nothing when he is further up', async () => {
  await withDom(server, {}, async (d) => {
    const { keepsEnd } = await d.ssr('/src/v2/lib/tall-box.ts'), box = d.w.document.createElement('textarea'); let high = 200;
    d.w.document.body.append(box); box.value = 'x'.repeat(300); Object.defineProperties(box, { clientHeight: { get: () => high }, scrollHeight: { get: () => 600 } });
    const at = (from, was, now) => { box.setSelectionRange(from, from); box.scrollTop = 50; high = now; keepsEnd(box, was); return box.scrollTop; };
    assert.equal(at(300, 200, 92), 600); assert.equal(at(40, 200, 92), 50, 'in the middle'); assert.equal(at(300, 92, 200), 50, 'higher');
  });
});

test('nine lines at most, by what he sees with the keyboard open, and fewer while she asks something', () => {
  const css = fs.readFileSync(path.join(__dirname, '../../src/v2/surfaces/novie-chat.css'), 'utf8');
  assert.match(css, /\.nt-box \.composer > textarea \{[^}]*max-height: min\(9lh \+ 20px, var\(--box-most\)\)/);
  assert.match(css, /\.nt-box \{ --box-most: calc\(var\(--visible-viewport-height, 100dvh\) \* \.4\) \}/); assert.match(css, /\.nt\[data-asks\] \.nt-box \{ --box-most: min\(4lh \+ 20px, var\(--visible-viewport-height, 100dvh\) \* \.2\) \}/);
});
