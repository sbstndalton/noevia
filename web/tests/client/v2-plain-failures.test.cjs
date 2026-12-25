'use strict';
// What a failed request says (live check, 24 Dec 2026): the side list showed "GET /api/workspace failed: 502". A person gets a sentence and a way to ask again, never
// the request. And code inside bold is code, without its backticks. Synthetic data only.
const test = require('node:test');
const assert = require('node:assert/strict');
const { startServer, withDom, json } = require('./v2-dom-harness.cjs');

let server;
test.before(async () => { server = await startServer(); });
test.after(async () => { await server.close(); });
const RAW = /\/api\/|\b(GET|POST|HTTP)\b|failed: \d|502/;

test('the chats could not be read: a sentence with Try again, which reads them', async () => {
  let down = true;
  const writes = [];
  const handler = (rel, method) => (method !== 'GET' && writes.push(`${method} ${rel}`), rel === '/api/workspace' ? (down ? json({}, 502) : { projects: [], freeChats: [{ id: 'c1', title: 'Garden plan', updatedAt: Date.now(), createdAt: 1 }] }) : rel === '/api/features' ? { flags: {} } : undefined);
  await withDom(server, { hash: '#/chat', handler }, async (d) => {
    (await d.ssr('/src/shared/request-cache.ts')).clearRequestCache();
    const { RailList } = await d.ssr('/src/v2/shell/Rail.tsx');
    const { WorkspaceProvider, useWorkspace } = await d.ssr('/src/v2/data/workspace.tsx');
    const { TooltipProvider } = await d.ssr('/src/v2/components/ui/tooltip.tsx');
    const E = d.React.createElement;
    let ws;
    const Look = () => { ws = useWorkspace(); return null; };
    await d.mount(E(TooltipProvider, null, E(WorkspaceProvider, null, E(Look), E(RailList, { mode: 'chat', surface: 'chat', collapsed: false, rail: [{ id: 'recents', visible: true }], agentNav: {}, onNavigate() {} }))));
    const list = () => d.q('[data-rail-section="chats"]');
    await d.waitFor(() => list()?.querySelector('[role="alert"]'), { what: 'the sentence' });
    assert.equal(list().querySelector('[role="alert"]').textContent, 'Could not load your chats.');
    assert.doesNotMatch(d.text(), RAW);
    // The list here is empty only because it was not read: saved now, it would take the place of all his chats on the server.
    const refused = await d.act(() => ws.upsertChat(null, 'c9', () => ({ id: 'c9', title: 'New', updatedAt: 1, createdAt: 1 })).then(() => false, () => true));
    assert.equal(refused, true, 'nothing is saved before the chats were read');
    assert.deepEqual(writes, []);
    down = false;
    await d.click(d.q('[data-chats-again]'));
    await d.waitFor(() => d.q('[data-chat-row="c1"]'), { what: 'the chats' });
    assert.equal(list().querySelector('[role="alert"]'), null);
    // A change that does not save says so, again without the request, and offers no reading again: that would not save it.
    const write = global.fetch;
    global.fetch = async (input, init = {}) => ((init.method || 'GET') === 'POST' ? json({}, 502) : write(input, init));
    await d.act(async () => { await ws.patchChat(ws.chats[0], { title: 'Other' }).catch(() => undefined); });
    await d.waitFor(() => list().querySelector('[role="alert"]'), { what: 'the second sentence' });
    assert.match(list().textContent, /Change did not save\./);
    assert.doesNotMatch(list().textContent, RAW);
    assert.equal(d.q('[data-chats-again]'), null);
  });
});

test('code inside bold is code; other bold text stays as it was', async () => {
  await withDom(server, {}, async (d) => {
    const { MarkdownPreview } = await d.ssr('/src/shared/markdown-preview.tsx');
    await d.mount(d.React.createElement(MarkdownPreview, { text: '- **`rle_encode(s)`** packs it, **use `test_rle()` first**, **plain** and **one ` alone**\n\n| a |\n|---|\n| **x<br>`y`** |' }));
    const bold = d.qa('strong').map((b) => b.innerHTML);
    assert.deepEqual(bold.slice(0, 4), ['<code>rle_encode(s)</code>', 'use <code>test_rle()</code> first', 'plain', 'one ` alone']);
    assert.equal(d.q('td strong').innerHTML, 'x<br><code>y</code>');
  });
});
