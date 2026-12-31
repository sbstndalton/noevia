'use strict';
// PR #5062: when a slow client stops reading on a kept detached turn, the server closes the SSE stream without `done`
// or `error` while finishing and saving the reply itself. The open page must show "Still writing this reply" (no failure,
// no failure notice) and replace it with the saved whole reply once polling finds it. If the turn is really lost (not
// running past the limit), it must flip to the honest failure instead of staying stuck as "Still writing".
const test = require('node:test');
const assert = require('node:assert/strict');
const { startServer, withDom, json } = require('./v2-dom-harness.cjs');

let server;
test.before(async () => { server = await startServer(); });
test.after(async () => { await server.close(); });

const CHAT = 'chat-slow';
const EARLIER = [{ role: 'user', content: 'Earlier question' }, { role: 'assistant', content: 'Earlier answer' }];
const FULL = 'Part 1. Part 2. Part 3, the whole saved reply.';

function createWorld() {
  const store = { history: [...EARLIER], revision: 'rev-1' };
  let seq = 1;
  const streams = [];
  const notices = [];
  const opts = { running: true, stopSave: undefined };
  const savedPosts = [];

  const handler = async (rel, method, body) => {
    if (rel === '/api/workspace') return { projects: [], freeChats: [{ id: CHAT, title: 'Slow phone', updatedAt: 100, createdAt: 100 }] };
    const m = /^\/api\/chats\/([^/]+)\/history$/.exec(rel);
    if (m && decodeURIComponent(m[1]) === CHAT) {
      if (method === 'GET') return { history: store.history, revision: store.revision };
      if (method === 'POST') {
        if (body.baseRevision && body.baseRevision !== store.revision) return json({ history: store.history, revision: store.revision }, 409);
        savedPosts.push(body.history);
        store.history = body.history;
        store.revision = `rev-${++seq}`;
        return { ok: true, revision: store.revision };
      }
    }
    if (rel.startsWith('/api/tool-approvals?')) return { pending: [] };
    if (rel.startsWith('/api/toolboxes/permitted')) return { mode: 'chat', boxes: [] };
    if (rel === '/api/freechats' && method === 'POST') return { ok: true, skipped: [] };
    if (rel === '/api/auth/session') return { user: { id: 'u1', username: 'someone', displayName: 'Someone', role: 'admin', disabled: false, diaryEnabled: true } };
    return undefined;
  };

  function serverAppend(message, entry) {
    const last = store.history.at(-1);
    if (!last || last.role !== 'user' || last.content !== message) return false;
    store.history = [...store.history, entry];
    store.revision = `rev-${++seq}`;
    return true;
  }

  function install(d, t) {
    const inner = global.fetch;
    // Record any away-notification attempt (failure notice must NOT fire on an early close of a kept turn,
    // and MUST fire on an early close of a non-kept turn).
    const hadGlobal = Object.prototype.hasOwnProperty.call(globalThis, 'Notification');
    const prevGlobal = globalThis.Notification;
    const FakeNotification = class {
      static permission = 'granted';
      constructor(title, options) { notices.push({ title, body: options?.body, tag: options?.tag }); }
      close() {}
    };
    d.w.Notification = FakeNotification;
    globalThis.Notification = FakeNotification;
    t?.after?.(() => {
      if (hadGlobal) globalThis.Notification = prevGlobal;
      else delete globalThis.Notification;
    });
    try { d.w.localStorage.setItem('noevia:notify', '1'); } catch { /* ignore */ }
    Object.defineProperty(d.w.document, 'visibilityState', { configurable: true, value: 'hidden' });
    global.fetch = (input, init = {}) => {
      const rel = String(input).replace(/^https?:\/\/[^/]+/, '');
      const body = typeof init.body === 'string' ? (() => { try { return JSON.parse(init.body); } catch { return init.body; } })() : undefined;
      if (rel === '/api/chat/running') return Promise.resolve(json({ running: opts.running }));
      if (rel === '/api/chat/stop') return Promise.resolve(json(opts.stopSave === undefined ? { stopped: true } : { stopped: true, save: opts.stopSave }));
      if (rel !== '/api/chat') return inner(input, init);
      const enc = new TextEncoder();
      let ctrl;
      const s = {
        message: body.message,
        push(ev) { try { ctrl.enqueue(enc.encode(`data: ${JSON.stringify(ev)}\n\n`)); } catch { /* closed */ } },
        closeEarly() { try { ctrl.close(); } catch { /* closed */ } },
      };
      streams.push(s);
      return Promise.resolve(new Response(new ReadableStream({
        start(controller) { ctrl = controller; },
      }), { status: 200, headers: { 'content-type': 'text/event-stream' } }));
    };
  }

  return { store, streams, notices, savedPosts, opts, handler, install, serverAppend };
}

