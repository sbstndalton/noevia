'use strict';
// #1668: the embedding service is settings-driven (the model manager serves a set of models in
// cowork-embed, or nothing when embedding is off). Synthetic model names and stub servers only.
const test = require('node:test');
const assert = require('node:assert/strict');
const http = require('node:http');

const embeddingService = require('../../server/embedding-service.cjs');
const embeddingConfigModule = require('../../server/embedding-config.cjs');
const { createEmbeddingConfig } = embeddingConfigModule;
const { sidecarModelNames, isSidecarModel } = require('../../server/model-system.cjs');
const rag = require('../../server/rag.cjs');

const SVC = 'http://embed:8080';
const NOMIC = { model: 'nomic-embed-text-v1', file: 'nomic-embed-text-v1/nomic-embed-text-v1.Q8_0.gguf' };
const GEMMA = { model: 'embeddinggemma-2', file: 'embeddinggemma-2/embeddinggemma-2-Q8_0.gguf' };

function stub(handler) {
  const seen = [];
  const srv = http.createServer((req, res) => { seen.push(`${req.method} ${req.url}`); handler(req, res); });
  return new Promise((resolve) => srv.listen(0, '127.0.0.1', () => resolve({ seen, url: `http://127.0.0.1:${srv.address().port}`, close: () => { srv.closeAllConnections?.(); srv.close(); } })));
}

/** A fake model manager: GET/PUT /api/v1/embedding-service, GET /api/v1/models. */
function fakeLoader({ models = [NOMIC], loaded = null, installed = [NOMIC, GEMMA], loadOnServe = true } = {}) {
  const state = { models: [...models], previous: [], loaded: loaded || models.map((m) => m.model), puts: [], up: true };
  const body = () => ({ managed: true, container: 'cowork-embed-1', enabled: state.models.length > 0, models: state.models, previous: state.previous,
    running: { reachable: state.models.length > 0, loaded: state.loaded, listed: state.models.map((m) => m.model) } });
  const fetchJson = async (url, init = {}) => {
    if (!state.up) throw new Error('ECONNREFUSED');
    const p = new URL(url).pathname;
    if (p === '/api/v1/embedding-service' && (init.method || 'GET') === 'GET') {
      // The model manager's warm-up releases `previous` once the router has dropped it.
      if (loadOnServe) state.previous = [];
      return { ok: true, status: 200, body: body() };
    }
    if (p === '/api/v1/embedding-service' && init.method === 'PUT') {
      const want = JSON.parse(init.body).models;
      state.puts.push(want.map((m) => m.model));
      state.previous = state.models.filter((m) => !want.some((w) => w.model === m.model));
      state.models = want;
      state.loaded = loadOnServe ? want.map((m) => m.model) : state.loaded.filter((id) => want.some((w) => w.model === id));
      if (!want.length) { state.previous = []; state.loaded = []; }
      return { ok: true, status: 202, body: body() };
    }
    if (p === '/api/v1/models') return { ok: true, status: 200, body: installed.map((m) => ({ modelId: m.model, sections: [m.model], name: m.file.split('/').pop(), file: m.file })) };
    throw new Error(`unexpected ${p}`);
  };
  return { state, fetchJson };
}

const LOADER_ENV = { MODEL_LOADER_URL: 'http://model-loader:8090', EMBEDDING_SERVICE_URL: SVC };

async function installService(loader, env = LOADER_ENV, clock = { t: 0 }) {
  const svc = embeddingService.createEmbeddingService({ env, fetchJson: loader.fetchJson, now: () => clock.t, sleep: async () => { clock.t += 2000; }, log: () => {} });
  embeddingService.install(svc);
  await svc.refresh();
  return svc;
}

test.afterEach(() => { embeddingService.install(null); embeddingConfigModule.install(null); });

// ── identity: a router lists unloaded presets too ─────────────────────────────────────────────

test('servedModels counts only loaded router entries, so an unloaded preset never passes the identity check', async () => {
  const s = await stub((req, res) => {
    res.setHeader('Content-Type', 'application/json');
    res.end(JSON.stringify({ data: [
      { id: 'nomic-embed-text-v1', status: { value: 'loaded' } },
      { id: 'embeddinggemma-2', status: { value: 'unloaded' } },
      { id: 'plain-single-model-server' },
    ] }));
  });
  try {
    const ids = await rag.servedModels({ baseUrl: s.url, model: 'embeddinggemma-2' });
    assert.ok(ids.includes('nomic-embed-text-v1'));
    assert.ok(ids.includes('plain-single-model-server'), 'a single-model server has no status: listed means served');
    assert.ok(!ids.includes('embeddinggemma-2'), 'an unloaded preset is not served');
  } finally { s.close(); }
});

