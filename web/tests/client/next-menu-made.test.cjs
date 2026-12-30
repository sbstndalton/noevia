'use strict';
// Rendered DOM checks for the next front end's What she made page (uses v2-dom-harness.cjs).
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const test = require('node:test');
const { startServer, withDom: dom } = require('./v2-dom-harness.cjs');

const root = path.resolve(__dirname, '../..');
const read = (rel) => fs.readFileSync(path.join(root, rel), 'utf8');

let server;
test.before(async () => { server = await startServer(); });
test.after(async () => { await server.close(); });

/** The message box under the page has the one chat of this account, which asks her door again and again: it ends with the test. */
const withDom = (at, given, fn) => dom(at, given, async (d) => { try { await fn(d); } finally { (await d.ssr('/src/v2/data/novie-tab.ts')).novieTabOf('u1').close(); } });
const jsonRes = (body, status = 200) => new Response(JSON.stringify(body), { status, headers: { 'content-type': 'application/json' } });

async function mountMade(d) {
  (await d.ssr('/src/shared/request-cache.ts')).clearRequestCache();
  const { NextMadePage } = await d.ssr('/src/v2/next/menu/made/index.tsx');
  const { WorkspaceProvider } = await d.ssr('/src/v2/data/workspace.tsx');
  const { AgentsAvailabilityProvider } = await d.ssr('/src/v2/data/agents-availability.tsx');
  const { UnfinishedProvider } = await d.ssr('/src/v2/lib/unfinished.tsx');
  const { AreasProvider } = await d.ssr('/src/v2/data/areas.tsx');
  const E = d.React.createElement;
  await d.mount(E(UnfinishedProvider, null, E(WorkspaceProvider, null, E(AgentsAvailabilityProvider, null, E(AreasProvider, null, E(NextMadePage, null))))));
}

test('made page: notice with Open Chat link; old agents results shown separately; two Spaces picks chosen one; Save turns into Open in Space link', async () => {
  const savedTo = [];
  const handler = (rel, method, body) => {
    if (rel === '/api/workspace') return { projects: [], freeChats: [] };
    if (rel === '/api/features') return { flags: { agents: true, spaces: true }, features: ['agents', 'spaces'] };
    if (rel === '/api/agents/summary') return { runs: [] };
    if (rel === '/api/agents/outputs?limit=24') {
      return {
        outputs: [{ id: 'o1', runId: 'r1', title: 'Morning brief', body: 'All quiet.', points: ['Point one'], createdAt: Date.now() - 60000 }],
      };
    }
    if (rel === '/api/spaces') return { spaces: [{ id: 's1', name: 'Notes' }, { id: 's2', name: 'Garden' }] };
    if (rel.startsWith('/api/spaces/') && rel.endsWith('/pages') && method === 'GET') return { pages: [] };
    if (rel.startsWith('/api/spaces/') && rel.endsWith('/pages') && method === 'POST') {
      savedTo.push(rel);
      return { page: { id: 'pg9', title: body.title, content: body.content, updatedAt: Date.now(), bytes: 20 } };
    }
    return undefined;
  };
  await withDom(server, { role: 'admin', hash: '#/agents/more/made', handler }, async (d) => {
    await mountMade(d);
    await d.waitFor(() => d.q('[data-next-made-output="o1"]'), { what: 'agent result card' });
    assert.match(d.q('[data-next-made-not-yet]').textContent, /^Her files are on her messages in your talk with her\./);
    assert.equal(d.q('[data-next-made-open-chat]').getAttribute('href'), '#/agents');
    assert.match(d.q('[data-next-made-old-agents]').textContent, /From the old agents, not Novie’s/);
    assert.equal(d.q('[data-next-made-inspect="o1"]').getAttribute('href'), '#/agents/tasks/r1');
    assert.equal(d.q('[data-next-made-sandbox]'), null);
    assert.equal(d.q('[data-next-made-limit]'), null);

    await d.waitFor(() => d.q('[data-next-made-space-select]'), { what: 'space picker' });
    await d.act(async () => { const at = d.q('[data-next-made-space-select]'); at.value = 's2'; at.dispatchEvent(new d.w.Event('change', { bubbles: true })); });
    await d.click(d.q('[data-next-made-save="o1"]'));
    await d.waitFor(() => d.q('[data-next-made-open-space="o1"]'), { what: 'Open in Space link' });
    assert.deepEqual(savedTo, ['/api/spaces/s2/pages']);
    const link = d.q('[data-next-made-open-space="o1"]');
    assert.equal(link.tagName, 'A');
    assert.equal(link.getAttribute('href'), '#/spaces/s2/pg9');
    assert.match(link.textContent, /Open in Space/);
    assert.equal(d.q('[data-next-made-save="o1"]'), null);
  });
});

test('made page: 24 results shows newest 24 notice; body is clamped to 3 lines', async () => {
  const outputs = Array.from({ length: 24 }, (_, i) => ({
    id: `o${i}`,
    runId: `r${i}`,
    title: `Brief ${i}`,
    body: 'A long body line that gets clamped.',
    points: [],
    createdAt: Date.now() - i * 1000,
  }));
  const handler = (rel) => {
    if (rel === '/api/workspace') return { projects: [], freeChats: [] };
    if (rel === '/api/features') return { flags: { agents: true }, features: ['agents'] };
    if (rel === '/api/agents/summary') return { runs: [] };
    if (rel === '/api/agents/outputs?limit=24') return { outputs };
    return undefined;
  };
  await withDom(server, { role: 'admin', hash: '#/agents/more/made', handler }, async (d) => {
    await mountMade(d);
    await d.waitFor(() => d.q('[data-next-made-limit]'), { what: 'newest 24 notice' });
    assert.match(d.q('[data-next-made-limit]').textContent, /Only the newest 24 are shown\./);
    assert.ok(d.q('[data-next-made-output="o0"] p').classList.contains('line-clamp-3'));
  });
});

