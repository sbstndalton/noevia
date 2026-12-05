'use strict';
// #177 (port of noevia#2906): an upward wheel or key leaves "follow the stream" at once. The browser applies a wheel as a
// scroll animation, so a streamed chunk landing before its first frame used to pin the view to the end again and cancel it.
// Part 1: the pure decisions (src/shared/scroll-away.ts). Part 2: the v2 chat surface in jsdom through Vite SSR with a
// controllable stream; layout is faked (jsdom has none), so what is asserted is whether the app wrote scrollTop.
const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs'), path = require('node:path'), vm = require('node:vm'), ts = require('typescript');
const { startServer, withDom, json } = require('./v2-dom-harness.cjs');

const code = ts.transpileModule(fs.readFileSync(path.join(__dirname, '../../src/shared/scroll-away.ts'), 'utf8'),
  { compilerOptions: { module: ts.ModuleKind.CommonJS, target: ts.ScriptTarget.ES2022 } }).outputText;
const mod = {};
vm.runInNewContext(code, { exports: mod });
const { wheelLeavesEnd, keyLeavesEnd, touchLeavesEnd, TOUCH_SLOP, reconcileScroll, isNearEnd } = mod;

const scroller = (over = {}) => ({ scrollHeight: 2000, clientHeight: 500, scrollTop: 1500, parentElement: null, ...over });

test('pure: only an upward wheel on something that overflows leaves the end', () => {
  const s = scroller();
  assert.equal(wheelLeavesEnd(-120, s, s), true);
  assert.equal(wheelLeavesEnd(120, s, s), false);
  assert.equal(wheelLeavesEnd(0, s, s), false);
  assert.equal(wheelLeavesEnd(-120, scroller({ scrollHeight: 400 }), s), false, 'nothing to scroll');
});

test('pure: a wheel a nested scroller (a code block) can still use is not the reader leaving the stream', () => {
  const s = scroller();
  const block = { scrollHeight: 400, clientHeight: 100, scrollTop: 150, parentElement: s };
  const inner = { scrollHeight: 20, clientHeight: 20, scrollTop: 0, parentElement: block };
  assert.equal(wheelLeavesEnd(-120, s, inner), false);
  block.scrollTop = 0; // the block is already at its top: the wheel goes on to the transcript
  assert.equal(wheelLeavesEnd(-120, s, inner), true);
});

test('pure: ArrowUp, PageUp and Home leave; other keys, modifiers and text fields do not', () => {
  const s = scroller();
  for (const key of ['ArrowUp', 'PageUp', 'Home']) assert.equal(keyLeavesEnd({ key, target: s }, s), true, key);
  for (const key of ['ArrowDown', 'PageDown', 'End', 'a', ' ']) assert.equal(keyLeavesEnd({ key, target: s }, s), false, key);
  for (const mod of ['ctrlKey', 'metaKey', 'altKey', 'shiftKey']) assert.equal(keyLeavesEnd({ key: 'ArrowUp', target: s, [mod]: true }, s), false, mod);
  assert.equal(keyLeavesEnd({ key: 'ArrowUp', target: { tagName: 'TEXTAREA' } }, s), false);
  assert.equal(keyLeavesEnd({ key: 'Home', target: { tagName: 'input' } }, s), false);
  assert.equal(keyLeavesEnd({ key: 'Home', target: { tagName: 'DIV', isContentEditable: true } }, s), false);
  assert.equal(keyLeavesEnd({ key: 'ArrowUp', target: s }, scroller({ scrollHeight: 400 })), false, 'nothing to scroll');
});

