'use strict';
// View-only screen card and memory percent client tests (src/v2/data/novie-screen-card.ts,
// src/v2/surfaces/NovieScreenCard.tsx, src/v2/next/menu/place/index.tsx, novie-tab.ts, novie-tasks.ts).
// Uses made-up viewers and sockets only; no network, no real screen.
const test = require('node:test');
const assert = require('node:assert/strict');
const { startServer, withDom } = require('./v2-dom-harness.cjs');

let server;
test.before(async () => { server = await startServer(); });
test.after(async () => { await server.close(); });

function madeUp(d) {
  const views = [];
  class Line extends d.w.EventTarget {
    constructor(url) { super(); this.url = url; this.sent = []; this.readyState = 1; this.closed = false; }
    send(x) { this.sent.push(x); }
    close() { this.readyState = 3; this.closed = true; }
    shut(code = 1000) { this.readyState = 3; const e = new d.w.Event('close'); e.code = code; this.dispatchEvent(e); }
    fail() { this.readyState = 3; this.dispatchEvent(new d.w.Event('error')); }
  }
  class Viewer {
    constructor(target, line, options) {
      Object.assign(this, { target, line, options, viewOnly: false, focusOnClick: true, gone: false });
      const canvas = d.w.document.createElement('canvas');
      canvas.width = 640;
      canvas.height = 400;
      const cleared = [];
      canvas.getContext = () => ({ clearRect: (...args) => cleared.push(args) });
      canvas.__cleared = cleared;
      target.append(canvas);
      this.canvas = canvas;
      views.push(this);
    }
    disconnect() { this.gone = true; }
  }
  return {
    views,
    tools: {
      load: async () => Viewer,
      open: (url) => new Line(url),
    },
  };
}

test('strict parsing for screen card and memory percent', async () => {
  const M = await server.ssrLoadModule('/src/v2/data/novie-screen-card.ts');
  assert.equal(M.isScreenCardShown({ shown: true }), true);
  for (const bad of [undefined, null, false, true, {}, { shown: false }, { shown: 'true' }, { shown: true, extra: 1 }, [{ shown: true }]]) {
    assert.equal(M.isScreenCardShown(bad), false, JSON.stringify(bad));
  }
  assert.equal(M.memoryPercentOf(0), 0);
  assert.equal(M.memoryPercentOf(42), 42);
  assert.equal(M.memoryPercentOf(100), 100);
  for (let v = 101; v <= 255; v += 1) {
    assert.equal(M.memoryPercentOf(v), null, String(v));
  }
  for (const bad of [undefined, null, -1, 256, 42.5, '42', true, {}, [42]]) {
    assert.equal(M.memoryPercentOf(bad), null, JSON.stringify(bad));
  }
});

test('ScreenCardGate allows opening + 0/2/3 only and blocks key, pointer, clipboard', async () => {
  const { ScreenCardGate } = await server.ssrLoadModule('/src/v2/data/novie-screen-card.ts');
  const gate = new ScreenCardGate();
  // RFB opening (14 bytes)
  assert.equal(gate.allow(new Uint8Array([...Buffer.from('RFB 003.008\n'), 1, 1])), true);
  // SetPixelFormat (0, 20 bytes)
  assert.equal(gate.allow(new Uint8Array([0, ...new Array(19).fill(0)])), true);
  // SetEncodings (2, 2 encodings = 4 + 8 bytes)
  assert.equal(gate.allow(new Uint8Array([2, 0, 0, 2, 0, 0, 0, 1, 0, 0, 0, 7])), true);
  // FramebufferUpdateRequest (3, 10 bytes)
  assert.equal(gate.allow(new Uint8Array([3, 1, 0, 0, 0, 0, 2, 0, 1, 0])), true);
  // Forbidden: key (4), pointer (5), clipboard (6), resize (251), string
  for (const bad of [
    new Uint8Array([4, 1, 0, 0, 0, 0, 0, 65]),
    new Uint8Array([5, 1, 0, 10, 0, 20]),
    new Uint8Array([6, 0, 0, 0, 0, 0, 0, 2, 65, 66]),
    new Uint8Array([251, 0, 0, 0]),
    'not binary',
  ]) {
    const g = new ScreenCardGate();
    g.allow(new Uint8Array([...Buffer.from('RFB 003.008\n'), 1, 1]));
    assert.equal(g.allow(bad), false);
  }
});

