'use strict';
// The phone navigation, rendered (not read as source): the real AppShell in jsdom with matchMedia reporting the mobile breakpoint
// (useIsMobile reads window.matchMedia('(max-width: 767px)')). Same harness as v2-entry-routes.test.cjs. jsdom is not a real browser:
// layout, safe areas and touch are not covered.
const test = require('node:test');
const assert = require('node:assert/strict');
const { startServer, withDom } = require('./v2-dom-harness.cjs');

let server;
test.before(async () => { server = await startServer(); });
test.after(async () => { await server.close(); });

const WS = { projects: [], freeChats: [{ id: 'c1', title: 'Live chat', updatedAt: 2, createdAt: 1 }] };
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
  await d.waitFor(() => bar(d), { what: 'the bottom bar' });
  await d.settle(300);
}
const bar = (d) => d.q('nav[aria-label="Main"]');
const barButton = (d, label) => [...bar(d).querySelectorAll('button')].find((b) => b.textContent.trim() === label);
const trimmed = (el) => [...el.querySelectorAll('button')].map((b) => b.textContent.trim());

test('phone: the bottom bar is Chat, Agents, Diary and More, in that order', async () => {
  await withDom(server, { role: 'admin', hash: '#/chat', handler }, async (d) => {
    await phone(d);
    assert.ok(bar(d), 'the bottom bar is there');
    assert.deepEqual(trimmed(bar(d)), ['Chat', 'Agents', 'Diary', 'More']);
  });
});

test('phone: on #/projects More is the current page and Chat is not', async () => {
  await withDom(server, { role: 'admin', hash: '#/projects', handler }, async (d) => {
    await phone(d);
    assert.equal(barButton(d, 'More').getAttribute('aria-current'), 'page');
    assert.equal(barButton(d, 'Chat').getAttribute('aria-current'), null);
  });
});

test('phone: More lists Projects under Workspace and Models and Settings under System', async () => {
  await withDom(server, { role: 'admin', hash: '#/chat', handler }, async (d) => {
    await phone(d);
    await d.click(barButton(d, 'More'));
    const dlg = d.q('[role="dialog"]');
    assert.ok(dlg, 'More opens a drawer');
    const items = [...dlg.querySelectorAll('div, button')].filter((n) => n.children.length === 0 || n.tagName === 'BUTTON').map((n) => n.textContent.trim());
    const at = (s) => items.indexOf(s);
    assert.ok(at('Workspace') >= 0 && at('System') > at('Workspace'), `group headings in order: ${items.join('|')}`);
    const workspace = items.slice(at('Workspace') + 1, at('System'));
    const system = items.slice(at('System') + 1);
    // The Engine page is called Models (Models & connections) in the navigation since 2026-12-01.
    assert.ok(workspace.includes('Projects'), `Workspace holds Projects: ${workspace.join('|')}`);
    assert.ok(system.includes('Models') && system.includes('Settings'), `System holds Models and Settings: ${system.join('|')}`);
    assert.ok(!workspace.includes('Models') && !system.includes('Projects'));
  });
});

test('phone: the sidebar (hamburger) has no Chat, Agents, Diary or Engine entries', async () => {
  await withDom(server, { role: 'admin', hash: '#/chat', handler }, async (d) => {
    await phone(d);
    await d.click(d.q('button[aria-label="Chats and projects"]'));
    const dlg = d.q('[role="dialog"]');
    assert.ok(dlg, 'the sidebar sheet is open');
    assert.match(dlg.textContent, /Live chat/, 'it still lists chats');
    const labels = [...dlg.querySelectorAll('button, a')].map((n) => n.textContent.trim());
    for (const gone of ['Chat', 'Agents', 'Diary', 'Models']) assert.equal(labels.includes(gone), false, `${gone} is not in the sidebar: ${labels.join('|')}`);
  });
});

// The Settings dialog is its own lazy chunk: wait for it instead of a fixed pause, so a slow build box does not fail the test.
const until = (d, check, what) => d.waitFor(check, { what });
const searchBox = (d) => d.q('input[type="search"][aria-label="Search settings"]');
async function openSettingsFromMore(d) {
  await phone(d);
  await d.click(barButton(d, 'More'));
  await d.click(d.byText('[role="dialog"] button', 'Settings'));
  await until(d, () => searchBox(d), 'the Settings search field');
}

test('phone: a Settings search with no match says so and shows no stale page; reopening starts with an empty search', async () => {
  await withDom(server, { role: 'admin', hash: '#/chat', handler }, async (d) => {
    await openSettingsFromMore(d);
    const dlg = () => d.q('[role="dialog"]');
    assert.ok(searchBox(d), 'the search field is there');
    assert.ok(dlg().querySelector('h2, [role="heading"]') || dlg().textContent.includes('Appearance'), 'a page is showing before the search');
    await d.setValue(searchBox(d), 'zzqxnomatch');
    await d.waitFor(() => [...d.qa('[role="status"]')].some((n) => n.textContent.includes('No page matches that')), { what: 'the no-match message' });
    const status = [...d.qa('[role="status"]')].find((n) => n.textContent.includes('No page matches that'));
    assert.ok(status, 'the no-match message shows');
    const select = d.q('select[aria-label="Page"], label select');
    const options = select ? [...select.options].map((o) => o.textContent.trim()) : [];
    // The page chooser keeps the open page only so it has a value; the stale page's CONTENT must not be kept on screen under a no-match search.
    assert.equal(options.length <= 1, true, `no matching pages are listed: ${options.join('|')}`);
    const title = dlg().querySelector('[id^="radix-"][id*="title"], h2');
    // The title stays for screen readers (the dialog needs a name) but is visually hidden; the page body is replaced.
    assert.equal(Boolean(title && /Appearance/.test(title.textContent) && !title.classList.contains('sr-only')), false, 'no visible stale page title under a no-match search');
    assert.ok(dlg().querySelector('[data-testid="settings-no-match"]'), 'the page body is replaced by the no-match state');
    // Close with Escape, then reopen.
    await d.act(async () => { d.w.document.dispatchEvent(new d.w.KeyboardEvent('keydown', { key: 'Escape', bubbles: true })); });
    await d.waitFor(() => !searchBox(d), { what: 'Settings to close' });
    await d.click(barButton(d, 'More'));
    await d.click(d.byText('[role="dialog"] button', 'Settings'));
    await until(d, () => searchBox(d), 'the Settings search field after reopening');
    assert.equal(searchBox(d).value, '', 'the search field is empty after reopening');
  });
});
