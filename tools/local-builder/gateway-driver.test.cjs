'use strict';

const assert = require('node:assert/strict');
const fs = require('node:fs');
const fsp = require('node:fs/promises');
const http = require('node:http');
const { once } = require('node:events');
const { tmpdir } = require('node:os');
const path = require('node:path');
const { test } = require('node:test');

const { createShim, readTokenFile, adaptQueue } = require('./shim.cjs');
const { runBuilder } = require('./loop.cjs');
const { createGateClient } = require('./lib/clients.cjs');
const { createDriver, computeDiff, safeResolve } = require('./lib/driver.cjs');

test('readTokenFile requires 0600 mode and single-line non-empty token', async () => {
  const dir = await fsp.mkdtemp(path.join(tmpdir(), 'lb-tok-'));
  try {
    const good = path.join(dir, 'good.tok');
    await fsp.writeFile(good, 'nvs_test_secret_123\n', { mode: 0o600 });
    await fsp.chmod(good, 0o600);
    assert.equal(readTokenFile(good), 'nvs_test_secret_123');

    const wide = path.join(dir, 'wide.tok');
    await fsp.writeFile(wide, 'nvs_test_secret_123\n', { mode: 0o644 });
    await fsp.chmod(wide, 0o644);
    assert.throws(() => readTokenFile(wide), /0600/);

    const empty = path.join(dir, 'empty.tok');
    await fsp.writeFile(empty, '   \n', { mode: 0o600 });
    await fsp.chmod(empty, 0o600);
    assert.throws(() => readTokenFile(empty), /single-line/);
  } finally {
    await fsp.rm(dir, { recursive: true, force: true });
  }
});

test('adaptQueue maps /api/inference/queue counts to activity shape', () => {
  assert.deepEqual(adaptQueue(JSON.stringify({ waiting: 0, userWaiting: 0, running: 0, swapping: 0 })), {
    others_active: false,
    seconds_since: null,
    queue: { waiting: 0, userWaiting: 0, running: 0, swapping: 0 },
  });
  assert.equal(adaptQueue(JSON.stringify({ waiting: 1, userWaiting: 1, running: 1, swapping: 0 })).others_active, true);
  assert.equal(adaptQueue(JSON.stringify({ waiting: 0, userWaiting: 0, running: 0, swapping: 1 })).others_active, true);
  const busy = adaptQueue(JSON.stringify({ waiting: 0, userWaiting: 0, running: 1, swapping: 0 }));
  assert.equal(busy.others_active, false);
  assert.equal(busy.seconds_since, 0);
});

test('shim sends bearer token from 0600 file and adapts /api/inference/queue', async () => {
  const dir = await fsp.mkdtemp(path.join(tmpdir(), 'lb-shim-gw-'));
  const tokFile = path.join(dir, 'svc.tok');
  await fsp.writeFile(tokFile, 'nvs_synthetic_token_abc\n', { mode: 0o600 });
  await fsp.chmod(tokFile, 0o600);

  const seen = [];
  let userWaiting = 0;
  const upstream = http.createServer((req, res) => {
    seen.push({ method: req.method, url: req.url, auth: req.headers.authorization });
    if (req.url === '/v1/models') {
      res.writeHead(200, { 'content-type': 'application/json' });
      return res.end(JSON.stringify({ object: 'list', data: [{ id: 'auto' }, { id: 'smart' }, { id: 'local-1' }] }));
    }
    if (req.url === '/api/inference/queue') {
      res.writeHead(200, { 'content-type': 'application/json' });
      return res.end(JSON.stringify({ waiting: userWaiting, userWaiting, running: 0, swapping: 0 }));
    }
    res.writeHead(404).end();
  });
  upstream.listen(0, '127.0.0.1');
  await once(upstream, 'listening');

  const logs = [];
  const shim = createShim({
    upstream: `http://127.0.0.1:${upstream.address().port}`,
    tokenFile: tokFile,
    queuePath: '/api/inference/queue',
    log: line => logs.push(line),
  });
  shim.listen(0, '127.0.0.1');
  await once(shim, 'listening');
  const base = `http://127.0.0.1:${shim.address().port}`;

  try {
    const mRes = await fetch(base + '/v1/models');
    assert.equal(mRes.status, 200);
    const mJson = await mRes.json();
    assert.ok(mJson.data.some(x => x.id === 'smart'));

    const aRes = await fetch(base + '/activity');
    assert.equal(aRes.status, 200);
    const aJson = await aRes.json();
    assert.equal(aJson.others_active, false);
    assert.equal(aJson.seconds_since, null);

    userWaiting = 2;
    const aRes2 = await fetch(base + '/activity');
    const aJson2 = await aRes2.json();
    assert.equal(aJson2.others_active, true);

    assert.equal(seen.length, 3);
    assert.ok(seen.every(s => s.auth === 'Bearer nvs_synthetic_token_abc'));
    assert.equal(seen[1].url, '/api/inference/queue');
    assert.ok(logs.every(l => !l.includes('nvs_synthetic_token_abc')));
  } finally {
    shim.close();
    upstream.close();
    await fsp.rm(dir, { recursive: true, force: true });
  }
});

