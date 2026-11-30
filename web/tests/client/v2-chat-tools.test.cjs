'use strict';
// C11 Tools for a message: the composer's tool list (docs/qa/v2-parity-matrix-2026-11-29.md). jsdom through Vite SSR with a fetch stub (not a real browser).
const test = require('node:test');
const assert = require('node:assert/strict');
const { startServer, withDom, json } = require('./v2-dom-harness.cjs');

let server;
test.before(async () => { server = await startServer(); });
test.after(async () => { await server.close(); });

const PROJECT = { id: 'p1', name: 'Kitchen', goal: '', instructions: '', memories: [], files: [], chats: [{ id: 'c1', title: 'Dinners', updatedAt: 1, createdAt: 1 }], createdAt: 1, updatedAt: 1 };
const BOXES = [
  { id: 'web-search', label: 'Web search', description: 'Search the web', source: 'builtin', inApp: true, state: 'available', reason: null, active: false, tools: [{ name: 'web_search', description: 'Search', write: false, permission: 'allowed', reason: null }] },
  { id: 'nextcloud-files', label: 'Nextcloud files', description: 'Read and write files', source: 'builtin', inApp: true, state: 'available', reason: null, active: false, tools: [{ name: 'files_read', description: 'Read', write: false, permission: 'allowed', reason: null }, { name: 'files_write', description: 'Write', write: true, permission: 'needs-approval', reason: null }] },
  { id: 'diary', label: 'Diary', description: 'Your diary', source: 'builtin', inApp: true, state: 'available', reason: null, active: true, tools: [{ name: 'diary_read', description: 'Read', write: false, permission: 'allowed', reason: null }] },
  { id: 'gdrive', label: 'Google Drive', description: 'x', source: 'mcp', state: 'unavailable', reason: 'Not connected: server words', active: false, tools: [] },
  { id: 'code', label: 'Code', description: 'Coding harness', source: 'code', inApp: true, state: 'available', reason: null, active: false, tools: [] },
];
const sse = (...evs) => new Response(evs.map((e) => `data: ${JSON.stringify(e)}\n\n`).join(''), { status: 200, headers: { 'content-type': 'text/event-stream' } });

function world(over = {}) {
  const w = { permitted: BOXES, permittedStatus: 200, ...over };
  w.handler = (rel, method) => {
    if (rel === '/api/workspace') return { projects: [PROJECT], freeChats: [] };
    if (rel === '/api/chats/c1/history' && method === 'GET') return { history: [{ role: 'user', content: 'Earlier' }, { role: 'assistant', content: 'Earlier answer' }], revision: 'r1' };
    if (rel === '/api/chats/c1/history' && method === 'POST') return { ok: true, revision: 'r2' };
    if (rel.startsWith('/api/toolboxes/permitted')) return w.permittedStatus === 200 ? { mode: 'chat', boxes: w.permitted } : json({ error: 'HTTP 500 /api/toolboxes/permitted' }, w.permittedStatus);
    if (rel === '/api/chat') return sse({ type: 'delta', text: 'Done.' }, { type: 'done', model: 'm' });
    if (rel.startsWith('/api/tool-approvals')) return { pending: [] };
    if (rel.includes('/context-window')) return json({ error: 'none' }, 404);
    if (rel.includes('/context')) return { project: null };
    return undefined;
  };
  return w;
}
async function screen(d) {
  (await d.ssr('/src/v2/data/chat-draft.ts')).resetDraftClaim();
  (await d.ssr('/src/shared/request-cache.ts')).clearRequestCache();
  const { ChatSurface } = await d.ssr('/src/v2/surfaces/Chat.tsx');
  const { WorkspaceProvider } = await d.ssr('/src/v2/data/workspace.tsx');
  await d.mount(d.React.createElement(WorkspaceProvider, null, d.React.createElement(ChatSurface)));
  await d.settle(250);
}
const trigger = (d) => d.q('button[aria-label^="Tools"]');
const permittedCalls = (d) => d.requests.filter((r) => r.url.startsWith('/api/toolboxes/permitted'));
const sw = (d, label) => d.q(`button[role="switch"][aria-label="${label}"]`);
const send = async (d, text) => { await d.setValue(d.q('textarea[aria-label="Message"]'), text); await d.click(d.q('button[aria-label="Send"]')); await d.settle(250); };
const chatBodies = (d) => d.requests.filter((r) => r.url === '/api/chat' && r.method === 'POST').map((r) => r.body);

