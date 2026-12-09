'use strict';

const assert = require('node:assert/strict');
const { mkdtemp, rm } = require('node:fs/promises');
const { createServer } = require('node:http');
const { resolve } = require('node:path');
const { once } = require('node:events');
const { PassThrough } = require('node:stream');
const { test } = require('node:test');
const { runBuilder } = require('./loop.cjs');
const { createGateClient, createPiClient, renderModels, piArgs } = require('./lib/clients.cjs');

const modelId = 'fixture-' + 4;
const task = { kind: 'fix', text: 'Fix the synthetic fixture', paths: ['src/widget.cjs'], files: [],
  failingTest: 'expected true', tree: 'src/widget.cjs' };

function fixture(overrides = {}) {
  const route = [], prompts = [], files = new Map();
  let now = 1, tests = 0;
  const gate = createGateClient('http://127.0.0.1:1/v1', async url => {
    const path = new URL(url).pathname;
    route.push(path);
    if (path === '/v1/models') return Response.json({ data: (overrides.models ?? [modelId]).map(id => ({ id })) });
    assert.equal(path, '/activity');
    return Response.json(overrides.activity?.(now) ?? { others_active: false, seconds_since: 901 });
  });
  const config = { role: 'builder', roles: { builder: modelId }, baseUrl: 'http://127.0.0.1:1/v1',
    minIdleSeconds: overrides.minIdleSeconds };
  const deps = {
    gate,
    clock: { now: () => now, wait: async ms => { now += ms; }, timeout: () => new AbortController().signal },
    pi: {
      configure: async spec => assert.equal(spec.modelId, modelId),
      prompt: async (prompt, options) => {
        prompts.push(prompt);
        return overrides.prompt?.(prompts.length, options) ?? { edited: true };
      },
    },
    fs: {
      read: async name => files.get(name),
      write: async (name, content) => files.set(name, content),
      diff: async () => overrides.diff ?? { paths: ['src/widget.cjs'], lines: 1, text: '+fixture change' },
    },
    runTest: async () => { tests++; return overrides.test ?? { code: 0 }; },
  };
  return { run: input => runBuilder(config, input ?? task, deps), deps, route, prompts, files,
    now: () => now, tests: () => tests };
}

test('default owner-idle rule waits ten minutes and saves resumable state', async () => {
  const f = fixture({ activity: () => ({ others_active: false, seconds_since: 100 }) });
  assert.equal(await f.run(), 2);
  assert.equal(f.now(), 600_001);
  assert.equal(f.route.filter(path => path === '/activity').length, 21);
  assert.equal(f.prompts.length, 0);
  assert.equal(JSON.parse(f.files.get('STATE.json')).steps, 0);
});

test('owner-idle override still yields to others and polls each step', async () => {
  const f = fixture({ minIdleSeconds: 0,
    activity: now => ({ others_active: now === 1, seconds_since: null }) });
  assert.equal(await f.run(), 0);
  assert.equal(f.now(), 30_001);
  assert.equal(f.tests(), 1);
  assert.deepEqual(f.route, ['/v1/models', '/activity', '/activity']);
});

test('mid-step pause retries without a red round', async () => {
  const f = fixture({ prompt: n => {
    if (n === 1) throw Object.assign(Error('pause'), { status: 503 });
    return { edited: true };
  } });
  assert.equal(await f.run(), 0);
  assert.equal(f.tests(), 1);
  assert.equal(f.prompts.length, 2);
  assert.equal(f.now(), 30_001);
  assert.deepEqual(f.route, ['/v1/models', '/activity', '/activity']);
  assert.equal(JSON.parse(f.files.get('STATE.json')).rounds, 0);
});

test('three red edits produce the synthetic handback with the latest plan and test tail', async () => {
  const f = fixture({ test: { code: 1, output: 'failure tail' } });
  f.files.set('PLAN.md', 'Keep the fixture plan');
  f.files.set('NOTES.md', 'Reuse these notes');
  assert.equal(await f.run(), 3);
  assert.equal(f.tests(), 3);
  assert.match(f.prompts[0], /Keep the fixture plan[\s\S]*Reuse these notes/);
  assert.match(f.prompts[1], /failure tail/);
  assert.match(f.files.get('HANDBACK.md'), /Fix the synthetic fixture[\s\S]*Keep the fixture plan[\s\S]*failure tail[\s\S]*\+fixture change/);
});

