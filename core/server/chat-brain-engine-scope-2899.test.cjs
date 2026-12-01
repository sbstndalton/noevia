'use strict';
// #2899: the chat brain builder runs from the front's loopback call (POST /internal/chat-mirror/brain), which is answered before
// the request scope opens. The registry over the workspace's providers (index.cjs arrayProxy) throws there, so every build ended as
// brain.fallback reason 'error' and never reached the engine. The builder now reads the default row from a registry that needs no scope.
const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const { AsyncLocalStorage } = require('node:async_hooks');
const { createProviderRegistry } = require('./providers.cjs');
const { createEngineCompletion } = require('./framing-reasoner.cjs');
const { createBrainBuilder } = require('./chat-brain.cjs');

const ROW = { id: 'default', label: 'Local', baseUrl: 'http://engine:8080', apiKey: 'local', shared: true };
const BRAIN = JSON.stringify({ brain_schema: 1, summary: 'Planning a synthetic garden shed.', decisions: ['Use untreated timber'], facts: ['The plot is 3 by 4 metres'], open_questions: ['Is a permit needed?'], entities: ['Garden shed'] });

// The same shape index.cjs builds: an array index that reads the request's workspace and throws without one.
function scopedRegistry() {
  const scope = new AsyncLocalStorage();
  const providers = new Proxy([], {
    get(_t, prop) { const ws = scope.getStore()?.workspace; if (!ws) throw new Error('authenticated workspace context required'); return ws.providers[prop]; },
  });
  return { scope, registry: createProviderRegistry({ PROVIDERS: providers, DEFAULT_PROVIDER_ID: 'default' }) };
}

const history = [{ role: 'user', content: 'Plan a shed.' }, { role: 'assistant', content: 'Start with the base.' }];
const fakeFetch = (calls) => async (url) => { calls.push(url); return { ok: true, headers: new Map(), json: async () => ({ choices: [{ message: { content: BRAIN } }] }), text: async () => JSON.stringify({ choices: [{ message: { content: BRAIN } }] }), body: null }; };

test('a registry over the workspace throws outside a request scope (the fault the builder had)', async () => {
  const { registry } = scopedRegistry();
  const complete = createEngineCompletion({ getProvider: registry.getProvider, providerHeaders: registry.providerHeaders, providerId: 'default', fetch: fakeFetch([]) });
  await assert.rejects(() => complete({ model: 'm', messages: [], schema: {} }), /workspace context required/);
});

test('index.cjs builds the brain builder\'s engine read over the default row alone, not over the request-scoped registry', () => {
  const src = fs.readFileSync(path.join(__dirname, 'index.cjs'), 'utf8');
  const builder = src.slice(src.indexOf('chatBrainLib.createBrainBuilder({'));
  const complete = builder.slice(0, builder.indexOf('admit:')).match(/complete: .*/)[0];
  assert.match(complete, /getProvider: engineRegistry\.getProvider/);
  assert.match(complete, /providerHeaders: engineRegistry\.providerHeaders/);
  assert.match(src, /const engineRegistry = require\('\.\/providers\.cjs'\)\.createProviderRegistry\(\{ PROVIDERS: \[\{ \.\.\.DEFAULT_PROVIDER_ROW \}\], DEFAULT_PROVIDER_ID \}\);/);
  assert.match(src, /createWorkspaceStore\(DATA_DIR, DEFAULT_PROVIDER_ROW, /, 'the workspace store and the engine registry read the one default row');
});

test('a fixed-row registry answers the engine read with no scope, so the builder reaches the engine', async () => {
  const registry = createProviderRegistry({ PROVIDERS: [{ ...ROW }], DEFAULT_PROVIDER_ID: 'default' });
  assert.equal(registry.getProvider('default').baseUrl, 'http://engine:8080');
  assert.equal(registry.getProvider('lemonade').id, 'default');
  const calls = [];
  const complete = createEngineCompletion({ getProvider: registry.getProvider, providerHeaders: registry.providerHeaders, providerId: 'default', fetch: fakeFetch(calls) });
  const builder = createBrainBuilder({ enabled: () => true, model: () => 'm', complete, admit: async () => null });
  const r = await builder.build({ chat: { id: 'c1', title: 'Shed' }, history });
  assert.equal(r.ok, true, JSON.stringify(r));
  assert.deepEqual(calls, ['http://engine:8080/v1/chat/completions']);
});

test('the builder with the scoped registry falls back with reason error and makes no engine call (before the fix)', async () => {
  const { registry } = scopedRegistry();
  const calls = [];
  const logs = [];
  const complete = createEngineCompletion({ getProvider: registry.getProvider, providerHeaders: registry.providerHeaders, providerId: 'default', fetch: fakeFetch(calls) });
  const builder = createBrainBuilder({ enabled: () => true, model: () => 'm', complete, admit: async () => null, log: (e) => logs.push(e) });
  const r = await builder.build({ chat: { id: 'c1', title: 'Shed' }, history });
  assert.deepEqual(r, { ok: false, reason: 'error' });
  assert.deepEqual(calls, []);
  assert.equal(logs[0].reason, 'error');
});