test('made page: old agents off shows unavailable; failed probe shows Can’t tell right now and retries', async () => {
  const offHandler = (rel) => {
    if (rel === '/api/workspace') return { projects: [], freeChats: [] };
    if (rel === '/api/features') return { flags: { agents: false }, features: [] };
    return undefined;
  };
  await withDom(server, { role: 'admin', hash: '#/agents/more/made', handler: offHandler }, async (d) => {
    await mountMade(d);
    await d.waitFor(() => d.q('[data-next-made="unavailable"]'), { what: 'unavailable notice' });
  });

  let probeFail = true;
  const probeHandler = (rel) => {
    if (rel === '/api/workspace') return { projects: [], freeChats: [] };
    if (rel === '/api/features') return { flags: { agents: true }, features: ['agents'] };
    if (rel === '/api/agents/summary') return probeFail ? jsonRes({ error: 'down' }, 500) : { runs: [] };
    if (rel === '/api/agents/outputs?limit=24') return { outputs: [] };
    return undefined;
  };
  await withDom(server, { role: 'admin', hash: '#/agents/more/made', handler: probeHandler }, async (d) => {
    await mountMade(d);
    await d.waitFor(() => d.q('[data-next-made="error"]'), { what: 'probe error' });
    assert.match(d.q('[data-next-made="error"]').textContent, /Can’t tell right now\./);
    probeFail = false;
    await d.click(d.q('[data-next-made-retry]'));
    await d.waitFor(() => !d.q('[data-next-made-old-agents]'), { what: 'the page without the old agents, who made nothing' });
    assert.ok(d.q('[data-next-made-open-chat]'));
  });
});

test('made page: failed outputs read recovers; failed save keeps button; unreadable Spaces shows retry', async () => {
  let outputsFail = true;
  let spacesFail = true;
  let asked = 0; // the first question is only whether there are Spaces at all (data/areas.tsx)
  const handler = (rel, method) => {
    if (rel === '/api/workspace') return { projects: [], freeChats: [] };
    if (rel === '/api/features') return { flags: { agents: true, spaces: true }, features: ['agents', 'spaces'] };
    if (rel === '/api/agents/summary') return { runs: [] };
    if (rel === '/api/agents/outputs?limit=24') {
      return outputsFail
        ? jsonRes({ error: 'down' }, 500)
        : { outputs: [{ id: 'o1', runId: 'r1', title: 'Report', body: 'Done', points: [], createdAt: Date.now() }] };
    }
    if (rel === '/api/spaces') return spacesFail && (asked += 1) > 1 ? jsonRes({ error: 'down' }, 500) : { spaces: [{ id: 's1', name: 'Notes' }] };
    if (rel === '/api/spaces/s1/pages' && method === 'GET') return { pages: [] };
    if (rel === '/api/spaces/s1/pages' && method === 'POST') return jsonRes({ error: 'refused' }, 500);
    return undefined;
  };
  await withDom(server, { role: 'admin', hash: '#/agents/more/made', handler }, async (d) => {
    await mountMade(d);
    await d.waitFor(() => d.q('[data-next-made="error"]'), { what: 'outputs error' });
    await d.waitFor(() => d.q('[data-next-made-spaces-error]'), { what: 'spaces error' });
    assert.match(d.q('[data-next-made-spaces-error]').textContent, /Your Spaces can’t be read right now\./);

    outputsFail = false;
    await d.click(d.q('[data-next-made-retry]'));
    await d.waitFor(() => d.q('[data-next-made-output="o1"]'), { what: 'recovered output' });

    spacesFail = false;
    await d.click(d.q('[data-next-made-spaces-retry]'));
    await d.waitFor(() => d.q('[data-next-made-save="o1"]'), { what: 'Save to Space button after Spaces retry' });

    await d.click(d.q('[data-next-made-save="o1"]'));
    await d.waitFor(() => d.q('[data-next-made-save-error]'), { what: 'save error alert' });
    assert.ok(d.q('[data-next-made-save="o1"]'));
    assert.equal(d.q('[data-next-made-open-space="o1"]'), null);
  });
});

test('made page: all nine nextMenu locales define every nextMenu.made key', () => {
  const en = read('src/v2/i18n/nextMenu/en-GB.ts');
  const keys = [...en.matchAll(/^\s*"(nextMenu\.made\.[^"]+)":/gm)].map((m) => m[1]);
  assert.ok(keys.length >= 10, `expected nextMenu.made keys, got ${keys.length}`);
  for (const loc of ['de-DE', 'es-ES', 'fr-FR', 'it-IT', 'nb-NO', 'nl-NL', 'pt-BR', 'sv-SE']) {
    const src = read(`src/v2/i18n/nextMenu/${loc}.ts`);
    for (const k of keys) {
      assert.ok(src.includes(`"${k}"`), `${loc} is missing ${k}`);
    }
  }
});