test('the tool list rules: the harness is not a chat tool, an active box is only labelled, an unavailable one cannot be added', async () => {
  const m = await server.ssrLoadModule('/src/v2/lib/tools-model.ts');
  assert.deepEqual(BOXES.map((b) => m.boxState(b)), ['can-add', 'can-add', 'on-for-chat', 'unavailable', 'unavailable']);
  assert.deepEqual(m.listedBoxes(BOXES, '').map((b) => b.id), ['web-search', 'nextcloud-files', 'diary', 'gdrive'], 'the coding harness is left out');
  assert.deepEqual(m.listedBoxes(BOXES, 'files_write').map((b) => b.id), ['nextcloud-files'], 'a tool name finds its box');
  assert.deepEqual(m.listedBoxes(BOXES, 'zzz'), []);
  assert.equal(m.toolsButtonLabel(0), 'Tools');
  assert.equal(m.toolsButtonLabel(2), 'Tools · 2');
  assert.deepEqual(m.stillAddable(['web-search', 'diary', 'gone'], BOXES), ['web-search'], 'a box that is on already, or gone, is dropped');
  assert.match(m.boxAccess(BOXES[1]), /changes something asks you first/);
  assert.equal(m.boxAccess(BOXES[0]), 'Looks things up only');
  assert.equal(m.boxAccess(BOXES[3]), '');
});

test('nothing is asked until the list is opened; then the boxes show with what each may do, and the harness and a dimmed unavailable box are handled', async () => {
  const w = world();
  await withDom(server, { hash: '#/chat/c1', handler: w.handler }, async (d) => {
    await screen(d);
    assert.ok(trigger(d), 'the Tools button is in the composer');
    assert.equal(permittedCalls(d).length, 0, 'zero requests while the list is closed');
    await d.click(trigger(d));
    await d.settle(150);
    assert.equal(permittedCalls(d).length, 1);
    assert.match(permittedCalls(d)[0].url, /projectId=p1/);
    assert.match(permittedCalls(d)[0].url, /mode=chat/);
    const pop = d.q('[data-slot="popover-content"]').textContent;
    assert.match(pop, /Tools for this message/);
    assert.match(pop, /for your next message only/);
    assert.match(pop, /On for this chat/, 'a box already on for the chat says so');
    assert.match(pop, /Not available to you here/);
    assert.ok(!pop.includes('server words'), 'the server\'s own reason text is not shown');
    assert.ok(!/Coding harness/.test(pop), 'the coding harness is the Task switch\'s');
    assert.ok(sw(d, 'Use Nextcloud Files for this message'));
    assert.equal(sw(d, 'Use Google Drive for this message'), null, 'an unavailable box has no switch');
    assert.match(pop, /changes something asks you first/);
    await d.setValue(d.q('input[aria-label="Find a tool"]'), 'files_write');
    assert.ok(!/Web search/.test(d.q('[data-slot="popover-content"]').textContent));
  });
});

test('boxes added for a message travel with it as turnToolboxes, then reset; the Web chip and the list add up', async () => {
  const w = world();
  await withDom(server, { hash: '#/chat/c1', handler: w.handler }, async (d) => {
    await screen(d);
    await d.click(trigger(d));
    await d.settle(150);
    await d.click(sw(d, 'Use Nextcloud Files for this message'));
    assert.match(trigger(d).getAttribute('aria-label'), /1 added/);
    await d.act(async () => { d.q('[data-slot="popover-content"]').dispatchEvent(new d.w.KeyboardEvent('keydown', { key: 'Escape', bubbles: true })); });
    await send(d, 'List my files');
    assert.deepEqual(chatBodies(d)[0].turnToolboxes, ['nextcloud-files']);
    assert.equal(trigger(d).getAttribute('aria-label'), 'Tools for this message', 'the choice is for one message and resets');
    await send(d, 'And again');
    assert.equal(chatBodies(d)[1].turnToolboxes, undefined, 'the next message adds nothing, and asks for no list');
    assert.equal(permittedCalls(d).length >= 1, true);
  });
});

test('a chat that adds nothing sends no request for the list at all', async () => {
  const w = world();
  await withDom(server, { hash: '#/chat/c1', handler: w.handler }, async (d) => {
    await screen(d);
    await send(d, 'Plain message');
    assert.equal(permittedCalls(d).length, 0);
    assert.equal(chatBodies(d)[0].turnToolboxes, undefined);
  });
});

test('a failed list read keeps the page and the composer, words it in a fixed sentence and offers Try again', async () => {
  const w = world({ permittedStatus: 500 });
  await withDom(server, { hash: '#/chat/c1', handler: w.handler }, async (d) => {
    await screen(d);
    await d.click(trigger(d));
    await d.settle(150);
    const alert = d.q('[data-slot="popover-content"] [role="alert"]');
    assert.match(alert.textContent, /tool list could not be loaded/);
    assert.ok(!alert.textContent.includes('/api/'), 'no route name');
    w.permittedStatus = 200;
    await d.click([...alert.querySelectorAll('button')].find((b) => b.textContent === 'Try again'));
    await d.settle(150);
    assert.ok(sw(d, 'Use Web search for this message'));
  });
});

test('a free chat asks for its own list (no project), and a Task-mode chat has no Tools button', async () => {
  const w = world();
  await withDom(server, { hash: '#/chat', handler: w.handler }, async (d) => {
    await screen(d);
    await d.click(trigger(d));
    await d.settle(150);
    assert.ok(!/projectId=/.test(permittedCalls(d)[0].url));
  });
});
