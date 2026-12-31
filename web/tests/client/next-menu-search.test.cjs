'use strict';
// Rendered DOM checks for the next front end's Search page (uses v2-dom-harness.cjs).
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const test = require('node:test');
const { startServer, withDom } = require('./v2-dom-harness.cjs');

const root = path.resolve(__dirname, '../..');
const read = (rel) => fs.readFileSync(path.join(root, rel), 'utf8');

let server;
test.before(async () => { server = await startServer(); });
test.after(async () => { await server.close(); });

const jsonRes = (body, status = 200) => new Response(JSON.stringify(body), { status, headers: { 'content-type': 'application/json' } });

async function mountSearch(d, props = {}, { novie = false } = {}) {
  (await d.ssr('/src/shared/request-cache.ts')).clearRequestCache();
  (await d.ssr('/src/shared/api.ts')).resetProjectFileTextSearch();
  const { NextSearchPage } = await d.ssr('/src/v2/next/menu/search/index.tsx');
  const { WorkspaceProvider } = await d.ssr('/src/v2/data/workspace.tsx');
  const { ActiveTasksProvider } = await d.ssr('/src/v2/data/active-tasks.tsx');
  const { AgentsAvailabilityProvider } = await d.ssr('/src/v2/data/agents-availability.tsx');
  const { UnfinishedProvider } = await d.ssr('/src/v2/lib/unfinished.tsx');
  const { NovieHomeContext } = await d.ssr('/src/v2/shell/novie-home.ts');
  const E = d.React.createElement;
  const page = E(UnfinishedProvider, null, E(WorkspaceProvider, null, E(ActiveTasksProvider, null, E(AgentsAvailabilityProvider, null, E(NextSearchPage, props)))));
  await d.mount(E(NovieHomeContext.Provider, { value: { on: novie, known: true } }, page));
}

test('search page: Diary-only word finds nothing and asks no diary URL; Diary as a place is found; short placeholder and Never the Diary line', async () => {
  const seenUrls = [];
  const handler = (rel) => {
    seenUrls.push(rel);
    if (rel === '/api/workspace') return { projects: [{ id: 'p1', name: 'Garden', files: [{ name: 'notes.md' }], chats: [] }], freeChats: [{ id: 'c1', title: 'Lemon tree', updatedAt: 5, createdAt: 1 }] };
    if (rel === '/api/features') return { flags: { diary: true, chatFraming: true }, features: [] };
    if (rel.startsWith('/api/diary')) return { entries: [{ id: 'd1', title: 'secret-diary-only-token', body: 'secret-diary-only-token' }] };
    if (rel.startsWith('/api/chats/search')) return { chats: [], truncated: false };
    if (rel.startsWith('/api/workspace/search')) return { files: [], truncated: false };
    return undefined;
  };
  await withDom(server, { role: 'admin', hash: '#/agents/more/search', handler }, async (d) => {
    await mountSearch(d);
    await d.waitFor(() => d.q('[data-next-search-input]'), { what: 'search input' });
    assert.equal(d.q('[data-next-search-input]').getAttribute('placeholder'), 'Search Noevia');
    assert.equal(d.q('h1.nx-title')?.textContent, 'Search');
    assert.ok(d.q('[data-next-search-never-diary]').classList.contains('nx-subtitle'));
    assert.match(d.q('[data-next-search-never-diary]').textContent, /^Chats, projects, files, places and settings\. Never the Diary\.$/);
    assert.equal(d.q('[data-next-search-not-yet]'), null);
    await d.waitFor(() => d.q('[data-next-search-hit="chat:c1"]'), { what: 'default recent chat hit' });
    assert.ok(d.q('#next-search-results .nx-heading'), 'default Go to / Recent headings use nx-heading');
    assert.ok(d.q('#next-search-results .nx-group').hasAttribute('data-sky-glass'), 'default Go to card uses glass');
    assert.ok(d.q('[data-next-search-hit="place:diary"]'), 'Diary place link appears under Go to');
    assert.equal(seenUrls.some((u) => u.startsWith('/api/diary')), false, `unexpected diary request before typing: ${seenUrls.join(', ')}`);

    await d.setValue(d.q('[data-next-search-input]'), 'chat');
    await d.waitFor(() => d.q('[data-next-search-hit="new-chat"]'), { what: 'new chat hit' });
    assert.ok(d.q('#next-search-results .nx-heading'), 'group heading uses nx-heading');
    assert.equal(d.q('[data-next-search-hit="new-chat"] .nx-mark').getAttribute('data-state'), null);
    assert.equal(d.q('[data-state="working"]'), null);
    assert.equal(d.q('[data-next-search-hit="place:chat"]').textContent.includes('Chat with a model'), true);

    await d.setValue(d.q('[data-next-search-input]'), 'secret-diary-only-token');
    await d.waitFor(() => d.q('[data-next-search-empty]'), { what: 'empty search result' });
    assert.ok(d.q('[data-next-search-empty]').classList.contains('nx-reply'), 'no-match uses plain nx-reply without a card');
    assert.match(d.q('[data-next-search-empty]').textContent, /Nothing with that word\./);

    await d.setValue(d.q('[data-next-search-input]'), 'diary');
    await d.waitFor(() => d.q('[data-next-search-hit="place:diary"]'), { what: 'Diary place hit' });
    assert.equal(d.q('[data-next-search-hit="place:diary"]').textContent.includes('Place'), true);
    assert.equal(d.q('[data-next-search-hit="place:diary"] .nx-mark').getAttribute('data-state'), null);
    assert.equal(seenUrls.some((u) => u.startsWith('/api/diary')), false, `unexpected diary request: ${seenUrls.join(', ')}`);
  });
});

