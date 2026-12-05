'use strict';
// UI PR4 (plan 2026-12-03-9slot-autorouter §2.3 steps 4–5): a reply that carries `answeredBy: { kind: "cloud", label }` shows a visible
// "Answered by cloud" chip with the label, a turn that overflowed while its lane was busy shows a "Busy, using …" notice, and a reply
// without either field (or with a malformed one) shows neither. jsdom through Vite SSR with a fetch stub that streams server events.
// #291: the same fields on a saved reply (GET /api/chats/:id/history) show the same chip and notice after a reload.
const test = require('node:test');
const assert = require('node:assert/strict');
const { startServer, withDom, json } = require('./v2-dom-harness.cjs');

let server;
test.before(async () => { server = await startServer(); });
test.after(async () => { await server.close(); });

const PROJECT = { id: 'p1', name: 'Kitchen', goal: '', instructions: '', memories: [], files: [], chats: [{ id: 'c1', title: 'Dinners', updatedAt: 1, createdAt: 1 }], createdAt: 1, updatedAt: 1 };
const sse = (...evs) => new Response(evs.map((e) => `data: ${JSON.stringify(e)}\n\n`).join(''), { status: 200, headers: { 'content-type': 'text/event-stream' } });

function world(events, saved = []) {
  return (rel, method) => {
    if (rel === '/api/workspace') return { projects: [PROJECT], freeChats: [] };
    if (rel === '/api/chats/c1/history' && method === 'GET') return { history: saved, revision: 'r1' };
    if (rel === '/api/chats/c1/history' && method === 'POST') return { ok: true, revision: 'r2' };
    if (rel === '/api/chat') return sse(...events, { type: 'done', model: 'm' });
    if (rel.startsWith('/api/tool-approvals')) return { pending: [] };
    if (rel.includes('/context-window')) return json({ error: 'none' }, 404);
    if (rel.includes('/context')) return { project: null };
    return undefined;
  };
}
async function mountChat(d) {
  (await d.ssr('/src/v2/data/chat-draft.ts')).resetDraftClaim();
  (await d.ssr('/src/shared/request-cache.ts')).clearRequestCache();
  const { ChatSurface } = await d.ssr('/src/v2/surfaces/Chat.tsx');
  const { WorkspaceProvider } = await d.ssr('/src/v2/data/workspace.tsx');
  await d.mount(d.React.createElement(WorkspaceProvider, null, d.React.createElement(ChatSurface)));
  await d.settle(250);
}
async function sendOne(d, text) {
  await mountChat(d);
  await d.setValue(d.qa('textarea[aria-label="Message"]')[0], text);
  await d.click(d.qa('button[aria-label="Send"]')[0]);
  await d.settle(300);
}

test('answered_by with kind cloud shows the "Answered by cloud" chip with the server label', async () => {
  const events = [{ type: 'answered_by', answeredBy: { kind: 'cloud', label: 'Cloud account A' } }, { type: 'delta', text: 'Hello.' }];
  await withDom(server, { hash: '#/chat/c1', handler: world(events) }, async (d) => {
    await sendOne(d, 'hi');
    await d.waitFor(() => d.qa('[data-testid="answered-by-cloud"]').length, { what: 'the cloud chip' });
    const chip = d.qa('[data-testid="answered-by-cloud"]')[0];
    assert.equal(chip.textContent, 'Answered by cloud · Cloud account A');
    assert.equal(chip.getAttribute('title'), 'This reply came from Cloud account A, a cloud service.');
    assert.match(d.text(), /Hello\./);
  });
});

test('answeredBy riding on the meta event shows the chip too; a local answer shows none', async () => {
  await withDom(server, { hash: '#/chat/c1', handler: world([{ type: 'meta', model: 'm', answeredBy: { kind: 'cloud', label: 'Cloud account B' } }, { type: 'delta', text: 'B.' }]) }, async (d) => {
    await sendOne(d, 'hi');
    await d.waitFor(() => d.qa('[data-testid="answered-by-cloud"]').length, { what: 'the cloud chip' });
    assert.match(d.qa('[data-testid="answered-by-cloud"]')[0].textContent, /Cloud account B/);
  });
  await withDom(server, { hash: '#/chat/c1', handler: world([{ type: 'answered_by', answeredBy: { kind: 'local', label: 'This server' } }, { type: 'delta', text: 'C.' }]) }, async (d) => {
    await sendOne(d, 'hi');
    assert.match(d.text(), /C\./);
    assert.equal(d.qa('[data-testid="answered-by-cloud"]').length, 0);
  });
});

test('an overflow event shows the visible "Busy, using …" notice', async () => {
  const events = [{ type: 'overflow', busyWith: 'image_gen', label: 'Quick lane' }, { type: 'delta', text: 'D.' }];
  await withDom(server, { hash: '#/chat/c1', handler: world(events) }, async (d) => {
    await sendOne(d, 'hi');
    await d.waitFor(() => d.qa('[data-testid="overflow-notice"]').length, { what: 'the busy notice' });
    assert.equal(d.qa('[data-testid="overflow-notice"]')[0].textContent, 'Busy, using Quick lane');
    assert.ok(!d.text().includes('image_gen'), 'the slot code is not shown');
  });
});

