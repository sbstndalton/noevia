// Historical Node registry fixture; runtime clients are covered by native-machines-client tests.
'use strict';
// sbstndalton/noevia#1853: the Code pipeline (role engine) and the Code sandbox follow the Code role to its
// Inference machine. A fake llama-server on loopback is the machine. A full pipeline task runs its Planner,
// review and Auditor on it through the role engine's machine pin (no admission, no residency read, no budget,
// no local key), and its Executor reaches it only through web's relay (code-machine.cjs) with a per-run token.
// An unreachable machine and one serving another model refuse the task with the #1840 texts and send nothing.
// With nothing assigned, every request is what it was. Synthetic repositories, models and prompts only.
const test = require('node:test'), assert = require('node:assert/strict');
const http = require('node:http');
const { createInferenceMachines } = require('../tests/reference/inference-machines.node.cjs');
const { createChatMachines } = require('./chat-machines.cjs');
const { createMachineHealth } = require('./machine-health.cjs');
const { codeTargetFrom, createEngineRelay, startEngineRelayFromEnv } = require('./code-machine.cjs');

const REMOTE = 'synthetic-coder-1853';
const LOCAL_KEY = 'synthetic-local-key-1853';
function memoryStore() { const map = new Map(); return { get: (k) => map.get(k), set: (k, v) => map.set(k, v) }; }

const PLAN = { goal: 'Change a.', context: [], constraints: [], investigation: [], steps: [{ n: 1, do: 'Edit a.txt', done_when: 'a.txt says b' }],
  capabilities: [], approval_boundaries: [], verification: [], completion: 'done', non_goals: [] };
const VERDICT = { verdict: 'approve', summary: 'Fine.', findings: [] };
const AUDIT = { completeness: 'complete', summary: 'Measured.', evidence: [{ source: 'tests', note: 'passed' }], gaps: [] };

/** The answer a role asks for, from its persona block (role-engine.cjs buildMessages). */
function roleAnswer(body) {
  const user = String(body?.messages?.[1]?.content || '');
  if (user.includes('You are the Planner. Write')) return PLAN;
  if (user.includes('reviewing a finished code change')) return VERDICT;
  if (user.includes('You are the Auditor')) return AUDIT;
  return null;
}

/** A fake llama-server: /health, /v1/models, /props, /v1/chat/completions (SSE for role calls, JSON otherwise). */
async function fakeLlama(t, { models = [REMOTE], redirect = false } = {}) {
  const seen = [];
  const server = http.createServer((req, res) => {
    let raw = '';
    req.on('data', (c) => { raw += c; });
    req.on('end', () => {
      seen.push({ method: req.method, url: req.url, headers: req.headers, body: raw ? JSON.parse(raw) : null });
      if (req.url === '/health') { res.writeHead(200, { 'Content-Type': 'application/json' }); return res.end('{"status":"ok"}'); }
      if (req.url === '/v1/models') { res.writeHead(200, { 'Content-Type': 'application/json' }); return res.end(JSON.stringify({ data: models.map((id) => ({ id })) })); }
      if (req.url.startsWith('/props')) { res.writeHead(200, { 'Content-Type': 'application/json' }); return res.end(JSON.stringify({ default_generation_settings: { n_ctx: 16384 } })); }
      if (req.url === '/v1/chat/completions') {
        if (redirect) { res.writeHead(302, { Location: 'http://127.0.0.1:1/elsewhere' }); return res.end(); }
        const body = JSON.parse(raw);
        const answer = roleAnswer(body);
        if (body.stream) {
          res.writeHead(200, { 'Content-Type': 'text/event-stream' });
          const text = answer ? JSON.stringify(answer) : 'Executor hello.';
          for (let i = 0; i < text.length; i += 16) res.write(`data: ${JSON.stringify({ choices: [{ delta: { content: text.slice(i, i + 16) } }] })}\n\n`);
          res.write(`data: ${JSON.stringify({ choices: [{ delta: {}, finish_reason: 'stop' }], timings: { prompt_n: 10, predicted_n: 5 } })}\n\n`);
          res.write('data: [DONE]\n\n');
          return res.end();
        }
        res.writeHead(200, { 'Content-Type': 'application/json' });
        return res.end(JSON.stringify({ choices: [{ message: { content: answer ? JSON.stringify(answer) : 'Executor hello.' }, finish_reason: 'stop' }] }));
      }
      res.writeHead(404); res.end();
    });
  });
  await new Promise((r) => server.listen(0, '127.0.0.1', r));
  t.after(() => new Promise((r) => { server.closeAllConnections?.(); server.close(r); }));
  return { port: server.address().port, seen, chats: () => seen.filter((s) => s.url === '/v1/chat/completions') };
}

