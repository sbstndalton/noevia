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
  const { AgentsAvailabilityProvider } = await d.ssr('/src/v2/data/agents-availability.tsx');
  const { UnfinishedProvider } = await d.ssr('/src/v2/lib/unfinished.tsx');
  const E = d.React.createElement;
  await d.mount(E(UnfinishedProvider, null, E(WorkspaceProvider, null, E(AgentsAvailabilityProvider, null, E(NextChannelsPage, props)))));
}

test('channels list: honest notice, filter says Nothing with that word, create opens today page, needs/working/waiting marks, no Everything link', async () => {
  const channels = [
    { id: 'ch1', name: 'ops', personaPrompt: 'Server care', createdAt: 1 },
    { id: 'ch2', name: 'build', personaPrompt: '', createdAt: 2 },
    { id: 'ch3', name: 'queue', personaPrompt: '', createdAt: 3 },
  ];
  let failCreate = true;
  const handler = (rel, method, body) => {
    if (rel === '/api/workspace') return { projects: [], freeChats: [] };
    if (rel === '/api/features') return { flags: { agents: true }, features: ['agents'] };
    if (rel === '/api/agents/summary') return { runs: [] };
    if (rel.startsWith('/api/agents/runs')) {
      return {
        runs: [
          { id: 'r1', title: 'Check', channel: 'ops', state: 'needs-input', bucket: 'needs-you', elapsedMs: 1000 },
          { id: 'r2', title: 'Run', channel: 'build', state: 'running', bucket: 'active', elapsedMs: 2000 },
          { id: 'r3', title: 'Wait', channel: 'queue', state: 'queued', bucket: 'active', elapsedMs: 0 },
        ],
      };
    }
    if (rel.startsWith('/api/agents/feed')) return { items: [] };
    if (rel === '/api/channels' && method === 'GET') return { channels };
    if (rel === '/api/channels' && method === 'POST') {
      if (failCreate) return jsonRes({ error: 'Name taken' }, 409);
      const created = { id: 'ch4', name: body.name, personaPrompt: body.personaPrompt || '', createdAt: 4 };
      channels.push(created);
      return { channel: created };
    }
    return undefined;
  };
  await withDom(server, { role: 'admin', hash: '#/agents/more/channels', handler }, async (d) => {
    await mountChannels(d);
    await d.waitFor(() => d.q('[data-next-channel-row="ops"]'), { what: 'ops channel row' });
    assert.equal(d.q('h1.nx-title')?.textContent, 'Channels');
    assert.equal(d.q('p.nx-subtitle')?.textContent, 'The old agents answer here, not Novie.');
    assert.equal(d.q('[data-next-channels-not-yet]'), null);
    assert.equal(d.q('[data-next-channel-row="ops"] a').getAttribute('href'), '#/agents/channels/ops');
    await d.waitFor(() => d.q('[data-next-channel-row="ops"] .nx-mark').getAttribute('data-state') === 'needs', { what: 'needs mark' });
    assert.equal(d.q('[data-next-channel-row="build"] .nx-mark').getAttribute('data-state'), 'working');
    assert.equal(d.q('[data-next-channel-row="queue"] .nx-mark').getAttribute('data-state'), 'waiting');
    assert.doesNotMatch(d.w.document.body.textContent, /Back to Everything/);

    // Filter with no match says Nothing with that word, not No channels yet.
    await d.click(d.q('[data-next-channels-filter-toggle]'));
    await d.setValue(d.q('[data-next-channels-filter]'), 'zzz');
    await d.waitFor(() => d.q('[data-next-channels="empty"]'), { what: 'filtered empty' });
    assert.ok(d.q('[data-next-channels="empty"]').classList.contains('nx-reply'), 'empty state is plain text without a card');
    assert.match(d.q('[data-next-channels="empty"]').textContent, /Nothing with that word\./);
    await d.setValue(d.q('[data-next-channels-filter]'), '');
    await d.waitFor(() => d.q('[data-next-channel-row="ops"]'), { what: 'ops restored' });

    // Refused create shows error and keeps what was typed.
    await d.click(d.q('[data-next-channels-add]'));
    await d.setValue(d.q('[data-next-channels-name]'), 'notes');
    await d.setValue(d.q('[data-next-channels-persona]'), 'Daily summaries');
    await d.click(d.q('[data-next-channels-create]'));
    await d.waitFor(() => d.q('[data-next-channels-form-error]'), { what: 'create refusal error' });
    assert.equal(d.q('[data-next-channels-name]').value, 'notes');
    assert.equal(d.q('[data-next-channels-persona]').value, 'Daily summaries');

    // Create channel succeeds and opens today's channel page (#/agents/channels/<name>).
    failCreate = false;
    await d.click(d.q('[data-next-channels-create]'));
    await d.waitFor(() => d.w.location.hash === '#/agents/channels/notes', { what: 'navigated to created channel' });
  });
});

test('channels list: unreadable runs shows honest line', async () => {
  const handler = (rel) => {
    if (rel === '/api/workspace') return { projects: [], freeChats: [] };
    if (rel === '/api/features') return { flags: { agents: true }, features: ['agents'] };
    if (rel === '/api/agents/summary') return { runs: [] };
    if (rel.startsWith('/api/agents/runs')) return jsonRes({ error: 'down' }, 500);
    if (rel.startsWith('/api/agents/feed')) return { items: [] };
    if (rel === '/api/channels') return { channels: [{ id: 'ch1', name: 'ops', personaPrompt: '', createdAt: 1 }] };
    return undefined;
  };
  await withDom(server, { role: 'admin', hash: '#/agents/more/channels', handler }, async (d) => {
    await mountChannels(d);
    await d.waitFor(() => d.q('[data-next-channels-runs-error]'), { what: 'runs error line' });
    assert.match(d.q('[data-next-channels-runs-error]').textContent, /Can’t tell right now which ones are at work\./);
  });
});