test('pure: the first frames of an upward scroll, still inside the threshold, do not re-arm following', () => {
  assert.equal(isNearEnd({ scrollHeight: 2000, clientHeight: 500, scrollTop: 1480 }), true);
  assert.deepEqual({ ...reconcileScroll(true, 1500, { scrollHeight: 2000, clientHeight: 500, scrollTop: 1480 }) }, { away: true, end: null }, 'moving up, inside the threshold: still away');
  assert.deepEqual({ ...reconcileScroll(true, 1480, { scrollHeight: 2000, clientHeight: 500, scrollTop: 1200 }) }, { away: false, end: false }, 'outside the threshold: really away');
  assert.deepEqual({ ...reconcileScroll(true, 1200, { scrollHeight: 2000, clientHeight: 500, scrollTop: 1500 }) }, { away: false, end: true }, 'a downward scroll back to the end resumes following');
  assert.deepEqual({ ...reconcileScroll(false, 1500, { scrollHeight: 2000, clientHeight: 500, scrollTop: 1480 }) }, { away: false, end: true }, 'without the flag, the position decides as before');
});

test('pure: a Ctrl-wheel (pinch-zoom, browser zoom) never leaves the end', () => {
  const s = scroller();
  assert.equal(wheelLeavesEnd(-120, s, s, true), false);
  assert.equal(wheelLeavesEnd(-120, s, s, false), true);
  assert.equal(wheelLeavesEnd(-120, s, s), true, 'the flag is optional');
});

test('pure: a finger dragged down the screen (content scrolling up) past the slop leaves the end', () => {
  const s = scroller();
  assert.equal(TOUCH_SLOP, 4);
  assert.equal(touchLeavesEnd(300, 320, s, s), true);
  assert.equal(touchLeavesEnd(300, 305, s, s), true, 'just past the slop');
  assert.equal(touchLeavesEnd(300, 304, s, s), false, 'exactly the slop is still a tap-sized wobble');
  assert.equal(touchLeavesEnd(300, 300, s, s), false);
  assert.equal(touchLeavesEnd(300, 250, s, s), false, 'a finger moving up the screen scrolls toward the end');
  assert.equal(touchLeavesEnd(300, 320, scroller({ scrollHeight: 400 }), s), false, 'nothing to scroll');
});

test('pure: a touch a nested scroller can still use is not the reader leaving the stream', () => {
  const s = scroller();
  const block = { scrollHeight: 400, clientHeight: 100, scrollTop: 150, parentElement: s };
  const inner = { scrollHeight: 20, clientHeight: 20, scrollTop: 0, parentElement: block };
  assert.equal(touchLeavesEnd(300, 330, s, inner), false);
  block.scrollTop = 0;
  assert.equal(touchLeavesEnd(300, 330, s, inner), true);
});

// ---- the v2 chat surface ----
let server;
test.before(async () => { server = await startServer(); });
test.after(async () => { await server.close(); });

const sseEv = (e) => new TextEncoder().encode(`data: ${JSON.stringify(e)}\n\n`);
function world(stream) {
  return (rel, method) => {
    if (rel === '/api/workspace') return { projects: [], freeChats: [{ id: 'c1', title: 'Long chat', updatedAt: 1, createdAt: 1 }] };
    if (rel === '/api/chats/c1/history' && method === 'GET') return { history: [{ role: 'user', content: 'Earlier' }, { role: 'assistant', content: 'Reply' }], revision: 'r1' };
    if (rel === '/api/chats/c1/history' && method === 'POST') return { ok: true, revision: 'r2' };
    if (rel === '/api/chat') return new Response(stream, { status: 200, headers: { 'content-type': 'text/event-stream' } });
    if (rel.startsWith('/api/tool-approvals')) return { pending: [] };
    if (rel.includes('/context-window')) return json({ error: 'none' }, 404);
    if (rel.includes('/context')) return { project: null };
    return undefined;
  };
}

/** A transcript with a fake layout: 500px tall window on a page that grows; every write to scrollTop is recorded. */
function fakeLayout(el) {
  const m = { height: 2000, top: 1500, writes: [] };
  Object.defineProperty(el, 'clientHeight', { get: () => 500, configurable: true });
  Object.defineProperty(el, 'scrollHeight', { get: () => m.height, configurable: true });
  Object.defineProperty(el, 'scrollTop', { get: () => m.top, set: (v) => { m.writes.push(v); m.top = Math.max(0, Math.min(v, m.height - 500)); }, configurable: true });
  return m;
}