async function machinesFor(assign = []) {
  const machines = createInferenceMachines({ store: memoryStore(), log: () => {} });
  const { machine } = await machines.add({ name: 'Synthetic Pi', address: '127.0.0.1' }, 'admin');
  for (const a of assign) machines.assign({ ...a, machine: machine.id }, 'admin');
  return createChatMachines({ machines, health: createMachineHealth() });
}

/** The relay on loopback (production binds web's code-network address). */
async function relayFor(t, chatMachines, target) {
  let relay = null;
  const server = http.createServer((req, res) => { relay.handle(req, res); });
  await new Promise((r) => server.listen(0, '127.0.0.1', r));
  t.after(() => new Promise((r) => { server.closeAllConnections?.(); server.close(r); }));
  const url = `http://127.0.0.1:${server.address().port}/v1`;
  relay = createEngineRelay({ chatMachines, target, url });
  return { relay, url };
}

/** The relay wiring index.cjs sets up for Code. */
async function wiring(t, { chatMachines, autoRoles = () => ({ smart: 'synthetic-local-smart' }) }) {
  const target = () => codeTargetFrom(chatMachines, autoRoles);
  const r = await relayFor(t, chatMachines, target);
  const engine = () => {
    const remote = target();
    if (remote) return { baseUrl: r.url, apiKey: null, model: remote.model, relay: r.relay };
    return { baseUrl: 'http://local-engine.invalid/v1', apiKey: LOCAL_KEY, model: 'synthetic-local-smart' };
  };
  return { target, relay: r.relay, relayUrl: r.url, engine };
}

// Removed with the Node Code executor (the Rust front's crates replay these): the Code-service end-to-end test (Planner, Executor via the relay, review and Auditor on the machine's model).

test('Smart on a machine and no Code model here: the task follows Smart; a local Code model keeps it here', async () => {
  const chatMachines = await machinesFor([{ service: 'chatSmart', port: 9, model: REMOTE }]);
  assert.equal(codeTargetFrom(chatMachines, () => ({}))?.model, REMOTE);
  assert.equal(codeTargetFrom(chatMachines, () => ({ code: 'synthetic-local-coder' })), null);
  assert.equal(codeTargetFrom(await machinesFor(), () => ({})), null);
  assert.equal(codeTargetFrom(null, () => ({})), null);
});

// Removed with the Node Code executor (the Rust front's crates replay these): the unreachable / wrong-model service refusal tests (they drove createCodeService).

test('the Executor alone (a direct task) also needs the machine ready, and refuses a task naming another model', async (t) => {
  const fake = await fakeLlama(t, { models: ['synthetic-other-model'] });
  const chatMachines = await machinesFor([{ service: 'chatCode', port: fake.port, model: REMOTE }]);
  const w = await wiring(t, { chatMachines });
  await assert.rejects(() => w.relay.open({ taskId: 't1' }), (e) => /serves synthetic-other-model, not synthetic-coder-1853/.test(e.publicMessage) && e.code === 'machineWrongModel');
  const ok = await fakeLlama(t);
  const chatMachines2 = await machinesFor([{ service: 'chatCode', port: ok.port, model: REMOTE }]);
  const w2 = await wiring(t, { chatMachines: chatMachines2 });
  await assert.rejects(() => w2.relay.open({ taskId: 't2', model: 'synthetic-elsewhere' }), (e) => e.code === 'model_mismatch' && /One task runs on one model/.test(e.message));
  await assert.rejects(() => w2.relay.open({ taskId: 't3', expect: null }), (e) => e.code === 'model_mismatch', 'pinned here, but the role is now on a machine');
  const lease = await w2.relay.open({ taskId: 't4' });
  assert.equal(lease.contextTokens, 16384);
  lease.close();
  // No relay configured: the task says how to fix it, never falls back to the local engine.
  const none = createEngineRelay({ chatMachines: chatMachines2, target: () => codeTargetFrom(chatMachines2, () => ({})), url: null });
  await assert.rejects(() => none.open({ taskId: 't5' }), (e) => e.code === 'machineRelayOff' && /CODE_ENGINE_RELAY_PORT/.test(e.message));
  assert.equal(ok.chats().length, 0);
});

