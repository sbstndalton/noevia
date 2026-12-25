'use strict';
// #4639, #4638: one chat open in two tabs (or on two devices). Nothing either of them wrote may be lost, and nothing may be there twice.
// The real save code of the page with a small stand-in server; made-up messages. jsdom through Vite SSR (not a real browser).
const test = require('node:test');
const assert = require('node:assert/strict');
const { startServer, withDom, json } = require('./v2-dom-harness.cjs');

let server;
test.before(async () => { server = await startServer(); });
test.after(async () => { await server.close(); });

const user = (content, more) => ({ role: 'user', content, ...more });
const reply = (content, more) => ({ role: 'assistant', content, ...more });
const contents = (list) => list.map((h) => h.content);
const sse = (...evs) => new Response(evs.map((e) => `data: ${JSON.stringify(e)}\n\n`).join(''), { status: 200, headers: { 'content-type': 'text/event-stream' } });
const DONE = [{ type: 'delta', text: 'Noted.' }, { type: 'done', model: 'm' }];

/** A server with one chat, c1, at a revision this tab has not seen. `beforeSave` may hold a save back. */
function store(history) {
  const s = { history, revision: 'r2', saves: 0, posts: 0, archived: 0, beforeSave: async () => {}, chat: async () => sse(...DONE) };
  s.write = (next) => { s.history = next; s.revision = `r${Number(s.revision.slice(1)) + 1}`; };
  s.handler = async (rel, method, body) => {
    if (rel === '/api/chat') return s.chat(body);
    if (rel.startsWith('/api/chats/c1/') && rel !== '/api/chats/c1/history') return { ok: true };
    if (rel !== '/api/chats/c1/history') return undefined;
    if (method === 'GET') return { history: s.history, revision: s.revision, ...(s.archived ? { archived: s.archived } : {}) };
    s.posts += 1;
    await s.beforeSave(body);
    if (body.baseRevision !== s.revision) return json({ history: s.history, revision: s.revision }, 409);
    s.saves += 1;
    s.write(body.history);
    return { ok: true, revision: s.revision };
  };
  return s;
}
/** A tab that still shows `history`. `send` runs a message through the real stream and save code. */
async function withTab(s, history, fn) {
  await withDom(server, { handler: s.handler }, async (d) => {
    const streams = await d.ssr('/src/v2/data/chat-streams.ts');
    const { messageFromEntry } = await d.ssr('/src/shared/transcript-variants.ts');
    streams.resetChatStreams();
    streams.retainChatViewer('c1'); // the chat is open, so its messages stay after the reply
    const loaded = history.map((h, i) => messageFromEntry(h, `m${i}`));
    await fn({
      streams, d, loaded,
      shown: () => streams.getChatStreamMessages('c1'),
      send: (text, more = {}) => streams.startChatStream({
        chatId: 'c1', home: null, getChat: () => null, modelChoice: null, text, fallbackMessages: loaded, initialRevision: 'r1',
        initialSaveQueue: Promise.resolve(), upsertChat: async () => {}, patchChat: async () => {}, ...more,
      }),
      saved: async (n) => { await d.waitFor(() => s.saves >= n, { what: `${n} saves` }); await d.settle(30); },
    });
  });
}
const answersOf = (h) => contents(h.answers ?? []);

const OLD = 'a long old answer that goes on for a while';

test('#4639: an answer regenerated on another device stays stored after an older tab has sent two messages', async () => {
  for (const [what, answers] of [
    ['stored as an answer', [OLD, 'short new']],
    // The server appends the reply of a kept turn itself: it is the reply, but not in the list of answers yet.
    ['only appended by the server', [OLD]],
  ]) {
    const s = store([user('q', { answers: answers.map((content) => ({ content })), answer: 1 }), reply('short new')]);
    await withTab(s, [user('q'), reply(OLD)], async (tab) => {
      await tab.send('first');
      await tab.saved(2);
      await tab.send('second');
      await tab.saved(4);
      assert.deepEqual(contents(s.history), ['q', OLD, 'first', 'Noted.', 'second', 'Noted.'], what);
      assert.deepEqual(answersOf(s.history[0]).sort(), [OLD, 'short new'].sort(), `${what}: both answers are stored, each once`);
      assert.equal(s.history[0].answers[s.history[0].answer].content, OLD, `${what}: the switcher names the answer on screen`);
      const { selectAnswer } = await tab.d.ssr('/src/shared/transcript-variants.ts');
      const other = answersOf(s.history[0]).indexOf('short new');
      assert.equal(selectAnswer(tab.shown(), 0, other)[1].content, 'short new', `${what}: the new answer can be chosen`);
    });
  }
});
