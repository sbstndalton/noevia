'use strict';
// Engine > Live "Right now": what each model is doing, from the `activity` list on GET /api/engine/devices, and the motion that goes with it.
// Rendered in jsdom (v2-dom-harness.cjs; no layout and no real animation: motion is asserted by what is marked to move). Synthetic names only.
// Rule under test: nothing moves unless the server said a model is working AND the reading is current; missing data is said in words.
const test = require('node:test');
const assert = require('node:assert/strict');
const { startServer, withDom, json } = require('./v2-dom-harness.cjs');

let server;
test.before(async () => { server = await startServer(); });
test.after(async () => { await server.close(); });

const GIB = 1073741824;
const LONG = 600_000;
const MODELS = () => [{ name: 'synth-chat-big', sizeGB: 17.1, loaded: true, labels: [], maxContext: 131072, suggested: false, source: 'cache' }];
const busy = (state, tokensPerSecond = null) => [{ model: 'synth-chat-big', machineId: 'local', state, tokensPerSecond }];
const reading = (activity, ageSec = 1) => ({
  measuredAt: new Date(Date.now() - ageSec * 1000).toISOString(),
  ...(activity === undefined ? {} : { activity }),
  machines: [{ machineId: 'local', name: 'Local engine', kind: 'engine', source: 'local', reason: null, devices: [
    { id: 'gpu0', kind: 'gpu', name: 'Synthetic GPU', memTotalBytes: 16 * GIB, memUsedBytes: 8 * GIB, sharesMemoryWith: null, utilPct: 73 },
    { id: 'cpu', kind: 'cpu', name: 'CPU', utilPct: 12 },
  ] }],
});
const PLACEMENT = { version: 'pl-1', models: [{ model: 'synth-chat-big', machineId: 'local', parts: [{ deviceId: 'gpu0', weightsBytes: 5 * GIB, kvBytes: GIB, computeBytes: 0 }], source: 'measured' }] };

function handler(devices) {
  return (rel) => {
    const p = rel.split('?')[0];
    if (p === '/api/engine/devices') { const v = devices(); return v === null ? json({ error: 'not_found' }, 404) : v; }
    if (p === '/api/engine/placement') return PLACEMENT;
    if (p === '/api/features') return { flags: { engineView: true, enginePlacementApply: false } };
    if (p === '/api/stats') return { up: true, tokensPerSecond: 41.2, requestCount: 7 };
    if (p === '/api/models/machines') return { machines: [{ id: 'local', builtIn: true, name: null, address: null, services: [] }], services: [], health: { services: {}, machines: { local: 'up' } } };
    if (p === '/api/models/assignments') return { admin: true, services: [] };
    return undefined;
  };
}
async function mount(d, intervals = {}) {
  const { clearRequestCache } = await d.ssr('/src/shared/request-cache.ts');
  clearRequestCache();
  const { EngineLive } = await d.ssr('/src/v2/surfaces/EngineLive.tsx');
  await d.mount(d.React.createElement(EngineLive, { isAdmin: true, models: MODELS(), intervals: { stats: LONG, machines: LONG, slow: LONG, devices: LONG, placement: LONG, age: LONG, ...intervals } }));
  await d.settle(250);
}
const run = (devices, body, intervals) => withDom(server, { role: 'admin', hash: '#/engine/live', handler: handler(devices) }, async (d) => { await mount(d, intervals); await body(d); });
const now = (d) => d.q('[data-engine-now]');
const note = (d, id) => d.q(`[data-now-note="${id}"]`);
const moving = (d) => d.qa('[data-engine-flow="moving"]').length;

test('two machines share a device id and the server names no machine: the model and its work show on the engine card only', async () => {
  const gpu = { id: 'gpu0', kind: 'gpu', name: 'Synthetic GPU', memTotalBytes: 16 * GIB, memUsedBytes: 8 * GIB, sharesMemoryWith: null, utilPct: 50 };
  const two = () => ({ measuredAt: new Date().toISOString(), activity: [{ model: 'synth-chat-big', state: 'generating', tokensPerSecond: 5 }], machines: [
    { machineId: 'local', name: 'Local engine', kind: 'engine', source: 'local', reason: null, devices: [gpu] },
    { machineId: 'm2', name: 'Garage box', kind: 'engine', source: 'agent', reason: null, devices: [gpu] },
  ] });
  const base = handler(two);
  const h = (rel) => {
    const p = rel.split('?')[0];
    if (p === '/api/engine/placement') return { version: 'pl-2', models: [{ ...PLACEMENT.models[0], machineId: null }] };
    if (p === '/api/models/machines') return { machines: [{ id: 'local', builtIn: true, name: null, address: null, services: [] }, { id: 'm2', name: 'Garage box', address: '10.0.0.2', services: [] }], services: [], health: { services: {}, machines: { local: 'up', m2: 'up' } } };
    return base(rel);
  };
  await withDom(server, { role: 'admin', hash: '#/engine/live', handler: h }, async (d) => {
    await mount(d);
    const engine = d.q('[data-machine="local"] [data-device="gpu0"]');
    const other = d.q('[data-machine="m2"] [data-device="gpu0"]');
    assert.ok(engine && other, 'both cards show their gpu0');
    assert.ok(engine.querySelector('[data-held="synth-chat-big"]'));
    assert.equal(engine.getAttribute('data-working'), 'true');
    assert.ok(!other.querySelector('[data-held]'), 'nothing is placed on the other machine');
    assert.ok(!other.getAttribute('data-working'));
    assert.ok(!other.querySelector('[data-engine-flow]'));
  });
});

