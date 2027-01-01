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
    await d.mount(d.React.createElement(NovieScreenCard, { shown: false, tools }));
    assert.equal(d.q('[data-novie-screen-card]'), null);
    assert.equal(views.length, 0);

    // On (scoped to a task): opens /api/novie-tab/screen-card?task=... view-only, no Take Over.
    await d.mount(d.React.createElement(NovieScreenCard, { shown: true, task: 't-1', tools }));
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
    await d.mount(d.React.createElement(NovieScreenCard, { shown: false, task: 't-1', tools }));
    await d.mount(d.React.createElement(NovieScreenCard, { shown: true, task: 't-1', tools }));
    await d.waitFor(() => views.length === 2, { what: 'second card viewer', timeout: 3000 });
    await d.act(() => views[1].line.fail());
    assert.equal(views[1].canvas.width, 0);
    assert.equal(views[1].canvas.height, 0);
    assert.equal(d.q('[data-novie-screen-card]'), null);
    await new Promise((r) => setTimeout(r, 250));
    assert.equal(views.length, 2, 'must not auto-reconnect after error');

    // Reset again, then hiding the tab immediately wipes and removes the card.
    await d.mount(d.React.createElement(NovieScreenCard, { shown: false, task: 't-1', tools }));
    await d.mount(d.React.createElement(NovieScreenCard, { shown: true, task: 't-1', tools }));
    await d.waitFor(() => views.length === 3, { what: 'third card viewer', timeout: 3000 });
    Object.defineProperty(d.w.document, 'visibilityState', { configurable: true, value: 'hidden' });
    await d.act(() => d.w.document.dispatchEvent(new d.w.Event('visibilitychange')));
    assert.equal(views[2].canvas.width, 0);
    assert.equal(views[2].canvas.height, 0);
    assert.equal(d.q('[data-novie-screen-card]'), null);
    await new Promise((r) => setTimeout(r, 250));
    assert.equal(views.length, 3, 'must not auto-reconnect after hide');
    Object.defineProperty(d.w.document, 'visibilityState', { configurable: true, value: 'visible' });

    // On /next quiet talk (openHref set): shows concept frosted strip ("Her screen · Live · Open") linking to Her screen
    // only while a real picture exists, and disappears completely on close with zero reason.
    await d.mount(d.React.createElement(NovieScreenCard, { shown: false, openHref: '#/workspace/novie-computer', tools }));
    await d.mount(d.React.createElement(NovieScreenCard, { shown: true, openHref: '#/workspace/novie-computer', tools }));
    await d.waitFor(() => views.length === 4, { what: 'fourth card viewer', timeout: 3000 });
    await d.waitFor(() => d.q('[data-novie-screen-card-open]') !== null, { what: 'frosted strip link', timeout: 3000 });
    const openLink = d.q('[data-novie-screen-card-open]');
    assert.equal(openLink.getAttribute('href'), '#/workspace/novie-computer');
    assert.match(openLink.textContent, /Her computer.*Live.*Open/s);
    assert.ok(d.q('[data-novie-screen-card]').classList.contains('nx-shot'));
    assert.ok(openLink.classList.contains('nx-shot-cap'));
    await d.act(() => views[3].line.shut(1000));
    assert.equal(d.q('[data-novie-screen-card]'), null);
    assert.equal(d.q('[data-novie-screen-card-open]'), null);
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

