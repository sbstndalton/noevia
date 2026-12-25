'use strict';
// What a picked sign-in reads of a chat: said at the message box before anything is sent and at the reply afterwards, always in the server's numbers. jsdom through
// Vite SSR with a fetch stub; the numbers have the shape cli_provider_routes.rs `in_numbers` gives.
const test = require('node:test');
const assert = require('node:assert/strict');
const { startServer, withDom, json } = require('./v2-dom-harness.cjs');

let server;
test.before(async () => { server = await startServer(); });
test.after(async () => { await server.close(); });

const some = { state: 'ok', sent: 3, total: 5, tooOld: 0, unproven: 2, from: ['claude', 'codex'] };
const all = { state: 'ok', sent: 1, total: 1, tooOld: 0, unproven: 0, from: ['claude'] };
const alone = { state: 'alone', sent: 0, total: 0, tooOld: 0, unproven: 0, from: [] };
const claude = (extra) => ({ kind: 'account', label: 'Claude', provider: 'claude-cli', model: 'claude-opus-5-5', ...extra });
const HISTORY = [{ role: 'user', content: 'Hi' }, { role: 'assistant', content: 'Hello.', model: 'opus', answeredBy: claude() }];

function world({ earlier = some, on = true, history = HISTORY, chat = { source: 'cli:claude-cli', model: 'opus' }, status = 200 } = {}) {
  const w = { asked: 0 };
  w.handler = (rel, method) => {
    const p = rel.split('?')[0];
    if (p === '/api/features') return { flags: { perChatModel: true, cliSignIn: true, aiPane: true, ...(on ? { signInHistory: true } : {}) } };
    if (p === '/api/workspace') return { projects: [], freeChats: [{ id: 'c1', title: 'Dinners', updatedAt: 1, createdAt: 1, ...chat }] };
    if (p === '/api/chats/c1/history' && method === 'GET') return { history, revision: 'r1' };
    if (p === '/api/cli-providers/earlier/c1') { w.asked++; return status === 200 ? earlier : json({ error: 'x' }, status); }
    if (p.startsWith('/api/tool-approvals')) return { pending: [] };
    if (p.includes('/context-window')) return { meter: null };
    if (p.includes('/context')) return { project: null };
    return method === 'GET' ? undefined : { ok: true };
  };
  return w;
}
async function mountChat(d) {
  (await d.ssr('/src/v2/data/chat-draft.ts')).resetDraftClaim();
  (await d.ssr('/src/shared/request-cache.ts')).clearRequestCache();
  const { ChatSurface } = await d.ssr('/src/v2/surfaces/Chat.tsx');
  const { WorkspaceProvider } = await d.ssr('/src/v2/data/workspace.tsx');
  await d.mount(d.React.createElement(WorkspaceProvider, null, d.React.createElement(ChatSurface)));
  await d.settle(400);
}
const line = (d) => d.q('[data-account-earlier]')?.textContent ?? null;

test('the numbers are read as a whole or not at all', async () => {
  const { parseEarlier } = await server.ssrLoadModule('/src/shared/cli-earlier.ts');
  assert.deepEqual(parseEarlier({ ...some, from: ['claude', 'codex', 'moon', 7] }), { ...some, from: ['Claude', 'ChatGPT'] });
  assert.deepEqual(parseEarlier({ ...some, from: ['Claude', 'ChatGPT'] }).from, ['Claude', 'ChatGPT'], 'as a saved reply holds them');
  for (const bad of [null, {}, { ...some, sent: -1 }, { ...some, sent: 6 }, { ...some, total: '5' }, { ...some, state: 'maybe' }]) assert.equal(parseEarlier(bad), null);
});

test('part of the chat goes along: how much, and on a press what stays and to whom answers go', async () => {
  const w = world();
  await withDom(server, { hash: '#/chat/c1', handler: w.handler }, async (d) => {
    await mountChat(d);
    await d.waitFor(() => line(d), { what: 'the line at the box' });
    assert.equal(line(d), 'Claude reads 3 of your 5 earlier questions here, with their answers.');
    assert.equal(d.q('[data-account-earlier] button').getAttribute('aria-expanded'), 'false');
    await d.click(d.q('[data-account-earlier] button'));
    await d.waitFor(() => d.q('[data-slot="popover-content"]'), { what: 'the details' });
    const said = d.q('[data-slot="popover-content"]').textContent;
    assert.match(said, /no answer from your accounts can be proven for them: 2/);
    assert.match(said, /Answers from ChatGPT in this chat go to Claude too\./);
    assert.doesNotMatch(said, /long/, 'nothing was left out for its length');
  });
});

