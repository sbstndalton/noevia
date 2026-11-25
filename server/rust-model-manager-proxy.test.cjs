'use strict';
// Track R11: the /api/model-manager/* proxy is the Rust front's under NOEVIA_RUST_MODEL_MANAGER=rust; unset, Node answers it.
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const test = require('node:test');
const { SWITCH, SWEEP_SWITCH, ROUTE_REFUSAL, frontOwns, frontOwnsSweep, owned, refuseOwned } = require('./rust-model-manager-proxy.cjs');

const parseRequestUrl = (req, base = 'http://localhost') => { try { return new URL(req.url, base); } catch { return null; } };
const ask = (method, url, env) => {
  const seen = [];
  const refused = refuseOwned({ method, url, headers: {} }, {}, { parseRequestUrl, json: (_, s, b) => seen.push([s, b]), env });
  return { refused, seen };
};
const PROXIED = [['GET', '/api/model-manager/benchmark/sweep'], ['POST', '/api/model-manager/benchmark/sweep/cancel'], ['POST', '/api/model-manager/benchmark/sweep%zz'], ['GET', '/api/model-manager/status'], ['PUT', '/api/model-manager/models-ini'], ['DELETE', '/api/model-manager/sections/qa'],
  ['POST', '/api/model-manager/sections/qa/rename'], ['POST', '/api/model-manager/models/delete'], ['POST', '/api/model-manager/benchmark/start'],
  ['GET', '/api/model-manager/benchmark/runs/3'], ['POST', '/api/model-manager/models'], ['GET', '/api/model-manager/sections/qa/autoconfig?x=1'],
  ['PATCH', '/api/model-manager/'], ['POST', '/api/model-manager/benchmark%2Fsweep'], ['POST', '/api/model-manager/benchmark%5Csweep'],
  ['HEAD', '/api/model-manager/models'], ['POST', '/api/model-manager/models']];

test('the front owns the proxy unless the switch is exactly node', () => {
  assert.equal(SWITCH, 'NOEVIA_RUST_MODEL_MANAGER');
  for (const env of [{}, { [SWITCH]: '' }, { [SWITCH]: 'Rust' }]) assert.equal(frontOwns(env), true, JSON.stringify(env));
  for (const env of [{ [SWITCH]: 'node' }]) {
    assert.equal(frontOwns(env), false, JSON.stringify(env));
    for (const [m, p] of PROXIED) assert.deepEqual(ask(m, p, env), { refused: false, seen: [] }, `${m} ${p}`);
  }
  const env = { [SWITCH]: 'rust' };
  for (const [m, p] of PROXIED) assert.deepEqual(ask(m, p, env), { refused: true, seen: [[503, ROUTE_REFUSAL]] }, `${m} ${p}`);
  assert.equal(ROUTE_REFUSAL.code, 'RUST_MODEL_MANAGER_OWNED');
});

test('the sweep, the scan read and everything outside the prefix stay where they were', () => {
  const env = { [SWITCH]: 'rust' };
  for (const [m, p] of [['POST', '/api/model-manager/benchmark/sweep'], ['POST', '/api/model-manager/benchmark/sw%65ep'], ['POST', '/api/model-manager/%62enchmark/sweep'],
    ['GET', '/api/model-manager/models'], ['GET', '/api/model-manager'],
    ['GET', '/api/models/installed'], ['PUT', '/api/models/preset'], ['POST', '/api/model-managerx/status']]) {
    assert.equal(owned(m, p), false, `${m} ${p}`);
    assert.deepEqual(ask(m, p, env), { refused: false, seen: [] }, `${m} ${p}`);
  }
});

test('index.cjs mounts the refusal before the scan read refusal and the models routes', () => {
  const index = fs.readFileSync(path.join(__dirname, 'index.cjs'), 'utf8');
  const at = index.indexOf("require('./rust-model-manager-proxy.cjs').refuseOwned(req, res, { parseRequestUrl, json })");
  assert.ok(at > 0);
  assert.ok(at < index.indexOf("require('./rust-model-manager-scan.cjs').refuseOwned(req, res, { parseRequestUrl, json })"));
});

