'use strict';
// The v2 QA stub answers what Engine > Live reads when QA_ENGINE_VIEW=1: the switch on, a varying reply speed, one model the server flags as the system model, a
// look-alike that is not flagged, and the service assignments. Synthetic data only.
const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const http = require('node:http');

const get = (port, p, cookie) => new Promise((resolve, reject) => {
  http.get({ host: '127.0.0.1', port, path: p, headers: cookie ? { cookie } : {} }, (res) => {
    let d = ''; res.on('data', (c) => { d += c; }); res.on('end', () => resolve({ status: res.statusCode, body: d, headers: res.headers }));
  }).on('error', reject);
});
const post = (port, p, obj) => new Promise((resolve, reject) => {
  const data = JSON.stringify(obj);
  const r = http.request({ host: '127.0.0.1', port, path: p, method: 'POST', headers: { 'content-type': 'application/json', 'content-length': Buffer.byteLength(data) } }, (res) => {
    let d = ''; res.on('data', (c) => { d += c; }); res.on('end', () => resolve({ status: res.statusCode, body: d, headers: res.headers }));
  });
  r.on('error', reject); r.end(data);
});

test('stub with QA_ENGINE_VIEW=1 serves the Live section its data', async (t) => {
  process.env.QA_ENGINE_VIEW = '1';
  const port = 31900 + Math.floor(Math.random() * 90);
  const dist = fs.mkdtempSync(path.join(os.tmpdir(), 'qa-stub-dist-'));
  const realCreate = http.createServer;
  let server;
  http.createServer = (...a) => { server = realCreate.apply(http, a); return server; };
  const savedArgv = process.argv[2];
  process.argv[2] = String(port);
  process.env.QA_DIST = dist;
  const log = console.log; console.log = () => {};
  try { require('../../qa/v2-stub-server.cjs'); } finally { http.createServer = realCreate; console.log = log; process.argv[2] = savedArgv; }
  t.after(() => { server.close(); server.closeAllConnections?.(); fs.rmSync(dist, { recursive: true, force: true }); delete process.env.QA_ENGINE_VIEW; });
  if (!server.listening) await new Promise((resolve) => server.once('listening', resolve));
  const login = await post(port, '/api/auth/login/password', { username: 'qa-v2', password: 'qa-v2-password' });
  const cookie = (login.headers['set-cookie'] || []).map((c) => c.split(';')[0]).join('; ');

  assert.equal(JSON.parse((await get(port, '/api/features', cookie)).body).flags.engineView, true);
  const stats = JSON.parse((await get(port, '/api/stats', cookie)).body);
  assert.equal(stats.up, true);
  assert.equal(typeof stats.tokensPerSecond, 'number');
  const models = JSON.parse((await get(port, '/api/models/installed', cookie)).body);
  assert.deepEqual(models.filter((m) => m.system === true).map((m) => m.name), ['Synthetic-Router'], 'one model carries the server system flag');
  const lookalike = models.find((m) => m.name === 'Synthetic-System-One-Lookalike');
  assert.ok(lookalike && lookalike.loaded && lookalike.system === undefined, 'the look-alike is loaded and has no flag');
  const assignments = JSON.parse((await get(port, '/api/models/assignments', cookie)).body);
  assert.equal(assignments.services.find((s) => s.id === 'decision').model, 'Synthetic-Router');
  const machines = JSON.parse((await get(port, '/api/models/machines?health=1', cookie)).body);
  assert.ok(machines.machines.length >= 2 && machines.health.machines.local === 'up');

  // The device readings, in the Backend plan's row 8 shape: "This server" measured, the engine machines with no reader yet.
  const devices = JSON.parse((await get(port, '/api/engine/devices', cookie)).body);
  assert.equal(typeof devices.measuredAt, 'string');
  const serverMachine = devices.machines.find((m) => m.machineId === 'server');
  assert.deepEqual([serverMachine.kind, serverMachine.source, serverMachine.reason], ['server', 'local', null]);
  const igpu = serverMachine.devices.find((x) => x.kind === 'igpu');
  assert.equal(igpu.sharesMemoryWith, 'ram');
  assert.ok(igpu.memTotalBytes > igpu.memUsedBytes && igpu.shared.totalBytes > 0 && igpu.powerScope === 'package' && igpu.link === null);
  for (const key of ['utilPct', 'tempC', 'powerW', 'clockMhz']) assert.equal(typeof igpu[key], 'number', key);
  const second = serverMachine.devices.find((x) => x.id === 'gpu0');
  assert.equal(second.tempC, 44);
  assert.deepEqual([second.memTotalBytes, second.memUsedBytes, second.utilPct, second.powerW, second.clockMhz], [null, null, null, null, null], 'a card that only reports a temperature');
  assert.deepEqual(serverMachine.devices.map((x) => x.kind).sort(), ['cpu', 'gpu', 'igpu', 'ram']);
  const engineMachines = devices.machines.filter((m) => m.kind === 'engine');
  assert.ok(engineMachines.length >= 1 && engineMachines.every((m) => m.source === 'none' && m.reason === 'noExporter' && m.devices.length === 0));
  for (const name of serverMachine.devices.map((x) => x.name)) assert.doesNotMatch(name, /nvidia|amd|intel|radeon|geforce/i, 'synthetic names only');

  // R3 of the review of #202: measuredAt is the time of each read (it advances), and QA_ENGINE_DEVICES_STALE=1 freezes it a minute in the past.
  await new Promise((r) => setTimeout(r, 15));
  const later = JSON.parse((await get(port, '/api/engine/devices', cookie)).body);
  assert.ok(Date.parse(later.measuredAt) > Date.parse(devices.measuredAt), 'measuredAt advances between reads');
  assert.ok(Math.abs(Date.now() - Date.parse(later.measuredAt)) < 5000, 'and is the time of the read');
  process.env.QA_ENGINE_DEVICES_STALE = '1';
  try {
    const frozenA = JSON.parse((await get(port, '/api/engine/devices', cookie)).body);
    await new Promise((r) => setTimeout(r, 15));
    const frozenB = JSON.parse((await get(port, '/api/engine/devices', cookie)).body);
    assert.equal(frozenA.measuredAt, frozenB.measuredAt, 'frozen');
    assert.ok(Date.now() - Date.parse(frozenA.measuredAt) > 55_000, 'and already older than the stale limit');
    assert.deepEqual(frozenA.machines.map((m) => m.machineId), later.machines.map((m) => m.machineId), 'the rest of the answer is the same');
  } finally { delete process.env.QA_ENGINE_DEVICES_STALE; }

  // R4 of the review of #202: QA_ENGINE_MACHINES_FAIL=1 makes the machines list fail (the devices route keeps answering).
  process.env.QA_ENGINE_MACHINES_FAIL = '1';
  try {
    assert.equal((await get(port, '/api/models/machines?health=1', cookie)).status, 500);
    assert.equal((await get(port, '/api/engine/devices', cookie)).status, 200, 'the devices route is not touched by the hook');
  } finally { delete process.env.QA_ENGINE_MACHINES_FAIL; }
  assert.equal((await get(port, '/api/models/machines?health=1', cookie)).status, 200, 'and it is back with the hook off');

  // A member gets the reduced device fields and no gauges.
  const memberLogin = await post(port, '/api/auth/login/password', { username: 'qa-member', password: 'qa-v2-password' });
  const memberCookie = (memberLogin.headers['set-cookie'] || []).map((c) => c.split(';')[0]).join('; ');
  const memberDevices = JSON.parse((await get(port, '/api/engine/devices', memberCookie)).body);
  for (const x of memberDevices.machines.find((m) => m.machineId === 'server').devices) {
    assert.deepEqual(Object.keys(x).sort(), ['id', 'kind', 'memTotalBytes', 'memUsedBytes', 'name', 'sharesMemoryWith']);
  }
});
