'use strict';
// Web chip (#277, noevia-rs#924): every chat turn sends the chip's state as `webChip: true|false`. The chip starts as the chat's saved
// setting (web search in the project's or home's saved tools list, reported as an `active` web-search box) and a tap changes it for that
// chat only. OFF sends `webChip: false` and no turnToolboxes, so the server leaves web search out even where it is saved; ON sends
// `webChip: true` and adds the web-search toolbox for the turn when it is not already in the saved list. Retry and Regenerate send it too.
const test = require('node:test');
const assert = require('node:assert/strict');
const { startServer, withDom, json } = require('./v2-dom-harness.cjs');

let server;
test.before(async () => { server = await startServer(); });
test.after(async () => { await server.close(); });

// p1 has web search in its saved tools list; home (free chats) does not.
const SAVED = { id: 'p1', name: 'Kitchen', goal: '', instructions: '', memories: [], files: [], chats: [{ id: 'c1', title: 'Dinners', updatedAt: 2, createdAt: 2 }, { id: 'c2', title: 'Lunches', updatedAt: 1, createdAt: 1 }], createdAt: 1, updatedAt: 1 };
const FREE = { id: 'f1', title: 'Loose ends', updatedAt: 1, createdAt: 1 };
const sse = (...evs) => new Response(evs.map((e) => `data: ${JSON.stringify(e)}\n\n`).join(''), { status: 200, headers: { 'content-type': 'text/event-stream' } });

function makeHandler({ failFirstChat = false } = {}) {
  let chats = 0;
  return (rel, method) => {
    if (rel === '/api/workspace') return { projects: [SAVED], freeChats: [FREE] };
    const hist = /^\/api\/chats\/(\w+)\/history$/.exec(rel);
    if (hist && method === 'GET') return { history: [{ role: 'user', content: 'Earlier' }, { role: 'assistant', content: 'Earlier answer' }], revision: 'r1' };
    if (hist && method === 'POST') return { ok: true, revision: `r${Date.now()}` };
    if (rel.startsWith('/api/toolboxes/permitted')) {
      const saved = new URLSearchParams(rel.split('?')[1] || '').get('projectId') === 'p1';
      return { mode: 'chat', boxes: [{ id: 'web-search', label: 'Web search', description: '', source: 'builtin', state: 'available', reason: null, active: saved, tools: [{ name: 'web_search', description: '', write: false, permission: 'allowed', reason: null }] }] };
    }
    if (rel === '/api/chat') {
      chats += 1;
      if (failFirstChat && chats === 1) return json({ error: 'The model is not answering.' }, 500);
      return sse({ type: 'delta', text: `Done ${chats}.` }, { type: 'done', model: 'm' });
    }
    if (rel.startsWith('/api/tool-approvals')) return { pending: [] };
    if (rel.includes('/context-window')) return json({ error: 'none' }, 404);
    if (rel.includes('/context')) return { project: null };
    return undefined;
  };
}

async function mountChat(d) {
  (await d.ssr('/src/v2/data/chat-draft.ts')).resetDraftClaim();
  (await d.ssr('/src/shared/request-cache.ts')).clearRequestCache();
  // Each test starts with no chat's chip changed (the choices are module state that outlives one window).
  await d.ssr('/src/v2/data/web-chip.ts').then((m) => m.resetWebChips(), () => undefined);
  const { ChatSurface } = await d.ssr('/src/v2/surfaces/Chat.tsx');
  const { WorkspaceProvider } = await d.ssr('/src/v2/data/workspace.tsx');
  await d.mount(d.React.createElement(WorkspaceProvider, null, d.React.createElement(ChatSurface)));
  await d.settle(250);
}

// The chip in a given state; a missing chip is an assertion failure, not a timeout.
async function chip(d, state, what) {
  const sel = `button[aria-label="Web search ${state}"]`;
  for (let i = 0; i < 100 && !d.q(sel); i++) await d.settle(50);
  const el = d.q(sel);
  assert.ok(el, `${what}: the Web chip shows ${state.toUpperCase()}`);
  return el;
}

const chatPosts = (d) => d.requests.filter((r) => r.url === '/api/chat' && r.method === 'POST' && !r.body?.compactOnly);
async function send(d, text) {
  const before = chatPosts(d).length;
  await d.setValue(d.q('textarea[aria-label="Message"]'), text);
  await d.click(d.q('button[aria-label="Send"]'));
  await d.waitFor(() => chatPosts(d).length === before + 1, { what: `/api/chat POST for "${text}"` });
  await d.waitFor(() => d.q('button[aria-label="Send"]') && !d.q('button[aria-label="Stop"]'), { what: 'reply finished' });
  return chatPosts(d).at(-1).body;
}

