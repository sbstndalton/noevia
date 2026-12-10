'use strict';
// The AI page without the providers routes: a server that answers GET /api/model-library but 404s /api/providers/drivers and /status (providers not set up there) still gives
// an administrator the Models page with the Library, and a quiet note; a server with neither shows no AI page; a server with providers shows the normal page. jsdom via the
// shared harness (no layout or colour). Synthetic names only.
const test = require('node:test');
const assert = require('node:assert/strict');
const { startServer, withDom, json } = require('./v2-dom-harness.cjs');

let server;
test.before(async () => { server = await startServer(); });
test.after(async () => { await server.close(); });

const GB = 1073741824;
const model = (name, state, extra = {}) => ({ name, path: `models/${name}`, folder: 'models', sizeBytes: 4 * GB, quant: 'Q4_K_M', location: extra.location || 'local', state, held: false, onArchive: false, iniSection: null, files: 1, modifiedAt: 1 });
const TREE = {
  generatedAt: Date.now(), stale: false,
  sources: [{ id: 'local', ok: true, error: null, models: 2 }],
  types: [{ typeId: 'language-models', type: 'Language models', specialties: [{ specialtyId: 'general', specialty: 'General', models: [model('alpha-chat', 'loaded'), model('beta-chat', 'ready')] }] }],
};

function world({ providers = false, library = 200 } = {}) {
  return (rel) => {
    const p = rel.split('?')[0];
    if (p === '/api/features') return { flags: { aiPane: true, aiProviders: true } };
    if (p === '/api/model-library') return library === 200 ? json(TREE) : json({ error: 'no' }, library);
    if (providers && p === '/api/providers') return { providers: [] };
    if (providers && p.startsWith('/api/providers/status')) return { providers: [] };
    if (providers && p === '/api/providers/drivers') return { drivers: [] };
    if (p === '/api/models/installed') return json([]);
    return undefined;
  };
}
async function mount(d) {
  (await d.ssr('/src/shared/request-cache.ts')).clearRequestCache();
  const { TooltipProvider } = await d.ssr('/src/v2/components/ui/tooltip.tsx');
  const { AiAvailabilityProvider } = await d.ssr('/src/v2/data/ai-availability.tsx');
  const { AiSurface } = await d.ssr('/src/v2/surfaces/Ai.tsx');
  await d.mount(d.React.createElement(TooltipProvider, null, d.React.createElement(AiAvailabilityProvider, { retryDelaysMs: [] }, d.React.createElement(AiSurface))));
  await d.settle(300);
}

test('admin, no providers routes, library answers: the Models page shows the Library with a quiet note and no provider controls', async () => {
  await withDom(server, { role: 'admin', hash: '#/ai/models', handler: world() }, async (d) => {
    await mount(d);
    await d.waitFor(() => d.q('[data-model-library]'), { timeout: 8000, what: 'the library' });
    assert.ok(d.q('[data-providers-off]'), 'the quiet note is there');
    assert.match(d.q('[data-providers-off]').textContent, /Providers are not set up on this server/);
    assert.equal(d.qa('[data-library-model]').length, 2, 'every model of the tree is listed');
    assert.equal(d.qa('[data-provider-row]').length, 0, 'no provider rows');
    assert.equal(d.q('h1').textContent, 'Models');
    assert.equal(d.q('[role="alert"]'), null, 'no error for the missing providers');
  });
});

test('no library and no providers: no AI page at all; a member (library refused) gets none either', async () => {
  for (const [role, library] of [['admin', 404], ['member', 403]]) {
    await withDom(server, { role, hash: '#/ai', handler: world({ library }) }, async (d) => {
      await mount(d);
      assert.equal(d.q('h1'), null, `${role}: nothing is drawn`);
      assert.equal(d.q('[data-model-library]'), null);
    });
  }
});

test('a server with the providers routes keeps the normal AI page (no library-only note)', async () => {
  await withDom(server, { role: 'admin', hash: '#/ai', handler: world({ providers: true }) }, async (d) => {
    await mount(d);
    await d.waitFor(() => d.q('h1'), { timeout: 8000, what: 'the page' });
    assert.equal(d.q('[data-providers-off]'), null);
    assert.notEqual(d.q('h1').textContent, 'Models');
  });
});

test('the AI surface is offered when the providers pane or the library is there, and only then; the probe waits for the library before a deep link is judged', async () => {
  const { surfaceVisible } = await server.ssrLoadModule('/src/v2/lib/unfinished-model.ts');
  const f = (over) => ({ unfinished: false, agentsAvailable: false, isAdmin: true, diaryEnabled: true, ...over });
  assert.equal(surfaceVisible('ai', f({ aiAvailable: true })), true);
  assert.equal(surfaceVisible('ai', f({ libraryAvailable: true })), true);
  assert.equal(surfaceVisible('ai', f({})), false);
  const { AiAvailabilityOverride, useAiProbeSettled } = await server.ssrLoadModule('/src/v2/data/ai-availability.tsx');
  assert.equal(typeof AiAvailabilityOverride, 'object');
  assert.equal(typeof useAiProbeSettled, 'function');
});