test('the relay: a live task token only, two paths only, the machine’s model forced, and nothing after the run', async (t) => {
  const fake = await fakeLlama(t);
  const chatMachines = await machinesFor([{ service: 'chatCode', port: fake.port, model: REMOTE }]);
  const w = await wiring(t, { chatMachines });
  const post = (token, p = '/chat/completions', body = { model: 'x', messages: [] }, method = 'POST') => fetch(`${w.relayUrl}${p}`, { method,
    headers: { 'Content-Type': 'application/json', ...(token ? { Authorization: `Bearer ${token}` } : {}) }, ...(method === 'POST' ? { body: JSON.stringify(body) } : {}) });
  assert.equal((await post(null)).status, 401);
  assert.equal((await post('ncr_forged')).status, 401);
  const lease = await w.relay.open({ taskId: 'relay-1' });
  const models = await post(lease.token, '/models', null, 'GET');
  assert.deepEqual((await models.json()).data.map((m) => m.id), [REMOTE]);
  for (const p of ['/embeddings', '/../props', '/completions']) assert.equal((await post(lease.token, p)).status, 404, p);
  assert.equal((await fetch(w.relayUrl.replace(/\/v1$/, '/health'), { headers: { Authorization: `Bearer ${lease.token}` } })).status, 404);
  const r = await post(lease.token, '/chat/completions', { model: 'synthetic-elsewhere', messages: [{ role: 'user', content: 'QA-SYNTH' }], stream: true });
  assert.equal(r.status, 200);
  assert.match(await r.text(), /data: \[DONE\]/);
  const sent = fake.chats().at(-1);
  assert.equal(sent.body.model, REMOTE);
  assert.equal(sent.headers.authorization, undefined, 'the relay token is never forwarded');
  // A body over the cap is refused before anything is sent.
  const small = createEngineRelay({ chatMachines, target: w.target, url: 'http://unused.invalid/v1', bodyCap: 64 });
  const s = http.createServer((req, res) => { small.handle(req, res); });
  await new Promise((rr) => s.listen(0, '127.0.0.1', rr)); t.after(() => new Promise((rr) => s.close(rr)));
  const sl = await small.open({ taskId: 'relay-2' });
  const big = await fetch(`http://127.0.0.1:${s.address().port}/v1/chat/completions`, { method: 'POST', headers: { Authorization: `Bearer ${sl.token}` }, body: 'x'.repeat(1000) });
  assert.equal(big.status, 413);
  lease.close(); sl.close();
  assert.equal((await post(lease.token)).status, 401);
});

test('the relay never reaches past the on-this-network rules: link-local, public and redirects are refused', async (t) => {
  const redirecting = await fakeLlama(t, { redirect: true });
  const cases = [
    { address: '169.254.169.254', port: 80, want: /unreachable/ },
    { address: '8.8.8.8', port: 80, want: /not on this network|unreachable/ },
    { address: '127.0.0.1', port: redirecting.port, want: /redirect/ },
  ];
  for (const c of cases) {
    const t0 = { role: 'code', service: 'chatCode', machine: { id: 'm1', name: 'Synthetic Pi', address: c.address }, port: c.port, model: REMOTE, baseUrl: `http://${c.address}:${c.port}` };
    // No health cache: ready() passes, so the request itself meets serviceFetch.
    const chatMachines = createChatMachines({ machines: { chatTarget: (role) => (role === 'code' ? t0 : null), machine: () => null }, health: null });
    const relay = createEngineRelay({ chatMachines, target: () => chatMachines.target('code'), url: 'http://unused.invalid/v1' });
    const s = http.createServer((req, res) => { relay.handle(req, res); });
    await new Promise((r) => s.listen(0, '127.0.0.1', r));
    const lease = await relay.open({ taskId: 'net-1' });
    const r = await fetch(`http://127.0.0.1:${s.address().port}/v1/chat/completions`, { method: 'POST',
      headers: { Authorization: `Bearer ${lease.token}`, 'Content-Type': 'application/json' }, body: JSON.stringify({ messages: [] }), signal: AbortSignal.timeout(20000) });
    const body = await r.json();
    assert.equal(r.status, 502, `${c.address}: ${JSON.stringify(body)}`);
    assert.match(body.error.message, c.want, c.address);
    lease.close();
    await new Promise((r2) => s.close(r2));
  }
  assert.equal(redirecting.chats().length, 1, 'the redirect was answered once and never followed');
});

