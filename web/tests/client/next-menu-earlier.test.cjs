'use strict';
// Rendered DOM checks for the next front end's Earlier page (uses v2-dom-harness.cjs).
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

async function mountEarlier(d) {
  (await d.ssr('/src/shared/request-cache.ts')).clearRequestCache();
  const { NextEarlierPage } = await d.ssr('/src/v2/next/menu/earlier/index.tsx');
  const { WorkspaceProvider } = await d.ssr('/src/v2/data/workspace.tsx');
  const { UnfinishedProvider } = await d.ssr('/src/v2/lib/unfinished.tsx');
  const E = d.React.createElement;
  await d.mount(E(UnfinishedProvider, null, E(WorkspaceProvider, null, E(NextEarlierPage, null))));
}

test('earlier page: loading state shows honest loading copy before workspace answers', async () => {
  let release;
  const handler = (rel) => {
    if (rel === '/api/workspace') return new Promise((r) => { release = () => r({ projects: [], freeChats: [] }); });
    if (rel === '/api/features') return { flags: { chatFraming: true }, features: [] };
    return undefined;
  };
  await withDom(server, { role: 'admin', hash: '#/agents/more/earlier', handler }, async (d) => {
    await mountEarlier(d);
    await d.waitFor(() => d.q('[data-next-earlier="loading"]'), { what: 'loading state' });
    assert.equal(d.q('h1.nx-title')?.textContent, 'Earlier chats');
    assert.equal(d.q('p.nx-subtitle')?.textContent, 'Your chats with a model.');
    assert.equal(d.q('[data-next-earlier-not-yet]'), null);
    release();
    await d.waitFor(() => d.q('[data-next-earlier="empty"]'), { what: 'empty after load' });
    assert.ok(d.q('[data-next-earlier="empty"]').classList.contains('nx-reply'), 'empty state is plain text without a card');
    assert.match(d.q('[data-next-earlier="empty"]').textContent, /No chats yet\./);
  });
});

test('earlier page: shows pinned and recent chats labelled as a model with no task mark', async () => {
  const now = Date.now();
  const handler = (rel) => {
    if (rel === '/api/workspace') {
      return {
        projects: [{ id: 'p1', name: 'Garden', files: [], chats: [] }],
        freeChats: [
          { id: 'c1', title: 'Pinned chat', pinned: true, updatedAt: now - 1000, createdAt: now - 5000, frame: { projectId: null, kind: 'question', tags: ['work/notes'], links: [], confirmed: true, source: 'user' } },
          { id: 'c2', title: 'Older chat', pinned: false, updatedAt: now - 5 * 86400000, createdAt: now - 6 * 86400000, projectId: 'p1' },
          { id: 'c3', title: 'Old archived', archived: true, updatedAt: now - 9 * 86400000, createdAt: now - 10 * 86400000 },
        ],
      };
    }
    if (rel === '/api/features') return { flags: { chatFraming: true }, features: [] };
    return undefined;
  };
  await withDom(server, { role: 'admin', hash: '#/agents/more/earlier', handler }, async (d) => {
    await mountEarlier(d);
    await d.waitFor(() => d.q('[data-chat-row="c1"]'), { what: 'pinned chat row' });
    assert.ok(d.q('[data-earlier-pinned] [data-chat-row="c1"]'));
    assert.ok(d.q('[data-earlier-list] [data-chat-row="c2"]'));
    assert.equal(d.q('[data-chat-row="c3"]'), null);
    for (const id of ['c1', 'c2']) {
      const link = d.q(`[data-chat-row="${id}"] a`);
      assert.equal(link.getAttribute('href'), `#/chat/${id}`);
      assert.match(link.textContent, /a model/);
      assert.equal(link.querySelector('.nx-mark').getAttribute('data-state'), null);
    }

    // Active filter hides the 5-day-old chat.
    await d.click(d.q('[aria-label="Show only chats with activity"]'));
    await d.waitFor(() => !d.q('[data-chat-row="c2"]'), { what: 'inactive chat hidden' });
    assert.ok(d.q('[data-chat-row="c1"]'));
    await d.click(d.q('[aria-label="Show all chats"]'));
    await d.waitFor(() => d.q('[data-chat-row="c2"]'), { what: 'all chats restored' });

    assert.equal(d.q('[data-earlier-search]').getAttribute('placeholder'), 'Search these chats or #tag');

    // Tags tree filters by #tag.
    await d.waitFor(() => d.q('[data-earlier-tag="work"]'), { what: 'work tag' });
    await d.click(d.q('[data-earlier-tag="work"]'));
    await d.waitFor(() => !d.q('[data-chat-row="c2"]'), { what: 'tag filter applied' });
    assert.ok(d.q('[data-chat-row="c1"]'));

    // Clear the tag filter before opening archive so untagged archived row c3 appears.
    await d.setValue(d.q('[data-earlier-search]'), '');
    await d.waitFor(() => d.q('[data-chat-row="c2"]'), { what: 'tag filter cleared' });

    // Archive toggle shows archived list and back button.
    await d.click(d.q('[data-earlier-archive-toggle]'));
    await d.waitFor(() => d.q('[data-chat-row="c3"]'), { what: 'archived chat shown' });
    assert.match(d.q('[data-earlier-archive-toggle]').textContent, /Back to chats/);
    assert.match(d.q('[data-chat-row="c3"] a').textContent, /a model/);
  });
});

