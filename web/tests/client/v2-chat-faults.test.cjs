'use strict';
// Seven faults found live in Chat on 24 Dec 2026: a sent file's name gone after a reload, a file on an unsent new chat out of reach, Rename without the cursor,
// queue notes that outlive what they say, copies without files, stops and cards, and an explanation of numbers where none are. Synthetic data; jsdom through Vite SSR
// (the cursor in a real browser: qa/v2-chat-faults.cjs).
const test = require('node:test');
const assert = require('node:assert/strict');
const { startServer, withDom, json } = require('./v2-dom-harness.cjs');

let server;
test.before(async () => { server = await startServer(); });
test.after(async () => { await server.close(); });
const load = (p) => server.ssrLoadModule(p);
const chatRow = (id, title) => ({ id, title, updatedAt: Date.now(), createdAt: 1, preview: '' });

// ── A sent file stays named ─────────────────────────────────────────────────────────────────
test('the names of the files a message was sent with are saved with it and come back; anything else in their place is none', async () => {
  const { entriesFor, messageFromEntry } = await load('/src/shared/transcript-variants.ts');
  const saved = entriesFor([{ id: 'u', role: 'user', content: 'What is in it?', files: ['soup.txt', 'plan.png'] }, { id: 'a', role: 'assistant', content: 'Leeks.' }, { id: 'v', role: 'user', content: 'Thanks' }]);
  assert.deepEqual(saved[0].files, ['soup.txt', 'plan.png']);
  assert.ok(!('files' in saved[1]) && !('files' in saved[2]), 'only where there are some');
  const back = (entry) => messageFromEntry(JSON.parse(JSON.stringify(entry)), 'x').files;
  assert.deepEqual(back(saved[0]), ['soup.txt', 'plan.png']);
  assert.deepEqual(back({ role: 'user', content: 'x', files: ['ok.txt', 7, '', null, 'n'.repeat(256)] }), ['ok.txt']);
  for (const files of ['soup.txt', { 0: 'a' }, [], null]) assert.equal(back({ role: 'user', content: 'x', files }), undefined);
  assert.equal(back({ role: 'assistant', content: 'x', files: ['a.txt'] }), undefined);
  assert.equal(back({ role: 'user', content: 'x', files: Array.from({ length: 300 }, (_, i) => `f${i}`) }).length, 100);
});

// ── Copy chat ───────────────────────────────────────────────────────────────────────────────
test('Copy chat names the files of a message and says that an answer was stopped', async () => {
  await load('/src/v2/i18n/chat/index.ts');
  const { transcriptCopy } = await load('/src/v2/lib/transcript-copy.ts');
  const { t } = await load('/src/v2/i18n/index.ts');
  const text = transcriptCopy(t, [
    { id: '1', role: 'user', content: 'What is in it?', files: ['soup.txt', 'plan.png'] }, { id: '2', role: 'assistant', content: 'Leeks and', stopped: true },
    { id: '3', role: 'user', content: 'Go on' }, { id: '4', role: 'assistant', content: '', stopped: true }, { id: '5', role: 'assistant', content: 'Potatoes.' },
  ]);
  assert.equal(text, '**You**\n\nAttached files: soup.txt, plan.png\n\nWhat is in it?\n\n**Noevia**\n\nLeeks and\n\n*Stopped.*\n\n**You**\n\nGo on\n\n**Noevia**\n\n*Stopped before answering.*\n\n**Noevia**\n\nPotatoes.');
});

test('Copy chat calls a reply from a sign-in by its own name, as the page does', async () => {
  await load('/src/v2/i18n/chat/index.ts');
  const { transcriptCopy } = await load('/src/v2/lib/transcript-copy.ts');
  const { t } = await load('/src/v2/i18n/index.ts');
  const by = { kind: 'account', label: 'Synthetic account', provider: 'synthetic' };
  assert.equal(transcriptCopy(t, [{ id: '1', role: 'assistant', content: 'Leeks.', answeredBy: by, senderLabel: 'smart' }]), '**Synthetic account**\n\nLeeks.');
});