async function openStreaming(d) {
  (await d.ssr('/src/v2/data/chat-draft.ts')).resetDraftClaim();
  (await d.ssr('/src/shared/request-cache.ts')).clearRequestCache();
  const { ChatSurface } = await d.ssr('/src/v2/surfaces/Chat.tsx');
  const { WorkspaceProvider } = await d.ssr('/src/v2/data/workspace.tsx');
  await d.mount(d.React.createElement(WorkspaceProvider, null, d.React.createElement(ChatSurface)));
  await d.settle(250);
  const viewport = d.q('[data-slot="scroll-area-viewport"]');
  const layout = fakeLayout(viewport);
  await d.setValue(d.q('textarea[aria-label="Message"]'), 'hello');
  await d.click(d.q('button[aria-label="Send"]'));
  await d.settle(200);
  return { viewport, layout };
}
const grow = async (d, ctl, layout, text) => { layout.height += 40; ctl.enqueue(sseEv({ type: 'delta', text })); await d.settle(120); };
const jumpButton = (d) => d.byText('button', 'Jump to latest') || d.byText('button', 'latest');

for (const [label, dispatch] of [
  ['an upward wheel', (w, el) => el.dispatchEvent(new w.WheelEvent('wheel', { deltaY: -120, bubbles: true, cancelable: true }))],
  ['ArrowUp', (w, el) => el.dispatchEvent(new w.KeyboardEvent('keydown', { key: 'ArrowUp', bubbles: true, cancelable: true }))],
  ['PageUp', (w, el) => el.dispatchEvent(new w.KeyboardEvent('keydown', { key: 'PageUp', bubbles: true, cancelable: true }))],
  ['Home', (w, el) => el.dispatchEvent(new w.KeyboardEvent('keydown', { key: 'Home', bubbles: true, cancelable: true }))],
]) {
  test(`v2 chat: ${label} at the end, then a streamed chunk before the scroll moves, does not pin the view back down`, async () => {
    let ctl;
    const stream = new ReadableStream({ start(c) { ctl = c; } });
    await withDom(server, { hash: '#/chat/c1', handler: world(stream) }, async (d) => {
      const { viewport, layout } = await openStreaming(d);
      ctl.enqueue(sseEv({ type: 'delta', text: 'First words.' }));
      layout.height += 40; await d.settle(120);
      assert.ok(layout.writes.length > 0, 'while following, a chunk pins to the end (the harness sees writes)');
      assert.equal(jumpButton(d), undefined, 'at the end: no jump button');
      const before = layout.writes.length;
      await d.act(async () => { dispatch(d.w, viewport); });
      await grow(d, ctl, layout, ' More words.');
      assert.equal(layout.writes.length, before, 'a chunk after the intent must not write scrollTop (that cancels the scroll animation)');
      assert.ok(jumpButton(d), 'the jump to latest button is offered at once');
      // The animation then runs: the reader is above the end and stays there.
      layout.top = 1200; await d.act(async () => { viewport.dispatchEvent(new d.w.Event('scroll')); });
      await grow(d, ctl, layout, ' Even more.');
      assert.equal(layout.writes.length, before, 'later chunks leave the reader where they scrolled to');
      assert.equal(layout.top, 1200);
      ctl.enqueue(sseEv({ type: 'done', model: 'm' })); ctl.close(); await d.settle(100);
    });
  });
}

test('v2 chat: the first animation frame, still inside the 80px threshold, does not re-arm following', async () => {
  let ctl;
  const stream = new ReadableStream({ start(c) { ctl = c; } });
  await withDom(server, { hash: '#/chat/c1', handler: world(stream) }, async (d) => {
    const { viewport, layout } = await openStreaming(d);
    ctl.enqueue(sseEv({ type: 'delta', text: 'A.' })); layout.height += 40; await d.settle(120);
    await d.act(async () => { viewport.dispatchEvent(new d.w.WheelEvent('wheel', { deltaY: -120, bubbles: true, cancelable: true })); });
    const before = layout.writes.length;
    layout.top = layout.height - 500 - 20; // 20px up: "close enough" to the end
    await d.act(async () => { viewport.dispatchEvent(new d.w.Event('scroll')); });
    await grow(d, ctl, layout, ' B.');
    assert.equal(layout.writes.length, before, 'a chunk between the first and last frame must not pin');
    ctl.enqueue(sseEv({ type: 'done', model: 'm' })); ctl.close(); await d.settle(100);
  });
});