test('without the fields, or with malformed ones, neither the chip nor the notice renders', async () => {
  await withDom(server, { hash: '#/chat/c1', handler: world([{ type: 'delta', text: 'E.' }]) }, async (d) => {
    await sendOne(d, 'hi');
    assert.match(d.text(), /E\./);
    assert.equal(d.qa('[data-testid="answered-by-cloud"]').length, 0);
    assert.equal(d.qa('[data-testid="overflow-notice"]').length, 0);
  });
  const bad = [{ type: 'answered_by', answeredBy: { kind: 'moon', label: 'X' } }, { type: 'answered_by', answeredBy: { kind: 'cloud', label: '' } }, { type: 'overflow', busyWith: 'fast_worker' }, { type: 'delta', text: 'F.' }];
  await withDom(server, { hash: '#/chat/c1', handler: world(bad) }, async (d) => {
    await sendOne(d, 'hi');
    assert.match(d.text(), /F\./);
    assert.equal(d.qa('[data-testid="answered-by-cloud"]').length, 0);
    assert.equal(d.qa('[data-testid="overflow-notice"]').length, 0);
  });
});

// --- #291: the saved reply keeps both disclosures after a reload.
const savedReply = (extra) => [{ role: 'user', content: 'hi' }, { role: 'assistant', content: 'Saved reply.', model: 'm', ...extra }];

test('#291 a saved reply with answeredBy kind cloud shows the chip after the chat loads', async () => {
  await withDom(server, { hash: '#/chat/c1', handler: world([], savedReply({ answeredBy: { kind: 'cloud', label: 'Cloud account A' } })) }, async (d) => {
    await mountChat(d);
    await d.waitFor(() => d.qa('[data-testid="answered-by-cloud"]').length, { what: 'the cloud chip from history' });
    const chip = d.qa('[data-testid="answered-by-cloud"]')[0];
    assert.equal(chip.textContent, 'Answered by cloud · Cloud account A');
    assert.equal(chip.getAttribute('title'), 'This reply came from Cloud account A, a cloud service.');
    assert.equal(d.qa('[data-testid="overflow-notice"]').length, 0);
  });
});

test('#291 a saved reply with overflow shows the busy notice after the chat loads', async () => {
  await withDom(server, { hash: '#/chat/c1', handler: world([], savedReply({ overflow: { label: 'Quick lane', busyWith: 'image_gen' } })) }, async (d) => {
    await mountChat(d);
    await d.waitFor(() => d.qa('[data-testid="overflow-notice"]').length, { what: 'the busy notice from history' });
    assert.equal(d.qa('[data-testid="overflow-notice"]')[0].textContent, 'Busy, using Quick lane');
    assert.ok(!d.text().includes('image_gen'), 'the slot code is not shown');
    assert.equal(d.qa('[data-testid="answered-by-cloud"]').length, 0);
  });
});

test('#291 saved replies with malformed or absent fields show neither; a user turn never does', async () => {
  const saved = [
    { role: 'user', content: 'one', answeredBy: { kind: 'cloud', label: 'On a user turn' }, overflow: { label: 'On a user turn' } },
    { role: 'assistant', content: 'Reply one.', model: 'm', answeredBy: { kind: 'moon', label: 'X' }, overflow: { busyWith: 'fast_worker' } },
    { role: 'user', content: 'two' },
    { role: 'assistant', content: 'Reply two.', model: 'm', answeredBy: 'cloud', overflow: 'Quick lane' },
    { role: 'user', content: 'three' },
    { role: 'assistant', content: 'Reply three.', model: 'm', answeredBy: { kind: 'cloud', label: '   ' }, overflow: null },
    { role: 'user', content: 'four' },
    { role: 'assistant', content: 'Reply four.', model: 'm' },
  ];
  await withDom(server, { hash: '#/chat/c1', handler: world([], saved) }, async (d) => {
    await mountChat(d);
    await d.waitFor(() => /Reply four\./.test(d.text()), { what: 'the saved transcript' });
    assert.equal(d.qa('[data-testid="answered-by-cloud"]').length, 0);
    assert.equal(d.qa('[data-testid="overflow-notice"]').length, 0);
    assert.ok(!d.text().includes('On a user turn'));
  });
});

test('#291 the transcript save keeps both fields, so a later save does not drop them', async () => {
  await withDom(server, { hash: '#/chat/c1', handler: world([]) }, async (d) => {
    const tv = await d.ssr('/src/shared/transcript-variants.ts');
    const reply = tv.messageFromEntry({ role: 'assistant', content: 'R', answeredBy: { kind: 'cloud', label: 'Cloud account A' }, overflow: { label: 'Quick lane', busyWith: 'image_gen' } }, 'id1');
    assert.deepEqual(reply.answeredBy, { kind: 'cloud', label: 'Cloud account A' });
    assert.deepEqual(reply.overflow, { label: 'Quick lane', busyWith: 'image_gen' });
    const [entry] = tv.entriesFor([reply]);
    assert.deepEqual(entry.answeredBy, { kind: 'cloud', label: 'Cloud account A' });
    assert.deepEqual(entry.overflow, { label: 'Quick lane', busyWith: 'image_gen' });
    const bad = tv.messageFromEntry({ role: 'assistant', content: 'R', answeredBy: { kind: 'x', label: 'y' }, overflow: 7 }, 'id2');
    assert.equal(bad.answeredBy, undefined);
    assert.equal(bad.overflow, undefined);
  });
});