test('a card in an answer is copied as its text, in its place: after the words, before "Stopped", and alone where there are no words', async () => {
  await load('/src/v2/i18n/chat/index.ts');
  const { answerCopy, transcriptCopy } = await load('/src/v2/lib/transcript-copy.ts');
  const { t } = await load('/src/v2/i18n/index.ts');
  const ui = { v: 1, uiId: 'ui_1', spec: { v: 1, nodes: [] }, fallback: 'Shopping\n- Leeks\n- Potatoes' };
  const words = { id: '1', role: 'assistant', content: 'Here is the list.', ui };
  assert.equal(answerCopy(words), 'Here is the list.\n\nShopping\n- Leeks\n- Potatoes');
  assert.equal(answerCopy({ ...words, content: '' }), ui.fallback);
  assert.equal(answerCopy({ ...words, ui: undefined }), 'Here is the list.');
  assert.equal(answerCopy({ ...words, error: true }), 'Here is the list.', 'the page shows no card there');
  assert.equal(answerCopy({ ...words, ui: { ...ui, fallback: '' } }), 'Here is the list.');
  assert.equal(transcriptCopy(t, [{ ...words, stopped: true }, { ...words, content: '', stopped: true }]), '**Noevia**\n\nHere is the list.\n\nShopping\n- Leeks\n- Potatoes\n\n*Stopped.*\n\n**Noevia**\n\nShopping\n- Leeks\n- Potatoes\n\n*Stopped.*');
});

test('the Copy button under an answer takes the card along, and is there for an answer that is only a card', async () => {
  const card = { v: 1, uiId: 'ui_1', fallback: 'Shopping\n- Leeks' };
  const history = [{ role: 'user', content: 'A list' }, { role: 'assistant', content: 'Here it is.', ui: card }, { role: 'user', content: 'Again' }, { role: 'assistant', content: '', ui: { ...card, uiId: 'ui_2' } }];
  const handler = (rel) => (rel === '/api/workspace' ? { projects: [], freeChats: [chatRow('c1', 'Lists')] } : rel === '/api/features' ? { flags: {} } : rel.endsWith('/history') ? { history, revision: 'r' } : rel === '/api/models/installed' ? [{ id: 's', name: 'S' }] : rel.startsWith('/api/tool-approvals') ? { pending: [] } : undefined);
  await withDom(server, { hash: '#/chat/c1', handler }, async (d) => {
    const copied = [];
    Object.defineProperty(d.w.navigator, 'clipboard', { value: { writeText: async (x) => { copied.push(x); } }, configurable: true });
    (await d.ssr('/src/shared/request-cache.ts')).clearRequestCache();
    (await d.ssr('/src/v2/data/chat-streams.ts')).clearChatStreams();
    const { ChatSurface } = await d.ssr('/src/v2/surfaces/Chat.tsx');
    const { WorkspaceProvider } = await d.ssr('/src/v2/data/workspace.tsx');
    await d.mount(d.React.createElement(WorkspaceProvider, null, d.React.createElement(ChatSurface)));
    await d.waitFor(() => /Leeks/.test(d.text()), { what: 'the chat' });
    const buttons = d.qa('button').filter((b) => /^Copy( chat)?$/.test(b.getAttribute('aria-label') ?? b.textContent.trim()));
    for (const b of buttons) await d.click(b);
    await d.settle(50);
    assert.ok(copied.includes('Here it is.\n\nShopping\n- Leeks'), JSON.stringify(copied));
    assert.ok(copied.includes('Shopping\n- Leeks'), 'the answer that is only a card');
    assert.ok(copied.some((x) => x.startsWith('**You**') && x.split('- Leeks').length === 3), 'Copy chat has both');
  });
});

// ── Why this model? ─────────────────────────────────────────────────────────────────────────
test('the numbers are explained only where there is one', async () => {
  const base = { offered: [{ id: 'fast', label: 'x' }, { id: 'smart', label: 'y' }], selectedRole: 'smart', effectiveRole: 'smart', backend: 'b', model: null, calibrated: false, latencyMs: 4, status: 'fallback', fallbackReason: 'deadline' };
  const { RouteWhy } = await load('/src/v2/components/RouteWhy.tsx');
  for (const [scores, said] of [[{}, false], [{ smart: 0.7 }, true]]) {
    await withDom(server, {}, async (d) => {
      await d.mount(d.React.createElement(RouteWhy, { decision: { ...base, scores } }));
      await d.click(d.q('button')); await d.settle(50);
      assert.match(d.text(), /Fast/);
      assert.equal(/higher number/i.test(d.text()), said, JSON.stringify(scores));
      assert.doesNotMatch(d.text(), /null/);
    });
  }
});