// ── delete protection ─────────────────────────────────────────────────────────────────────────

test('unmanaged service: the env name stays protected (pre-#1668 behaviour)', () => {
  assert.equal(isSidecarModel('nomic-embed-text-v1', { EMBEDDING_MODEL: 'nomic-embed-text-v1' }), true);
});

test('managed service: protection follows the saved set and running state, the env name is only a seed', async () => {
  const loader = fakeLoader({ models: [GEMMA] });
  await installService(loader);
  const env = { EMBEDDING_MODEL: 'nomic-embed-text-v1' };
  assert.equal(isSidecarModel('nomic-embed-text-v1', env), false, 'the env seed no longer pins nomic');
  assert.equal(isSidecarModel('embeddinggemma-2', env), true, 'the model the service serves is protected');
  assert.ok(sidecarModelNames(env).has(GEMMA.file), 'and by file');
});

test('managed service: a model the router still reports loaded is protected even if the set dropped it (#336)', async () => {
  const loader = fakeLoader({ models: [GEMMA], loaded: ['embeddinggemma-2', 'nomic-embed-text-v1'] });
  await installService(loader);
  assert.equal(isSidecarModel('nomic-embed-text-v1', {}), true);
});

test('embedding off: the last embedding model can be deleted', async () => {
  const loader = fakeLoader({ models: [] });
  await installService(loader);
  assert.equal(isSidecarModel('nomic-embed-text-v1', { EMBEDDING_MODEL: 'nomic-embed-text-v1' }), false);
});

test('stale service status fails closed: env names and last known set are protected', async () => {
  const loader = fakeLoader({ models: [GEMMA] });
  const clock = { t: 0 };
  await installService(loader, LOADER_ENV, clock);
  loader.state.up = false;
  clock.t = 60000;
  const env = { EMBEDDING_MODEL: 'nomic-embed-text-v1' };
  assert.equal(isSidecarModel('nomic-embed-text-v1', env), true);
  assert.equal(isSidecarModel('embeddinggemma-2', env), true);
});

test('a configured embedding model on the inference engine (baseUrl null) stays protected while managed', async () => {
  const loader = fakeLoader({ models: [] });
  await installService(loader);
  embeddingConfigModule.install(createEmbeddingConfig({ env: { EMBEDDING_MODEL: 'engine-embed' }, log: () => {} }));
  assert.equal(isSidecarModel('engine-embed', {}), true);
});

// ── a chat load never evicts embeddings ───────────────────────────────────────────────────────

test('a chat model load only ever talks to the chat engine, never to the embedding service', async () => {
  const urls = [];
  const state = { 'chat-a': 'loaded', 'chat-b': 'unloaded' };
  const manager = require('../../server/llamacpp-manager.cjs').createLlamaCppManager({ gate: require('../../server/fixtures/fake-inference-gate.cjs').fakeGate(), baseUrl: 'http://llama:8080', fetchJson: async (url, options = {}) => {
    urls.push(url);
    const route = new URL(url).pathname, body = options.body ? JSON.parse(options.body) : {};
    if (route === '/models') return { ok: true, status: 200, body: { data: Object.entries(state).map(([id, value]) => ({ id, status: { value } })) } };
    if (route === '/models/unload') { state[body.model] = 'unloaded'; return { ok: true, status: 200, body: { success: true } }; }
    if (route === '/models/load') { state[body.model] = 'loaded'; return { ok: true, status: 200, body: { success: true } }; }
    throw Error(`unexpected ${route}`);
  } });
  await manager.load('chat-b');
  assert.ok(urls.length > 0);
  assert.ok(urls.every((u) => u.startsWith('http://llama:8080/')), urls.join(', '));
  assert.ok(!urls.some((u) => u.startsWith(SVC)));
});

// ── Models page overview row ──────────────────────────────────────────────────────────────────


test('addresses with and without /v1 or a trailing slash name the same service', () => {
  const { sameAddress } = require('../../server/embedding-service.cjs');
  assert.equal(sameAddress('http://embed:8080/v1', 'http://embed:8080'), true);
  assert.equal(sameAddress('http://embed:8080/', 'http://embed:8080/v1/'), true);
  assert.equal(sameAddress('http://embed-next:8080/v1', 'http://embed:8080'), false);
  assert.equal(sameAddress(null, 'http://embed:8080'), false);
});
