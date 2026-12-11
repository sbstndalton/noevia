'use strict';
// System-model guards on the delete and autotune paths, and client-safe error messages.
// Synthetic fakes only: no model server, no model runs.
const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs'), os = require('node:os'), path = require('node:path');
const { Readable } = require('node:stream');
const { createModelRoutes } = require('../../server/routes/models.cjs');
const modelSystem = require('../../server/model-system.cjs');

// The system-one model is marked by its role in models.roles.json, never by its name or file (owner order 2026-12-01).
const SYSTEM_KEY = 'files/syn-system-one.gguf';
const SCAN = { models: [{ key: SYSTEM_KEY, modelId: 'syn-system-one', sections: [] }, { key: 'files/other.gguf', modelId: 'other', sections: [] }] };
test.beforeEach(() => { modelSystem.useRolesBeside(null); modelSystem.rememberSectionRoles(JSON.stringify({ 'syn-system-one': 'system-routing', 'router-a': 'system-routing' })); });
test.afterEach(() => { modelSystem.useRolesBeside(null); modelSystem.rememberSectionRoles(''); });

function routes({ manager = {}, loader = async () => ({ ok: true, status: 200, body: SCAN }) } = {}) {
  const sent = [], fetched = [], scan = new Map();
  const modelManager = { enabled: true, kind: 'llamacpp', capabilities: {}, deleteModel: async () => ({ ok: true }), unload: async () => ({ ok: true }), ...manager };
  const handle = createModelRoutes({
    json: (res, status, body) => { sent.push({ status, body }); },
    readBody: async (req) => { let s = ''; for await (const c of req) s += c; return s; },
    readJson: async (req) => { let s = ''; for await (const c of req) s += c; return s ? JSON.parse(s) : {}; },
    fetchJson: async (url, init) => { fetched.push({ url, method: init.method }); return loader(url, init); },
    env: { MODEL_LOADER_URL: 'http://loader.invalid' }, modelManager,
    getProvider: () => ({}), providerHeaders: () => ({}), DEFAULT_PROVIDER_ID: 'default',
    createVisionProbe: () => async () => ({ supported: true }),
    missingRoles: () => null, currentWorkspace: () => ({ userId: 'u1' }),
    service: { modelScanCache: scan, refreshModelScan: () => {}, autoRoles: () => null, setAutoRoles: () => {}, ensureRolesLoaded: () => {},
      servedCatalogue: async () => [], modelsInstalled: async () => { throw Error('ENOENT /secret/path/models.ini'); }, deriveUserModelName: c => c,
      lastLoadedModel: () => null, clearLastLoadedModel: () => {}, forgetModelState: async () => {}, clearRoleReferences: () => [] },
  });
  const call = (method, p, body) => {
    const req = Readable.from(body === undefined ? [] : [Buffer.from(JSON.stringify(body))]);
    req.method = method;
    return handle(req, { setHeader() {} }, { path: p, authn: { user: { id: 'u1', role: 'admin' } }, url: new URL('http://localhost' + p) });
  };
  return { call, sent, fetched, scan };
}

test('model-manager delete of the system-one model is refused even when the scan cache was just cleared', async () => {
  const f = routes();
  await f.call('POST', '/api/models/unload', { name: 'x' }); // any /api/models write clears the cache
  assert.equal(f.scan.size, 0);
  await f.call('POST', '/api/model-manager/models/delete', { models: [SYSTEM_KEY] });
  assert.deepEqual(f.sent.pop(), { status: 400, body: { error: 'System routing model — not deleted', errorId: 'systemModel', service: 'decision' } });
  assert.deepEqual(f.fetched.map(x => x.method), ['GET'], 'scanned first, never forwarded the delete');
});

test('model-manager delete refuses with 409 when the scan cannot be read', async () => {
  const f = routes({ loader: async () => null });
  await f.call('POST', '/api/model-manager/models/delete', { models: [SYSTEM_KEY] });
  assert.equal(f.sent.pop().status, 409);
  assert.equal(f.fetched.length, 1);
});

test('model-manager delete of a non-system file still goes through after a fresh scan', async () => {
  const f = routes();
  await f.call('POST', '/api/model-manager/models/delete', { models: ['files/other.gguf'] });
  assert.equal(f.sent.pop().status, 200);
  assert.deepEqual(f.fetched.map(x => x.method), ['GET', 'POST']);
});

test('/api/models/delete refuses the router entry with the system routing role; a file name decides nothing', async () => {
  let deleted = 0;
  const f = routes({ manager: {
    request: async () => ({ ok: true, body: { data: [{ id: 'router-a', status: { args: ['--model', '/models/syn-a.gguf'] } }, { id: 'plain', status: { args: ['-m', '/models/laya_multilingual_f16.gguf'] } }] } }),
    deleteModel: async () => { deleted++; return { ok: true }; },
  } });
  await f.call('POST', '/api/models/delete', { name: 'router-a' });
  assert.deepEqual(f.sent.pop(), { status: 400, body: { error: 'System routing model — not deleted', errorId: 'systemModel', service: 'decision' } });
  await f.call('POST', '/api/models/delete', { name: 'plain' });
  assert.equal(f.sent.pop().status, 200, 'a former routing model file name without a role is an ordinary model');
  assert.equal(deleted, 1);
});

test('/api/models/delete refuses with 409 when the router listing is unavailable', async () => {
  const f = routes({ manager: { request: async () => { throw Error('down'); } } });
  await f.call('POST', '/api/models/delete', { name: 'router-b' });
  assert.equal(f.sent.pop().status, 409);
});

test('internal error text is not sent to the client', async (t) => {
  t.mock.method(console, 'error', () => {});
  const f = routes({ manager: { reloadPresets: async () => { throw Error('EACCES /secret/models.ini'); } } });
  // The preset reload's POST is the Rust front's (#2210; its fixed sentence for a failed reload is asserted in
  // noevia-rs tests/model_reload.rs): a POST that reaches this route does not run the manager at all.
  await f.call('POST', '/api/models/presets/reload', {});
  assert.deepEqual(f.sent.pop(), { status: 405, body: { error: 'Method not allowed' } });
});

// #2352: the assignments port moved these two out of this router; the signature must not keep them.
test("createModelRoutes no longer declares the dead servedEmbeddingModels and decisionSettings parameters", () => {
  const head = String(createModelRoutes).split(') {')[0];
  assert.doesNotMatch(head, /servedEmbeddingModels|decisionSettings/);
});
