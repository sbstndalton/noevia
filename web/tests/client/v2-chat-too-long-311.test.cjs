'use strict';
// #311: a chat the server will not save more of. noevia-rs#941 refuses a history save with 413 "this chat is too long, start a new chat" when
// the chat's oldest entries cannot be archived or its newest entry alone is over the cap. Saving again sends the same transcript and is
// refused the same way, so the chat says so once, offers Start a new chat, takes no more messages and saves nothing more.
// The turn itself is never refused for length (noevia-rs transcript.rs `append_reply`: "a reply ... is never refused"), so there is no
// turn-path case. jsdom through Vite SSR with a fetch stub (not a real browser: layout is checked by qa/v2-chat-too-long-311.cjs).
const test = require('node:test');
const assert = require('node:assert/strict');
const { startServer, withDom, json } = require('./v2-dom-harness.cjs');

let server;
test.before(async () => { server = await startServer(); });
test.after(async () => { await server.close(); });

const TOO_LONG = 'This chat is too long to save more. Start a new chat to keep going.';
const CHAT = { id: 'c1', title: 'Garden log', updatedAt: 1, createdAt: 1 };
const EARLIER = [{ role: 'user', content: 'Earlier' }, { role: 'assistant', content: 'Earlier answer' }];
const sse = (...evs) => new Response(evs.map((e) => `data: ${JSON.stringify(e)}\n\n`).join(''), { status: 200, headers: { 'content-type': 'text/event-stream' } });

/** `answers` are the history-save replies in order; the last one repeats. */
function world(answers) {
  const w = { saves: [] };
  w.handler = (rel, method, body) => {
    if (rel === '/api/workspace') return { projects: [], freeChats: [CHAT] };
    if (rel === '/api/chats/c1/history' && method === 'GET') return { history: EARLIER, revision: 'r1' };
    if (rel === '/api/chats/c1/history' && method === 'POST') {
      w.saves.push(body);
      const answer = answers[Math.min(w.saves.length - 1, answers.length - 1)];
      return typeof answer === 'function' ? answer(body) : answer;
    }
    if (rel === '/api/chat') return sse({ type: 'delta', text: 'Noted.' }, { type: 'done', model: 'm' });
    if (rel.startsWith('/api/tool-approvals')) return { pending: [] };
    if (rel.includes('/context-window')) return json({ error: 'none' }, 404);
    if (rel.includes('/context')) return { project: null };
    return undefined;
  };
  return w;
}
const tooLong = () => json({ error: 'this chat is too long, start a new chat' }, 413);
const saved = (n) => () => ({ ok: true, revision: `r${n}` });

async function screen(d) {
  (await d.ssr('/src/v2/data/chat-streams.ts')).resetChatStreams();
  (await d.ssr('/src/v2/data/chat-draft.ts')).resetDraftClaim();
  (await d.ssr('/src/shared/request-cache.ts')).clearRequestCache();
  const { ChatSurface } = await d.ssr('/src/v2/surfaces/Chat.tsx');
  const { WorkspaceProvider } = await d.ssr('/src/v2/data/workspace.tsx');
  await d.mount(d.React.createElement(WorkspaceProvider, null, d.React.createElement(ChatSurface)));
  await d.waitFor(() => /Earlier answer/.test(d.text()), { what: 'the saved chat' });
}
const chatPosts = (d) => d.requests.filter((r) => r.url === '/api/chat' && r.method === 'POST');
/** Send a message and wait until its reply has streamed in (the same on any build). */
async function send(d, text) {
  const before = chatPosts(d).length;
  await d.setValue(d.q('textarea[aria-label="Message"]'), text);
  await d.click(d.q('button[aria-label="Send"]'));
  await d.waitFor(() => chatPosts(d).length > before && /Noted\./.test(d.text()) && !d.q('button[aria-label="Stop generating"]'), { what: `the reply to "${text}"` });
  await d.settle(300);
}
const startButton = (d) => d.qa('[role="status"] button').find((b) => b.textContent.trim() === 'Start a new chat');