test('v2 chat: a downward wheel or Shift+ArrowUp leaves following alone', async () => {
  let ctl;
  const stream = new ReadableStream({ start(c) { ctl = c; } });
  await withDom(server, { hash: '#/chat/c1', handler: world(stream) }, async (d) => {
    const { viewport, layout } = await openStreaming(d);
    ctl.enqueue(sseEv({ type: 'delta', text: 'A.' })); layout.height += 40; await d.settle(120);
    await d.act(async () => {
      viewport.dispatchEvent(new d.w.WheelEvent('wheel', { deltaY: 120, bubbles: true, cancelable: true }));
      viewport.dispatchEvent(new d.w.KeyboardEvent('keydown', { key: 'ArrowUp', shiftKey: true, bubbles: true, cancelable: true }));
    });
    const before = layout.writes.length;
    await grow(d, ctl, layout, ' B.');
    assert.ok(layout.writes.length > before, 'still following: the chunk pins');
    assert.equal(jumpButton(d), undefined);
    ctl.enqueue(sseEv({ type: 'done', model: 'm' })); ctl.close(); await d.settle(100);
  });
});

test('v2 chat: after leaving, jump to latest follows again, and a downward return to the end resumes following', async () => {
  let ctl;
  const stream = new ReadableStream({ start(c) { ctl = c; } });
  await withDom(server, { hash: '#/chat/c1', handler: world(stream) }, async (d) => {
    const { viewport, layout } = await openStreaming(d);
    viewport.scrollTo = (o) => { layout.top = Math.min(o.top, layout.height - 500); viewport.dispatchEvent(new d.w.Event('scroll')); };
    ctl.enqueue(sseEv({ type: 'delta', text: 'A.' })); layout.height += 40; await d.settle(120);
    await d.act(async () => { viewport.dispatchEvent(new d.w.WheelEvent('wheel', { deltaY: -120, bubbles: true, cancelable: true })); });
    layout.top = 1000; await d.act(async () => { viewport.dispatchEvent(new d.w.Event('scroll')); });
    await d.click(jumpButton(d));
    let before = layout.writes.length;
    await grow(d, ctl, layout, ' B.');
    assert.ok(layout.writes.length > before, 'jump to latest: following again');
    // Away again, then scroll back to the end by hand.
    await d.act(async () => { viewport.dispatchEvent(new d.w.WheelEvent('wheel', { deltaY: -120, bubbles: true, cancelable: true })); });
    layout.top = 1000; await d.act(async () => { viewport.dispatchEvent(new d.w.Event('scroll')); });
    await d.act(async () => { viewport.dispatchEvent(new d.w.WheelEvent('wheel', { deltaY: 120, bubbles: true, cancelable: true })); });
    layout.top = layout.height - 500; await d.act(async () => { viewport.dispatchEvent(new d.w.Event('scroll')); });
    before = layout.writes.length;
    await grow(d, ctl, layout, ' C.');
    assert.ok(layout.writes.length > before, 'back at the end by scrolling down: following again');
    ctl.enqueue(sseEv({ type: 'done', model: 'm' })); ctl.close(); await d.settle(100);
  });
});

const touch = (d, el, type, y) => {
  const ev = new d.w.Event(type, { bubbles: true, cancelable: true });
  const list = type === 'touchend' || type === 'touchcancel' ? [] : [{ clientY: y, clientX: 10, identifier: 1, target: el }];
  Object.defineProperty(ev, 'touches', { value: list });
  el.dispatchEvent(ev);
  return ev;
};