test('writing a reply: the model says so with its real speed, its device lists it and is marked working, and the flow runs in both places', async () => {
  await run(() => reading(busy('generating', 42.25)), async (d) => {
    const row = now(d).querySelector('[data-activity="generating"]');
    assert.match(row.textContent, /synth-chat-big/);
    assert.match(row.textContent, /Writing a reply · 42\.[23] tok\/s/);
    const gpu = d.q('[data-device="gpu0"]');
    assert.equal(gpu.getAttribute('data-working'), 'true');
    assert.match(gpu.querySelector('[data-held="synth-chat-big"]').textContent, /synth-chat-big6\sGiB/);
    assert.equal(gpu.querySelector('[data-busy-bar] [role="meter"]').getAttribute('aria-valuenow'), '73');
    assert.equal(d.q('[data-device="cpu"]').getAttribute('data-working'), null, 'a device holding nothing is not marked working');
    assert.equal(moving(d), 2);
    assert.equal(note(d, 'old'), null);
  });
});

test('a null field reads "not measured": a speed the server did not give, a size it did not give, and no placement at all', async () => {
  await run(() => reading(busy('generating', null)), async (d) => {
    assert.match(now(d).textContent, /Writing a reply · speed not measured/);
    assert.doesNotMatch(now(d).textContent, /tok\/s/);
    assert.equal(note(d, 'no-placement'), null, 'placement answered');
  });
});

test('no placement route: it says which device holds a model is not measured', async () => {
  const base = handler(() => reading(busy('idle')));
  await withDom(server, { role: 'admin', hash: '#/engine/live', handler: (rel) => (rel.split('?')[0] === '/api/engine/placement' ? json({ error: 'not_found' }, 404) : base(rel)) }, async (d) => {
    await mount(d);
    assert.match(note(d, 'no-placement').textContent, /holds each model is not measured/);
    assert.equal(d.q('[data-held]'), null);
  });
});

test('reading the prompt shows no speed; idle shows the word and nothing moves', async () => {
  await run(() => reading(busy('prompt', 99)), async (d) => {
    assert.match(now(d).textContent, /Reading the prompt/);
    assert.doesNotMatch(now(d).textContent, /tok\/s/);
    assert.equal(moving(d), 2);
  });
  await run(() => reading(busy('idle')), async (d) => {
    assert.match(now(d).textContent, /Idle/);
    assert.equal(d.qa('[data-engine-flow]').length, 0);
    assert.equal(d.q('[data-working]'), null);
  });
});

test('missing data is said plainly and nothing moves: no list, an empty list, no route at all', async () => {
  await run(() => reading(undefined), async (d) => {
    assert.match(note(d, 'no-activity').textContent, /does not say whether a model is busy/);
    assert.equal(d.qa('[data-engine-flow]').length, 0);
  });
  await run(() => reading([]), async (d) => {
    assert.ok(note(d, 'nothing'));
  });
  await run(() => null, async (d) => {
    assert.match(note(d, 'unavailable').textContent, /does not report live graphics card or processor readings yet/);
    assert.equal(d.qa('[data-engine-flow]').length, 0);
    assert.equal(d.q('[data-devices]'), null);
  });
});

test('an old reading is still shown but nothing moves, and it says why', async () => {
  await run(() => reading(busy('generating', 42), 120), async (d) => {
    assert.ok(note(d, 'old'));
    assert.match(now(d).textContent, /Writing a reply/);
    assert.equal(d.qa('[data-engine-flow]').length, 0);
    assert.equal(d.q('[data-working]'), null);
  });
});

test('a server whose reading time stops moving loses the motion after a few polls', async () => {
  const frozen = reading(busy('generating', 42));
  await run(() => frozen, async (d) => {
    // 30 ms polls: the window is 3 polls plus 2 s of slack.
    await d.settle(2400);
    assert.equal(d.qa('[data-engine-flow]').length, 0);
    assert.ok(note(d, 'old'));
  }, { devices: 30, age: 200 });
});

test('reduced motion: a still bar and the same words, nothing animates', async () => {
  await withDom(server, { role: 'admin', hash: '#/engine/live', handler: handler(() => reading(busy('generating', 42))) }, async (d) => {
    d.w.matchMedia = (q) => ({ matches: /prefers-reduced-motion/.test(q), addEventListener() {}, removeEventListener() {} });
    await mount(d);
    assert.equal(d.qa('[data-engine-flow="still"]').length, 2);
    assert.equal(moving(d), 0);
    assert.equal(d.qa('.animate-engine-flow').length, 0);
    assert.match(now(d).textContent, /Writing a reply/);
  });
});
