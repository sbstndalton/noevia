'use strict';
// #357: on a phone there was no touch way to search chats (the chat filter opened only with Ctrl/Cmd+K). The phone drawer ("Chats and projects") now
// has its own Search chats button. Rendered, not read as source: the real AppShell in jsdom with matchMedia reporting the mobile breakpoint (same
// harness as v2-mobile-nav-render.test.cjs). jsdom has no layout, so the 44 px touch target is asserted from the classes that give it; the real size
// is measured in a browser by qa/v2-phone-search-357.cjs.
const test = require('node:test');
const assert = require('node:assert/strict');
const { startServer, withDom } = require('./v2-dom-harness.cjs');

let server;
test.before(async () => { server = await startServer(); });
test.after(async () => { await server.close(); });

const WS = { projects: [], freeChats: [
  { id: 'c1', title: 'Alpha plan', updatedAt: 3, createdAt: 1 },
  { id: 'c2', title: 'Beta notes', updatedAt: 2, createdAt: 1 },
] };
const handler = (rel) => (rel === '/api/workspace' ? WS : undefined);

async function phone(d) {
  d.w.matchMedia = (query) => ({ matches: /max-width:\s*767px/.test(query), media: query, addEventListener() {}, removeEventListener() {} });
  (await d.ssr('/src/shared/request-cache.ts')).clearRequestCache();
  const { AppShell } = await d.ssr('/src/v2/shell/AppShell.tsx');
  const { WorkspaceProvider } = await d.ssr('/src/v2/data/workspace.tsx');
  const { ActiveTasksProvider } = await d.ssr('/src/v2/data/active-tasks.tsx');
  const { AgentsAvailabilityProvider } = await d.ssr('/src/v2/data/agents-availability.tsx');
  const { UnfinishedProvider } = await d.ssr('/src/v2/lib/unfinished.tsx');
  const E = d.React.createElement;
  await d.mount(E(UnfinishedProvider, null, E(WorkspaceProvider, null, E(ActiveTasksProvider, null, E(AgentsAvailabilityProvider, null, E(AppShell))))));
  await d.waitFor(() => d.q('button[aria-label="Chats and projects"]'), { what: 'the Chats and projects button' });
  await d.settle(300);
}
const drawer = (d) => d.q('[role="dialog"]');
const searchButton = (d) => drawer(d).querySelector('button[aria-label="Search chats"]');
const field = (d) => drawer(d).querySelector('input[aria-label^="Search chats"]');
const openDrawer = async (d) => { await d.click(d.q('button[aria-label="Chats and projects"]')); assert.ok(drawer(d), 'the drawer is open'); };

test('phone: the Chats and projects drawer has a Search chats button with a name and a 44 px touch target', async () => {
  await withDom(server, { role: 'admin', hash: '#/chat', handler }, async (d) => {
    await phone(d);
    await openDrawer(d);
    const btn = searchButton(d);
    assert.ok(btn, 'the drawer has a button named "Search chats"');
    assert.match(btn.className, /min-h-touch/, 'at least 44 px tall (min-h-touch)');
    assert.match(btn.className, /min-w-touch/, 'at least 44 px wide (min-w-touch)');
    assert.equal(field(d), null, 'the filter field is not open until asked for');
  });
});

test('phone: tapping Search chats shows and focuses the filter field, and typing narrows the chat list', async () => {
  await withDom(server, { role: 'admin', hash: '#/chat', handler }, async (d) => {
    await phone(d);
    await openDrawer(d);
    assert.match(drawer(d).textContent, /Alpha plan/);
    assert.match(drawer(d).textContent, /Beta notes/);
    await d.click(searchButton(d));
    await d.waitFor(() => field(d), { what: 'the filter field' });
    assert.equal(d.w.document.activeElement, field(d), 'the field has focus, so a phone keyboard opens');
    await d.setValue(field(d), 'beta');
    await d.waitFor(() => !/Alpha plan/.test(drawer(d).textContent), { what: 'the list to narrow' });
    assert.match(drawer(d).textContent, /Beta notes/);
    assert.doesNotMatch(drawer(d).textContent, /Alpha plan/);
  });
});

test('phone: a second tap on Search chats puts focus back in an already open field', async () => {
  await withDom(server, { role: 'admin', hash: '#/chat', handler }, async (d) => {
    await phone(d);
    await openDrawer(d);
    await d.click(searchButton(d));
    await d.waitFor(() => field(d), { what: 'the filter field' });
    searchButton(d).focus();
    assert.notEqual(d.w.document.activeElement, field(d));
    await d.click(searchButton(d));
    assert.equal(d.w.document.activeElement, field(d), 'focus is back in the field');
  });
});