test('open talk polls status every 5s when idle (2s while streaming), nothing when hidden/locked/away, at once on return, and keeps card on transient status error', async () => {
  await withDom(server, {}, async (d) => {
    const { NovieTab } = await d.ssr('/src/v2/data/novie-tab.ts');
    const tick = () => new Promise((r) => setTimeout(r, 0));
    let now = Date.now();
    let visible = true;
    let statusBody = { unlocked: true, novie: 'awake', runs: [], waiting: [], doing: null };
    let statusError = false;
    let statusCalls = 0;
    const timers = [];
    let streamController = null;
    const deps = {
      fetch: async (path) => {
        if (path === '/api/novie-tab/status') {
          statusCalls += 1;
          if (statusError) throw new Error('boom');
          return new Response(JSON.stringify(statusBody), { status: 200, headers: { 'content-type': 'application/json' } });
        }
        if (path.startsWith('/api/novie-tab/history')) {
          return new Response(JSON.stringify({ messages: [], older: null }), { status: 200, headers: { 'content-type': 'application/json' } });
        }
        if (path === '/api/novie-tab/send') {
          const body = new ReadableStream({
            start(c) {
              streamController = c;
              c.enqueue(new TextEncoder().encode('data: {"event":"accepted","run":"r_1"}\n\n'));
            },
          });
          return new Response(body, { status: 200, headers: { 'content-type': 'text/event-stream' } });
        }
        return new Response('{}', { status: 200, headers: { 'content-type': 'application/json' } });
      },
      touch: async () => ({}),
      make: async () => ({}),
      uuid: () => 'e2b1c3d4-2222-4a5b-8c6d-7e8f9a0b1c04',
      tab: () => 'tab-1',
      now: () => now,
      later: (fn, ms) => {
        const entry = { fn, ms, cancelled: false };
        timers.push(entry);
        return () => { entry.cancelled = true; };
      },
      visible: () => visible,
      opening: { take: () => false, still: () => false },
    };
    const tab = new NovieTab('u1', deps);
    const unsub = tab.subscribe(() => {});

    // Initial open (idle, unlocked, awake, visible)
    await tab.open();
    await tick();
    assert.equal(tab.snapshot().at, 'open');
    assert.equal(tab.snapshot().screenShown, false);

    // Every 5 s while idle on screen (no round of his visible) picks up screen.shown
    const beforeIdle = statusCalls;
    statusBody = { unlocked: true, novie: 'awake', runs: [], waiting: [], doing: null, screen: { shown: true } };
    for (let i = 0; i < 6; i += 1) {
      now += 5000;
      await tab.glance();
      await tick();
    }
    assert.equal(statusCalls - beforeIdle, 6, 'idle open talk polls status every 5s via glance()');
    assert.equal(tab.snapshot().screenShown, true, 'picks up screen.shown outside his round');

    // Transient /status error must NOT cut screenShown (server cut owns gone)
    statusError = true;
    now += 5000;
    await tab.glance();
    await tick();
    assert.equal(tab.snapshot().screenShown, true, 'transient status error leaves card decision to server');
    statusError = false;

    // Hidden: nothing polled
    visible = false;
    const beforeHidden = statusCalls;
    now += 60000;
    await tab.glance();
    await tick();
    assert.equal(statusCalls, beforeHidden, 'nothing polled while hidden');

    // At once when he comes back
    visible = true;
    await tab.open();
    await tick();
    assert.equal(statusCalls, beforeHidden + 1, 'checks status immediately on return');

    // Away: nothing polled by glance
    statusBody = { unlocked: true, novie: 'away', wakes: new Date(now + 600000).toISOString(), runs: [], waiting: [], doing: null };
    now += 5000;
    await tab.glance();
    await tick();
    const beforeAway = statusCalls;
    now += 60000;
    await tab.glance();
    await tick();
    assert.equal(statusCalls, beforeAway, 'nothing polled while away');

    // Back to awake and start a streaming round -> polls every 2 s
    statusBody = { unlocked: true, novie: 'awake', runs: [], waiting: [], doing: null, screen: { shown: true } };
    await tab.open();
    await tick();
    timers.length = 0;
    tab.type('Hello');
    const sendPromise = tab.send();
    await tick();
    await tick();
    const streamTimer = timers.find((t) => !t.cancelled && t.ms === 2000);
    assert.ok(streamTimer, 'schedules 2s status poll while round streams');

    // Transient error during stream leaves screenShown true
    statusError = true;
    const beforeStreamErr = statusCalls;
    streamTimer.fn();
    await tick();
    assert.equal(statusCalls, beforeStreamErr + 1);
    assert.equal(tab.snapshot().screenShown, true, 'transient stream status error does not cut card');
    statusError = false;

    // Returning while streaming checks immediately
    const beforeReturnStream = statusCalls;
    await tab.open();
    await tick();
    assert.equal(statusCalls, beforeReturnStream + 1, 'return while streaming checks status at once');

    // Locked: nothing polled
    statusBody = { unlocked: false };
    await tab.open();
    await tick();
    // Force lock via refresh when stream finishes
    if (streamController) {
      streamController.enqueue(new TextEncoder().encode('data: {"event":"end"}\n\n'));
      streamController.close();
    }
    await sendPromise.catch(() => {});
    await tick();
    assert.equal(tab.snapshot().at, 'locked');
    assert.equal(tab.snapshot().screenShown, false);
    const beforeLocked = statusCalls;
    now += 60000;
    await tab.glance();
    await tick();
    assert.equal(statusCalls, beforeLocked, 'nothing polled while locked');

    unsub();
    tab.close();
  });
});
