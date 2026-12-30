'use strict';
// Rendered DOM checks for the next front end's What she made page (uses v2-dom-harness.cjs).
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

async function mountMade(d, props = {}) {
  (await d.ssr('/src/shared/request-cache.ts')).clearRequestCache();
  const { NextMadePage } = await d.ssr('/src/v2/next/menu/made/index.tsx');
  const { WorkspaceProvider } = await d.ssr('/src/v2/data/workspace.tsx');
  const { ActiveTasksProvider } = await d.ssr('/src/v2/data/active-tasks.tsx');
  const { AgentsAvailabilityProvider } = await d.ssr('/src/v2/data/agents-availability.tsx');
  const { UnfinishedProvider } = await d.ssr('/src/v2/lib/unfinished.tsx');
  const E = d.React.createElement;
  await d.mount(E(UnfinishedProvider, null, E(WorkspaceProvider, null, E(ActiveTasksProvider, null, E(AgentsAvailabilityProvider, null, E(NextMadePage, props))))));
}

test('made page: notice with Open Chat link; old agents outputs shown separately with Inspect run, Download and Save to Space', async () => {
  const createdPages = [];
  const handler = (rel, method, body) => {
    if (rel === '/api/workspace') return { projects: [], freeChats: [] };
    if (rel === '/api/features') return { flags: { agents: true, spaces: true }, features: ['agents', 'spaces'] };
    if (rel === '/api/agents/summary') return { runs: [] };
    if (rel === '/api/agents/outputs?limit=24') {
      return {
        outputs: [{ id: 'o1', runId: 'r1', title: 'Morning brief', body: 'All quiet.', points: ['Point one'], createdAt: Date.now() - 60000 }],
      };
    }
    if (rel === '/api/code/active') return { tasks: [], total: 0 };
    if (rel === '/api/spaces') return { spaces: [{ id: 's1', name: 'Notes' }] };
    if (rel === '/api/spaces/s1/pages' && method === 'GET') return { pages: [] };
    if (rel === '/api/spaces/s1/pages' && method === 'POST') {
      createdPages.push(body);
      return { page: { id: 'pg1', title: body.title, content: body.content, updatedAt: Date.now(), bytes: 20 } };
    }
    return undefined;
  };
  await withDom(server, { role: 'admin', hash: '#/agents/more/made', handler }, async (d) => {
    await mountMade(d);
    await d.waitFor(() => d.q('[data-next-made-output="o1"]'), { what: 'agent output card' });
    assert.match(d.q('[data-next-made-not-yet]').textContent, /Not there yet: a list of everything Novie made\. Her files are on her messages in Chat\./);
    assert.equal(d.q('[data-next-made-open-chat]').getAttribute('href'), '#/agents');
    assert.match(d.q('[data-next-made-old-agents]').textContent, /From the old agents, not Novie’s/);
    assert.equal(d.q('[data-next-made-inspect="o1"]').getAttribute('href'), '#/agents/tasks/r1');
    assert.ok(d.q('[data-next-made-download="o1"]'));

    await d.waitFor(() => d.q('[data-next-made-save="o1"]'), { what: 'Save to Space button' });
    await d.click(d.q('[data-next-made-save="o1"]'));
    await d.waitFor(() => /Saved to Space/.test(d.q('[data-next-made-save="o1"]').textContent), { what: 'Saved to Space label' });
    assert.equal(createdPages.length, 1);
  });
});

test('made page: error with Try again recovery never looks empty', async () => {
  let fail = true;
  const handler = (rel) => {
    if (rel === '/api/workspace') return { projects: [], freeChats: [] };
    if (rel === '/api/features') return { flags: { agents: true }, features: ['agents'] };
    if (rel === '/api/agents/summary') return { runs: [] };
    if (rel === '/api/code/active') return { tasks: [], total: 0 };
    if (rel === '/api/agents/outputs?limit=24') {
      return fail ? jsonRes({ error: 'down' }, 500) : { outputs: [] };
    }
    return undefined;
  };
  await withDom(server, { role: 'admin', hash: '#/agents/more/made', handler }, async (d) => {
    await mountMade(d);
    await d.waitFor(() => d.q('[data-next-made="error"]'), { what: 'outputs error' });
    assert.match(d.q('[data-next-made="error"]').textContent, /Can’t tell right now\./);
    assert.equal(d.q('[data-next-made="empty"]'), null);
    fail = false;
    await d.click(d.q('[data-next-made-retry]'));
    await d.waitFor(() => d.q('[data-next-made="empty"]'), { what: 'empty state after retry' });
  });
});

test('made page: failed sandbox tasks read shows Can’t tell right now instead of looking empty', async () => {
  const handler = (rel) => {
    if (rel === '/api/workspace') return { projects: [], freeChats: [] };
    if (rel === '/api/features') return { flags: { agents: true }, features: ['agents'] };
    if (rel === '/api/agents/summary') return { runs: [] };
    if (rel === '/api/agents/outputs?limit=24') return { outputs: [] };
    if (rel === '/api/code/active') return jsonRes({ error: 'down' }, 500);
    return undefined;
  };
  await withDom(server, { role: 'admin', hash: '#/agents/more/made', handler }, async (d) => {
    await mountMade(d);
    await d.waitFor(() => d.q('[data-next-made-sandbox-error]'), { what: 'sandbox error' });
    assert.match(d.q('[data-next-made-sandbox-error]').textContent, /Can’t tell right now\./);
    assert.equal(d.q('[data-next-made="empty"]'), null);
  });
});

test('made page: all nine nextMenu locales define every nextMenu.made key', () => {
  const en = read('src/v2/i18n/nextMenu/en-GB.ts');
  const keys = [...en.matchAll(/^\s*"(nextMenu\.made\.[^"]+)":/gm)].map((m) => m[1]);
  assert.ok(keys.length >= 9, `expected nextMenu.made keys, got ${keys.length}`);
  for (const loc of ['de-DE', 'es-ES', 'fr-FR', 'it-IT', 'nb-NO', 'nl-NL', 'pt-BR', 'sv-SE']) {
    const src = read(`src/v2/i18n/nextMenu/${loc}.ts`);
    for (const k of keys) {
      assert.ok(src.includes(`"${k}"`), `${loc} is missing ${k}`);
    }
  }
});