test('search page: each source failing alone shows nx-unknown and never Nothing with that word', async () => {
  for (const which of ['workspace', 'chats', 'files']) {
    const handler = (rel) => {
      if (rel === '/api/workspace') return which === 'workspace' ? jsonRes({ error: 'down' }, 500) : { projects: [], freeChats: [] };
      if (rel === '/api/features') return { flags: {}, features: [] };
      if (rel.startsWith('/api/chats/search')) return which === 'chats' ? jsonRes({ error: 'down' }, 500) : { chats: [], truncated: false };
      if (rel.startsWith('/api/workspace/search')) return which === 'files' ? jsonRes({ error: 'down' }, 500) : { files: [], truncated: false };
      return undefined;
    };
    await withDom(server, { role: 'admin', hash: '#/agents/more/search', handler }, async (d) => {
      await mountSearch(d);
      await d.waitFor(() => d.q('[data-next-search-input]'), { what: 'search input' });
      await d.setValue(d.q('[data-next-search-input]'), 'zznomatch');
      await d.waitFor(() => d.q('[data-next-search-error]'), { what: `${which} failure` });
      assert.equal(d.q('[data-next-search-empty]'), null);
      if (which === 'workspace') assert.match(d.q('[data-next-search-error]').textContent, /Could not load your chats\./);
      if (which === 'chats') assert.match(d.q('[data-next-search-error]').textContent, /Chats could not be searched/i);
      if (which === 'files') assert.match(d.q('[data-next-search-error]').textContent, /Project files could not be searched/i);
    });
  }
});

test('search page: truncated answer with no match says not everything could be searched', async () => {
  const handler = (rel) => {
    if (rel === '/api/workspace') return { projects: [], freeChats: [] };
    if (rel === '/api/features') return { flags: {}, features: [] };
    if (rel.startsWith('/api/chats/search')) return { chats: [], truncated: true };
    if (rel.startsWith('/api/workspace/search')) return { files: [], truncated: false };
    return undefined;
  };
  await withDom(server, { role: 'admin', hash: '#/agents/more/search', handler }, async (d) => {
    await mountSearch(d);
    await d.waitFor(() => d.q('[data-next-search-input]'), { what: 'search input' });
    await d.setValue(d.q('[data-next-search-input]'), 'zznomatch');
    await d.waitFor(() => d.q('[data-next-search-empty]'), { what: 'truncated empty message' });
    assert.doesNotMatch(d.q('[data-next-search-empty]').textContent, /^Nothing with that word\.$/);
  });
});