test('v2 chat: a slow finger drag that pulls the content up leaves following, so a chunk does not pin the view back down', async () => {
  let ctl;
  const stream = new ReadableStream({ start(c) { ctl = c; } });
  await withDom(server, { hash: '#/chat/c1', handler: world(stream) }, async (d) => {
    const { viewport, layout } = await openStreaming(d);
    ctl.enqueue(sseEv({ type: 'delta', text: 'A.' })); layout.height += 40; await d.settle(120);
    assert.equal(jumpButton(d), undefined);
    const before = layout.writes.length;
    let move;
    await d.act(async () => { touch(d, viewport, 'touchstart', 300); move = touch(d, viewport, 'touchmove', 312); });
    assert.equal(move.defaultPrevented, false, 'passive: the handler never prevents the scroll');
    await grow(d, ctl, layout, ' B.');
    assert.equal(layout.writes.length, before, 'a chunk after the drag began must not write scrollTop');
    assert.ok(jumpButton(d), 'the jump to latest button is offered');
    ctl.enqueue(sseEv({ type: 'done', model: 'm' })); ctl.close(); await d.settle(100);
  });
});

test('v2 chat: a finger drag toward the end, a tiny wobble, or a drag after touchend leaves following alone', async () => {
  let ctl;
  const stream = new ReadableStream({ start(c) { ctl = c; } });
  await withDom(server, { hash: '#/chat/c1', handler: world(stream) }, async (d) => {
    const { viewport, layout } = await openStreaming(d);
    ctl.enqueue(sseEv({ type: 'delta', text: 'A.' })); layout.height += 40; await d.settle(120);
    await d.act(async () => {
      touch(d, viewport, 'touchstart', 300); touch(d, viewport, 'touchmove', 250); // finger up: scrolls toward the end
      touch(d, viewport, 'touchstart', 300); touch(d, viewport, 'touchmove', 303); // under the slop
      touch(d, viewport, 'touchstart', 300); touch(d, viewport, 'touchend'); touch(d, viewport, 'touchmove', 340); // no gesture in flight
    });
    const before = layout.writes.length;
    await grow(d, ctl, layout, ' B.');
    assert.ok(layout.writes.length > before, 'still following: the chunk pins');
    assert.equal(jumpButton(d), undefined);
    ctl.enqueue(sseEv({ type: 'done', model: 'm' })); ctl.close(); await d.settle(100);
  });
});

test('v2 chat: a Ctrl-wheel (zoom) and a wheel or key another handler already prevented do not leave following', async () => {
  let ctl;
  const stream = new ReadableStream({ start(c) { ctl = c; } });
  await withDom(server, { hash: '#/chat/c1', handler: world(stream) }, async (d) => {
    const { viewport, layout } = await openStreaming(d);
    ctl.enqueue(sseEv({ type: 'delta', text: 'A.' })); layout.height += 40; await d.settle(120);
    // A listener nearer the target than React's root runs first and prevents the default.
    const stop = (e) => e.preventDefault();
    const inner = d.w.document.createElement('div'); viewport.appendChild(inner);
    inner.addEventListener('wheel', stop); inner.addEventListener('keydown', stop);
    await d.act(async () => {
      viewport.dispatchEvent(new d.w.WheelEvent('wheel', { deltaY: -120, ctrlKey: true, bubbles: true, cancelable: true }));
      inner.dispatchEvent(new d.w.WheelEvent('wheel', { deltaY: -120, bubbles: true, cancelable: true }));
      inner.dispatchEvent(new d.w.KeyboardEvent('keydown', { key: 'ArrowUp', bubbles: true, cancelable: true }));
    });
    const before = layout.writes.length;
    await grow(d, ctl, layout, ' B.');
    assert.ok(layout.writes.length > before, 'still following: the chunk pins');
    assert.equal(jumpButton(d), undefined);
    ctl.enqueue(sseEv({ type: 'done', model: 'm' })); ctl.close(); await d.settle(100);
  });
});