test('earlier page: searching state waits for text search, truncated answer never says nothing, activity filter offers Show all', async () => {
  let releaseSearch;
  let truncated = false;
  const now = Date.now();
  const handler = (rel) => {
    if (rel === '/api/workspace') {
      return {
        projects: [],
        freeChats: [{ id: 'c1', title: 'Old chat', updatedAt: now - 5 * 86400000, createdAt: now - 6 * 86400000 }],
      };
    }
    if (rel === '/api/features') return { flags: { chatFraming: false }, features: [] };
    if (rel.startsWith('/api/chats/search')) {
      return new Promise((r) => {
        releaseSearch = () => r(jsonRes({ chats: [], truncated }));
      });
    }
    return undefined;
  };
  await withDom(server, { role: 'admin', hash: '#/agents/more/earlier', handler }, async (d) => {
    await mountEarlier(d);
    await d.waitFor(() => d.q('[data-chat-row="c1"]'), { what: 'old chat row' });

    // Activity filter hiding the only chat explains why and offers Show all.
    await d.click(d.q('[aria-label="Show only chats with activity"]'));
    await d.waitFor(() => d.q('[data-next-earlier="empty-active"]'), { what: 'empty active message' });
    assert.match(d.q('[data-next-earlier="empty-active"]').textContent, /No chat with activity in the last day\./);
    await d.click(d.q('[data-earlier-show-all]'));
    await d.waitFor(() => d.q('[data-chat-row="c1"]'), { what: 'chat restored by Show all' });

    // Pending text search shows Searching… instead of Nothing with that word.
    truncated = true;
    await d.setValue(d.q('[data-earlier-search]'), 'zznomatch');
    await d.waitFor(() => d.q('[data-earlier-searching]'), { what: 'searching state' });
    assert.equal(d.q('[data-next-earlier="empty"]'), null);
    await d.waitFor(() => typeof releaseSearch === 'function', { what: 'search request issued' });
    releaseSearch();
    await d.waitFor(() => d.q('[data-next-earlier="empty"]'), { what: 'truncated empty state' });
    assert.match(d.q('[data-next-earlier="empty"]').textContent, /not everything could be searched/i);
  });
});

