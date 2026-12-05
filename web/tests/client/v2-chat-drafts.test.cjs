'use strict';
// C23: a half-typed message is kept per chat and per account, survives switching chats and a reload, and is cleared on send.
// jsdom through Vite SSR with a fetch stub (not a real browser).
const test = require('node:test');
const assert = require('node:assert/strict');
const { startServer, withDom, json } = require('./v2-dom-harness.cjs');

let server;
test.before(async () => { server = await startServer(); });
test.after(async () => { await server.close(); });

const CHATS = [
  { id: 'c1', title: 'Weekly notes', updatedAt: 2, createdAt: 1 },
  { id: 'c2', title: 'Trip plan', updatedAt: 1, createdAt: 1 },
];
const sse = (...evs) => new Response(evs.map((e) => `data: ${JSON.stringify(e)}\n\n`).join(''), { status: 200, headers: { 'content-type': 'text/event-stream' } });
function handler(rel, method) {
  if (rel === '/api/workspace') return { projects: [], freeChats: CHATS };
  if (/^\/api\/chats\/c[12]\/history$/.test(rel) && method === 'GET') return { history: [{ role: 'user', content: 'Earlier question' }, { role: 'assistant', content: 'Earlier answer' }], revision: 'r1' };
  if (/\/history$/.test(rel)) return { ok: true, revision: 'r2' };
  if (rel === '/api/chat') return sse({ type: 'delta', text: 'Sure.' }, { type: 'done', model: 'm' });
  if (rel.startsWith('/api/tool-approvals')) return { pending: [] };
  if (rel.includes('/context')) return { project: null };
  return undefined;
}

async function screen(d) {
  const { resetDraftClaim } = await d.ssr('/src/v2/data/chat-draft.ts');
  resetDraftClaim();
  const { ChatSurface } = await d.ssr('/src/v2/surfaces/Chat.tsx');
  const { WorkspaceProvider } = await d.ssr('/src/v2/data/workspace.tsx');
  await d.mount(d.React.createElement(WorkspaceProvider, null, d.React.createElement(ChatSurface)));
  await d.settle(150);
}
const box = (d) => d.q('textarea[aria-label="Message"]');
const goTo = async (d, hash) => { await d.act(async () => { d.w.location.hash = hash; d.w.dispatchEvent(new d.w.HashChangeEvent('hashchange')); }); await d.settle(150); };

test('a half-typed message comes back when you return to the chat, and does not leak into another chat', async () => {
  await withDom(server, { hash: '#/chat/c1', handler }, async (d) => {
    await screen(d);
    await d.setValue(box(d), 'Remind me to buy oat milk');
    await goTo(d, '#/chat/c2');
    assert.equal(box(d).value, '', 'the other chat starts empty');
    await d.setValue(box(d), 'Pack the blue bag');
    await goTo(d, '#/chat/c1');
    assert.equal(box(d).value, 'Remind me to buy oat milk');
    await goTo(d, '#/chat/c2');
    assert.equal(box(d).value, 'Pack the blue bag');
    const stored = JSON.parse(d.w.localStorage.getItem('noevia:chat-drafts'));
    assert.equal(stored.c1.text, 'Remind me to buy oat milk');
    assert.equal(stored.c2.text, 'Pack the blue bag');
  });
});

test('a reload (a fresh page with the same storage) restores the draft; sending clears it for good', async () => {
  const drafts = JSON.stringify({ c1: { text: 'Left half way', updatedAt: Date.now() } });
  await withDom(server, { hash: '#/chat/c1', handler }, async (d) => {
    d.w.localStorage.setItem('noevia:chat-drafts', drafts);
    d.w.localStorage.setItem('noevia:chat-drafts-owner', 'u1');
    await screen(d);
    assert.equal(box(d).value, 'Left half way');
    await d.click(d.q('button[aria-label="Send"]'));
    await d.settle(150);
    assert.ok(d.requests.some((r) => r.url === '/api/chat' && r.body.message === 'Left half way'));
    assert.equal(box(d).value, '');
    assert.equal(JSON.parse(d.w.localStorage.getItem('noevia:chat-drafts') || '{}').c1, undefined, 'the saved draft is gone once sent');
  });
});

test('another account on the same browser never sees the first account\'s draft', async () => {
  await withDom(server, { hash: '#/chat/c1', handler }, async (d) => {
    d.w.localStorage.setItem('noevia:chat-drafts', JSON.stringify({ c1: { text: 'Private text of someone else', updatedAt: Date.now() } }));
    d.w.localStorage.setItem('noevia:chat-drafts-owner', 'u-other');
    await screen(d);
    assert.equal(box(d).value, '');
    assert.doesNotMatch(d.w.localStorage.getItem('noevia:chat-drafts') || '', /Private text/);
  });
});

test('a new chat keeps its half-typed message when you look at another chat and come back', async () => {
  await withDom(server, { hash: '#/chat', handler }, async (d) => {
    await screen(d);
    await d.setValue(box(d), 'Something for a new chat');
    await goTo(d, '#/chat/c2');
    assert.equal(box(d).value, '');
    await goTo(d, '#/chat');
    assert.equal(box(d).value, 'Something for a new chat');
  });
});