test('channels list: unreadable list shows Can’t tell right now and Try again recovers', async () => {
  let fail = true;
  const handler = (rel) => {
    if (rel === '/api/workspace') return { projects: [], freeChats: [] };
    if (rel === '/api/features') return { flags: { agents: true }, features: ['agents'] };
    if (rel === '/api/agents/summary') return { runs: [] };
    if (rel.startsWith('/api/agents/runs')) return { runs: [] };
    if (rel.startsWith('/api/agents/feed')) return { items: [] };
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

test('channels list: direct slug redirects to today’s page #/agents/channels/<slug>', async () => {
  const handler = (rel) => {
    if (rel === '/api/workspace') return { projects: [], freeChats: [] };
    if (rel === '/api/features') return { flags: { agents: true }, features: ['agents'] };
    if (rel === '/api/agents/summary') return { runs: [] };
    if (rel.startsWith('/api/agents/runs')) return { runs: [] };
    if (rel.startsWith('/api/agents/feed')) return { items: [] };
    if (rel.startsWith('/api/channels')) return { channels: [] };
    return undefined;
  };
  await withDom(server, { role: 'admin', hash: '#/agents/more/channels/ops', handler }, async (d) => {
    await mountChannels(d, { rest: ['ops'] });
    await d.waitFor(() => d.w.location.hash === '#/agents/channels/ops', { what: 'redirected to today channel page' });
  });
});

test('channels list: delete Cancel sends nothing, refusal keeps row, Delete sends once', async () => {
  const deletes = [];
  let failDelete = true;
  const handler = (rel, method) => {
    if (rel === '/api/workspace') return { projects: [], freeChats: [] };
    if (rel === '/api/features') return { flags: { agents: true }, features: ['agents'] };
    if (rel === '/api/agents/summary') return { runs: [] };
    if (rel.startsWith('/api/agents/runs')) return { runs: [] };
    if (rel.startsWith('/api/agents/feed')) return { items: [] };
    if (rel === '/api/channels' && method === 'GET') return { channels: [{ id: 'ch1', name: 'ops', personaPrompt: '', createdAt: 1 }] };
    if (rel === '/api/channels/ch1' && method === 'DELETE') {
      deletes.push(rel);
      return failDelete ? jsonRes({ error: 'Refused' }, 500) : { ok: true };
    }
    return undefined;
  };
  await withDom(server, { role: 'admin', hash: '#/agents/more/channels', handler }, async (d) => {
    await mountChannels(d);
    await d.waitFor(() => d.q('[data-next-channel-row="ops"] [data-row-menu]'), { what: 'channel row menu' });

    const openDeleteDialog = async () => {
      const btn = d.q('[data-next-channel-row="ops"] [data-row-menu]');
      await d.act(async () => { btn.dispatchEvent(new d.w.KeyboardEvent('keydown', { key: 'Enter', bubbles: true, cancelable: true })); });
      await d.waitFor(() => d.q('[data-next-channel-delete="ops"]'), { what: 'delete menu item' });
      await d.click(d.q('[data-next-channel-delete="ops"]'));
      await d.waitFor(() => d.w.document.querySelector('[role="alertdialog"]'), { what: 'delete confirm dialog' });
    };

    // Cancel sends nothing.
    await openDeleteDialog();
    const cancelBtn = [...d.w.document.querySelectorAll('[role="alertdialog"] button')].find((el) => /Cancel/.test(el.textContent));
    await d.click(cancelBtn);
    await d.waitFor(() => !d.w.document.querySelector('[role="alertdialog"]'), { what: 'dialog closed on cancel' });
    assert.equal(deletes.length, 0);
    assert.ok(d.q('[data-next-channel-row="ops"]'));

    // Refused Delete shows error and row stays.
    await openDeleteDialog();
    let confirmBtn = [...d.w.document.querySelectorAll('[role="alertdialog"] button')].find((el) => /Delete/.test(el.textContent));
    await d.click(confirmBtn);
    await d.waitFor(() => d.q('[data-next-channels-form-error]'), { what: 'delete refusal error' });
    assert.equal(deletes.length, 1);
    assert.ok(d.q('[data-next-channel-row="ops"]'));

    // Allowed Delete sends once more.
    failDelete = false;
    await openDeleteDialog();
    confirmBtn = [...d.w.document.querySelectorAll('[role="alertdialog"] button')].find((el) => /Delete/.test(el.textContent));
    await d.click(confirmBtn);
    await d.waitFor(() => deletes.length === 2, { what: 'DELETE sent on retry' });
  });
});

test('channels page: all nine nextMenu locales define every nextMenu.channels key', () => {
  const en = read('src/v2/i18n/nextMenu/en-GB.ts');
  const keys = [...en.matchAll(/^\s*"(nextMenu\.channels\.[^"]+)":/gm)].map((m) => m[1]);
  assert.ok(keys.length >= 10, `expected nextMenu.channels keys, got ${keys.length}`);
  for (const loc of ['de-DE', 'es-ES', 'fr-FR', 'it-IT', 'nb-NO', 'nl-NL', 'pt-BR', 'sv-SE']) {
    const src = read(`src/v2/i18n/nextMenu/${loc}.ts`);
    for (const k of keys) {
      assert.ok(src.includes(`"${k}"`), `${loc} is missing ${k}`);
    }
  }
});
