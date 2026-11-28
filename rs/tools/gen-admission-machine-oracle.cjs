'use strict';
// sbstndalton/noevia#3247 slice F (NOEVIA_RUST_ADMISSION_AUTHORITY): records
// bins/noevia-server/tests/fixtures/admission-machine-turn-node.v1.json, what Node's admission latch answers an ask
// for a machine's turn ({role, machine, model}), over loopback HTTP as the front calls it, with core's own modules
// behind it: server/inference-admission-lease.cjs (createAdmissionRoutes, holdMachine), server/chat-machines.cjs
// (createChatMachines: target, ready, beginTurn) and server/machine-health.cjs (createMachineHealth).
// bins/noevia-server/src/model_maint/machine_turns_tests.rs replays the same schedules against the front's own latch
// (crates/engine-admission latch + model_maint NativeHolds + machine_turns MachineSide + machine_service turn count).
//
//   node tools/gen-admission-machine-oracle.cjs <core checkout> <core commit> > bins/noevia-server/tests/fixtures/admission-machine-turn-node.v1.json
//
// Synthetic only: QA-named machines, a scripted fetch (no network), a scripted registry in place of the front's
// machine registry (what core's native-machines-client.cjs would answer: the chatTarget answer, or its `unavailable()`
// error, whose shape is copied below; the client itself blocks on a second process and is not started here).
const crypto = require('node:crypto');
const fs = require('node:fs');
const http = require('node:http');
const path = require('node:path');

const core = path.resolve(process.argv[2] || '');
const commit = String(process.argv[3] || '');
if (!process.argv[2] || !/^[0-9a-f]{40}$/.test(commit)) { console.error('usage: gen-admission-machine-oracle.cjs <core checkout> <core commit>'); process.exit(2); }
for (const level of ['log', 'info', 'warn', 'error']) console[level] = (...args) => process.stderr.write(`${args.map(String).join(' ')}\n`);
const FILES = ['server/inference-admission-lease.cjs', 'server/chat-machines.cjs', 'server/machine-health.cjs', 'server/native-machines-client.cjs'];
const sources = {};
for (const rel of FILES) sources[rel] = crypto.createHash('sha256').update(fs.readFileSync(path.join(core, rel))).digest('hex');
const { createAdmissionRoutes, PREFIX } = require(path.join(core, 'server/inference-admission-lease.cjs'));
const { createChatMachines } = require(path.join(core, 'server/chat-machines.cjs'));
const { createMachineHealth } = require(path.join(core, 'server/machine-health.cjs'));
const { json, readJson } = require(path.join(core, 'server/http.cjs'));

const SECRET = 's'.repeat(40);
const A = { epoch: 'a'.repeat(32), incarnation: 1 };
const B = { epoch: 'b'.repeat(32), incarnation: 1 };
const TTL_MS = 80;
const SETTLE_MS = 150;
// native-machines-client.cjs `unavailable()`.
const unavailable = () => Object.assign(Error('Inference machines are unavailable.'), { status: 503, code: 'machinesUnavailable' });

const M1 = { id: 'qa-m1', name: 'QA Pi', address: 'http://qa-pi.lan' };
const M2 = { id: 'qa-m2', name: 'QA Rock', address: 'http://qa-rock.lan' };
const target = (machine, model, port = 8080) => ({ role: 'smart', service: 'chatSmart', machine, port, model, baseUrl: `${machine.address}:${port}` });
const T1 = target(M1, 'qa-remote');
const T2 = target(M2, 'qa-remote', 9090);
const ASK = { role: 'smart', machine: 'qa-m1', model: 'qa-remote' };
const ASK2 = { role: 'smart', machine: 'qa-m2', model: 'qa-remote' };
const urls = (t) => ({ H: `${t.baseUrl}/health`, M: `${t.baseUrl}/v1/models`, P: `${t.baseUrl}/props?model=${encodeURIComponent(t.model)}` });
const PROPS = JSON.stringify({ default_generation_settings: { n_ctx: 16384 }, modalities: { vision: false } });
const serving = (t, ids = [t.model]) => { const u = urls(t); return { [u.H]: { status: 200 }, [u.M]: { status: 200, body: JSON.stringify({ data: ids.map((id) => ({ id })) }) }, [u.P]: { status: 200, body: PROPS } }; };
const UP = serving(T1);
const H1 = urls(T1).H, MODELS1 = urls(T1).M;

