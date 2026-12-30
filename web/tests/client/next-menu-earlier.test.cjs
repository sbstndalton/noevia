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
    assert.match(d.q('[data-next-earlier-not-yet]').textContent, /Not there yet: older talks with Novie\. These are your chats with a model\./);
    release();
    await d.waitFor(() => d.q('[data-next-earlier="empty"]'), { what: 'empty after load' });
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
          { id: 'c1', title: 'Pinned chat', pinned: true, updatedAt: now - 1000, createdAt: now - 5000, tags: ['work/notes'] },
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

    // Tags tree filters by #tag.
    await d.waitFor(() => d.q('[data-earlier-tag="work"]'), { what: 'work tag' });
    await d.click(d.q('[data-earlier-tag="work"]'));
    await d.waitFor(() => !d.q('[data-chat-row="c2"]'), { what: 'tag filter applied' });
    assert.ok(d.q('[data-chat-row="c1"]'));

    // Archive toggle shows archived list and back button.
    await d.click(d.q('[data-earlier-archive-toggle]'));
    await d.waitFor(() => d.q('[data-chat-row="c3"]'), { what: 'archived chat shown' });
    assert.match(d.q('[data-earlier-archive-toggle]').textContent, /Back to chats/);
    assert.match(d.q('[data-chat-row="c3"] a').textContent, /a model/);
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