async function setup(d, world, t) {
  try { (await d.ssr('/src/v2/data/chat-streams.ts')).resetChatStreams(); } catch { /* fresh */ }
  (await d.ssr('/src/v2/data/streaming-state.ts')).resetStreamingState();
  (await d.ssr('/src/shared/request-cache.ts')).clearRequestCache();
  try { d.w.sessionStorage.clear(); } catch { /* none */ }
  world.install(d, t);
  const { useChat } = await d.ssr('/src/v2/data/use-chat.ts');
  const { WorkspaceProvider, useWorkspace } = await d.ssr('/src/v2/data/workspace.tsx');
  const { React } = d;
  let latest = null;
  function Probe() {
    const ws = useWorkspace();
    const row = ws.chats.find((c) => c.id === CHAT) ?? null;
    latest = useChat(CHAT, row, true, null);
    const last = latest.messages.at(-1);
    return React.createElement('div', { 'data-testid': 'probe' }, last?.role === 'assistant' ? last.content : '');
  }
  await d.mount(React.createElement(WorkspaceProvider, null, React.createElement(Probe)));
  await d.waitFor(() => latest && !latest.loading && latest.messages.length >= EARLIER.length, { what: 'chat loaded' });
  return { get chat() { return latest; } };
}

test('early close on a kept turn with the page open: shows "Still writing this reply", no failure, no notice, then the whole saved reply arrives', async (t) => {
  const world = createWorld();
  await withDom(server, { hash: `#/chat/${CHAT}`, handler: world.handler }, async (d) => {
    const h = await setup(d, world, t);
    await d.act(async () => { void h.chat.send('Slow phone question'); });
    await d.waitFor(() => world.streams.length === 1, { what: 'stream started' });
    const s = world.streams[0];
    await d.waitFor(() => world.store.history.at(-1)?.content === 'Slow phone question', { what: 'user message saved' });
    await d.act(async () => {
      s.push({ type: 'detach', kept: true });
      s.push({ type: 'delta', text: 'Part 1.' });
    });
    await d.waitFor(() => h.chat.messages.at(-1)?.content === 'Part 1.', { what: 'partial shown' });

    // PR #5062: server drops the stalled client without `done` or `error`.
    await d.act(async () => { s.closeEarly(); });
    await d.settle(200);

    const mid = h.chat.messages.at(-1);
    assert.equal(mid?.error ?? false, false, 'must not show as failed while server keeps writing');
    assert.equal(mid?.keptRunning, true, 'marked keptRunning');
    assert.equal(mid?.processingStatus, 'Still writing this reply. It appears here when it is saved.');
    assert.equal(mid?.content, 'Part 1.', 'keeps partial text');
    assert.equal(h.chat.streaming, true, 'composer stays waiting while turn runs');
    assert.equal(world.notices.length, 0, 'no failure notification sent');

    // Server finishes and saves the whole reply.
    await d.act(async () => {
      world.serverAppend('Slow phone question', { role: 'assistant', content: FULL, model: 'm' });
    });
    await d.waitFor(() => h.chat.streaming === false && h.chat.messages.at(-1)?.content === FULL, { what: 'whole saved reply arrived', timeout: 10000 });
    const end = h.chat.messages.at(-1);
    assert.equal(end?.error ?? false, false);
    assert.equal(end?.keptRunning ?? false, false);
  });
});

