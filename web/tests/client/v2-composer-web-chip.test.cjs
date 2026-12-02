'use strict';
// Web chip (#277): with the composer's Web chip on (readPref 'webSearch') and the server permitting web-search,
// /api/chat carries turnToolboxes: ['web-search']; when toggled back off, the next message sends none.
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
  if (rel.startsWith('/api/toolboxes/permitted')) {
    return {
      mode: 'chat',
      boxes: [{ id: 'web-search', state: 'available', active: false, source: 'builtin', tools: [{ name: 'web_search', permission: 'auto' }] }],
    };
  }
  if (rel === '/api/chat') return sse({ type: 'delta', text: 'Done.' }, { type: 'done', model: 'm' });
  if (rel.startsWith('/api/tool-approvals')) return { pending: [] };
  if (rel.includes('/context-window')) return json({ error: 'none' }, 404);
  if (rel.includes('/context')) return { project: null };
  return undefined;
}

test('composer Web chip sends turnToolboxes ["web-search"] when on and none when off', async () => {
  await withDom(server, { hash: '#/chat/c1', handler }, async (d) => {
    (await d.ssr('/src/v2/data/chat-draft.ts')).resetDraftClaim();
    (await d.ssr('/src/shared/request-cache.ts')).clearRequestCache();
    const { ChatSurface } = await d.ssr('/src/v2/surfaces/Chat.tsx');
    const { WorkspaceProvider } = await d.ssr('/src/v2/data/workspace.tsx');
    await d.mount(d.React.createElement(WorkspaceProvider, null, d.React.createElement(ChatSurface)));
    await d.settle(250);

    // Turn Web chip on
    const webOffBtn = d.q('button[aria-label="Web search off"]');
    assert.ok(webOffBtn, 'Web chip starts off');
    await d.click(webOffBtn);
    await d.waitFor(() => d.q('button[aria-label="Web search on"]'), { what: 'Web chip turns on' });

    await d.setValue(d.q('textarea[aria-label="Message"]'), 'Search the web for soup');
    await d.click(d.q('button[aria-label="Send"]'));
    await d.settle(250);

    let chatPosts = d.requests.filter((r) => r.url === '/api/chat' && r.method === 'POST');
    assert.equal(chatPosts.length, 1);
    assert.deepEqual(chatPosts[0].body.turnToolboxes, ['web-search']);

    // Turn Web chip off and send another message
    await d.click(d.q('button[aria-label="Web search on"]'));
    await d.waitFor(() => d.q('button[aria-label="Web search off"]'), { what: 'Web chip turns off' });

    await d.setValue(d.q('textarea[aria-label="Message"]'), 'Follow-up without web');
    await d.click(d.q('button[aria-label="Send"]'));
    await d.settle(250);

    chatPosts = d.requests.filter((r) => r.url === '/api/chat' && r.method === 'POST');
    assert.equal(chatPosts.length, 2);
    assert.equal(chatPosts[1].body.turnToolboxes, undefined);
  });
});