test('the whole chat, only the new message, and a Diary chat each have their own sentence', async () => {
  for (const [earlier, want, button] of [
    [all, 'Claude reads this chat so far.', false],
    [alone, 'Only this message goes along. Claude won’t know what was said before.', true],
    [{ ...some, sent: 0, unproven: 5, from: [] }, 'Only this message goes along. Claude won’t know what was said before.', true],
    [{ ...alone, state: 'diary' }, 'This chat has used your Diary, so it stays here. Claude can’t answer in it.', true],
  ]) {
    await withDom(server, { hash: '#/chat/c1', handler: world({ earlier }).handler }, async (d) => {
      await mountChat(d);
      await d.waitFor(() => line(d), { what: want });
      assert.equal(line(d).replace('New chat with Claude', ''), want);
      assert.equal(/New chat with Claude/.test(line(d)), button, want);
    });
  }
});

test('no line without the switch, without a picked sign-in, or without numbers', async () => {
  for (const [what, opts, asks] of [
    ['switch off', { on: false }, false], ['home model', { chat: {} , history: [{ role: 'user', content: 'Hi' }, { role: 'assistant', content: 'x', model: 'Synth' }] }, false],
    ['refused', { status: 500 }, true], ['unreadable', { earlier: { state: 'ok' } }, true], ['an empty chat', { history: [] }, false],
  ]) {
    const w = world(opts);
    await withDom(server, { hash: '#/chat/c1', handler: w.handler }, async (d) => {
      await mountChat(d);
      assert.equal(line(d), null, what);
      assert.equal(w.asked > 0, asks, what);
    });
  }
});

test('"New chat" takes the account and what is typed along, sends nothing, and leaves the text here', async () => {
  const w = world({ earlier: alone });
  const calls = [];
  await withDom(server, { hash: '#/chat/c1', handler: (rel, method, body) => { if (method !== 'GET') calls.push(rel); return w.handler(rel, method, body); } }, async (d) => {
    await mountChat(d);
    await d.waitFor(() => line(d), { what: 'the line' });
    const drafts = await d.ssr('/src/shared/chat-drafts.ts');
    drafts.writeDraft('new-chat', 'waiting there');
    await d.setValue(d.qa('textarea[aria-label="Message"]')[0], 'half a thought');
    await d.click(d.qa('[data-account-earlier] button').find((b) => /New chat/.test(b.textContent)));
    await d.settle(400);
    assert.equal(d.qa('textarea[aria-label="Message"]')[0].value, 'waiting there\n\nhalf a thought', 'nothing typed is lost');
    assert.match(d.q('button[aria-label^="Model "]').getAttribute('aria-label'), /opus/i);
    assert.equal(drafts.readDraft('c1'), 'half a thought');
    assert.deepEqual(calls.filter((c) => /\/api\/chat$/.test(c)), []);
  });
});

test('at the reply: what went along with it, in its own numbers; nothing when all of it did', async () => {
  for (const [earlier, want] of [
    [some, 'Claude read 3 of your 5 earlier questions here.'], [alone, 'Claude saw only this message.'], [all, null],
    [undefined, 'Claude doesn’t see earlier messages. Every message starts fresh.'],
  ]) {
    const history = [HISTORY[0], { ...HISTORY[1], answeredBy: claude(earlier ? { earlier } : {}) }];
    await withDom(server, { hash: '#/chat/c1', handler: world({ history, on: !!earlier }).handler }, async (d) => {
      await mountChat(d);
      assert.equal(d.q('[data-account-fresh]')?.textContent ?? null, want);
    });
  }
});

test('the model menu no longer says "fresh" when earlier answers can be read', async () => {
  const { en } = { en: await server.ssrLoadModule('/src/v2/i18n/chat/en-GB.ts') };
  const words = Object.values(en).find((v) => v && typeof v === 'object' && v['chat.model.knowsNote']);
  assert.match(words['chat.model.knowsNote'], /Other answers, files, project instructions and memories are not sent/);
  assert.doesNotMatch(words['chat.model.knowsShort'] + words['chat.model.knowsNote'], /fresh|everything|whole chat/i, 'no promise that all is remembered');
});