test('earlier page: rename saves on Enter and cancels on Escape; delete asks first; failed save keeps list', async () => {
  const calls = [];
  let failSave = false;
  // A change to a chat is saved as its row in the list (data/workspace.tsx).
  const saved = () => calls.filter((c) => c.rel === '/api/freechats' && c.method === 'POST').map((c) => c.body.chats[0]);
  const handler = (rel, method, body) => {
    calls.push({ rel, method, body });
    if (rel === '/api/workspace') {
      return { projects: [], freeChats: [{ id: 'c1', title: 'Alpha', updatedAt: Date.now(), createdAt: Date.now() }] };
    }
    if (rel === '/api/features') return { flags: { chatFraming: false }, features: [] };
    if (rel === '/api/freechats' && method === 'POST') return failSave ? jsonRes({ error: 'Save refused' }, 500) : { ok: true };
    if (rel === '/api/freechats/c1' && method === 'DELETE') return { ok: true };
    return undefined;
  };
  await withDom(server, { role: 'admin', hash: '#/agents/more/earlier', handler }, async (d) => {
    await mountEarlier(d);
    await d.waitFor(() => d.q('[data-chat-row="c1"] [data-row-menu]'), { what: 'row menu button' });

    // Open row menu by keyboard (Radix DropdownMenu) -> Rename -> Escape cancels.
    const openMenu = async () => {
      const btn = d.q('[data-chat-row="c1"] [data-row-menu]');
      await d.act(async () => { btn.dispatchEvent(new d.w.KeyboardEvent('keydown', { key: 'Enter', bubbles: true, cancelable: true })); });
      await d.waitFor(() => d.w.document.querySelector('[role="menuitem"]'), { what: 'menu open' });
    };
    const pickItem = async (re) => {
      const item = [...d.w.document.querySelectorAll('[role="menuitem"]')].find((el) => re.test(el.textContent));
      assert.ok(item, `menu item matching ${re}`);
      await d.click(item);
    };

    await openMenu();
    await pickItem(/Rename/);
    await d.waitFor(() => d.q('[aria-label="Chat name"]'), { what: 'rename input' });
    await d.setValue(d.q('[aria-label="Chat name"]'), 'Ignored');
    await d.act(async () => { d.q('[aria-label="Chat name"]').dispatchEvent(new d.w.KeyboardEvent('keydown', { key: 'Escape', bubbles: true })); });
    await d.waitFor(() => !d.q('[aria-label="Chat name"]'), { what: 'rename cancelled' });
    await d.settle(50);
    assert.deepEqual(saved(), [], 'Escape saves nothing');

    // Rename -> Enter saves the new name.
    await openMenu();
    await pickItem(/Rename/);
    await d.waitFor(() => d.q('[aria-label="Chat name"]'), { what: 'rename input again' });
    await d.setValue(d.q('[aria-label="Chat name"]'), 'Beta');
    await d.act(async () => { d.q('[aria-label="Chat name"]').dispatchEvent(new d.w.KeyboardEvent('keydown', { key: 'Enter', bubbles: true })); });
    await d.waitFor(() => saved().length > 0, { what: 'the new name is sent' });
    await d.settle(50);
    assert.deepEqual(saved().map((c) => [c.id, c.title]), [['c1', 'Beta']], 'one name, saved once');
    await d.waitFor(() => /Beta/.test(d.q('[data-chat-row="c1"]').textContent), { what: 'the new name in the list' });

    // Failed save keeps loaded row visible and shows error banner.
    failSave = true;
    await openMenu();
    await pickItem(/Pin/);
    await d.waitFor(() => d.q('[data-earlier-save-error]'), { what: 'save error banner' });
    assert.ok(d.q('[data-chat-row="c1"]'));

    // Delete asks first and only sends DELETE after confirm.
    await openMenu();
    await pickItem(/Delete/);
    await d.waitFor(() => d.w.document.querySelector('[role="alertdialog"]'), { what: 'delete confirm dialog' });
    assert.equal(calls.filter((c) => c.method === 'DELETE').length, 0);
    const confirmBtn = [...d.w.document.querySelectorAll('[role="alertdialog"] button')].find((el) => /Delete/.test(el.textContent));
    await d.click(confirmBtn);
    await d.waitFor(() => calls.some((c) => c.method === 'DELETE' && c.rel === '/api/freechats/c1'), { what: 'DELETE sent after confirm' });
  });
});

