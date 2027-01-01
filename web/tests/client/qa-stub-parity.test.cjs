'use strict';
// H43 (BE-B10 / UI-B15): Verifies the QA stub server serves schema-accurate HTTP 200 JSON
// for all 9 endpoints that returned false 404s during Pass 1 live click-through QA on /next,
// while preserving auth boundaries and Diary isolation.

const assert = require('node:assert/strict');
const { once } = require('node:events');
const http = require('node:http');
const os = require('node:os');
const path = require('node:path');
const { test, before, after } = require('node:test');

const STUB_PATH = path.resolve(__dirname, '..', '..', 'qa', 'v2-stub-server.cjs');
const SIGNALS = ['SIGTERM', 'SIGINT', 'SIGHUP'];
const ENV_KEYS = ['QA_DIST', 'AGENTS_BACKEND', 'QA_AGENT_STATES', 'QA_STUB_KEEP'];

let server;
let baseUrl;
let authCookie = '';
let savedEnv;
let savedSignalListeners;
let cleaned = false;

async function cleanupStub() {
  if (cleaned) return;
  cleaned = true;
  if (server && server.listening) {
    const closed = once(server, 'close');
    server.close();
    server.closeAllConnections?.();
    await closed;
  }
  server = undefined;
  if (savedEnv) {
    for (const [key, value] of Object.entries(savedEnv)) {
      if (value === undefined) delete process.env[key];
      else process.env[key] = value;
    }
    savedEnv = undefined;
  }
  if (savedSignalListeners) {
    SIGNALS.forEach((sig, i) => {
      for (const fn of process.listeners(sig)) {
        if (!savedSignalListeners[i].includes(fn)) process.removeListener(sig, fn);
      }
    });
    savedSignalListeners = undefined;
  }
  delete require.cache[STUB_PATH];
}

before(async () => {
  // Run v2-stub-server in-process on an OS-assigned ephemeral loopback port so
  // tests/hermetic-network.cjs registers the exact listener port in fixturePorts
  // (matching qa-stub-agent-states.test.cjs). A spawned child process bypasses
  // the parent worker's net.Server.prototype.listen hook and its connections are
  // refused by the hermetic network guard.
  cleaned = false;
  savedEnv = Object.fromEntries(ENV_KEYS.map((key) => [key, process.env[key]]));
  Object.assign(process.env, {
    QA_DIST: os.tmpdir(),
    AGENTS_BACKEND: '1',
    QA_AGENT_STATES: '1',
    QA_STUB_KEEP: '1',
  });
  savedSignalListeners = SIGNALS.map((sig) => process.listeners(sig));
  const realCreateServer = http.createServer;
  const savedArgv2 = process.argv[2];
  const savedLog = console.log;
  http.createServer = (...args) => {
    server = realCreateServer(...args);
    return server;
  };
  process.argv[2] = '0';
  console.log = () => {};
  try {
    delete require.cache[STUB_PATH];
    require(STUB_PATH);
  } catch (err) {
    await cleanupStub();
    throw err;
  } finally {
    http.createServer = realCreateServer;
    process.argv[2] = savedArgv2;
    console.log = savedLog;
  }
  assert.ok(server, 'v2-stub-server must create an HTTP server');
  if (!server.listening) await once(server, 'listening');
  const addr = server.address();
  assert.ok(addr && typeof addr === 'object' && addr.port > 0, 'v2-stub-server must bind an ephemeral loopback port');
  baseUrl = `http://127.0.0.1:${addr.port}`;
  const login = await fetch(`${baseUrl}/api/auth/login/password`, {
    method: 'POST',
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify({ username: 'qa-v2', password: 'qa-v2-password' }),
    signal: AbortSignal.timeout(5000),
  });
  assert.equal(login.status, 200, 'synthetic admin sign-in must succeed');
  const setCookie = login.headers.get('set-cookie');
  if (setCookie) authCookie = setCookie.split(';')[0];
});

after(async () => {
  await cleanupStub();
});

function authedGet(route) {
  return fetch(`${baseUrl}${route}`, {
    headers: authCookie ? { cookie: authCookie } : {},
    signal: AbortSignal.timeout(5000),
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