test('loop in gateway mode accepts multi-model /v1/models containing configured role', async () => {
  const files = new Map();
  let now = 1;
  const z = (...fields) => fields.join('\0') + '\0';
  const gate = createGateClient('http://127.0.0.1:1/v1', async url => {
    const p = new URL(url).pathname;
    if (p === '/v1/models') {
      return Response.json({ object: 'list', data: [{ id: 'auto' }, { id: 'smart' }, { id: 'fast' }] });
    }
    return Response.json({ others_active: false, seconds_since: 901 });
  });
  const code = await runBuilder(
    { role: 'smart', roles: { smart: 'smart' }, gateway: true, baseUrl: 'http://127.0.0.1:1/v1', minIdleSeconds: 0 },
    { kind: 'fix', text: 'Fix synthetic widget', paths: ['src/widget.cjs'], files: [] },
    {
      gate,
      clock: { now: () => now, wait: async ms => { now += ms; }, timeout: () => new AbortController().signal },
      pi: {
        kill: async () => {},
        configure: async spec => assert.equal(spec.modelId, 'smart'),
        prompt: async () => ({ edited: true }),
      },
      fs: {
        read: async name => files.get(name),
        write: async (name, content) => files.set(name, content),
        diff: async () => ({
          nameStatus: z('M', 'src/widget.cjs'),
          rawMode: z(':100644 100644 abcd efab M', 'src/widget.cjs'),
          lines: 2,
          text: '+ok',
        }),
        lstat: async () => ({ isSymbolicLink: () => false }),
      },
      stateFiles: {
        read: async name => files.get('state:' + name),
        write: async (name, content) => files.set('state:' + name, content),
      },
      runTest: async () => ({ code: 0, output: 'ok' }),
    },
  );
  assert.equal(code, 0);
});

test('driver computes diffs, blocks traversal, and runs tests', async () => {
  const root = await fsp.mkdtemp(path.join(tmpdir(), 'lb-drv-'));
  const baseDir = path.join(root, 'base');
  const workDir = path.join(root, 'work');
  const stateDir = path.join(root, 'state');
  await fsp.mkdir(path.join(baseDir, 'src'), { recursive: true });
  await fsp.mkdir(path.join(workDir, 'src'), { recursive: true });
  await fsp.mkdir(stateDir, { recursive: true });
  await fsp.writeFile(path.join(baseDir, 'src', 'a.js'), 'const x = 1;\n');
  await fsp.writeFile(path.join(workDir, 'src', 'a.js'), 'const x = 1;\n');

  try {
    assert.throws(() => safeResolve(workDir, '../escape'), /escapes/);
    assert.throws(() => safeResolve(workDir, '/etc/passwd'), /relative/);

    const drv = await createDriver({
      baseDir,
      workDir,
      stateDir,
      testCmd: 'node -e "process.exit(0)"',
    });
    await drv.fs.write('PLAN.md', 'scratch should be ignored\n');
    await drv.fs.write('src/a.js', 'const x = 2;\n');
    const diff = await drv.fs.diff();
    assert.equal(diff.nameStatus, 'M\0src/a.js\0');
    assert.ok(diff.lines >= 1);

    const res = await drv.runTest({});
    assert.equal(res.code, 0);
  } finally {
    await fsp.rm(root, { recursive: true, force: true });
  }
});