// ── Notes over the message box ──────────────────────────────────────────────────────────────
test('a queue note goes when the item is taken off and when the reply has ended; "paused" stays for as long as something is held', async () => {
  const { resetSteerQueueState, useSteerQueue } = await load('/src/v2/data/use-steer-queue.ts');
  await withDom(server, {}, async (d) => {
    resetSteerQueueState();
    let q;
    const H = ({ streaming, chatId = 'c1', drain = false, turnKey = 't' }) => { q = useSteerQueue({ chatId, enabled: true, streaming, canAutoDrain: drain, turnKey, onSendPrompt: () => true, onStopForSteer: async () => 'stopped' }); return null; };
    const show = async (props) => { await d.mount(d.React.createElement(H, props)); await d.settle(30); };
    const act = (fn) => d.act(async () => { await fn(); });
    await show({ streaming: true });
    await act(() => q.enqueue('One'));
    assert.equal(q.status, 'Added to queue.');
    await act(() => q.removeItem(q.items[0].id));
    assert.equal(q.status, null, 'taken off again');

    await act(() => q.steer('Now'));
    assert.match(q.status, /Answering your new message/);
    await show({ streaming: false });
    assert.equal(q.status, null, 'that answer is there');

    await show({ streaming: true, chatId: 'c2' });
    await act(() => q.enqueue('Next'));
    await show({ streaming: false, chatId: 'c2', drain: true });
    assert.equal(q.status, 'Sent next queued message.');
    await show({ streaming: true, chatId: 'c2', turnKey: 't2' });
    assert.equal(q.status, 'Sent next queued message.', 'it is being answered');
    await show({ streaming: false, chatId: 'c2', turnKey: 't3' });
    assert.equal(q.status, null);

    await show({ streaming: true, chatId: 'c3' });
    await act(() => q.enqueue('A')); await act(() => q.enqueue('B')); await act(() => q.pauseDrain());
    await show({ streaming: false, chatId: 'c3' });
    assert.match(q.status, /Queue paused/, 'the reply has ended, the queue is held');
    await act(() => q.removeItem(q.items[0].id));
    assert.match(q.status, /Queue paused/, 'one is still held');
    await act(() => q.removeItem(q.items[0].id));
    assert.equal(q.status, null);
  });
});

// ── Rename ──────────────────────────────────────────────────────────────────────────────────
test('Rename puts the cursor into the name with all of it marked; what is typed is the new name', async () => {
  const handler = (rel) => (rel === '/api/workspace' ? { projects: [], freeChats: [chatRow('c1', 'Soup for tonight')] } : rel === '/api/freechats' ? { ok: true } : rel === '/api/features' ? { flags: {} } : undefined);
  await withDom(server, { hash: '#/chat', handler }, async (d) => {
    if (!globalThis.DOMRect) globalThis.DOMRect = class { constructor(x = 0, y = 0, w = 0, h = 0) { Object.assign(this, { x, y, width: w, height: h, top: y, left: x, right: x + w, bottom: y + h }); } };
    (await d.ssr('/src/shared/request-cache.ts')).clearRequestCache();
    const [{ Rail }, { ActiveTasksProvider }, { UnfinishedProvider }, { TooltipProvider }, { DEFAULT_LAYOUT }, { WorkspaceProvider }] = await Promise.all(['shell/Rail.tsx', 'data/active-tasks.tsx', 'lib/unfinished.tsx', 'components/ui/tooltip.tsx', 'shell/layout-model.ts', 'data/workspace.tsx'].map((p) => d.ssr(`/src/v2/${p}`)));
    const h = d.React.createElement;
    await d.mount(h(UnfinishedProvider, null, h(WorkspaceProvider, null, h(ActiveTasksProvider, null, h(TooltipProvider, null, h(Rail, { surface: 'chat', mode: 'chat', rail: DEFAULT_LAYOUT.rail, onClose() {}, onSettings() {}, agentNav: { recent: 'hide' } }))))));
    const button = await d.waitFor(() => d.q('[data-chat-row="c1"] [data-row-menu]'), { what: 'the row' });
    button.focus();
    await d.act(async () => { button.dispatchEvent(new d.w.KeyboardEvent('keydown', { key: 'Enter', bubbles: true, cancelable: true })); });
    const item = await d.waitFor(() => d.byText('[role="menuitem"]', 'Rename'), { what: 'the menu' });
    await d.click(item); await d.settle(200);
    const box = await d.waitFor(() => d.q('input[aria-label="Chat name"]'), { what: 'the box' });
    assert.equal(d.w.document.activeElement === box, true, `the focus is on ${d.w.document.activeElement?.outerHTML.slice(0, 90)}`);
    assert.deepEqual([box.selectionStart, box.selectionEnd], [0, 'Soup for tonight'.length]);
    await d.setValue(box, 'Leek soup');
    await d.act(async () => { box.dispatchEvent(new d.w.KeyboardEvent('keydown', { key: 'Enter', bubbles: true, cancelable: true })); });
    await d.waitFor(() => /Leek soup/.test(d.q('[data-chat-row="c1"]').textContent), { what: 'the new name' });
  });
});