// Removed with the Node Code executor (the Rust front's crates replay these): the role-engine model-pin test and the nothing-assigned role/Planner/reviewer test.

test('startEngineRelayFromEnv: unset is no relay; set binds the code-network name, never all interfaces', async () => {
  const off = startEngineRelayFromEnv({}, { chatMachines: null, target: () => null });
  assert.equal(off.url, null); assert.equal(off.server, null);
  assert.throws(() => startEngineRelayFromEnv({ CODE_ENGINE_RELAY_PORT: '8095', CODE_EGRESS_HOST: 'bad host' }, { target: () => null }), /CODE_ENGINE_RELAY_HOST/);
  const lookups = [];
  const on = startEngineRelayFromEnv({ CODE_ENGINE_RELAY_PORT: '0', CODE_EGRESS_HOST: 'egress' }, { target: () => null });
  assert.equal(on.server, null, 'port 0 is not a port');
  const bound = startEngineRelayFromEnv({ CODE_ENGINE_RELAY_PORT: '18953', CODE_EGRESS_HOST: 'egress' }, { target: () => null,
    lookup: async (h) => { lookups.push(h); return { address: '127.0.0.1' }; } });
  assert.equal(bound.url, 'http://egress:18953/v1');
  await new Promise((r) => bound.server.once('listening', r));
  assert.deepEqual(lookups, ['egress']);
  assert.equal(bound.server.address().address, '127.0.0.1');
  await new Promise((r) => bound.server.close(r));
});

// ---- #1876 relay hardening ----
const { bindProblem } = require('./code-machine.cjs');
const net = require('node:net');
const T1876 = { machine: { id: 'm1', name: 'Synthetic' }, baseUrl: 'http://synthetic.invalid', model: 'synthetic-model' };

test('#1876 a bind failure (port in use) does not crash web: relay off, tasks refuse machineRelayOff', async (t) => {
  const blocker = http.createServer(); await new Promise((r) => blocker.listen(0, '127.0.0.1', r)); t.after(() => new Promise((r) => blocker.close(r)));
  const logs = [];
  const r = startEngineRelayFromEnv({ CODE_ENGINE_RELAY_PORT: String(blocker.address().port), CODE_ENGINE_RELAY_BIND: '127.0.0.1' },
    { target: () => T1876, chatMachines: { ready: async () => ({ ok: true }) }, log: (e) => logs.push(e) });
  assert.ok(r.url);
  const deadline = Date.now() + 5000;
  while (!logs.some((l) => l.event === 'relay.bind_failed') && Date.now() < deadline) await new Promise((x) => setTimeout(x, 20));
  assert.ok(logs.some((l) => l.event === 'relay.bind_failed'));
  assert.equal(r.url, null);
  await assert.rejects(r.relay.open({ taskId: 'x' }), (e) => e.code === 'machineRelayOff');
  assert.equal(r.server.listening, false);
});

test('#1876 CODE_ENGINE_RELAY_BIND is validated: unspecified, empty, non-IP and foreign addresses keep the relay off', async () => {
  for (const bad of ['0.0.0.0', '::', '', '  ', 'egress', 'not-an-ip', '203.0.113.9']) {
    const logs = [];
    const r = startEngineRelayFromEnv({ CODE_ENGINE_RELAY_PORT: '18961', CODE_ENGINE_RELAY_BIND: bad }, { target: () => T1876, log: (e) => logs.push(e) });
    await new Promise((x) => setTimeout(x, 50));
    assert.ok(logs.some((l) => l.event === 'relay.bind_rejected'), JSON.stringify(bad));
    assert.equal(r.url, null, JSON.stringify(bad));
    assert.equal(r.server.listening, false);
  }
  assert.equal(bindProblem('127.0.0.1'), null);
  assert.equal(bindProblem('10.9.9.9', () => ({ eth0: [{ address: '10.9.9.9' }] })), null);
  assert.match(bindProblem('10.9.9.8', () => ({ eth0: [{ address: '10.9.9.9' }] })), /interface/);
});

