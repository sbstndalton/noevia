'use strict';
// The v2 QA stub answers GET /api/engine/placement (the Backend plan's #9) for the layer strip when QA_ENGINE_VIEW=1: administrators only (a member gets 403), one model
// over two synthetic devices with a per-layer list and one without a list, an estimated and a measured variant, a wide variant, one with no lists, and a 404 variant.
// Each variant is its own copy of the stub (the variant is read when the stub loads). Synthetic data only.
const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const http = require('node:http');

const request = (port, method, p, { cookie, body } = {}) => new Promise((resolve, reject) => {
  const data = body ? JSON.stringify(body) : null;
  const r = http.request({ host: '127.0.0.1', port, path: p, method, headers: { ...(cookie ? { cookie } : {}), ...(data ? { 'content-type': 'application/json', 'content-length': Buffer.byteLength(data) } : {}) } }, (res) => {
    let d = ''; res.on('data', (c) => { d += c; }); res.on('end', () => resolve({ status: res.statusCode, body: d, headers: res.headers }));
  });
  r.on('error', reject); r.end(data);
});

/** A port the system says is free right now (a random pick from a fixed range could collide with another test file running at the same time, which made this file fail only in the full parallel run). */
const freePort = () => new Promise((resolve, reject) => {
  const probe = require('node:net').createServer();
  probe.once('error', reject);
  probe.listen(0, '127.0.0.1', () => { const { port } = probe.address(); probe.close(() => resolve(port)); });
});

/** Starts the stub in this process (the hermetic network only lets a test talk to servers it started itself) with `env`, signs in as `user` and returns { port, cookie, stop }.
 *  The variant is read when the stub loads, so each call loads its own copy. */
async function stub(env, user = { username: 'qa-v2', password: 'qa-v2-password' }) {
  const port = await freePort();
  const dist = fs.mkdtempSync(path.join(os.tmpdir(), 'qa-stub-dist-'));
  const wanted = { QA_ENGINE_VIEW: '1', QA_DIST: dist, ...env };
  const saved = Object.fromEntries(Object.keys(wanted).map((k) => [k, process.env[k]]));
  Object.assign(process.env, wanted);
  const realCreate = http.createServer;
  let server;
  http.createServer = (...a) => { server = realCreate.apply(http, a); return server; };
  const savedArgv = process.argv[2];
  process.argv[2] = String(port);
  const log = console.log; console.log = () => {};
  const file = require.resolve('../../qa/v2-stub-server.cjs');
  delete require.cache[file];
  try { require(file); } finally {
    http.createServer = realCreate; console.log = log; process.argv[2] = savedArgv;
    for (const [k, v] of Object.entries(saved)) { if (v === undefined) delete process.env[k]; else process.env[k] = v; }
  }
  if (!server.listening) await new Promise((resolve) => server.once('listening', resolve));
  const login = await request(port, 'POST', '/api/auth/login/password', { body: user });
  const cookie = (login.headers['set-cookie'] || []).map((c) => c.split(';')[0]).join('; ');
  return { port, cookie, stop: () => { server.close(); server.closeAllConnections?.(); fs.rmSync(dist, { recursive: true, force: true }); delete require.cache[file]; } };
}
const placement = async (s) => { const r = await request(s.port, 'GET', '/api/engine/placement', { cookie: s.cookie }); return { status: r.status, body: r.body ? JSON.parse(r.body) : null }; };

test('measured (the default): one model over two devices with a per-layer list in order, one model without a list; the shape is the contract', async (t) => {
  const s = await stub({}); t.after(s.stop);
  const { status, body } = await placement(s);
  assert.equal(status, 200);
  assert.equal(typeof body.version, 'string');
  const big = body.models.find((m) => m.model === 'Synthetic-27B');
  assert.deepEqual([big.machineId, big.splitMode, big.source, big.layersSource], ['local', 'layer', 'measured', 'measured']);
  assert.equal(big.layers.length, 48);
  assert.deepEqual(big.layers.map((l) => l.i), Array.from({ length: 48 }, (_, i) => i));
  assert.equal(big.layers.filter((l) => l.deviceId === 'gpu0').length, 32);
  assert.equal(big.layers.filter((l) => l.deviceId === 'gpu1').length, 16);
  for (const part of big.parts) assert.ok(['deviceId', 'weightsBytes', 'kvBytes', 'computeBytes'].every((k) => k in part));
  const embed = body.models.find((m) => m.model === 'Synthetic-Embed');
  assert.equal('layers' in embed, false, 'the model without a list has no layers field at all');
  for (const m of body.models) assert.doesNotMatch(m.model, /nvidia|amd|intel|radeon|geforce|llama|qwen|gemma/i, 'synthetic names only');
  // The devices route names the same ids only when a variant is chosen explicitly.
  const devices = JSON.parse((await request(s.port, 'GET', '/api/engine/devices', { cookie: s.cookie })).body);
  assert.equal(devices.machines.find((m) => m.machineId === 'local').devices.length, 0, 'unchanged by default');
});

test('estimated: the numbers say estimated and the layer map is derived; the engine machine reports its devices with synthetic names', async (t) => {
  const s = await stub({ QA_ENGINE_PLACEMENT: 'estimated' }); t.after(s.stop);
  const { status, body } = await placement(s);
  assert.equal(status, 200);
  const big = body.models.find((m) => m.model === 'Synthetic-27B');
  assert.deepEqual([big.source, big.layersSource], ['estimated', 'derived']);
  const devices = JSON.parse((await request(s.port, 'GET', '/api/engine/devices', { cookie: s.cookie })).body);
  const local = devices.machines.find((m) => m.machineId === 'local');
  assert.deepEqual(local.devices.map((d) => [d.id, d.name]), [['gpu0', 'Synthetic GPU A'], ['gpu1', 'Synthetic GPU B'], ['ram', 'RAM']]);
  assert.equal(local.source, 'agent');
});

test('wide: 160 layers over three devices; nolayers: no list anywhere; off: 404', async (t) => {
  const wide = await stub({ QA_ENGINE_PLACEMENT: 'wide' }); t.after(wide.stop);
  const w = (await placement(wide)).body.models[0];
  assert.deepEqual([w.layers.length, ...['gpu0', 'gpu1', 'ram'].map((d) => w.layers.filter((l) => l.deviceId === d).length)], [160, 90, 50, 20]);
  const none = await stub({ QA_ENGINE_PLACEMENT: 'nolayers' }); t.after(none.stop);
  const n = await placement(none);
  assert.equal(n.status, 200);
  assert.ok(n.body.models.every((m) => !('layers' in m)));
  const off = await stub({ QA_ENGINE_PLACEMENT: 'off' }); t.after(off.stop);
  assert.equal((await placement(off)).status, 404);
});

test('a member (qa-member) gets 403 (placement is for administrators), and without QA_ENGINE_VIEW=1 the route does not exist', async (t) => {
  const member = await stub({}, { username: 'qa-member', password: 'qa-v2-password' }); t.after(member.stop);
  const refused = await placement(member);
  assert.equal(refused.status, 403);
  assert.ok(!('models' in refused.body), 'no placement in the refusal');
  const plain = await stub({ QA_ENGINE_VIEW: '0' }); t.after(plain.stop);
  assert.equal((await placement(plain)).status, 404);
});
