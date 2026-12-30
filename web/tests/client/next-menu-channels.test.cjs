'use strict';
// Rendered DOM checks for the next front end's Channels page (uses v2-dom-harness.cjs).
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

async function mountChannels(d, props = {}) {
  (await d.ssr('/src/shared/request-cache.ts')).clearRequestCache();
  const { NextChannelsPage } = await d.ssr('/src/v2/next/menu/channels/index.tsx');
  const { WorkspaceProvider } = await d.ssr('/src/v2/data/workspace.tsx');
  const { ActiveTasksProvider } = await d.ssr('/src/v2/data/active-tasks.tsx');
  const { AgentsAvailabilityProvider } = await d.ssr('/src/v2/data/agents-availability.tsx');
  const { UnfinishedProvider } = await d.ssr('/src/v2/lib/unfinished.tsx');
  const E = d.React.createElement;
  await d.mount(E(UnfinishedProvider, null, E(WorkspaceProvider, null, E(ActiveTasksProvider, null, E(AgentsAvailabilityProvider, null, E(NextChannelsPage, props))))));
}

test('channels list: honest notice, filter channels, create channel, no Everything link', async () => {
  const channels = [{ id: 'ch1', name: 'ops', personaPrompt: 'Server care', createdAt: 1 }];
  const handler = (rel, method, body) => {
    if (rel === '/api/workspace') return { projects: [], freeChats: [] };
    if (rel === '/api/features') return { flags: { agents: true }, features: ['agents'] };
    if (rel === '/api/agents/summary') return { runs: [] };
    if (rel === '/api/agents/runs') return { runs: [] };
    if (rel === '/api/agents/feed') return { items: [] };
    if (rel === '/api/code/active') return { tasks: [], total: 0 };
    if (rel === '/api/channels' && method === 'GET') return { channels };
    if (rel === '/api/channels' && method === 'POST') {
      const created = { id: 'ch2', name: body.name, personaPrompt: body.personaPrompt || '', createdAt: 2 };
      channels.push(created);
      return { channel: created };
    }
    return undefined;
  };
  await withDom(server, { role: 'admin', hash: '#/agents/more/channels', handler }, async (d) => {
    await mountChannels(d);
    await d.waitFor(() => d.q('[data-next-channel-row="ops"]'), { what: 'ops channel row' });
    assert.match(d.q('[data-next-channels-not-yet]').textContent, /The old agents answer here, not Novie\. Not there yet: channels with Novie\./);
    assert.equal(d.q('[data-next-channel-row="ops"] a').getAttribute('href'), '#/agents/more/channels/ops');
    assert.equal(d.q('[data-next-channel-row="ops"] .nx-mark').getAttribute('data-state'), null);
    assert.doesNotMatch(d.w.document.body.textContent, /Back to Everything/);

    // Filter channels
    await d.click(d.q('[data-next-channels-filter-toggle]'));
    await d.setValue(d.q('[data-next-channels-filter]'), 'zzz');
    await d.waitFor(() => d.q('[data-next-channels="empty"]'), { what: 'filtered empty' });
    await d.setValue(d.q('[data-next-channels-filter]'), '');
    await d.waitFor(() => d.q('[data-next-channel-row="ops"]'), { what: 'ops restored' });

    // Create channel
    await d.click(d.q('[data-next-channels-add]'));
    await d.setValue(d.q('[data-next-channels-name]'), 'notes');
    await d.setValue(d.q('[data-next-channels-persona]'), 'Daily summaries');
    await d.click(d.q('[data-next-channels-create]'));
    await d.waitFor(() => d.w.location.hash === '#/agents/more/channels/notes', { what: 'navigated to created channel' });
  });
});

test('channels list: error shows Can’t tell right now and Try again recovers', async () => {
  let fail = true;
  const handler = (rel) => {
    if (rel === '/api/workspace') return { projects: [], freeChats: [] };
    if (rel === '/api/features') return { flags: { agents: true }, features: ['agents'] };
    if (rel === '/api/agents/summary') return { runs: [] };
    if (rel === '/api/agents/runs') return { runs: [] };
    if (rel === '/api/agents/feed') return { items: [] };
    if (rel === '/api/code/active') return { tasks: [], total: 0 };
    if (rel === '/api/channels') return fail ? jsonRes({ error: 'down' }, 500) : { channels: [{ id: 'ch1', name: 'ops', personaPrompt: '', createdAt: 1 }] };
    return undefined;
  };
  await withDom(server, { role: 'admin', hash: '#/agents/more/channels', handler }, async (d) => {
    await mountChannels(d);
    await d.waitFor(() => d.q('[data-next-channels="error"]'), { what: 'channels error' });
    assert.match(d.q('[data-next-channels="error"]').textContent, /Can’t tell right now\./);
    assert.equal(d.q('[data-next-channels="empty"]'), null);
    fail = false;
    await d.click(d.q('[data-next-channels-retry]'));
    await d.waitFor(() => d.q('[data-next-channel-row="ops"]'), { what: 'recovered channel row' });
  });
});

test('single channel view: not-found shows Back to channels; valid channel mounts EverythingFeed', async () => {
  const handler = (rel) => {
    if (rel === '/api/workspace') return { projects: [], freeChats: [] };
    if (rel === '/api/features') return { flags: { agents: true }, features: ['agents'] };
    if (rel === '/api/agents/summary') return { runs: [] };
    if (rel.startsWith('/api/agents/runs')) return { runs: [] };
    if (rel.startsWith('/api/agents/feed')) return { items: [] };
    if (rel.startsWith('/api/channels')) return { channels: [{ id: 'ch1', name: 'ops', personaPrompt: 'Server care', createdAt: 1 }] };
    if (rel === '/api/code/active') return { tasks: [], total: 0 };
    return undefined;
  };
  await withDom(server, { role: 'admin', hash: '#/agents/more/channels/missing', handler }, async (d) => {
    await mountChannels(d, { rest: ['missing'] });
    await d.waitFor(() => d.q('[data-next-channels="not-found"]'), { what: 'not found state' });
    assert.equal(d.q('[data-next-channels-back]').getAttribute('href'), '#/agents/more/channels');
  });

  await withDom(server, { role: 'admin', hash: '#/agents/more/channels/ops', handler }, async (d) => {
    await mountChannels(d, { rest: ['ops'] });
    await d.waitFor(() => d.q('[data-next-channel-open="ops"]'), { what: 'channel view opened' });
    assert.equal(d.q('[data-next-channels-back]').getAttribute('href'), '#/agents/more/channels');
    assert.match(d.q('[data-next-channels-not-yet]').textContent, /The old agents answer here, not Novie\./);
  });
});

test('channels page: all nine nextMenu locales define every nextMenu.channels key', () => {
  const en = read('src/v2/i18n/nextMenu/en-GB.ts');
  const keys = [...en.matchAll(/^\s*"(nextMenu\.channels\.[^"]+)":/gm)].map((m) => m[1]);
  assert.ok(keys.length >= 9, `expected nextMenu.channels keys, got ${keys.length}`);
  for (const loc of ['de-DE', 'es-ES', 'fr-FR', 'it-IT', 'nb-NO', 'nl-NL', 'pt-BR', 'sv-SE']) {
    const src = read(`src/v2/i18n/nextMenu/${loc}.ts`);
    for (const k of keys) {
      assert.ok(src.includes(`"${k}"`), `${loc} is missing ${k}`);
    }
  }
});
