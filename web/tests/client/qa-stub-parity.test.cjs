'use strict';
// H43 (BE-B10 / UI-B15): Verifies the QA stub server serves schema-accurate HTTP 200 JSON
// for all 9 endpoints that returned false 404s during Pass 1 live click-through QA on /next,
// while preserving auth boundaries and Diary isolation.

const assert = require('node:assert/strict');
const { spawn } = require('node:child_process');
const net = require('node:net');
const os = require('node:os');
const path = require('node:path');
const { test, before, after } = require('node:test');

const STUB_PATH = path.resolve(__dirname, '..', '..', 'qa', 'v2-stub-server.cjs');

function pickFreePort() {
  return new Promise((resolve, reject) => {
    const srv = net.createServer();
    srv.unref();
    srv.on('error', reject);
    srv.listen(0, '127.0.0.1', () => {
      const addr = srv.address();
      const port = addr && typeof addr === 'object' ? addr.port : 0;
      srv.close((err) => (err ? reject(err) : resolve(port)));
    });
  });
}

async function waitForReady(baseUrl, timeoutMs = 10000) {
  const deadline = Date.now() + timeoutMs;
  while (Date.now() < deadline) {
    try {
      const res = await fetch(`${baseUrl}/api/ready`);
      if (res.status < 500) return;
    } catch {
      // Server still starting.
    }
    await new Promise((r) => setTimeout(r, 100));
  }
  throw new Error(`QA stub server did not become ready at ${baseUrl}`);
}

let child;
let baseUrl;
let authCookie = '';

before(async () => {
  const port = await pickFreePort();
  baseUrl = `http://127.0.0.1:${port}`;
  child = spawn(process.execPath, [STUB_PATH, String(port)], {
    env: {
      ...process.env,
      QA_DIST: os.tmpdir(),
      AGENTS_BACKEND: '1',
      QA_AGENT_STATES: '1',
    },
    stdio: ['ignore', 'ignore', 'pipe'],
  });
  let stderr = '';
  child.stderr.on('data', (chunk) => {
    stderr += chunk.toString('utf8');
  });
  child.on('exit', (code, signal) => {
    if (code && code !== 0 && !signal) {
      throw new Error(`v2-stub-server exited early (code=${code}): ${stderr}`);
    }
  });
  await waitForReady(baseUrl);
  const login = await fetch(`${baseUrl}/api/auth/login/password`, {
    method: 'POST',
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify({ username: 'qa-v2', password: 'qa-v2-password' }),
  });
  assert.equal(login.status, 200, 'synthetic admin sign-in must succeed');
  const setCookie = login.headers.get('set-cookie');
  if (setCookie) authCookie = setCookie.split(';')[0];
});

after(async () => {
  if (!child || child.exitCode !== null) return;
  const exited = new Promise((resolve) => child.once('exit', resolve));
  child.kill('SIGTERM');
  await Promise.race([exited, new Promise((r) => setTimeout(r, 3000))]);
});

function authedGet(route) {
  return fetch(`${baseUrl}${route}`, {
    headers: authCookie ? { cookie: authCookie } : {},
  });
}

function assertNoDiaryLeak(route, payload) {
  const serialized = JSON.stringify(payload).toLowerCase();
  assert.equal(
    serialized.includes('diary'),
    false,
    `${route} payload must not leak Diary keys or data`,
  );
}

test('GET /version.json returns 200 JSON with version and no-store', async () => {
  const res = await fetch(`${baseUrl}/version.json`);
  assert.equal(res.status, 200);
  assert.match(res.headers.get('cache-control') || '', /no-store/);
  const data = await res.json();
  assert.equal(typeof data.version, 'string');
  assert.ok(data.version.length > 0);
  assertNoDiaryLeak('/version.json', data);
});

test('GET /api/model-library returns 200 JSON matching model_library.rs shape', async () => {
  const res = await authedGet('/api/model-library');
  assert.equal(res.status, 200);
  const data = await res.json();
  assert.equal(typeof data.generatedAt, 'number');
  assert.equal(typeof data.stale, 'boolean');
  assert.ok(Array.isArray(data.sources));
  assert.ok(Array.isArray(data.types));
  assertNoDiaryLeak('/api/model-library', data);
});