test('NovieScreenCard is absent when off, view-only when on, wipes canvas and stays gone on close', async () => {
  await withDom(server, {}, async (d) => {
    const { NovieScreenCard } = await d.ssr('/src/v2/surfaces/NovieScreenCard.tsx');
    const { views, tools } = madeUp(d);

    // Off: nothing drawn, no socket opened.
    const view = await d.mount(d.React.createElement(NovieScreenCard, { shown: false, tools }));
    assert.equal(d.q('[data-novie-screen-card]'), null);
    assert.equal(views.length, 0);

    // On (scoped to a task): opens /api/novie-tab/screen-card?task=... view-only, no Take Over.
    await d.act(() => view.rerender(d.React.createElement(NovieScreenCard, { shown: true, task: 't-1', tools })));
    await d.waitFor(() => views.length === 1, { what: 'card viewer', timeout: 3000 });
    const [v1] = views;
    assert.equal(v1.line.url, '/api/novie-tab/screen-card?task=t-1');
    assert.equal(v1.viewOnly, true);
    assert.equal(v1.focusOnClick, false);
    assert.equal(d.q('[data-novie-screen-card]') !== null, true);
    assert.ok(!/take over|paused|keyboard|paste/i.test(d.w.document.body.textContent));

    // Attempted key (4), pointer (5), and clipboard (6) through line.send are each blocked before hitting socket.
    v1.line.send(new Uint8Array([...Buffer.from('RFB 003.008\n'), 1, 1]));
    v1.line.send(new Uint8Array([4, 1, 0, 0, 0, 0, 0, 65]));
    v1.line.send(new Uint8Array([5, 1, 0, 10, 0, 20]));
    v1.line.send(new Uint8Array([6, 0, 0, 0, 0, 0, 0, 2, 65, 66]));
    assert.equal(v1.line.sent.length, 1, 'only opening reached socket');

    // Close wipes canvas (clearRect + 0x0 + remove), removes card completely, no reconnect while shown stays true.
    await d.act(() => v1.line.shut(1000));
    assert.equal(v1.canvas.width, 0);
    assert.equal(v1.canvas.height, 0);
    assert.equal(v1.canvas.__cleared.length > 0, true);
    assert.equal(d.q('[data-novie-screen-card]'), null);
    assert.equal(d.q('canvas'), null);
    assert.equal(d.w.document.body.textContent.trim(), '');
    await new Promise((r) => setTimeout(r, 250));
    assert.equal(views.length, 1, 'must not auto-reconnect after close');

    // Reset happens only after shown transitions false -> true; error also never reconnects.
    await d.act(() => view.rerender(d.React.createElement(NovieScreenCard, { shown: false, task: 't-1', tools })));
    await d.act(() => view.rerender(d.React.createElement(NovieScreenCard, { shown: true, task: 't-1', tools })));
    await d.waitFor(() => views.length === 2, { what: 'second card viewer', timeout: 3000 });
    await d.act(() => views[1].line.fail());
    assert.equal(views[1].canvas.width, 0);
    assert.equal(views[1].canvas.height, 0);
    assert.equal(d.q('[data-novie-screen-card]'), null);
    await new Promise((r) => setTimeout(r, 250));
    assert.equal(views.length, 2, 'must not auto-reconnect after error');

    // Reset again, then hiding the tab immediately wipes and removes the card.
    await d.act(() => view.rerender(d.React.createElement(NovieScreenCard, { shown: false, task: 't-1', tools })));
    await d.act(() => view.rerender(d.React.createElement(NovieScreenCard, { shown: true, task: 't-1', tools })));
    await d.waitFor(() => views.length === 3, { what: 'third card viewer', timeout: 3000 });
    Object.defineProperty(d.w.document, 'visibilityState', { configurable: true, value: 'hidden' });
    await d.act(() => d.w.document.dispatchEvent(new d.w.Event('visibilitychange')));
    assert.equal(views[2].canvas.width, 0);
    assert.equal(views[2].canvas.height, 0);
    assert.equal(d.q('[data-novie-screen-card]'), null);
    await new Promise((r) => setTimeout(r, 250));
    assert.equal(views.length, 3, 'must not auto-reconnect after hide');
    Object.defineProperty(d.w.document, 'visibilityState', { configurable: true, value: 'visible' });
  });
});

test('NextMemoryPercent draws nothing when absent or invalid, and renders 0..=100 cleanly', async () => {
  await withDom(server, {}, async (d) => {
    const { tellHer } = await d.ssr('/src/v2/data/novie-mood.ts');
    const { NextMemoryPercent } = await d.ssr('/src/v2/next/menu/place/index.tsx');
    await d.act(() => tellHer({ at: 'open', mood: 'awake', working: false, running: false, asleepOver: false, wrote: false, memoryPercent: null, stop: null }));
    await d.mount(d.React.createElement(NextMemoryPercent));
    assert.equal(d.q('[data-next-memory-percent]'), null);

    await d.act(() => tellHer({ at: 'open', mood: 'awake', working: false, running: false, asleepOver: false, wrote: false, memoryPercent: 0, stop: null }));
    assert.equal(d.q('[data-memory-value]').textContent, '0%');
    assert.equal(d.q('[role=meter]').getAttribute('aria-valuenow'), '0');

    await d.act(() => tellHer({ at: 'open', mood: 'awake', working: false, running: false, asleepOver: false, wrote: false, memoryPercent: 68, stop: null }));
    assert.equal(d.q('[data-memory-value]').textContent, '68%');
    assert.equal(d.q('[role=meter]').getAttribute('aria-valuenow'), '68');

    await d.act(() => tellHer(null));
    assert.equal(d.q('[data-next-memory-percent]'), null);
  });
});

test('taskOf sets screenShown only for exact {"shown":true}', async () => {
  const { taskOf } = await server.ssrLoadModule('/src/v2/data/novie-tasks.ts');
  const base = { task: 'e2b1c3d4-2222-4a5b-8c6d-7e8f9a0b1c04', title: 'Test', state: 'working', talk: [], can: {} };
  assert.equal(taskOf(base).screenShown, false);
  assert.equal(taskOf({ ...base, screen: { shown: false } }).screenShown, false);
  assert.equal(taskOf({ ...base, screen: { shown: true, extra: 1 } }).screenShown, false);
  assert.equal(taskOf({ ...base, screen: { shown: true } }).screenShown, true);
});