// A world: { target: <chatTarget answer> | null | 'throw', answers: { url: {status, body?} | {error} | {wait:true, ...} }, beginThrows? }
// Steps:
//   ['acquire', body]                  PUT <prefix>/<new ticket>
//   ['acquire-as', body, fence|null]   the same carrying another session's headers
//   ['reacquire', n, body]             a take with the ticket of granted lease n
//   ['acquire-abort', body]            the caller leaves while the ask waits (its ticket is given back)
//   ['acquire-given-back', body]       the ticket is given back while its hold is being taken
//   ['renew', n] | ['release', n]      the n-th lease granted in this schedule (-1: a ticket never latched)
//   ['session', s | null]              the authority's session changes
//   ['world', patch]                   the registry / the machines change (merged into the world)
//   ['wait', ms]
const SCENARIOS = [
  { name: 'grant-renew-release', world: { target: T1, answers: UP }, steps: [['acquire', ASK], ['renew', 0], ['release', 0], ['renew', 0], ['release', 0]] },
  { name: 'two-holders-count-two-turns', world: { target: T1, answers: UP }, steps: [['acquire', ASK], ['acquire', ASK], ['release', 0], ['release', 0], ['renew', 1], ['release', 1]] },
  { name: 'health-and-models-are-read-once-inside-the-cache', world: { target: T1, answers: UP }, steps: [['acquire', ASK], ['world', { answers: { [H1]: { status: 503 } } }], ['acquire', ASK], ['release', 0], ['release', 1]] },
  { name: 'role-runs-here', world: { target: null, answers: UP }, steps: [['acquire', ASK]] },
  { name: 'assignment-moved-to-another-machine', world: { target: T2, answers: { ...UP, ...serving(T2) } }, steps: [['acquire', ASK], ['acquire', ASK2], ['release', 0]] },
  { name: 'assignment-names-another-model', world: { target: target(M1, 'qa-other'), answers: UP }, steps: [['acquire', ASK], ['acquire', { ...ASK, model: 'qa-other ' }]] },
  { name: 'assignment-moves-and-returns', world: { target: T1, answers: UP }, steps: [['acquire', ASK], ['world', { target: null }], ['acquire', ASK], ['renew', 0], ['world', { target: T1 }], ['acquire', ASK], ['release', 0], ['release', 1]] },
  { name: 'registry-unreadable', world: { target: 'throw', answers: UP }, steps: [['acquire', ASK], ['world', { target: T1 }], ['acquire', ASK], ['release', 0]] },
  { name: 'turn-not-counted', world: { target: T1, answers: UP, beginThrows: true }, steps: [['acquire', ASK], ['world', { beginThrows: false }], ['acquire', ASK], ['release', 0]] },
  { name: 'machine-down-503', world: { target: T1, answers: { [H1]: { status: 503 } } }, steps: [['acquire', ASK]] },
  { name: 'machine-down-404', world: { target: T1, answers: { [H1]: { status: 404 } } }, steps: [['acquire', ASK]] },
  { name: 'machine-timeout', world: { target: T1, answers: { [H1]: { error: 'TimeoutError' } } }, steps: [['acquire', ASK]] },
  { name: 'machine-not-on-this-network', world: { target: T1, answers: { [H1]: { error: 'EPUBLICADDR' } } }, steps: [['acquire', ASK]] },
  { name: 'machine-refused', world: { target: T1, answers: { [H1]: { error: 'ECONNREFUSED' } } }, steps: [['acquire', ASK]] },
  { name: 'machine-not-found', world: { target: T1, answers: { [H1]: { error: 'ENOTFOUND' } } }, steps: [['acquire', ASK]] },
  { name: 'machine-redirects', world: { target: T1, answers: { [H1]: { error: 'redirect' } } }, steps: [['acquire', ASK]] },
  { name: 'machine-socket-error', world: { target: T1, answers: {} }, steps: [['acquire', ASK]] },
  { name: 'machine-wants-a-login-is-up', world: { target: T1, answers: { ...UP, [H1]: { status: 401 } } }, steps: [['acquire', ASK], ['release', 0]] },
  { name: 'machine-serves-another-model', world: { target: T1, answers: serving(T1, ['qa-other-1', 'qa-other-2', 'qa-other-3', 'qa-other-4']) }, steps: [['acquire', ASK]] },
  { name: 'machine-serves-nothing', world: { target: T1, answers: serving(T1, []) }, steps: [['acquire', ASK]] },
  { name: 'models-unreadable-is-not-the-wrong-model', world: { target: T1, answers: { ...UP, [MODELS1]: { status: 200, body: 'not json' } } }, steps: [['acquire', ASK], ['release', 0]] },
  { name: 'models-http-500-is-not-the-wrong-model', world: { target: T1, answers: { ...UP, [MODELS1]: { status: 500 } } }, steps: [['acquire', ASK], ['release', 0]] },
  { name: 'not-a-machine-ask', world: { target: T1, answers: UP }, steps: [
    ['acquire', { ...ASK, role: 'fast' }], ['acquire', { ...ASK, role: 'Smart' }], ['acquire', { ...ASK, role: null }], ['acquire', { machine: 'qa-m1', model: 'qa-remote' }],
    ['acquire', { ...ASK, machine: '' }], ['acquire', { ...ASK, machine: 5 }], ['acquire', { ...ASK, machine: null }], ['acquire', { role: 'smart', model: 'qa-remote' }],
    ['acquire', { ...ASK, machine: 'm'.repeat(1025) }], ['acquire', { role: 'smart', machine: 'qa-m1' }], ['acquire', { ...ASK, model: '' }], ['acquire', { ...ASK, model: 'm'.repeat(1025) }],
    ['acquire', { ...ASK, embedding: true }], ['acquire', { ...ASK, gate: 'chat' }], ['acquire', { ...ASK, diaryExchange: { user: 'u-synthetic' } }],
    ['acquire', { ...ASK, extra: true }], ['release', 0]] },
  { name: 'no-session-and-other-sessions-ask-nothing', session: null, world: { target: T1, answers: UP }, steps: [['acquire', ASK], ['session', A], ['acquire-as', ASK, B], ['acquire-as', ASK, { epoch: A.epoch, incarnation: 2 }], ['acquire-as', ASK, null], ['acquire', ASK], ['release', 0]] },
  { name: 'one-ticket-is-one-turn', world: { target: T1, answers: UP }, steps: [['acquire', ASK], ['reacquire', 0, ASK], ['release', 0], ['reacquire', 0, ASK], ['renew', 0]] },
  { name: 'unrenewed-lease-gives-its-turn-back', world: { target: T1, answers: UP }, steps: [['acquire', ASK], ['wait', 25], ['renew', 0], ['wait', 25], ['renew', 0], ['wait', 250], ['renew', 0], ['release', 0]] },
  { name: 'new-epoch-ends-the-turn', world: { target: T1, answers: UP }, steps: [['acquire', ASK], ['acquire', ASK], ['session', B], ['renew', 0], ['release', 1]] },
  { name: 'retired-start-ends-the-turn', world: { target: T1, answers: UP }, steps: [['acquire', ASK], ['session', null], ['renew', 0]] },
  { name: 'given-back-while-readiness-waits', world: { target: T1, answers: { ...UP, [H1]: { status: 200, wait: true } } }, steps: [['acquire-given-back', ASK]] },
  { name: 'caller-leaves-while-readiness-waits', world: { target: T1, answers: { ...UP, [H1]: { status: 200, wait: true } } }, steps: [['acquire-abort', ASK]] },
];