// ── A file on a new chat that was not sent ──────────────────────────────────────────────────
function filesWorld() {
  const w = { stores: {}, deleted: [], sent: [], gone: false };
  // The server lists a file by its place, and that is what the upload answers as its path.
  w.at = (name) => `Chats/Text/${name}`;
  w.handler = (rel, method, body) => {
    if (rel === '/api/features') return { flags: {} };
    if (rel === '/api/workspace') return { projects: [], freeChats: [chatRow('old', 'An older chat')] };
    if (rel === '/api/models/installed') return [{ id: 's', name: 'S' }];
    if (rel === '/api/health') return { ok: true, inferenceUp: true };
    let m = /^\/api\/chats\/([^/]+)\/context$/.exec(rel);
    if (m) { if (method === 'POST') w.stores[m[1]] ??= []; return { project: w.stores[m[1]] ? { id: `ctx-${m[1]}`, name: 'Chat files', files: w.gone ? [] : w.stores[m[1]].map((name) => ({ name: w.at(name) })) } : null }; }
    if ((m = /^\/api\/projects\/ctx-([^/]+)\/files$/.exec(rel)) && method === 'DELETE') { w.deleted.push([m[1], (typeof body === 'string' ? JSON.parse(body) : body).path]); w.stores[m[1]] = []; return { ok: true }; }
    if (rel === '/api/jobs/u') return { done: true, status: 200, body: { name: 'soup.txt', path: w.at('soup.txt'), bytes: 5 } };
    if (rel.endsWith('/history')) return method === 'GET' ? { history: [], revision: 'r' } : { ok: true, revision: 'r2' };
    if (rel.startsWith('/api/tool-approvals')) return { pending: [] };
    if (rel.includes('/context-window')) return json({ error: 'none' }, 404);
    return undefined;
  };
  return w;
}
const chip = (d) => d.q('[aria-label="Files attached to your message"]')?.textContent ?? '';
async function onNewChat(w, fn, userId) {
  await withDom(server, { hash: '#/chat', handler: w.handler }, async (d) => {
    const prevXhr = global.XMLHttpRequest;
    global.XMLHttpRequest = class {
      constructor() { this.upload = {}; } open(_, url) { this.url = url; } setRequestHeader() {} getResponseHeader() { return null; }
      send(raw) { const m = /\/projects\/ctx-([^/]+)\//.exec(this.url); w.stores[m[1]].push(JSON.parse(raw).name); this.status = 200; this.responseText = JSON.stringify({ poll: '/api/jobs/u' }); queueMicrotask(() => this.onload?.()); }
    };
    d.w.XMLHttpRequest = global.XMLHttpRequest;
    const inner = global.fetch;
    global.fetch = (input, init = {}) => {
      if (!/\/api\/chat$/.test(String(input))) return inner(input, init);
      w.sent.push(JSON.parse(init.body));
      return Promise.resolve(new Response('data: {"type":"delta","text":"Leeks."}\n\ndata: {"type":"done"}\n\n', { status: 200, headers: { 'content-type': 'text/event-stream' } }));
    };
    try {
      (await d.ssr('/src/v2/data/chat-draft.ts')).resetDraftClaim();
      const { ChatSurface } = await d.ssr('/src/v2/surfaces/Chat.tsx');
      const { WorkspaceProvider } = await d.ssr('/src/v2/data/workspace.tsx');
      const { SessionContext } = await d.ssr('/src/v2/data/session.tsx');
      const h = d.React.createElement;
      let n = 0;
      /** What a reload does: nothing in memory is left, what the browser keeps is. */
      const reload = async (user = 'u1') => {
        (await d.ssr('/src/shared/request-cache.ts')).clearRequestCache();
        (await d.ssr('/src/v2/data/chat-streams.ts')).clearChatStreams();
        await d.mount(h(SessionContext.Provider, { key: ++n, value: { user: { id: user, username: user, displayName: user, role: 'member' }, signOut: async () => {}, setDiaryEnabled() {} } }, h(WorkspaceProvider, null, h(ChatSurface))));
        await d.settle(300);
      };
      const attach = async () => {
        const input = d.q('input[type="file"]');
        Object.defineProperty(input, 'files', { value: [new d.w.File(['hello'], 'soup.txt', { type: 'text/plain' })], configurable: true });
        await d.act(async () => { input.dispatchEvent(new d.w.Event('change', { bubbles: true })); });
        await d.waitFor(() => chip(d).includes('soup.txt'), { what: 'the file on the message' });
      };
      const goTo = async (hash) => { await d.act(async () => { d.w.location.hash = hash; }); await d.settle(300); };
      await reload(userId);
      await fn({ ...d, reload, attach, goTo });
    } finally { global.XMLHttpRequest = prevXhr; }
  });
}

test('a file on a new chat that was not sent is there after a reload and after another chat, and is sent with the chat it belongs to', async () => {
  const w = filesWorld();
  await onNewChat(w, async (d) => {
    await d.attach();
    const [id] = Object.keys(w.stores);
    await d.reload();
    assert.match(chip(d), /soup\.txt/, 'after a reload');
    await d.goTo('#/chat/old');
    assert.equal(chip(d), '', 'not on another chat');
    await d.goTo('#/chat');
    assert.match(chip(d), /soup\.txt/, 'back on the new chat');
    await d.setValue(d.q('textarea[aria-label="Message"]'), 'What is in it?');
    await d.click(d.q('button[aria-label="Send"]')); await d.settle(300);
    assert.equal(w.sent.length, 1);
    assert.equal(w.sent[0].chatId, id, 'the chat that has the file');
    assert.equal(d.w.localStorage.getItem('noevia:new-chat-files'), null, 'nothing is held any more');
    await d.goTo('#/chat');
    assert.equal(chip(d), '');
  });
});

test('after a reload he can remove it, at the server too; one that is gone there is not shown', async () => {
  const w = filesWorld();
  await onNewChat(w, async (d) => {
    await d.attach();
    const [id] = Object.keys(w.stores);
    await d.reload();
    await d.click(d.q('button[aria-label="Remove soup.txt"]')); await d.settle(200);
    assert.deepEqual(w.deleted, [[id, w.at('soup.txt')]]);
    await d.reload();
    assert.equal(chip(d), '');
    await d.attach();
    w.gone = true;
    await d.reload();
    assert.equal(chip(d), '', 'the server no longer has it');
  });
});

test('what is held is for the account that attached it, names no more than the file, and goes with a sign-out', async () => {
  const w = filesWorld();
  await onNewChat(w, async (d) => {
    await d.attach();
    assert.deepEqual(Object.keys(JSON.parse(d.w.localStorage.getItem('noevia:new-chat-files')).chats[0].items[0]).sort(), ['image', 'name', 'path']);
    await d.reload('u2');
    assert.equal(chip(d), '', 'another account');
    (await d.ssr('/src/shared/account-device-state.ts')).clearDeviceState();
    assert.equal(d.w.localStorage.getItem('noevia:new-chat-files'), null);
  });
});