test('saveChatHistory reads 413 as "too long", once: no retry, no thrown error', async () => {
  await withDom(server, { handler: (rel) => (rel === '/api/chats/c9/history' ? tooLong() : undefined) }, async (d) => {
    const { saveChatHistory } = await d.ssr('/src/shared/api.ts');
    const result = await saveChatHistory('c9', [{ role: 'user', content: 'x' }], 'r1');
    assert.deepEqual(result, { ok: false, tooLong: true });
    assert.equal(d.requests.filter((r) => r.url === '/api/chats/c9/history').length, 1, 'one request, no retry');
  });
});

test('a 413 on save: the chat says it is too long, offers Start a new chat, blocks the composer, and tried exactly one save', async () => {
  const w = world([tooLong]);
  await withDom(server, { hash: '#/chat/c1', handler: w.handler }, async (d) => {
    await screen(d);
    await send(d, 'One more note');
    assert.match(d.text(), new RegExp(TOO_LONG.replace(/\./g, '\\.')), 'the too-long note shows');
    assert.ok(startButton(d), 'Start a new chat is offered with it');
    assert.doesNotMatch(d.text(), /did not save/, 'not the generic save error');
    assert.equal(w.saves.length, 1, `one save, not retried and not re-sent when the reply finished (${w.saves.length})`);
    const composer = d.q('textarea[aria-label="Message"]').closest('[inert]');
    assert.ok(composer, 'the composer is blocked');
  });
});

test('after a 413, another send in that chat sends nothing and saves nothing', async () => {
  const w = world([tooLong]);
  await withDom(server, { hash: '#/chat/c1', handler: w.handler }, async (d) => {
    await screen(d);
    await send(d, 'One more note');
    const posts = chatPosts(d).length;
    const saves = w.saves.length;
    // jsdom does not honour `inert`, so this reaches the send path: the data layer refuses it too.
    await d.setValue(d.q('textarea[aria-label="Message"]'), 'And another');
    await d.click(d.q('button[aria-label="Send"]'));
    await d.settle(400);
    assert.equal(chatPosts(d).length, posts, 'no turn was sent');
    assert.equal(w.saves.length, saves, 'no save was posted');
    assert.doesNotMatch(d.text(), /And another/, 'the message was not added to the chat');
  });
});

test('Start a new chat opens a new, empty chat that takes a message', async () => {
  const w = world([tooLong]);
  await withDom(server, { hash: '#/chat/c1', handler: w.handler }, async (d) => {
    await screen(d);
    await send(d, 'One more note');
    const start = startButton(d);
    assert.ok(start, 'Start a new chat is offered');
    await d.click(start);
    await d.waitFor(() => d.w.location.hash === '#/chat' && !/Earlier answer/.test(d.text()), { what: 'the new chat' });
    assert.doesNotMatch(d.text(), /too long to save more/);
    const composer = d.q('textarea[aria-label="Message"]');
    assert.ok(composer, 'the new chat has a composer');
    assert.equal(d.qa('[inert]').some((n) => n.contains(composer)), false, 'and it is not blocked');
  });
});

test('no regression: a busy (503) save is still retried once, and a conflict (409) still merges', async () => {
  const busy = world([() => new Response('{}', { status: 503, headers: { 'Retry-After': '0' } }), saved(2)]);
  await withDom(server, { hash: '#/chat/c1', handler: busy.handler }, async (d) => {
    await screen(d);
    await send(d, 'Busy note');
    await d.waitFor(() => busy.saves.length >= 3, { what: 'the retried save and the reply save' });
    assert.deepEqual(busy.saves[0], busy.saves[1], 'the 503 retry sends the same save once');
    assert.doesNotMatch(d.text(), /too long to save more|did not save/);
  });
  const other = { role: 'user', content: 'Written on another device' };
  const conflict = world([() => json({ history: [...EARLIER, other], revision: 'r9' }, 409), saved(10)]);
  await withDom(server, { hash: '#/chat/c1', handler: conflict.handler }, async (d) => {
    await screen(d);
    await send(d, 'Conflicting note');
    await d.waitFor(() => conflict.saves.length >= 2, { what: 'the merged save' });
    const merged = conflict.saves[1];
    assert.equal(merged.baseRevision, 'r9', 'the merge saves against the server copy');
    assert.ok(merged.history.some((h) => h.content === 'Written on another device'), 'the other device\'s entry is kept');
    assert.ok(merged.history.some((h) => h.content === 'Conflicting note'), 'this device\'s entry is kept');
    assert.doesNotMatch(d.text(), /too long to save more|did not save/);
  });
});