test('search page: waits while workspace is not loaded yet', async () => {
  let release;
  const handler = (rel) => {
    if (rel === '/api/workspace') return new Promise((resolve) => { release = () => resolve(jsonRes({ projects: [], freeChats: [] })); });
    if (rel === '/api/features') return { flags: {}, features: [] };
    return undefined;
  };
  await withDom(server, { role: 'admin', hash: '#/agents/more/search', handler }, async (d) => {
    await mountSearch(d);
    await d.waitFor(() => d.q('[data-next-search-pending]'), { what: 'loading indicator' });
    assert.equal(d.q('[data-next-search-empty]'), null);
    release();
    await d.waitFor(() => !d.q('[data-next-search-pending]'), { what: 'loading ends' });
  });
});

test('search page: before typing or with only spaces shows Go to and up to 8 newest live chats with quiet ring and keyboard navigation', async () => {
  const freeChats = [
    ...Array.from({ length: 9 }, (_, i) => ({ id: `c${i}`, title: `Chat ${i}`, updatedAt: i + 1, createdAt: 1 })),
    { id: 'arch1', title: 'Archived talk', updatedAt: 999, createdAt: 1, archived: true },
  ];
  const projectChats = [{ id: 'c9', title: 'Chat 9', updatedAt: 10, createdAt: 1 }];
  const seenUrls = [];
  const handler = (rel) => {
    seenUrls.push(rel);
    if (rel === '/api/workspace') return { projects: [{ id: 'p1', name: 'Garden', files: [], chats: projectChats }], freeChats };
    if (rel === '/api/features') return { flags: { diary: true }, features: [] };
    if (rel.startsWith('/api/diary')) return { entries: [{ id: 'd1', title: 'Private diary row' }] };
    return undefined;
  };
  await withDom(server, { role: 'admin', hash: '#/agents/more/search', handler }, async (d) => {
    await mountSearch(d, {}, { novie: true });
    await d.waitFor(() => d.q('[data-next-search-hit="chat:c9"]'), { what: 'newest recent chat' });
    const input = d.q('[data-next-search-input]');
    for (const val of ['', '   ']) {
      if (val) await d.setValue(input, val);
      await d.settle(20);
      assert.equal(d.q('[data-next-search-empty]'), null);
      assert.equal(d.q('[data-next-code-search-group]'), null);
      assert.equal(input.getAttribute('aria-expanded'), 'true');
      assert.equal(input.getAttribute('aria-activedescendant'), 'next-search-opt-0');
      assert.equal(d.q('#next-search-results').hasAttribute('data-moved'), false);
      const headings = d.qa('#next-search-results .nx-heading').map((el) => el.textContent);
      assert.deepEqual(headings, ['Go to', 'Recent']);
      // Novie account hides New task.
      assert.equal(d.q('[data-next-search-hit="new-task"]'), null);
      assert.ok(d.q('[data-next-search-hit="new-chat"]'));
      assert.ok(d.q('[data-next-search-hit="settings"]'));
      assert.ok(d.q('[data-next-search-hit="place:diary"]'));
      // Recent lists 8 newest live chats only (no archived).
      const recentIds = d.qa('[aria-label="Recent"] [data-next-search-hit]').map((el) => el.getAttribute('data-next-search-hit'));
      assert.deepEqual(recentIds, ['chat:c9', 'chat:c8', 'chat:c7', 'chat:c6', 'chat:c5', 'chat:c4', 'chat:c3', 'chat:c2']);
      assert.equal(d.q('[data-next-search-hit="chat:arch1"]'), null);
      assert.match(d.q('[data-next-search-hit="chat:c9"]').textContent, /Garden/);
      assert.equal(seenUrls.some((u) => u.startsWith('/api/diary')), false);
    }
    input.dispatchEvent(new d.w.KeyboardEvent('keydown', { key: 'ArrowDown', bubbles: true }));
    await d.waitFor(() => d.q('#next-search-results').hasAttribute('data-moved'), { what: 'ring enabled after arrow' });
    assert.equal(d.q('#next-search-opt-1').getAttribute('aria-selected'), 'true');
    input.dispatchEvent(new d.w.KeyboardEvent('keydown', { key: 'ArrowUp', bubbles: true }));
    await d.waitFor(() => d.q('#next-search-opt-0').getAttribute('aria-selected') === 'true', { what: 'back to New chat' });
    input.dispatchEvent(new d.w.KeyboardEvent('keydown', { key: 'Enter', bubbles: true }));
    await d.waitFor(() => d.w.location.hash === '#/chat', { what: 'Enter opens New chat' });
  });
});