test('a project with web search saved: the chip starts ON, a tap turns it OFF and the turn sends webChip false with no web toolbox', async () => {
  await withDom(server, { hash: '#/chat/c1', handler: makeHandler() }, async (d) => {
    await mountChat(d);
    const on = await chip(d, 'on', 'Web chip starts ON from the saved setting');
    assert.equal(on.getAttribute('aria-pressed'), 'true');
    await d.click(on);
    await chip(d, 'off', 'Web chip turns OFF');
    const body = await send(d, 'No web for this one');
    assert.equal(body.webChip, false);
    assert.equal(body.turnToolboxes, undefined);
  });
});

test('a project with web search saved and the chip left ON sends webChip true (the saved box needs no turn toolbox)', async () => {
  await withDom(server, { hash: '#/chat/c1', handler: makeHandler() }, async (d) => {
    await mountChat(d);
    await chip(d, 'on', 'Web chip starts ON');
    const body = await send(d, 'Search for soup');
    assert.equal(body.webChip, true);
    assert.equal(body.turnToolboxes, undefined);
  });
});

test('a free chat with no saved setting starts OFF and sends webChip false; turned ON it sends true and adds web-search for the turn', async () => {
  await withDom(server, { hash: '#/chat/f1', handler: makeHandler() }, async (d) => {
    await mountChat(d);
    const off = await chip(d, 'off', 'Web chip starts OFF');
    assert.equal(off.getAttribute('aria-pressed'), 'false');
    let body = await send(d, 'Hello there');
    assert.equal(body.webChip, false);
    assert.equal(body.turnToolboxes, undefined);
    await d.click(d.q('button[aria-label="Web search off"]'));
    await chip(d, 'on', 'Web chip turns ON');
    body = await send(d, 'Now search the web');
    assert.equal(body.webChip, true);
    assert.deepEqual(body.turnToolboxes, ['web-search']);
  });
});

test('a new free chat with no saved setting sends webChip false', async () => {
  await withDom(server, { hash: '#/chat', handler: makeHandler() }, async (d) => {
    await mountChat(d);
    await chip(d, 'off', 'Web chip starts OFF');
    const body = await send(d, 'A brand new chat');
    assert.equal(body.webChip, false);
  });
});

test('the chip choice belongs to one chat: turning it OFF in one project chat leaves another chat at the saved setting', async () => {
  await withDom(server, { hash: '#/chat/c1', handler: makeHandler() }, async (d) => {
    await mountChat(d);
    await d.click(await chip(d, 'on', 'Web chip starts ON'));
    await chip(d, 'off', 'c1 chip OFF');
    await d.act(async () => { d.w.location.hash = '#/chat/c2'; d.w.dispatchEvent(new d.w.HashChangeEvent('hashchange')); });
    await chip(d, 'on', 'c2 chip still ON');
    const body = await send(d, 'Lunch ideas');
    assert.equal(body.webChip, true);
  });
});

test('Regenerate sends the chip state of the chat', async () => {
  await withDom(server, { hash: '#/chat/c1', handler: makeHandler() }, async (d) => {
    await mountChat(d);
    await d.click(await chip(d, 'on', 'Web chip starts ON'));
    await chip(d, 'off', 'Web chip OFF');
    await send(d, 'First question');
    const before = chatPosts(d).length;
    await d.click(await d.waitFor(() => d.qa('button[aria-label="Regenerate"]').at(-1), { what: 'Regenerate button' }));
    await d.waitFor(() => chatPosts(d).length === before + 1, { what: 'regenerate POST' });
    const body = chatPosts(d).at(-1).body;
    assert.ok(body.resend, 'a regenerate turn');
    assert.equal(body.webChip, false);
    assert.equal(body.turnToolboxes, undefined);
  });
});

test('Retry after a failed reply sends the chip state of the chat', async () => {
  await withDom(server, { hash: '#/chat/c1', handler: makeHandler({ failFirstChat: true }) }, async (d) => {
    await mountChat(d);
    await chip(d, 'on', 'Web chip starts ON');
    await d.setValue(d.q('textarea[aria-label="Message"]'), 'This one fails first');
    await d.click(d.q('button[aria-label="Send"]'));
    const retry = await d.waitFor(() => d.qa('button').find((b) => b.textContent.trim() === 'Retry'), { what: 'Retry button after the failed reply' });
    assert.equal(chatPosts(d).at(-1).body.webChip, true);
    const before = chatPosts(d).length;
    await d.click(retry);
    await d.waitFor(() => chatPosts(d).length === before + 1, { what: 'retry POST' });
    assert.equal(chatPosts(d).at(-1).body.webChip, true);
  });
});