test('earlier page: > 50 chats shows more row and expands', async () => {
  const now = Date.now();
  const freeChats = Array.from({ length: 55 }, (_, i) => ({ id: `c${i}`, title: `Chat ${i}`, updatedAt: now - i * 1000, createdAt: 1 }));
  const handler = (rel) => {
    if (rel === '/api/workspace') return { projects: [], freeChats };
    if (rel === '/api/features') return { flags: { chatFraming: false }, features: [] };
    return undefined;
  };
  await withDom(server, { role: 'admin', hash: '#/agents/more/earlier', handler }, async (d) => {
    await mountEarlier(d);
    await d.waitFor(() => d.q('[data-earlier-more]'), { what: 'more chats row' });
    assert.match(d.q('[data-earlier-more]').textContent, /5 more chats/);
    assert.equal(d.q('[data-chat-row="c54"]'), null);
    await d.click(d.q('[data-earlier-more]'));
    await d.waitFor(() => d.q('[data-chat-row="c54"]'), { what: 'last chat shown after expand' });
  });
});

test('earlier page: failed load shows Can’t tell right now and Try again recovers', async () => {
  let fail = true;
  const handler = (rel) => {
    if (rel === '/api/workspace') {
      return fail
        ? jsonRes({ error: 'down' }, 500)
        : { projects: [], freeChats: [{ id: 'c1', title: 'Recovered', updatedAt: Date.now(), createdAt: Date.now() }] };
    }
    if (rel === '/api/features') return { flags: { chatFraming: false }, features: [] };
    return undefined;
  };
  await withDom(server, { role: 'admin', hash: '#/agents/more/earlier', handler }, async (d) => {
    await mountEarlier(d);
    await d.waitFor(() => d.q('[data-next-earlier="error"]'), { what: 'error state' });
    assert.match(d.q('[data-next-earlier="error"]').textContent, /Can’t tell right now\./);
    assert.equal(d.q('[data-next-earlier="empty"]'), null);
    fail = false;
    await d.click(d.q('[data-earlier-retry]'));
    await d.waitFor(() => d.q('[data-chat-row="c1"]'), { what: 'recovered row' });
  });
});

test('earlier page: failed message text search shows alert instead of Nothing with that word', async () => {
  const handler = (rel) => {
    if (rel === '/api/workspace') {
      return { projects: [], freeChats: [{ id: 'c1', title: 'Alpha', updatedAt: Date.now(), createdAt: Date.now() }] };
    }
    if (rel === '/api/features') return { flags: { chatFraming: false }, features: [] };
    if (rel.startsWith('/api/chats/search')) return jsonRes({ error: 'boom' }, 500);
    return undefined;
  };
  await withDom(server, { role: 'admin', hash: '#/agents/more/earlier', handler }, async (d) => {
    await mountEarlier(d);
    await d.waitFor(() => d.q('[data-earlier-search]'), { what: 'search input' });
    const search = d.q('[data-earlier-search]');
    await d.setValue(search, 'zzznomatch');
    search.dispatchEvent(new d.w.KeyboardEvent('keydown', { key: 'Escape', isComposing: true, bubbles: true }));
    search.dispatchEvent(new d.w.KeyboardEvent('keydown', { key: 'Escape', keyCode: 229, bubbles: true }));
    assert.equal(search.value, 'zzznomatch');
    await d.waitFor(() => d.q('[data-earlier-search-error]'), { what: 'search error alert' });
    assert.match(d.q('[data-earlier-search-error]').textContent, /Message text could not be searched right now\./);
    assert.equal(d.q('[data-next-earlier="empty"]'), null);
  });
});

test('earlier page: all nine nextMenu locales define every nextMenu.earlier key', () => {
  const en = read('src/v2/i18n/nextMenu/en-GB.ts');
  const keys = [...en.matchAll(/^\s*"(nextMenu\.earlier\.[^"]+)":/gm)].map((m) => m[1]);
  assert.ok(keys.length >= 9, `expected nextMenu.earlier keys, got ${keys.length}`);
  for (const loc of ['de-DE', 'es-ES', 'fr-FR', 'it-IT', 'nb-NO', 'nl-NL', 'pt-BR', 'sv-SE']) {
    const src = read(`src/v2/i18n/nextMenu/${loc}.ts`);
    for (const k of keys) {
      assert.ok(src.includes(`"${k}"`), `${loc} is missing ${k}`);
    }
  }
});