test('the sweep is the front\'s only with the sweep switch exactly rust and the proxy not rolled back (council p17-1)', () => {
  assert.equal(SWEEP_SWITCH, 'NOEVIA_RUST_SWEEP_GUARD');
  const sweeps = [['POST', '/api/model-manager/benchmark/sweep'], ['POST', '/api/model-manager/benchmark/sw%65ep'], ['POST', '/api/model-manager/%62enchmark/sweep']];
  for (const env of [{}, { [SWEEP_SWITCH]: 'on' }, { [SWEEP_SWITCH]: '1' }, { [SWITCH]: 'rust' }, { [SWITCH]: 'rust', [SWEEP_SWITCH]: 'on' }, { [SWITCH]: 'node', [SWEEP_SWITCH]: 'rust' }]) {
    assert.equal(frontOwnsSweep(env), false, JSON.stringify(env));
    for (const [m, p] of sweeps) assert.deepEqual(ask(m, p, env), { refused: false, seen: [] }, `${m} ${p} ${JSON.stringify(env)}`);
  }
  for (const e of [{ [SWEEP_SWITCH]: 'rust' }, { [SWITCH]: 'rust', [SWEEP_SWITCH]: 'rust' }]) assert.equal(frontOwnsSweep(e), true, JSON.stringify(e));
  const env = { [SWITCH]: 'rust', [SWEEP_SWITCH]: 'rust' };
  for (const [m, p] of sweeps) assert.deepEqual(ask(m, p, env), { refused: true, seen: [[503, ROUTE_REFUSAL]] }, `${m} ${p}`);
  // The scan read and paths outside the prefix are untouched by the second switch.
  for (const [m, p] of [['GET', '/api/model-manager/models'], ['GET', '/api/model-manager'], ['GET', '/api/models/installed']]) {
    assert.deepEqual(ask(m, p, env), { refused: false, seen: [] }, `${m} ${p}`);
  }
  // Everything the first switch hands over stays handed over.
  for (const [m, p] of PROXIED) assert.deepEqual(ask(m, p, env), { refused: true, seen: [[503, ROUTE_REFUSAL]] }, `${m} ${p}`);
});

test('routes/models.cjs skips its own adopt when the front keeps the sweep', () => {
  const routes = fs.readFileSync(path.join(__dirname, 'routes', 'models.cjs'), 'utf8');
  const line = routes.split('\n').findIndex((l) => l.includes('const sweepAdopted ='));
  assert.ok(line > 0);
  assert.match(routes.split('\n')[line], /!require\('\.\.\/rust-model-manager-proxy\.cjs'\)\.frontOwnsSweep\(env\)/);
});

test('routes/models.cjs: this process\'s guard adopts at start unless the front keeps the sweep (run, not read)', async () => {
  const { createModelRoutes } = require('./routes/models.cjs');
  const start = async (env) => {
    const asked = [];
    const routes = createModelRoutes({
      json() {}, env: { MODEL_LOADER_URL: 'http://synthetic.invalid', ...env },
      modelManager: { holdMaintenance: async () => { asked.push('hold'); throw Object.assign(Error('no'), { status: 409 }); }, maintenanceBarrier: () => { asked.push('barrier'); return () => asked.push('lift'); } },
      service: { modelScanCache: { clear() {} } },
      fetchJson: async (url) => { asked.push(`GET ${url}`); return { ok: true, status: 200, body: { job: null } }; },
    });
    const adopted = await routes.sweepAdopted;
    routes.cancelSweepAdopt();
    return { adopted, asked };
  };
  const probe = 'GET http://synthetic.invalid/api/v1/benchmark/progress';
  // Today (no switch, either switch alone, or a value that is not exactly `rust`): the adopt asks the loader.
  for (const env of [{}, { [SWITCH]: 'rust' }, { [SWEEP_SWITCH]: '1' }, { [SWITCH]: 'node', [SWEEP_SWITCH]: 'rust' }, { [SWITCH]: 'rust', [SWEEP_SWITCH]: '1' }]) {
    const { adopted, asked } = await start(env);
    assert.equal(adopted, false, JSON.stringify(env));
    assert.ok(asked.includes(probe), JSON.stringify({ env, asked }));
  }
  // The front keeps the sweep: no barrier, no loader call, no hold from this process.
  for (const env of [{ [SWEEP_SWITCH]: 'rust' }, { [SWITCH]: 'rust', [SWEEP_SWITCH]: 'rust' }]) assert.deepEqual(await start(env), { adopted: false, asked: [] }, JSON.stringify(env));
});