test('#1876 close() aborts the lease’s in-flight upstream requests', async (t) => {
  let upstreamAborted = false;
  const chatMachines = { ready: async () => ({ ok: true }), connectError: () => 'x',
    fetch: async (_u, init) => {
      const enc = new TextEncoder();
      const body = new ReadableStream({ start(c) { c.enqueue(enc.encode('data: 1\n\n')); init.signal.addEventListener('abort', () => { upstreamAborted = true; c.error(new Error('aborted')); }); } });
      return new Response(body, { status: 200, headers: { 'content-type': 'text/event-stream' } });
    } };
  const relay = createEngineRelay({ chatMachines, target: () => T1876, url: 'http://unused.invalid/v1' });
  const s = http.createServer((q, p) => { relay.handle(q, p); });
  await new Promise((r) => s.listen(0, '127.0.0.1', r)); t.after(() => new Promise((r) => { s.closeAllConnections(); s.close(r); }));
  const lease = await relay.open({ taskId: 'abort-1' });
  const res = await fetch(`http://127.0.0.1:${s.address().port}/v1/chat/completions`, { method: 'POST', headers: { Authorization: `Bearer ${lease.token}` }, body: '{"stream":true}' });
  const reader = res.body.getReader();
  await reader.read();
  const t0 = Date.now();
  lease.close();
  await Promise.race([reader.read().catch(() => ({ done: true })), new Promise((_, rej) => setTimeout(() => rej(Error('not cut')), 1000))]);
  assert.ok(Date.now() - t0 < 1000);
  assert.ok(upstreamAborted);
});

test('#1876 a token-less slowloris is dropped and a token-less flood holds no task slots', async (t) => {
  const relay = createEngineRelay({ chatMachines: { ready: async () => ({ ok: true }) }, target: () => T1876, url: 'http://unused.invalid/v1', maxConcurrent: 1 });
  const lease = await relay.open({ taskId: 'slots-1' });
  const logs = [];
  const r = startEngineRelayFromEnv({ CODE_ENGINE_RELAY_PORT: '18962', CODE_ENGINE_RELAY_BIND: '127.0.0.1' },
    { target: () => T1876, chatMachines: { ready: async () => ({ ok: true }) }, log: (e) => logs.push(e), limits: { headersTimeout: 300, requestTimeout: 1000, connectionsCheckingInterval: 50, maxConnections: 8 } });
  await new Promise((x) => r.server.once('listening', x));
  t.after(() => new Promise((x) => { r.server.closeAllConnections(); r.server.close(x); }));
  assert.equal(r.server.maxConnections, 8);
  const sock = net.connect(18962, '127.0.0.1');
  await new Promise((x) => sock.once('connect', x));
  sock.resume(); sock.write('POST /v1/chat/completions HTTP/1.1\r\nHost: x\r\n'); // never finishes the headers
  const closed = new Promise((x) => { sock.on('close', x); sock.on('error', () => {}); });
  await Promise.race([closed, new Promise((_, rej) => setTimeout(() => rej(Error('slowloris kept')), 3000))]);
  // Token-less POSTs with a body that never completes: refused 401 and no lease slot taken.
  const open = await Promise.all([1, 2, 3].map(async () => {
    const s2 = net.connect(18962, '127.0.0.1'); await new Promise((x) => s2.once('connect', x));
    s2.on('error', () => {}); s2.write('POST /v1/chat/completions HTTP/1.1\r\nHost: x\r\nContent-Length: 100\r\n\r\n{');
    return s2;
  }));
  await new Promise((x) => setTimeout(x, 100));
  for (const s2 of open) s2.destroy();
  // The (separately handled) task still has its single slot free.
  const direct = http.createServer((q, p) => { relay.handle(q, p); });
  await new Promise((x) => direct.listen(0, '127.0.0.1', x)); t.after(() => new Promise((x) => { direct.closeAllConnections(); direct.close(x); }));
  const m = await fetch(`http://127.0.0.1:${direct.address().port}/v1/models`, { headers: { Authorization: `Bearer ${lease.token}` } });
  assert.equal(m.status, 200);
  assert.equal(relay.active(), 1);
  lease.close();
});