test('real loss on a kept turn with the page open: after the limit, shows the honest failure instead of "Still writing"', async (t) => {
  const world = createWorld();
  world.opts.running = false;
  const realNow = Date.now;
  try {
    await withDom(server, { hash: `#/chat/${CHAT}`, handler: world.handler }, async (d) => {
      const h = await setup(d, world, t);
      await d.act(async () => { void h.chat.send('Lost kept question'); });
      await d.waitFor(() => world.streams.length === 1, { what: 'stream started' });
      const s = world.streams[0];
      await d.waitFor(() => world.store.history.at(-1)?.content === 'Lost kept question', { what: 'user message saved' });
      await d.act(async () => { s.push({ type: 'detach', kept: true }); s.closeEarly(); });
      await d.waitFor(() => h.chat.messages.at(-1)?.keptRunning === true, { what: 'waiting initially' });
      assert.equal(h.chat.messages.at(-1)?.error ?? false, false);

      // Advance past KEPT_ENDED_WAIT_MS (30 s) while server reports running: false.
      Date.now = () => realNow() + 31_000;
      await d.waitFor(() => h.chat.streaming === false, { what: 'gave up after limit', timeout: 10000 });
      const end = h.chat.messages.at(-1);
      assert.equal(end?.keptRunning ?? false, false, 'no longer says still writing');
      assert.equal(end?.error, true, 'shows honest failure');
      assert.equal(end?.failure, 'Generation failed');
    });
  } finally {
    Date.now = realNow;
  }
});

test('early close on a non-kept turn still fails immediately', async (t) => {
  const world = createWorld();
  await withDom(server, { hash: `#/chat/${CHAT}`, handler: world.handler }, async (d) => {
    const h = await setup(d, world, t);
    await d.act(async () => { void h.chat.send('Not kept question'); });
    await d.waitFor(() => world.streams.length === 1, { what: 'stream started' });
    const s = world.streams[0];
    await d.waitFor(() => world.store.history.at(-1)?.content === 'Not kept question', { what: 'user message saved' });
    await d.act(async () => { s.push({ type: 'detach', kept: false }); s.closeEarly(); });
    await d.waitFor(() => h.chat.streaming === false, { what: 'failed immediately' });
    const end = h.chat.messages.at(-1);
    assert.equal(end?.error, true);
    assert.equal(end?.keptRunning ?? false, false);
    assert.equal(world.notices.length, 1, 'failure notification fires on a non-kept early close');
  });
});

async function startAndCloseEarly(d, world, t, question) {
  const h = await setup(d, world, t);
  await d.act(async () => { void h.chat.send(question); });
  await d.waitFor(() => world.streams.length === 1, { what: 'stream started' });
  const s = world.streams[0];
  await d.waitFor(() => world.store.history.at(-1)?.content === question, { what: 'user message saved' });
  await d.act(async () => {
    s.push({ type: 'detach', kept: true });
    s.push({ type: 'delta', text: 'Part 1.' });
  });
  await d.waitFor(() => h.chat.messages.at(-1)?.content === 'Part 1.', { what: 'partial shown' });
  await d.act(async () => { s.closeEarly(); });
  await d.waitFor(() => h.chat.messages.at(-1)?.keptRunning === true, { what: 'waiting as keptRunning' });
  return h;
}