test('denied pack and changed paths stop before invoking any tests', async () => {
  const initial = fixture();
  assert.equal(await initial.run({ ...task, files: [{ path: 'src/auth.cjs', content: 'fixture' }] }), 4);
  assert.deepEqual(initial.route, []);
  const final = fixture({ diff: { paths: ['deploy/fixture.sh'], text: '+fixture' } });
  assert.equal(await final.run(), 4);
  assert.equal(final.tests(), 0);
});

test('wrong or additional models refuse, and the gate alias can accompany the held model', async () => {
  for (const models of [[], ['wrong-' + 7], [modelId, 'other-' + 8], ['home', 'home', modelId]]) {
    const f = fixture({ models });
    assert.equal(await f.run(), 1);
    assert.deepEqual(f.route, ['/v1/models']);
    assert.equal(f.prompts.length, 0);
  }
  const f = fixture({ models: ['home', modelId] });
  assert.equal(await f.run(), 0);
});

test('corrections consume steps and the prompt timeout never exceeds 420 seconds', async () => {
  const f = fixture({ prompt: async (_n, { reserveCorrection }) => {
    await reserveCorrection();
    await reserveCorrection();
    return { edited: false };
  } });
  const limits = [];
  f.deps.clock.timeout = ms => { limits.push(ms); return new AbortController().signal; };
  assert.equal(await f.run(), 2);
  assert.ok(limits.every(ms => ms <= 420_000));
  assert.equal(f.prompts.length, 4);
  assert.equal(JSON.parse(f.files.get('STATE.json')).steps, 12);
});

test('RPC gates its prompt on retry disable, waits for settled and maps transient errors', async () => {
  for (const errorMessage of [null, '503 request reserved', '429 request limit', 'socket hang up']) {
    const input = new PassThrough(), output = new PassThrough(), sent = [];
    const pi = createPiClient({
      setModels: async models => assert.equal(models.providers.builder.models[0].id, modelId),
      open: async ({ args }) => {
        assert.ok(args.includes('--offline'));
        input.on('data', data => {
          const cmd = JSON.parse(data);
          sent.push(cmd.type);
          const events = [{ type: 'response', id: cmd.id, success: true }];
          if (cmd.type === 'prompt') {
            events.push({ type: 'tool_execution_end', toolName: 'edit', isError: false },
              { type: 'agent_end', messages: errorMessage ? [{ role: 'assistant', stopReason: 'error', errorMessage }] : [] },
              { type: 'agent_settled' });
          }
          output.write(events.map(event => JSON.stringify(event) + '\n').join(''));
        });
        return { input, output, close: async () => { input.destroy(); output.destroy(); } };
      },
    });
    await pi.configure({ modelId, baseUrl: 'http://127.0.0.1:1/v1' });
    const running = pi.prompt('test prompt', { signal: new AbortController().signal, reserveCorrection() {} });
    if (errorMessage) await assert.rejects(running, { code: 'TRANSIENT' });
    else assert.deepEqual(await running, { edited: true });
    assert.deepEqual(sent, ['set_auto_retry', 'set_auto_compaction', 'prompt']);
    assert.ok(input.destroyed);
    assert.ok(output.destroyed);
  }
  assert.equal(renderModels({ modelId, baseUrl: 'http://127.0.0.1:1/v1' }).providers.builder.models[0].maxTokens, 2048);
  assert.ok(!piArgs(modelId).includes('bash'));
});

test('a timed-out prompt saves state and starts no new pi request', async () => {
  const f = fixture({ prompt: () => new Promise(() => {}) });
  let timeout;
  f.deps.clock.timeout = (ms) => {
    assert.ok(ms <= 420_000);
    timeout = new AbortController();
    return timeout.signal;
  };
  const original = f.deps.pi.prompt;
  f.deps.pi.prompt = (...args) => {
    queueMicrotask(() => timeout.abort());
    return original(...args);
  };
  assert.equal(await f.run(), 2);
  assert.equal(f.tests(), 0);
  assert.equal(JSON.parse(f.files.get('STATE.json')).steps, 1);
});

test('direct Unix gate transport only calls the two read endpoints', async () => {
  const temp = await mkdtemp('.loop-fixture-');
  const socket = resolve(temp, 'gate');
  const calls = [];
  const server = createServer((req, res) => {
    calls.push(req.url);
    res.end('{}');
  });
  try {
    server.listen(socket);
    await once(server, 'listening');
    const gate = createGateClient(socket);
    await gate.models();
    await gate.activity();
    assert.deepEqual(calls, ['/v1/models', '/activity']);
  } finally {
    await new Promise(done => server.close(done));
    await rm(temp, { recursive: true, force: true });
  }
});