test('search page: New task appears for non-Novie accounts before and during search, and hides for Novie accounts', async () => {
  const handler = (rel) => {
    if (rel === '/api/workspace') return { projects: [], freeChats: [] };
    if (rel === '/api/features') return { flags: { agents: true }, features: [] };
    if (rel === '/api/agents/summary') return {};
    if (rel.startsWith('/api/chats/search')) return { chats: [], truncated: false };
    if (rel.startsWith('/api/workspace/search')) return { files: [], truncated: false };
    return undefined;
  };
  await withDom(server, { role: 'admin', hash: '#/agents/more/search', handler }, async (d) => {
    await mountSearch(d, {}, { novie: false });
    await d.waitFor(() => d.q('[data-next-search-hit="new-task"]'), { what: 'default New task hit' });
    assert.equal(d.q('[data-next-search-hit="new-task"]').getAttribute('href'), '#/agents');
    await d.setValue(d.q('[data-next-search-input]'), 'task');
    await d.waitFor(() => d.q('[data-next-search-hit="new-task"]'), { what: 'searched New task hit' });
  });
  await withDom(server, { role: 'admin', hash: '#/agents/more/search', handler }, async (d) => {
    await mountSearch(d, {}, { novie: true });
    await d.waitFor(() => d.q('[data-next-search-hit="new-chat"]'), { what: 'default New chat hit' });
    assert.equal(d.q('[data-next-search-hit="new-task"]'), null);
    await d.setValue(d.q('[data-next-search-input]'), 'task');
    // Novie accounts still match the Novie place via rail-search keywords ("tasks schedule"), never New task.
    await d.waitFor(() => d.q('[data-next-search-hit="place:agents"]'), { what: 'Novie place hit for task search' });
    assert.equal(d.q('[data-next-search-hit="new-task"]'), null);
  });
});

