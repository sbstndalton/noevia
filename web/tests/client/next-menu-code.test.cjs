'use strict';
// Rendered DOM checks for the next front end's Code way-in page (uses v2-dom-harness.cjs).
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

async function mountCode(d, props = {}) {
  (await d.ssr('/src/shared/request-cache.ts')).clearRequestCache();
  const { NextCodePage } = await d.ssr('/src/v2/next/menu/code/index.tsx');
  const { WorkspaceProvider } = await d.ssr('/src/v2/data/workspace.tsx');
  const { ActiveTasksProvider } = await d.ssr('/src/v2/data/active-tasks.tsx');
  const { UnfinishedProvider } = await d.ssr('/src/v2/lib/unfinished.tsx');
  const E = d.React.createElement;
  await d.mount(E(UnfinishedProvider, null, E(WorkspaceProvider, null, E(ActiveTasksProvider, null, E(NextCodePage, props)))));
}

test('code page: door on shows same-tab link without ready mark, todayHref link, and waiting count', async () => {
  const handler = (rel) => {
    if (rel === '/api/workspace') return { projects: [], freeChats: [] };
    if (rel === '/api/features') return { flags: { codeHarness: true }, continue: { origin: 'https://code.example' } };
    if (rel === '/api/code/active') {
      return {
        tasks: [{ id: 't1', projectId: 'p1', projectName: 'Alpha', task: 'Fix bug', status: 'waiting_approval', stage: 'approval', updatedAt: 10 }],
        total: 1,
      };
    }
    return undefined;
  };
  await withDom(server, { role: 'admin', hash: '#/code', handler }, async (d) => {
    await mountCode(d, { todayHref: '#/code/today' });
    await d.waitFor(() => d.q('[data-next-code-door="on"]'), { what: 'door on row' });
    await d.waitFor(() => /1 waiting question/.test(d.q('[data-next-code-today]').textContent), { what: 'waiting count' });
    const door = d.q('[data-next-code-door="on"]');
    assert.equal(door.tagName, 'A');
    assert.equal(door.getAttribute('href'), 'https://code.example/_door/start');
    assert.equal(door.getAttribute('target'), null);
    assert.equal(door.querySelector('.nx-mark').getAttribute('data-state'), null);
    const today = d.q('[data-next-code-today]');
    assert.equal(today.tagName, 'A');
    assert.equal(today.getAttribute('href'), '#/code/today');
    assert.equal(today.querySelector('.nx-mark').getAttribute('data-state'), 'needs');
    assert.match(d.q('[data-next-code-lights]').textContent, /Not there yet: the lights of your Code threads\./);
  });
});

test('code page: door off renders plain nx-not-yet with no button or link', async () => {
  const handler = (rel) => {
    if (rel === '/api/workspace') return { projects: [], freeChats: [] };
    if (rel === '/api/features') return { flags: { codeHarness: true } };
    if (rel === '/api/code/active') return { tasks: [], total: 0 };
    return undefined;
  };
  await withDom(server, { role: 'admin', hash: '#/code', handler }, async (d) => {
    await mountCode(d);
    await d.waitFor(() => d.q('[data-next-code-door="off"]'), { what: 'door off row' });
    const off = d.q('[data-next-code-door="off"]');
    assert.ok(off.classList.contains('nx-not-yet'));
    assert.equal(off.querySelector('a, button'), null);
    assert.match(off.textContent, /Open your coding app/);
  });
});

test('code page: failed features read shows Can’t tell right now and Try again recovers; failed tasks read never looks empty', async () => {
  let featuresFail = true;
  const handler = (rel) => {
    if (rel === '/api/workspace') return { projects: [], freeChats: [] };
    if (rel === '/api/features') {
      return featuresFail ? jsonRes({ error: 'down' }, 500) : { flags: { codeHarness: true }, continue: { origin: 'https://code.example' } };
    }
    if (rel === '/api/code/active') return jsonRes({ error: 'down' }, 500);
    return undefined;
  };
  await withDom(server, { role: 'admin', hash: '#/code', handler }, async (d) => {
    await mountCode(d);
    await d.waitFor(() => d.q('[data-next-code-door="error"]'), { what: 'door error' });
    assert.match(d.q('[data-next-code-door="error"]').textContent, /Can’t tell right now\./);
    assert.match(d.q('[data-next-code-today]').textContent, /Can’t tell right now\./);
    assert.equal(d.q('[data-next-code-today] .nx-mark').getAttribute('data-state'), null);

    featuresFail = false;
    await d.click(d.q('[data-next-code-retry]'));
    await d.waitFor(() => d.q('[data-next-code-door="on"]'), { what: 'door recovered' });
    assert.equal(d.q('[data-next-code-door="on"]').getAttribute('href'), 'https://code.example/_door/start');
  });
});

test('code page: loading state has no working data-state mark', async () => {
  let release;
  const handler = (rel) => {
    if (rel === '/api/workspace') return { projects: [], freeChats: [] };
    if (rel === '/api/features') return new Promise((resolve) => { release = () => resolve(jsonRes({ flags: { codeHarness: true } })); });
    if (rel === '/api/code/active') return { tasks: [], total: 0 };
    return undefined;
  };
  await withDom(server, { role: 'admin', hash: '#/code', handler }, async (d) => {
    await mountCode(d);
    await d.waitFor(() => d.q('[data-next-code-door="loading"]'), { what: 'loading row' });
    assert.equal(d.q('[data-next-code-door="loading"] .nx-mark').getAttribute('data-state'), null);
    release();
    await d.waitFor(() => d.q('[data-next-code-door="off"]'), { what: 'loading finishes' });
  });
});

test('code page: non-empty rest renders today CodeSurface directly', async () => {
  const handler = (rel) => {
    if (rel === '/api/workspace') return { projects: [{ id: 'p1', name: 'Alpha', files: [], chats: [] }], freeChats: [] };
    if (rel === '/api/features') return { flags: { codeHarness: true } };
    if (rel === '/api/code/active') return { tasks: [], total: 0 };
    if (rel.startsWith('/api/code/')) return { repositories: [], tasks: [] };
    return undefined;
  };
  await withDom(server, { role: 'admin', hash: '#/code/p1/t1', handler }, async (d) => {
    await mountCode(d, { rest: ['p1', 't1'] });
    await d.waitFor(() => d.q('[data-code-page]'), { what: 'today CodeSurface' });
    assert.equal(d.q('[data-next-page="code"]'), null);
  });
});

test('all 9 nextMenu locales define every code key', () => {
  const en = read('src/v2/i18n/nextMenu/en-GB.ts');
  const keys = [...en.matchAll(/"(nextMenu\.code\.[^"]+)":/g)].map((m) => m[1]);
  assert.ok(keys.length >= 10);
  for (const loc of ['de-DE', 'es-ES', 'fr-FR', 'it-IT', 'nb-NO', 'nl-NL', 'pt-BR', 'sv-SE']) {
    const body = read(`src/v2/i18n/nextMenu/${loc}.ts`);
    for (const k of keys) assert.ok(body.includes(`"${k}":`), `${loc} missing ${k}`);
  }
});
