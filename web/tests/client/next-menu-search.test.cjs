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

async function mountSearch(d, props = {}) {
  (await d.ssr('/src/shared/request-cache.ts')).clearRequestCache();
  const { NextSearchPage } = await d.ssr('/src/v2/next/menu/search/index.tsx');
  const { WorkspaceProvider } = await d.ssr('/src/v2/data/workspace.tsx');
  const { ActiveTasksProvider } = await d.ssr('/src/v2/data/active-tasks.tsx');
  const { AgentsAvailabilityProvider } = await d.ssr('/src/v2/data/agents-availability.tsx');
  const { UnfinishedProvider } = await d.ssr('/src/v2/lib/unfinished.tsx');
  const E = d.React.createElement;
  await d.mount(E(UnfinishedProvider, null, E(WorkspaceProvider, null, E(ActiveTasksProvider, null, E(AgentsAvailabilityProvider, null, E(NextSearchPage, props))))));
}

test('search page: Diary-only word finds nothing; Diary as a place is found; no task list adds "her tasks"', async () => {
  const handler = (rel) => {
    if (rel === '/api/workspace') return { projects: [{ id: 'p1', name: 'Garden', files: [{ name: 'notes.md' }], chats: [] }], freeChats: [{ id: 'c1', title: 'Lemon tree', updatedAt: 5, createdAt: 1 }] };
    if (rel === '/api/features') return { flags: { diary: true, chatFraming: true }, features: [] };
    if (rel.startsWith('/api/chats/search')) return { chats: [], truncated: false };
    if (rel.startsWith('/api/projects/search-files')) return { files: [], truncated: false };
    return undefined;
  };
  await withDom(server, { role: 'admin', hash: '#/agents/more/search', handler }, async (d) => {
    await mountSearch(d);
    await d.waitFor(() => d.q('[data-next-search-input]'), { what: 'search input' });
    assert.match(d.q('[data-next-search-not-yet]').textContent, /her tasks/);
    assert.equal(d.q('[data-next-search-input]').getAttribute('placeholder'), 'Talks, tasks, code, what she made, places and settings. Never the Diary.');

    await d.setValue(d.q('[data-next-search-input]'), 'secret-diary-only-token');
    await d.waitFor(() => d.q('[data-next-search-empty]'), { what: 'empty search result' });
    assert.match(d.q('[data-next-search-empty]').textContent, /Nothing with that word\./);

    await d.setValue(d.q('[data-next-search-input]'), 'diary');
    await d.waitFor(() => d.q('[data-next-search-hit="place:diary"]'), { what: 'Diary place hit' });
    assert.equal(d.q('[data-next-search-hit="place:diary"]').textContent.includes('Place'), true);
  });
});

test('search page: failed chat search shows nx-unknown and never Nothing with that word', async () => {
  const handler = (rel) => {
    if (rel === '/api/workspace') return { projects: [], freeChats: [] };
    if (rel === '/api/features') return { flags: {}, features: [] };
    if (rel.startsWith('/api/chats/search')) return jsonRes({ error: 'down' }, 500);
    if (rel.startsWith('/api/projects/search-files')) return { files: [], truncated: false };
    return undefined;
  };
  await withDom(server, { role: 'admin', hash: '#/agents/more/search', handler }, async (d) => {
    await mountSearch(d);
    await d.waitFor(() => d.q('[data-next-search-input]'), { what: 'search input' });
    await d.setValue(d.q('[data-next-search-input]'), 'zznomatch');
    await d.waitFor(() => d.q('[data-next-search-error]'), { what: 'search error' });
    assert.equal(d.q('[data-next-search-empty]'), null);
    assert.match(d.q('[data-next-search-error]').textContent, /Chats could not be searched/);
  });
});

test('search page: matches supplied Novie tasks and omits "her tasks" from notice', async () => {
  const handler = (rel) => {
    if (rel === '/api/workspace') return { projects: [], freeChats: [] };
    if (rel === '/api/features') return { flags: {}, features: [] };
    if (rel.startsWith('/api/chats/search')) return { chats: [], truncated: false };
    if (rel.startsWith('/api/projects/search-files')) return { files: [], truncated: false };
    return undefined;
  };
  const tasks = [{ task: '11111111-1111-4111-8111-111111111111', title: 'Water balcony pots', state: 'working', why: null, round: 1, question: null, choices: [], result: null, cut: false, kept: true, stopping: false, since: 1, updated: 2, can: { reply: true, stop: true, retry: false, done: false } }];
  await withDom(server, { role: 'admin', hash: '#/agents/more/search', handler }, async (d) => {
    await mountSearch(d, { tasks });
    await d.waitFor(() => d.q('[data-next-search-not-yet]'), { what: 'not yet note' });
    assert.doesNotMatch(d.q('[data-next-search-not-yet]').textContent, /her tasks/);
    await d.setValue(d.q('[data-next-search-input]'), 'balcony');
    await d.waitFor(() => d.q('[data-next-search-hit="task:11111111-1111-4111-8111-111111111111"]'), { what: 'task hit' });
  });
});

test('all 9 nextMenu locales define every search key', () => {
  const en = read('src/v2/i18n/nextMenu/en-GB.ts');
  const keys = [...en.matchAll(/"(nextMenu\.search\.[^"]+)":/g)].map((m) => m[1]);
  assert.ok(keys.length >= 20);
  for (const loc of ['de-DE', 'es-ES', 'fr-FR', 'it-IT', 'nb-NO', 'nl-NL', 'pt-BR', 'sv-SE']) {
    const body = read(`src/v2/i18n/nextMenu/${loc}.ts`);
    for (const k of keys) assert.ok(body.includes(`"${k}":`), `${loc} missing ${k}`);
  }
});