test('Cmd+K, Ctrl+K, and openPalette focus the next Search input on first press (including while loading and over Settings)', async () => {
  let releaseWorkspace;
  const handler = (rel) => {
    if (rel === '/api/workspace') return new Promise((resolve) => { releaseWorkspace = () => resolve(jsonRes({ projects: [], freeChats: [{ id: 'c1', title: 'Alpha', updatedAt: 5, createdAt: 1 }] })); });
    if (rel === '/api/features') return { flags: { novieTab: true }, features: [] };
    return undefined;
  };
  for (const trigger of ['meta', 'ctrl', 'event']) {
    releaseWorkspace = undefined;
    await withDom(server, { role: 'admin', hash: '#/chat', handler }, async (d) => {
      const doc = d.w.document;
      const meta = doc.createElement('meta');
      meta.setAttribute('name', 'noevia-front');
      meta.setAttribute('content', 'next');
      doc.head.appendChild(meta);
      (await d.ssr('/src/shared/request-cache.ts')).clearRequestCache();
      const focusMod = await d.ssr('/src/v2/next/menu/search/focus.ts');
      const { CommandPalette, openPalette } = await d.ssr('/src/v2/shell/CommandPalette.tsx');
      const { WorkspaceProvider } = await d.ssr('/src/v2/data/workspace.tsx');
      const { ActiveTasksProvider } = await d.ssr('/src/v2/data/active-tasks.tsx');
      const { AgentsAvailabilityProvider } = await d.ssr('/src/v2/data/agents-availability.tsx');
      const { UnfinishedProvider } = await d.ssr('/src/v2/lib/unfinished.tsx');
      const { NovieHomeContext } = await d.ssr('/src/v2/shell/novie-home.ts');
      const { NextSearchPage } = await d.ssr('/src/v2/next/menu/search/index.tsx');
      const E = d.React.createElement;
      // Start on #/chat with only CommandPalette mounted (Search not mounted yet).
      await d.mount(E(NovieHomeContext.Provider, { value: { on: true, known: true } }, E(UnfinishedProvider, null, E(WorkspaceProvider, null, E(ActiveTasksProvider, null, E(AgentsAvailabilityProvider, null, E(CommandPalette)))))));
      await d.settle(20);
      assert.equal(focusMod.hasSearchFocusRequest(), false);
      if (trigger === 'meta') d.w.dispatchEvent(new d.w.KeyboardEvent('keydown', { key: 'k', metaKey: true, bubbles: true, cancelable: true }));
      else if (trigger === 'ctrl') d.w.dispatchEvent(new d.w.KeyboardEvent('keydown', { key: 'k', ctrlKey: true, bubbles: true, cancelable: true }));
      else openPalette();
      await d.waitFor(() => d.w.location.hash === '#/agents/more/search', { what: `${trigger} routes to Search` });
      assert.equal(focusMod.hasSearchFocusRequest(), true, `${trigger} leaves focus request pending until Search mounts`);
      assert.equal(d.q('[data-palette]'), null, `${trigger} does not open old modal`);

      // Mount Search while workspace is still pending: input focuses immediately and Go to is shown.
      await d.mount(E(NovieHomeContext.Provider, { value: { on: true, known: true } }, E(UnfinishedProvider, null, E(WorkspaceProvider, null, E(ActiveTasksProvider, null, E(AgentsAvailabilityProvider, null, E(d.React.Fragment, null, E(CommandPalette), E('main', null, E(NextSearchPage)))))))));
      await d.waitFor(() => d.q('[data-next-search-input]') && doc.activeElement === d.q('[data-next-search-input]'), { what: `${trigger} focuses input while loading` });
      assert.equal(focusMod.hasSearchFocusRequest(), false);
      assert.ok(d.q('[data-next-search-hit="new-chat"]'), 'Go to renders while workspace is still loading');
      assert.ok(d.q('[data-next-search-pending]'), 'loading indicator remains visible while chats load');

      // With Settings modal over Search, Cmd+K keeps focus pending until modal closes.
      const modal = doc.createElement('div');
      modal.setAttribute('data-settings-modal', '');
      doc.body.appendChild(modal);
      d.w.location.hash = '#/settings';
      await d.settle(15);
      doc.activeElement.blur();
      d.w.dispatchEvent(new d.w.KeyboardEvent('keydown', { key: 'k', metaKey: true, bubbles: true, cancelable: true }));
      await d.waitFor(() => d.w.location.hash === '#/agents/more/search', { what: 'leaves Settings for Search' });
      assert.equal(focusMod.hasSearchFocusRequest(), true);
      modal.remove();
      await d.waitFor(() => doc.activeElement === d.q('[data-next-search-input]'), { what: 'focuses after Settings modal closes' });
      assert.equal(focusMod.hasSearchFocusRequest(), false);

      releaseWorkspace?.();
      await d.waitFor(() => d.q('[data-next-search-hit="chat:c1"]'), { what: 'recent chat arrives after load' });
    });
  }
});

