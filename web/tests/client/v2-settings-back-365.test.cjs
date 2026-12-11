'use strict';
// web#365: Back with Settings open went past the chat under it. Settings now holds one history entry at the same address while open.
// jsdom through Vite SSR with a fetch stub; jsdom keeps a real session history, but it is not a real browser.
const test = require('node:test');
const assert = require('node:assert/strict');
const { startServer, withDom } = require('./v2-dom-harness.cjs');

let server;
test.before(async () => { server = await startServer(); });
test.after(async () => { await server.close(); });

const WS = { projects: [], freeChats: [{ id: 'c0', title: 'Earlier chat', updatedAt: 1, createdAt: 1 }, { id: 'c1', title: 'Live chat', updatedAt: 2, createdAt: 2 }] };
const handler = (rel, method) => {
  if (rel === '/api/workspace') return WS;
  if (/^\/api\/chats\/[^/]+\/history$/.test(rel) && method === 'GET') return { history: [{ role: 'user', content: 'hello there' }, { role: 'assistant', content: 'Loaded reply.' }], revision: 'r1' };
  if (rel.startsWith('/api/tool-approvals')) return { pending: [] };
  return undefined;
};

async function shell(d) {
  (await d.ssr('/src/shared/request-cache.ts')).clearRequestCache();
  (await d.ssr('/src/v2/data/chat-draft.ts')).resetDraftClaim();
  const { AppShell } = await d.ssr('/src/v2/shell/AppShell.tsx');
  const { WorkspaceProvider } = await d.ssr('/src/v2/data/workspace.tsx');
  const { ActiveTasksProvider } = await d.ssr('/src/v2/data/active-tasks.tsx');
  const { AgentsAvailabilityProvider } = await d.ssr('/src/v2/data/agents-availability.tsx');
  const { UnfinishedProvider } = await d.ssr('/src/v2/lib/unfinished.tsx');
  const E = d.React.createElement;
  await d.mount(E(UnfinishedProvider, null, E(WorkspaceProvider, null, E(ActiveTasksProvider, null, E(AgentsAvailabilityProvider, null, E(AppShell))))));
  await d.settle(300);
}

const dialog = (d) => d.q('[role="dialog"]');
const key = async (d, init) => { await d.act(async () => { (d.w.document.activeElement || d.w.document.body).dispatchEvent(new d.w.KeyboardEvent('keydown', { bubbles: true, cancelable: true, ...init })); }); };
const back = async (d) => { await d.act(async () => { d.w.history.back(); }); await d.settle(80); };
/** An earlier chat, then the chat under test, as two history entries. */
async function inSecondChat(d) {
  await shell(d);
  await d.act(async () => { d.w.location.hash = '#/chat/c1'; });
  await d.waitFor(() => /Loaded reply\./.test(d.text()), { what: 'the chat' });
}
async function openSettings(d) {
  await key(d, { key: ',', ctrlKey: true });
  await d.waitFor(() => dialog(d), { what: 'Settings open' });
  await d.settle(80);
}

test('Back with Settings open closes it and stays in the chat; the next Back leaves the chat as usual', async () => {
  await withDom(server, { role: 'member', hash: '#/chat/c0', handler }, async (d) => {
    await inSecondChat(d);
    await openSettings(d);
    assert.equal(d.w.location.hash, '#/chat/c1', 'the address does not change');
    await back(d);
    await d.waitFor(() => !dialog(d), { what: 'Settings closed by Back' });
    assert.equal(d.w.location.hash, '#/chat/c1');
    await back(d);
    await d.waitFor(() => d.w.location.hash === '#/chat/c0', { what: 'the earlier chat' });
  });
});

test('closing Settings from the page leaves no extra entry behind: one Back goes to the earlier chat', async () => {
  await withDom(server, { role: 'member', hash: '#/chat/c0', handler }, async (d) => {
    await inSecondChat(d);
    for (let i = 0; i < 2; i++) {
      await openSettings(d);
      await key(d, { key: 'Escape' });
      await d.waitFor(() => !dialog(d) && !d.w.history.state?.noeviaSettings, { what: 'Settings closed and its entry gone' });
    }
    assert.equal(d.w.location.hash, '#/chat/c1');
    await back(d);
    await d.waitFor(() => d.w.location.hash === '#/chat/c0', { what: 'the earlier chat' });
  });
});

test('a link out of Settings takes its entry: one Back returns to the chat', async () => {
  await withDom(server, { role: 'member', hash: '#/chat/c0', handler }, async (d) => {
    await inSecondChat(d);
    await openSettings(d);
    const { goFromSettings } = await d.ssr('/src/v2/shell/settings-history.ts');
    await d.act(async () => { goFromSettings('engine', 'connections'); });
    await d.waitFor(() => d.w.location.hash === '#/engine/connections' && !dialog(d), { what: 'the other page, Settings closed' });
    await back(d);
    await d.waitFor(() => d.w.location.hash === '#/chat/c1', { what: 'back in the chat' });
  });
});
