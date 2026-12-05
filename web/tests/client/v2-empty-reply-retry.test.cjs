'use strict';
// Owner P0: "The reply ended without any answer text." offered Retry, but retry() only accepted failed, interrupted or stopped replies,
// so the click did nothing. The button and retry() now share one rule (src/v2/lib/reply-retry.ts); a Stop before any text marks the
// reply stopped. jsdom through Vite SSR with a fetch stub that streams server events (not a real browser).
const test = require('node:test');
const assert = require('node:assert/strict');
const { startServer, withDom } = require('./v2-dom-harness.cjs');

let server;
test.before(async () => { server = await startServer(); });
test.after(async () => { await server.close(); });

const PROJECT = { id: 'p1', name: 'Kitchen', goal: '', instructions: '', memories: [], files: [], chats: [{ id: 'c1', title: 'Dinners', updatedAt: 1, createdAt: 1 }], createdAt: 1, updatedAt: 1 };
const sse = (...evs) => new Response(evs.map((e) => `data: ${JSON.stringify(e)}\n\n`).join(''), { status: 200, headers: { 'content-type': 'text/event-stream' } });
const chatPosts = (d) => d.requests.filter((r) => r.url === '/api/chat' && r.method === 'POST');

function world(replies) {
  let n = 0;
  return (rel, method) => {
    if (rel === '/api/workspace') return { projects: [PROJECT], freeChats: [] };
    if (rel === '/api/chats/c1/history' && method === 'GET') return { history: [], revision: 'r1' };
    if (rel === '/api/chats/c1/history' && method === 'POST') return { ok: true, revision: `r${n + 2}` };
    if (rel === '/api/chat') return sse(...replies[Math.min(n++, replies.length - 1)], { type: 'done', model: 'm' });
    if (rel.startsWith('/api/tool-approvals')) return { pending: [] };
    if (rel.includes('/context-window')) return new Response('{}', { status: 404 });
    if (rel.includes('/context')) return { project: null };
    return undefined;
  };
}

async function mountAndSend(d, text) {
  (await d.ssr('/src/v2/data/chat-draft.ts')).resetDraftClaim();
  (await d.ssr('/src/shared/request-cache.ts')).clearRequestCache();
  const { ChatSurface } = await d.ssr('/src/v2/surfaces/Chat.tsx');
  const { WorkspaceProvider } = await d.ssr('/src/v2/data/workspace.tsx');
  await d.mount(d.React.createElement(WorkspaceProvider, null, d.React.createElement(ChatSurface)));
  await d.settle(250);
  await d.setValue(d.q('textarea[aria-label="Message"]'), text);
  await d.click(d.q('button[aria-label="Send"]'));
  await d.settle(300);
}

const retryButtons = (d) => d.qa('button').filter((b) => /^\s*Retry\s*$/.test(b.textContent));

test('Retry on a reply that ended without answer text sends the same prompt again and shows the new answer', async () => {
  await withDom(server, { hash: '#/chat/c1', handler: world([[], [{ type: 'delta', text: 'Pasta tonight.' }]]) }, async (d) => {
    await mountAndSend(d, 'What should I cook?');
    assert.match(d.text(), /The reply ended without any answer text\./);
    assert.equal(chatPosts(d).length, 1);
    const buttons = retryButtons(d);
    assert.equal(buttons.length, 1, 'exactly one Retry');
    await d.click(buttons[0]);
    await d.waitFor(() => /Pasta tonight\./.test(d.text()), { timeout: 5000, what: 'the retried answer' }).catch(() => undefined);
    const posts = chatPosts(d);
    assert.equal(posts.length, 2, 'Retry sent a second /api/chat request');
    assert.equal(posts[1].body.message, posts[0].body.message, 'the same prompt is sent again');
    assert.match(d.text(), /Pasta tonight\./);
    assert.doesNotMatch(d.text(), /The reply ended without any answer text\./);
  });
});

test('canRetry: failed, cut-off and empty replies; never a reply with an answer, tool calls, a pause or cards', async () => {
  await withDom(server, {}, async (d) => {
    const { canRetry, isEmptyAnswer } = await d.ssr('/src/v2/lib/reply-retry.ts');
    const base = { id: 'a', role: 'assistant', content: '' };
    assert.equal(canRetry(base), true, 'empty answer');
    assert.equal(canRetry({ ...base, reasoning: 'hmm' }), true, 'thinking but no answer');
    assert.equal(canRetry({ ...base, stopped: true }), true, 'stopped before any text');
    assert.equal(canRetry({ ...base, content: 'half', interrupted: true }), true);
    assert.equal(canRetry({ ...base, content: 'Failed', error: true }), true);
    assert.equal(canRetry({ ...base, content: 'An answer.' }), false);
    assert.equal(canRetry({ ...base, toolCalls: [{ id: 't', name: 'x', status: 'done' }] }), false);
    assert.equal(canRetry({ ...base, paused: { reason: 'supervision', applied: 0 } }), false);
    assert.equal(canRetry({ ...base, ui: { uiId: 'u', spec: {} } }), false);
    assert.equal(isEmptyAnswer({ ...base, content: 'x', error: true }), false);
  });
});