test('S1.1 after early close, Stop with save: failed leaves "Part 1." stopped with no keptRunning on page or saved copy', async (t) => {
  const world = createWorld();
  world.opts.stopSave = 'failed';
  const realNow = Date.now;
  try {
    await withDom(server, { hash: `#/chat/${CHAT}`, handler: world.handler }, async (d) => {
      const h = await startAndCloseEarly(d, world, t, 'Stop failed question');
      const postsBefore = world.savedPosts.length;
      await d.act(async () => { h.chat.stop(); });
      await d.settle(200);
      // markKeptEnded sets endedAt and unsaved; giveUp() runs after KEPT_ENDED_WAIT_MS (30 s).
      Date.now = () => realNow() + 31_000;
      await d.waitFor(() => h.chat.streaming === false, { what: 'wait ended after Stop save: failed', timeout: 10000 });
      const end = h.chat.messages.at(-1);
      assert.equal(end?.content, 'Part 1.');
      assert.equal(end?.stopped, true, 'marked stopped');
      assert.equal(end?.error ?? false, false, 'not failed');
      assert.equal(end?.keptRunning ?? false, false, 'no keptRunning on page');
      assert.equal(end?.processingStatus ?? null, null, 'no processingStatus on page');
      await d.waitFor(() => world.savedPosts.length > postsBefore, { what: 'saved copy persisted', timeout: 5000 });
      const savedLast = world.savedPosts.at(-1).at(-1);
      assert.equal(savedLast?.content, 'Part 1.');
      assert.equal(savedLast?.stopped, true, 'saved copy marked stopped');
      assert.equal(savedLast?.keptRunning ?? false, false, 'no keptRunning in saved copy');
    });
  } finally {
    Date.now = realNow;
  }
});

test('S1.2 after early close, Stop with nothing saved: 31 s later it is stopped, not failed', async (t) => {
  const world = createWorld();
  world.opts.running = false;
  const realNow = Date.now;
  try {
    await withDom(server, { hash: `#/chat/${CHAT}`, handler: world.handler }, async (d) => {
      const h = await startAndCloseEarly(d, world, t, 'Stop nothing saved');
      await d.act(async () => { h.chat.stop(); });
      await d.settle(200);
      Date.now = () => realNow() + 31_000;
      await d.waitFor(() => h.chat.streaming === false, { what: 'wait ended after 31 s', timeout: 10000 });
      const end = h.chat.messages.at(-1);
      assert.equal(end?.content, 'Part 1.');
      assert.equal(end?.stopped, true, 'stopped, not failed');
      assert.equal(end?.error ?? false, false, 'not Generation failed');
      assert.equal(end?.keptRunning ?? false, false, 'no keptRunning left');
    });
  } finally {
    Date.now = realNow;
  }
});

test('S1.3 after early close, Stop with save: saved brings the saved reply', async (t) => {
  const world = createWorld();
  world.opts.stopSave = 'saved';
  await withDom(server, { hash: `#/chat/${CHAT}`, handler: world.handler }, async (d) => {
    const h = await startAndCloseEarly(d, world, t, 'Stop saved question');
    await d.act(async () => {
      world.serverAppend('Stop saved question', { role: 'assistant', content: FULL, model: 'm' });
      h.chat.stop();
    });
    await d.waitFor(() => h.chat.streaming === false && h.chat.messages.at(-1)?.content === FULL, { what: 'saved reply arrived', timeout: 10000 });
    const end = h.chat.messages.at(-1);
    assert.equal(end?.error ?? false, false);
    assert.equal(end?.keptRunning ?? false, false);
  });
});

test('S1.4 after early close, steer with save: failed stops the old reply and sends the new one', async (t) => {
  const world = createWorld();
  world.opts.stopSave = 'failed';
  await withDom(server, { hash: `#/chat/${CHAT}`, handler: world.handler }, async (d) => {
    const h = await startAndCloseEarly(d, world, t, 'Steer old question');
    await d.act(async () => { await h.chat.stopForSteer(); });
    await d.waitFor(() => h.chat.streaming === false, { what: 'steer ended wait', timeout: 10000 });
    const stoppedOld = h.chat.messages.at(-1);
    assert.equal(stoppedOld?.content, 'Part 1.');
    assert.equal(stoppedOld?.stopped, true, 'old reply stopped');
    assert.equal(stoppedOld?.keptRunning ?? false, false, 'no keptRunning on old reply');
    await d.act(async () => { void h.chat.send('Steer new question'); });
    await d.waitFor(() => world.streams.length === 2, { what: 'new turn sent', timeout: 5000 });
    assert.equal(world.streams[1].message, 'Steer new question');
    assert.equal(h.chat.messages.some((m) => m.keptRunning), false, 'no stuck keptRunning anywhere in chat');
  });
});
