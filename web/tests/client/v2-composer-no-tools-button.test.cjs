'use strict';
// P0: the chat composer has no manual Tools button and sends no manual tools override in /api/chat.
const test = require('node:test');
const assert = require('node:assert/strict');
const { startServer, withDom, json } = require('./v2-dom-harness.cjs');

let server;
test.before(async () => { server = await startServer(); });
test.after(async () => { await server.close(); });

const PROJECT = { id: 'p1', name: 'Kitchen', goal: '', instructions: '', memories: [], files: [], chats: [{ id: 'c1', title: 'Dinners', updatedAt: 1, createdAt: 1 }], createdAt: 1, updatedAt: 1 };
const sse = (...evs) => new Response(evs.map((e) => `data: ${JSON.stringify(e)}\n\n`).join(''), { status: 200, headers: { 'content-type': 'text/event-stream' } });

function handler(rel, method) {
  if (rel === '/api/workspace') return { projects: [PROJECT], freeChats: [] };
  if (rel === '/api/chats/c1/history' && method === 'GET') return { history: [{ role: 'user', content: 'Earlier' }, { role: 'assistant', content: 'Earlier answer' }], revision: 'r1' };
  if (rel === '/api/chats/c1/history' && method === 'POST') return { ok: true, revision: 'r2' };
  if (rel === '/api/chat') return sse({ type: 'delta', text: 'Done.' }, { type: 'done', model: 'm' });
  if (rel.startsWith('/api/tool-approvals')) return { pending: [] };
  if (rel.includes('/context-window')) return json({ error: 'none' }, 404);
  if (rel.includes('/context')) return { project: null };
  return undefined;
}

async function mountChat(d) {
  (await d.ssr('/src/v2/data/chat-draft.ts')).resetDraftClaim();
  (await d.ssr('/src/shared/request-cache.ts')).clearRequestCache();
  const { ChatSurface } = await d.ssr('/src/v2/surfaces/Chat.tsx');
  const { WorkspaceProvider } = await d.ssr('/src/v2/data/workspace.tsx');
  await d.mount(d.React.createElement(WorkspaceProvider, null, d.React.createElement(ChatSurface)));
  await d.settle(250);
}

test('composer renders no Tools button on empty or existing chat and /api/chat carries no manual tools override', async () => {
  for (const hash of ['#/chat', '#/chat/c1']) {
    await withDom(server, { hash, handler }, async (d) => {
      await mountChat(d);
      assert.equal(d.q('button[aria-label^="Tools"]'), null, `${hash}: no Tools trigger button`);
      const toolsButtons = Array.from(d.w.document.querySelectorAll('button')).filter(
        (b) => b.textContent.trim() === 'Tools' || (b.getAttribute('aria-label') || '').startsWith('Tools'),
      );
      assert.equal(toolsButtons.length, 0, `${hash}: no button labelled Tools`);

      await d.setValue(d.q('textarea[aria-label="Message"]'), 'Hello there');
      await d.click(d.q('button[aria-label="Send"]'));
      await d.settle(250);

      const chatPosts = d.requests.filter((r) => r.url === '/api/chat' && r.method === 'POST');
      assert.equal(chatPosts.length, 1, `${hash}: one /api/chat POST`);
      assert.equal(chatPosts[0].body.turnToolboxes, undefined, `${hash}: no turnToolboxes override`);
      assert.equal(chatPosts[0].body.toolboxes, undefined, `${hash}: no toolboxes override`);
      // noevia-rs#924: the Web chip's state rides on every turn; with nothing saved and no tap it is OFF.
      assert.equal(chatPosts[0].body.webChip, false, `${hash}: webChip false`);
    });
  }
});
