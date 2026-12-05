// The v2 QA stub (QA_SLOTS=1) answers /api/providers/slots in the §1 contract shape (plan 2026-12-03-9slot-autorouter), so the Playwright walk
// (qa/v2-ai-slots.cjs) drives the same CAS, reset and member redaction the real routes will.
const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const http = require('node:http');

const call = (port, method, p, obj, cookie) => new Promise((resolve, reject) => {
  const data = obj === undefined ? '' : JSON.stringify(obj);
  const headers = { 'content-type': 'application/json', 'content-length': Buffer.byteLength(data), ...(cookie ? { cookie } : {}) };
  const r = http.request({ host: '127.0.0.1', port, path: p, method, headers }, (res) => {
    let d = ''; res.on('data', (c) => { d += c; }); res.on('end', () => resolve({ status: res.statusCode, body: d ? JSON.parse(d) : null, headers: res.headers }));
  });
  r.on('error', reject); r.end(data);
});

test('stub serves the slots routes like the real server (noevia-rs#882): generation from 0, 405 with Allow, the server checks in order, force=1, reset-all to 0, slots_damaged, member redaction with answeredBy null', async (t) => {
  const port = 31600 + Math.floor(Math.random() * 300);
  const dist = fs.mkdtempSync(path.join(os.tmpdir(), 'qa-stub-dist-'));
  const realCreate = http.createServer;
  let server;
  http.createServer = (...a) => { server = realCreate.apply(http, a); return server; };
  const savedArgv = process.argv[2];
  process.argv[2] = String(port);
  process.env.QA_DIST = dist;
  process.env.QA_SLOTS = '1';
  const log = console.log; console.log = () => {};
  try { require('../../qa/v2-stub-server.cjs'); } finally { http.createServer = realCreate; console.log = log; process.argv[2] = savedArgv; }
  t.after(() => { server.close(); server.closeAllConnections?.(); fs.rmSync(dist, { recursive: true, force: true }); });
  if (!server.listening) await new Promise((resolve) => server.once('listening', resolve));

  const login = async (username) => {
    const r = await call(port, 'POST', '/api/auth/login/password', { username, password: 'qa-v2-password' });
    return (r.headers['set-cookie'] || []).map((c) => c.split(';')[0]).join('; ');
  };
  const admin = await login('qa-v2');

  const features = await call(port, 'GET', '/api/features', undefined, admin);
  assert.equal(features.body.flags.aiProviders, true);
  assert.equal(features.body.flags.aiSlots, false);

  const first = await call(port, 'GET', '/api/providers/slots', undefined, admin);
  assert.equal(first.status, 200);
  assert.equal(first.body.generation, 0, 'like the server, an untouched set is generation 0');
  assert.equal(first.body.routingActive, false);
  assert.deepEqual(first.body.slots.map((s) => s.slot), ['system_one', 'retrieval', 'fast_worker', 'code_rag', 'creative', 'sota_local', 'image_gen', 'design_3d', 'cloud_frontier']);
  // The engine advertises no npu lane (the server's lanes until PR5), so the Quick decisions seed reads device_unavailable.
  assert.deepEqual(first.body.slots.find((s) => s.slot === 'system_one').problems, ['device_unavailable']);
  assert.deepEqual(first.body.slots.find((s) => s.slot === 'sota_local').problems, []);
  assert.deepEqual(first.body.slots.find((s) => s.slot === 'creative').problems, ['provider_missing']);
  // noevia-rs#902 R3: the admin view hides a gone provider's ids, so it reads the same as another account's private one.
  assert.equal(first.body.slots.find((s) => s.slot === 'creative').providerId, null);
  assert.equal(first.body.slots.find((s) => s.slot === 'creative').modelId, null);
  const gen = first.body.generation;

  // A wrong method answers 405 with the server's Allow header.
  for (const [method, p, allow] of [['POST', '/api/providers/slots', 'GET, PUT, DELETE'], ['GET', '/api/providers/slots/code_rag', 'PUT, DELETE'], ['PUT', '/api/providers/slots/status', 'GET']]) {
    const r = await call(port, method, p, method === 'GET' ? undefined : {}, admin);
    assert.equal(r.status, 405, `${method} ${p}`);
    assert.equal(r.headers.allow, allow, `${method} ${p} Allow`);
  }

  assert.equal((await call(port, 'PUT', '/api/providers/slots/code_rag', { modelId: 'model-b' }, admin)).body.code, 'generation_required');
  // Body shape refusals, before the generation check (the server parses first).
  assert.deepEqual((await call(port, 'PUT', '/api/providers/slots/code_rag', { generation: 99, colour: 'red' }, admin)).body, { error: 'unknown field', code: 'invalid_body', slot: 'code_rag', field: 'colour' });
  assert.equal((await call(port, 'PUT', '/api/providers/slots/code_rag', { generation: 99, policy: { colour: 1 } }, admin)).body.field, 'policy.colour');
  assert.equal((await call(port, 'PUT', '/api/providers/slots', { generation: 99, slots: {}, extra: 1 }, admin)).body.code, 'invalid_body');
  assert.equal((await call(port, 'PUT', '/api/providers/slots', { generation: 99, slots: { nine_and_three_quarters: {} } }, admin)).body.code, 'unknown_slot');
  assert.equal((await call(port, 'PUT', '/api/providers/slots/nope', { generation: gen }, admin)).body.code, 'unknown_slot');

  const saved = await call(port, 'PUT', '/api/providers/slots/code_rag', { generation: gen, modelId: 'model-b' }, admin);
  assert.equal(saved.status, 200);
  assert.equal(saved.body.generation, gen + 1);
  const row = saved.body.slots.find((s) => s.slot === 'code_rag');
  assert.equal(row.source, 'stored');
  assert.equal(row.modelId, 'model-b');

  const stale = await call(port, 'PUT', '/api/providers/slots/code_rag', { generation: gen, modelId: 'model-a' }, admin);
  assert.equal(stale.status, 409);
  assert.deepEqual(stale.body, { error: 'slots changed', code: 'stale_generation', generation: gen + 1 });

  // The server's checks, in its order.
  const refusal = async (slot, patch, q = '') => (await call(port, 'PUT', `/api/providers/slots/${slot}${q}`, { generation: gen + 1, ...patch }, admin)).body;
  assert.equal((await refusal('code_rag', { policy: { devicePin: 'npu' } })).code, 'device_not_allowed');
  assert.deepEqual(await refusal('image_gen', { providerId: 'qa-prov-default', modelId: 'model-a' }), { error: 'model kind does not fit this slot', code: 'kind_mismatch', slot: 'image_gen', field: 'modelId' });
  assert.equal((await refusal('image_gen', { providerId: 'qa-prov-default', modelId: 'model-draft' })).code, 'kind_mismatch');
  assert.equal((await refusal('code_rag', { modelId: 'model-decide' })).code, 'kind_mismatch', 'decision models are for Quick decisions only');
  assert.equal((await refusal('code_rag', { modelId: 'model-zzz' })).code, 'model_missing');
  assert.equal((await refusal('code_rag', { policy: { devicePin: 'gpu1' } })).code, 'device_conflict');
  assert.equal((await refusal('code_rag', { policy: { idleTtlSeconds: 600 } })).code, 'ttl_range');
  assert.equal((await refusal('code_rag', { policy: { minComplexityThreshold: 101 } })).code, 'threshold_range');
  assert.equal((await refusal('fast_worker', { policy: { overflowOrder: ['code_rag'] } })).code, 'overflow_invalid', 'a loop');
  assert.equal((await refusal('sota_local', { policy: { plannerDelegateSlot: 'creative' } })).code, 'delegate_invalid');
  assert.equal((await refusal('cloud_frontier', { providerId: 'qa-prov-default', modelId: 'model-a' })).code, 'device_not_allowed', 'a local provider cannot take the cloud lane');
  // device_unavailable, then the same change with ?force=1 is kept (it reads as a problem).
  assert.deepEqual(await refusal('system_one', { modelId: 'model-a' }), { error: 'the engine does not advertise this lane', code: 'device_unavailable', slot: 'system_one', field: 'policy.devicePin' });
  const forced = await call(port, 'PUT', '/api/providers/slots/system_one?force=1', { generation: gen + 1, modelId: 'model-decide' }, admin);
  assert.equal(forced.status, 200);
  assert.equal(forced.body.generation, gen + 2);
  assert.deepEqual(forced.body.slots.find((s) => s.slot === 'system_one').problems, ['device_unavailable']);

  const reset = await call(port, 'DELETE', `/api/providers/slots/code_rag?generation=${gen + 2}`, undefined, admin);
  assert.equal(reset.status, 200);
  assert.equal(reset.body.generation, gen + 3);
  assert.equal(reset.body.slots.find((s) => s.slot === 'code_rag').source, 'seeded');
  assert.equal((await call(port, 'DELETE', `/api/providers/slots?generation=${gen + 3}`, undefined, admin)).body.code, 'confirm_required');
  assert.equal((await call(port, 'DELETE', '/api/providers/slots?confirm=all', undefined, admin)).body.code, 'generation_required');
  // Reset all deletes the file: every slot is back to its seed and the generation is 0 again.
  const all = await call(port, 'DELETE', `/api/providers/slots?generation=${gen + 3}&confirm=all`, undefined, admin);
  assert.equal(all.status, 200);
  assert.equal(all.body.generation, 0);
  assert.ok(all.body.slots.every((s) => s.source !== 'stored'));

  // device_conflict (noevia-rs#890): a clash that appears without a slot write is reported on read, on both rows, like the server's R1 case; nothing
  // else comes with it, the generation does not move, and both slots read unavailable (routing skips them). Members see the state, not the code.
  assert.deepEqual(all.body.slots.find((s) => s.slot === 'code_rag').problems, [], 'no clash before');
  assert.equal((await call(port, 'POST', '/api/qa-slots-conflict', {}, admin)).status, 200);
  const clash = await call(port, 'GET', '/api/providers/slots', undefined, admin);
  assert.equal(clash.body.generation, 0, 'a read-side clash is not a write');
  assert.deepEqual(clash.body.slots.filter((s) => s.problems.includes('device_conflict')).map((s) => s.slot), ['fast_worker', 'code_rag']);
  assert.deepEqual(clash.body.slots.find((s) => s.slot === 'code_rag').problems, ['device_conflict']);
  assert.deepEqual(Object.keys(clash.body.slots.find((s) => s.slot === 'code_rag')).sort(), Object.keys(all.body.slots[0]).sort(), 'the row shape is unchanged');
  const clashStatus = await call(port, 'GET', '/api/providers/slots/status', undefined, admin);
  assert.equal(clashStatus.body.slots.find((s) => s.slot === 'code_rag').state, 'unavailable');
  assert.equal(clashStatus.body.slots.find((s) => s.slot === 'fast_worker').state, 'unavailable');
  const clashMember = await login('qa-member');
  assert.equal((await call(port, 'GET', '/api/providers/slots/status', undefined, clashMember)).body.slots.find((s) => s.slot === 'code_rag').state, 'unavailable');
  assert.equal((await call(port, 'GET', '/api/providers/slots', undefined, clashMember)).body.slots.find((s) => s.slot === 'code_rag').problems, undefined, 'members get no problem codes');
  await login('qa-v2');

  // A damaged file: every read and write answers 500 slots_damaged, except a confirmed reset of everything (any generation).
  await call(port, 'POST', '/api/qa-slots-damage', {}, admin);
  const damaged = { error: 'provider-slots.json is damaged; nothing was changed.', code: 'slots_damaged' };
  assert.deepEqual(await call(port, 'GET', '/api/providers/slots', undefined, admin).then((r) => [r.status, r.body]), [500, damaged]);
  assert.equal((await call(port, 'GET', '/api/providers/slots/status', undefined, admin)).status, 500);
  assert.deepEqual(await call(port, 'PUT', '/api/providers/slots/code_rag', { generation: 0, modelId: 'model-a' }, admin).then((r) => [r.status, r.body]), [500, damaged]);
  assert.equal((await call(port, 'DELETE', '/api/providers/slots/code_rag?generation=0', undefined, admin)).status, 500);
  const repaired = await call(port, 'DELETE', '/api/providers/slots?generation=41&confirm=all', undefined, admin);
  assert.equal(repaired.status, 200);
  assert.equal(repaired.body.generation, 0);

  const status = await call(port, 'GET', '/api/providers/slots/status', undefined, admin);
  assert.deepEqual(status.body.devices.map((d) => d.lane), ['gpu0', 'gpu1', 'both', 'cpu']);
  assert.deepEqual(status.body.devices.map((d) => d.label), ['GPU0 · PCIe 5 x8', 'GPU1 · PCIe 4 x4', 'GPU0 + GPU1', 'CPU']);
  assert.equal(status.body.slots.find((s) => s.slot === 'system_one').state, 'unavailable');
  assert.equal(status.body.slots.find((s) => s.slot === 'code_rag').state, 'resident');

  const member = await login('qa-member');
  const redacted = await call(port, 'GET', '/api/providers/slots', undefined, member);
  assert.equal(redacted.body.generation, undefined);
  assert.deepEqual(Object.keys(redacted.body.slots[0]).sort(), ['answeredBy', 'enabled', 'modelId', 'residency', 'slot']);
  assert.deepEqual(redacted.body.slots.find((s) => s.slot === 'code_rag').answeredBy, { kind: 'local', label: 'Noevia engine' });
  // The Writing slot's provider is gone: on, but nobody to show (the case that crashed the member list, W1).
  assert.deepEqual(redacted.body.slots.find((s) => s.slot === 'creative'), { slot: 'creative', enabled: true, answeredBy: null, modelId: null, residency: 'on_demand' });
  assert.equal((await call(port, 'PUT', '/api/providers/slots/code_rag', { generation: 99 }, member)).status, 403);
  const memberStatus = await call(port, 'GET', '/api/providers/slots/status', undefined, member);
  assert.deepEqual(Object.keys(memberStatus.body), ['slots']);
  assert.deepEqual(Object.keys(memberStatus.body.slots[0]).sort(), ['slot', 'state']);
});