test('search page: no ring before arrow keys; first arrow enables it and typing resets it', async () => {
  const freeChats = [
    { id: 'c0', title: 'Talk 0', updatedAt: 10, createdAt: 1 },
    { id: 'c1', title: 'Talk 1', updatedAt: 9, createdAt: 1 },
  ];
  const handler = (rel) => {
    if (rel === '/api/workspace') return { projects: [], freeChats };
    if (rel === '/api/features') return { flags: {}, features: [] };
    if (rel.startsWith('/api/chats/search')) return { chats: [], truncated: false };
    if (rel.startsWith('/api/workspace/search')) return { files: [], truncated: false };
    return undefined;
  };
  await withDom(server, { role: 'admin', hash: '#/agents/more/search', handler }, async (d) => {
    await mountSearch(d);
    await d.waitFor(() => d.q('[data-next-search-input]'), { what: 'search input' });
    const input = d.q('[data-next-search-input]');
    await d.setValue(input, 'talk');
    await d.waitFor(() => d.q('#next-search-opt-1'), { what: 'two talk hits' });
    assert.equal(d.q('#next-search-opt-0').getAttribute('aria-selected'), 'true');
    assert.equal(d.q('#next-search-results').hasAttribute('data-moved'), false);
    input.dispatchEvent(new d.w.KeyboardEvent('keydown', { key: 'ArrowDown', bubbles: true }));
    await d.waitFor(() => d.q('#next-search-results').hasAttribute('data-moved'), { what: 'ring enabled after arrow' });
    assert.equal(d.q('#next-search-opt-1').getAttribute('aria-selected'), 'true');
    await d.setValue(input, 'tal');
    await d.waitFor(() => !d.q('#next-search-results').hasAttribute('data-moved'), { what: 'ring reset on typing' });
    assert.equal(d.q('#next-search-opt-0').getAttribute('aria-selected'), 'true');
  });
  const menuCss = read('src/v2/next/menu/menu.css');
  assert.match(menuCss, /#next-search-results:not\(\[data-moved\]\)\s+\.nx-row\[aria-selected="true"\]::before\s*\{\s*outline:\s*none;/);
});

test('search page: more than 12 chats shows a more row that expands the list; keyboard arrows and Enter navigate', async () => {
  const freeChats = Array.from({ length: 15 }, (_, i) => ({ id: `c${i}`, title: `Talk ${i}`, updatedAt: 100 - i, createdAt: 1 }));
  const handler = (rel) => {
    if (rel === '/api/workspace') return { projects: [], freeChats };
    if (rel === '/api/features') return { flags: {}, features: [] };
    if (rel.startsWith('/api/chats/search')) return { chats: [], truncated: false };
    if (rel.startsWith('/api/workspace/search')) return { files: [], truncated: false };
    return undefined;
  };
  await withDom(server, { role: 'admin', hash: '#/agents/more/search', handler }, async (d) => {
    await mountSearch(d);
    await d.waitFor(() => d.q('[data-next-search-input]'), { what: 'search input' });
    const input = d.q('[data-next-search-input]');
    await d.setValue(input, 'talk');
    await d.waitFor(() => d.q('[data-next-search-hit="more:chats"]'), { what: 'more chats row' });
    await d.click(d.q('[data-next-search-hit="more:chats"]'));
    await d.waitFor(() => d.q('[data-next-search-hit="chat:c14"]'), { what: 'expanded chat row' });

    // Composition keys (IME) must not move selection or open a result.
    input.dispatchEvent(new d.w.KeyboardEvent('keydown', { key: 'ArrowDown', isComposing: true, bubbles: true }));
    input.dispatchEvent(new d.w.KeyboardEvent('keydown', { key: 'ArrowUp', isComposing: true, bubbles: true }));
    input.dispatchEvent(new d.w.KeyboardEvent('keydown', { key: 'Enter', isComposing: true, bubbles: true }));
    input.dispatchEvent(new d.w.KeyboardEvent('keydown', { key: 'Enter', keyCode: 229, bubbles: true }));
    await d.settle(30);
    assert.equal(d.q('#next-search-opt-0')?.getAttribute('aria-selected'), 'true');
    assert.equal(d.w.location.hash, '#/agents/more/search');

    input.dispatchEvent(new d.w.KeyboardEvent('keydown', { key: 'ArrowDown', bubbles: true }));
    await d.waitFor(() => d.q('#next-search-opt-1')?.getAttribute('aria-selected') === 'true', { what: 'second option selected' });
    input.dispatchEvent(new d.w.KeyboardEvent('keydown', { key: 'ArrowUp', bubbles: true }));
    await d.waitFor(() => d.q('#next-search-opt-0')?.getAttribute('aria-selected') === 'true', { what: 'first option selected' });
    input.dispatchEvent(new d.w.KeyboardEvent('keydown', { key: 'Enter', bubbles: true }));
    await d.waitFor(() => d.w.location.hash === '#/chat/c0', { what: 'Enter navigated to first chat' });
  });
});

test('search page: supplied Novie tasks use /agents/our-tasks/<id>', async () => {
  const handler = (rel) => {
    if (rel === '/api/workspace') return { projects: [], freeChats: [] };
    if (rel === '/api/features') return { flags: {}, features: [] };
    if (rel.startsWith('/api/chats/search')) return { chats: [], truncated: false };
    if (rel.startsWith('/api/workspace/search')) return { files: [], truncated: false };
    return undefined;
  };
  const taskId = '11111111-1111-4111-8111-111111111111';
  const tasks = [{ task: taskId, title: 'Water balcony pots', state: 'working', why: null, round: 1, question: null, choices: [], result: null, cut: false, kept: true, stopping: false, since: 1, updated: 2, can: { reply: true, stop: true, retry: false, done: false } }];
  await withDom(server, { role: 'admin', hash: '#/agents/more/search', handler }, async (d) => {
    await mountSearch(d, { tasks });
    await d.waitFor(() => d.q('[data-next-search-input]'), { what: 'search input' });
    assert.match(d.q('[data-next-search-never-diary]').textContent, /^Tasks, chats, projects, files, places and settings\. Never the Diary\.$/);
    assert.equal(d.q('[data-next-search-not-yet]'), null);
    await d.setValue(d.q('[data-next-search-input]'), 'balcony');
    await d.waitFor(() => d.q(`[data-next-search-hit="task:${taskId}"]`), { what: 'task hit' });
    assert.equal(d.q(`[data-next-search-hit="task:${taskId}"]`).getAttribute('href'), `#/agents/our-tasks/${taskId}`);
  });
});

test('search page: supplied made files appear under What she made and nothing shows when locked (null)', async () => {
  const handler = (rel) => {
    if (rel === '/api/workspace') return { projects: [], freeChats: [] };
    if (rel === '/api/features') return { flags: {}, features: [] };
    if (rel.startsWith('/api/chats/search')) return { chats: [], truncated: false };
    if (rel.startsWith('/api/workspace/search')) return { files: [], truncated: false };
    return undefined;
  };
  const taskId = '22222222-2222-4222-8222-222222222222';
  const made = [
    { made: { made: 'm-talk', name: 'planting-plan.md', type: 'text/markdown', size: 120 }, task: null },
    { made: { made: 'm-task', name: 'seed-chart.png', type: 'image/png', size: 4200 }, task: taskId },
  ];
  await withDom(server, { role: 'admin', hash: '#/agents/more/search', handler }, async (d) => {
    await mountSearch(d, { made });
    await d.waitFor(() => d.q('[data-next-search-input]'), { what: 'search input' });
    await d.setValue(d.q('[data-next-search-input]'), 'planting');
    await d.waitFor(() => d.q('[data-next-search-hit="made:m-talk"]'), { what: 'talk made hit' });
    assert.equal(d.q('[data-next-search-hit="made:m-talk"]').getAttribute('href'), '#/agents/more/made');
    await d.setValue(d.q('[data-next-search-input]'), 'seed-chart');
    await d.waitFor(() => d.q('[data-next-search-hit="made:m-task"]'), { what: 'task made hit' });
    assert.equal(d.q('[data-next-search-hit="made:m-task"]').getAttribute('href'), `#/agents/our-tasks/${taskId}`);
  });
  await withDom(server, { role: 'admin', hash: '#/agents/more/search', handler }, async (d) => {
    await mountSearch(d, { tasks: null, made: null });
    await d.waitFor(() => d.q('[data-next-search-input]'), { what: 'search input' });
    await d.setValue(d.q('[data-next-search-input]'), 'planting');
    await d.waitFor(() => d.q('[data-next-search-empty]'), { what: 'locked empty result' });
    assert.equal(d.q('[data-next-search-hit="made:m-talk"]'), null);
  });
});

test('all 9 nextMenu, shell, and common locales define every search key', () => {
  const en = read('src/v2/i18n/nextMenu/en-GB.ts');
  const keys = [...en.matchAll(/"(nextMenu\.search\.[^"]+)":/g)].map((m) => m[1]);
  assert.ok(keys.length >= 21);
  for (const loc of ['de-DE', 'es-ES', 'fr-FR', 'it-IT', 'nb-NO', 'nl-NL', 'pt-BR', 'sv-SE']) {
    const body = read(`src/v2/i18n/nextMenu/${loc}.ts`);
    for (const k of keys) assert.ok(body.includes(`"${k}":`), `${loc} missing ${k}`);
  }
  for (const loc of ['en-GB', 'de-DE', 'es-ES', 'fr-FR', 'it-IT', 'nb-NO', 'nl-NL', 'pt-BR', 'sv-SE']) {
    const shell = read(`src/v2/i18n/shell/${loc}.ts`);
    for (const k of ['rail.goTo', 'rail.recent', 'rail.newChat', 'rail.agent.newTask']) {
      assert.ok(shell.includes(`"${k}":`), `${loc} shell missing ${k}`);
    }
    const common = read(`src/v2/i18n/common/${loc}.ts`);
    assert.ok(common.includes('"common.settings":'), `${loc} common missing common.settings`);
  }
});