function normal(body) {
  if (!body || typeof body !== 'object') return body;
  const copy = { ...body };
  if (typeof copy.lease === 'string' && /^[0-9a-f]{32}$/.test(copy.lease)) copy.lease = '<lease>';
  return copy;
}

async function record(scenario) {
  const world = { beginThrows: false, ...scenario.world, answers: { ...scenario.world.answers } };
  const fetched = [];
  const counts = new Map();
  let waiting = [];
  const open = () => { for (const go of waiting.splice(0)) go(); };
  const scripted = async (url) => {
    fetched.push(String(url));
    const a = world.answers[String(url)];
    if (a?.wait) await new Promise((r) => waiting.push(r));
    if (!a || a.error === 'other') throw new Error('socket hang up');
    if (a.error === 'TimeoutError') throw Object.assign(new Error('The operation was aborted due to timeout'), { name: 'TimeoutError' });
    if (a.error === 'redirect') throw new TypeError('unexpected redirect');
    if (a.error) throw Object.assign(new Error(a.error), { code: a.error });
    return new Response(a.body ?? null, { status: a.status });
  };
  // The front's registry as core's native client presents it (inference-machines.cjs, `native: true`).
  const machines = {
    native: true,
    chatTarget(role) { if (world.target === 'throw') throw unavailable(); return role === 'smart' ? world.target : null; },
    beginTurn(id) {
      if (world.beginThrows) throw unavailable();
      counts.set(id, (counts.get(id) || 0) + 1);
      let done = false;
      return () => { if (done) return; done = true; const n = counts.get(id) - 1; if (n > 0) counts.set(id, n); else counts.delete(id); };
    },
  };
  const health = createMachineHealth({ fetchImpl: scripted });
  const chatMachines = createChatMachines({ machines, health, fetchImpl: scripted });
  let session = scenario.session === undefined ? A : scenario.session;
  const listeners = [];
  const authority = { current: () => session, onChange: (fn) => listeners.push(fn) };
  const refuse = (what) => () => { throw Error(`${what} is not a machine's turn`); };
  const routes = createAdmissionRoutes({ secret: SECRET, json, readJson, ttlMs: TTL_MS, settleMs: SETTLE_MS, log: () => {}, authority, chatMachines,
    // As index.cjs wires it: Diary exchanges are admitted here (so an ask naming both is refused in the exchange's words).
    modelManager: { enterInference: () => () => {} }, admitEngineModel: refuse('the budget check'), diaryExchange: { rateLimited: () => false } });
  const server = http.createServer(async (req, res) => { if (!await routes.handle(req, res)) { res.statusCode = 418; res.end(); } });
  await new Promise((r) => server.listen(0, '127.0.0.1', r));
  const base = `http://127.0.0.1:${server.address().port}${PREFIX}`;
  const own = scenario.session === undefined ? A : (scenario.steps.find((s) => s[0] === 'session' && s[1]) || [])[1] || A;
  const call = async (suffix, method, body, fence = own, signal) => {
    const headers = { 'content-type': 'application/json', 'x-noevia-store-token': SECRET };
    if (fence) { headers['x-noevia-admission-epoch'] = fence.epoch; headers['x-noevia-admission-incarnation'] = String(fence.incarnation); }
    const r = await fetch(`${base}${suffix}`, { method, signal, headers, body: body === undefined ? undefined : JSON.stringify(body) });
    const text = await r.text();
    const out = { status: r.status, body: text ? normal(JSON.parse(text)) : null };
    const hdr = {};
    if (r.headers.get('x-noevia-admission-code')) hdr.code = r.headers.get('x-noevia-admission-code');
    if (r.headers.get('retry-after')) hdr.retryAfter = r.headers.get('retry-after');
    if (Object.keys(hdr).length) out.hdr = hdr;
    return out;
  };
  const ticket = () => crypto.randomBytes(16).toString('hex');
  const settle = (ms = 30) => new Promise((r) => setTimeout(r, ms));
  const leases = [];
  const steps = [];
  let seen = 0;
  for (const [op, arg, extra] of scenario.steps) {
    const out = { op };
    if (op === 'acquire' || op === 'acquire-as' || op === 'reacquire') {
      const id = op === 'reacquire' ? leases[arg] : ticket();
      const r = await call(`/${id}`, 'PUT', op === 'reacquire' ? extra : arg, op === 'acquire-as' ? extra : own);
      if (r.status === 201) leases.push(id);
      Object.assign(out, r);
    } else if (op === 'acquire-abort') {
      const id = ticket();
      const controller = new AbortController();
      controller.signal.addEventListener('abort', () => { void call(`/${id}`, 'DELETE').catch(() => {}); });
      const pending = call(`/${id}`, 'PUT', arg, own, controller.signal).then(() => 'answered', () => 'gone');
      await settle();
      controller.abort();
      out.outcome = await pending;
      await settle();
      open();
      await settle();
    } else if (op === 'acquire-given-back') {
      const id = ticket();
      const pending = call(`/${id}`, 'PUT', arg);
      await settle();
      out.release = (await call(`/${id}`, 'DELETE')).status;
      await settle();
      open();
      Object.assign(out, await pending);
    } else if (op === 'renew') {
      Object.assign(out, await call(`/${arg < 0 ? ticket() : leases[arg]}/renew`, 'POST'));
    } else if (op === 'release') {
      Object.assign(out, await call(`/${arg < 0 ? ticket() : leases[arg]}`, 'DELETE'));
    } else if (op === 'session') {
      session = arg;
      for (const fn of listeners) fn(session);
    } else if (op === 'world') {
      if ('target' in arg) world.target = arg.target;
      if ('beginThrows' in arg) world.beginThrows = arg.beginThrows;
      Object.assign(world.answers, arg.answers || {});
    } else if (op === 'wait') {
      await settle(arg);
    } else throw Error(`unknown step ${op}`);
    await settle(10);
    // What the machines were asked at this step, the turns counted on each machine and the latches left.
    out.fetched = fetched.slice(seen);
    seen = fetched.length;
    out.turns = Object.fromEntries([...counts].sort());
    out.open = routes.latches.size();
    steps.push(out);
  }
  await settle(SETTLE_MS + TTL_MS + 60);
  server.closeAllConnections();
  await new Promise((r) => server.close(r));
  return { name: scenario.name, world: scenario.world, ...(scenario.session === null ? { session: null } : {}), schedule: scenario.steps, steps,
    after: { fetched: fetched.slice(seen), turns: Object.fromEntries([...counts].sort()), open: routes.latches.size() } };
}

(async () => {
  const scenarios = [];
  for (const scenario of SCENARIOS) scenarios.push(await record(scenario));
  process.stdout.write(`${JSON.stringify({
    version: 1,
    recordedFrom: `core ${commit} server/inference-admission-lease.cjs (createAdmissionRoutes over loopback HTTP) + chat-machines.cjs + machine-health.cjs`,
    coreCommit: commit, sources, node: process.version, ttlMs: TTL_MS, settleMs: SETTLE_MS,
    sessions: { own: A, other: B },
    scenarios,
  }, null, 1)}\n`);
})().catch((e) => { console.error(e); process.exit(1); });