test('GET /api/inference/queue returns 200 JSON matching inference_queue.rs 8-field shape', async () => {
  const res = await authedGet('/api/inference/queue');
  assert.equal(res.status, 200);
  const data = await res.json();
  for (const key of ['waiting', 'userWaiting', 'running', 'swapping', 'etaS', 'ownerHold', 'ownerHoldRemainingS', 'updatedAt']) {
    assert.ok(Object.prototype.hasOwnProperty.call(data, key), `missing key: ${key}`);
  }
  assert.equal(typeof data.waiting, 'number');
  assert.equal(typeof data.running, 'number');
  assert.equal(typeof data.swapping, 'boolean');
  assert.equal(typeof data.ownerHold, 'boolean');
  assert.equal(typeof data.updatedAt, 'number');
  assertNoDiaryLeak('/api/inference/queue', data);
});

test('GET /api/agents/browser/sessions returns 200 JSON with enabled and sessions', async () => {
  const res = await authedGet('/api/agents/browser/sessions');
  assert.equal(res.status, 200);
  const data = await res.json();
  assert.equal(typeof data.enabled, 'boolean');
  assert.ok(Array.isArray(data.sessions));
  assertNoDiaryLeak('/api/agents/browser/sessions', data);
});

test('GET /api/agents/briefing/schedule returns 200 JSON matching agents_routes.rs shape', async () => {
  const res = await authedGet('/api/agents/briefing/schedule');
  assert.equal(res.status, 200);
  const data = await res.json();
  assert.equal(typeof data.saved, 'boolean');
  assert.ok(data.schedule && typeof data.schedule === 'object');
  assert.equal(typeof data.schedule.enabled, 'boolean');
  assert.equal(typeof data.schedule.hour, 'number');
  assert.equal(typeof data.schedule.minute, 'number');
  assert.ok(Array.isArray(data.schedule.days));
  assert.equal(typeof data.schedule.timezone, 'string');
  assertNoDiaryLeak('/api/agents/briefing/schedule', data);
});

test('GET /api/auth/devices returns 200 JSON with devices array', async () => {
  const res = await authedGet('/api/auth/devices');
  assert.equal(res.status, 200);
  const data = await res.json();
  assert.ok(Array.isArray(data.devices));
  assertNoDiaryLeak('/api/auth/devices', data);
});

test('GET /api/admin/quota-hub returns 200 JSON with available, checked_at, and providers', async () => {
  const res = await authedGet('/api/admin/quota-hub');
  assert.equal(res.status, 200);
  const data = await res.json();
  assert.equal(typeof data.available, 'boolean');
  assert.equal(typeof data.checked_at, 'number');
  assert.ok(Array.isArray(data.providers));
  assertNoDiaryLeak('/api/admin/quota-hub', data);
});

test('GET /api/code/harnesses returns 200 JSON with harnesses array', async () => {
  const res = await authedGet('/api/code/harnesses');
  assert.equal(res.status, 200);
  const data = await res.json();
  assert.ok(Array.isArray(data.harnesses));
  assertNoDiaryLeak('/api/code/harnesses', data);
});

test('GET /api/models/helpers returns 200 JSON matching model_helpers_routes.rs shape', async () => {
  const res = await authedGet('/api/models/helpers');
  assert.equal(res.status, 200);
  const data = await res.json();
  assert.ok(Array.isArray(data.helpers));
  assert.ok(data.helpers.length > 0);
  for (const h of data.helpers) {
    assert.equal(typeof h.name, 'string');
    assert.ok(Array.isArray(h.roles));
    assert.equal(typeof h.state, 'string');
    assert.equal(typeof h.where, 'string');
    assert.ok(Array.isArray(h.usedBy));
  }
  assertNoDiaryLeak('/api/models/helpers', data);
});

test('auth boundary and unknown agent route remain isolated', async () => {
  const unknown = await authedGet('/api/agents/nonexistent-h43-route');
  assert.equal(unknown.status, 404);
  // v2-stub-server tracks a single process-wide state.signedIn session (no Set-Cookie header),
  // so sign out before asserting the unauthenticated 401 gate (matching qa-stub-agent-states.test.cjs).
  const logout = await fetch(`${baseUrl}/api/auth/logout`, { method: 'POST' });
  assert.equal(logout.status, 200);
  const unauth = await fetch(`${baseUrl}/api/agents/browser/sessions`);
  assert.equal(unauth.status, 401);
});
