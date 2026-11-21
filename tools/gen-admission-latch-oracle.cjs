'use strict';
// sbstndalton/noevia#2972: records crates/engine-admission/tests/fixtures/inference-admission-latch-node.v2.json,
// what Node's admission latch registry (core server/inference-admission-lease.cjs createAdmissionRoutes, over
// loopback HTTP as the front calls it) answers synthetic schedules, and which holds it takes and gives back at
// each step. crates/engine-admission/tests/latch_oracle.rs replays the same schedules against the Rust registry.
//
//   node tools/gen-admission-latch-oracle.cjs <core checkout> <core commit> > crates/engine-admission/tests/fixtures/inference-admission-latch-node.v2.json
//
// Synthetic holds only (core tools/admission-oracle-scenarios.cjs `holds`): no engine, no model, no account data.
const crypto = require('node:crypto');
const http = require('node:http');
const path = require('node:path');

const core = path.resolve(process.argv[2] || '');
const commit = String(process.argv[3] || '');
if (!process.argv[2] || !/^[0-9a-f]{40}$/.test(commit)) { console.error('usage: gen-admission-latch-oracle.cjs <core checkout> <core commit>'); process.exit(2); }
const { createAdmissionRoutes, PREFIX } = require(path.join(core, 'server/inference-admission-lease.cjs'));
const { json, readJson } = require(path.join(core, 'server/http.cjs'));
const { holds, SCENARIOS } = require(path.join(core, 'tools/admission-oracle-scenarios.cjs'));

const SECRET = 's'.repeat(40);
const A = { epoch: 'a'.repeat(32), incarnation: 1 };
const B = { epoch: 'b'.repeat(32), incarnation: 1 };
const TTL_MS = 80;
const SETTLE_MS = 150;
const TUNING = { status: 503, message: 'A model is being tuned.', code: 'inferenceMaintenance' };

// Steps, beyond core's ['acquire', body] | ['acquire-abort', body] | ['renew', n] | ['release', n] | ['wait', ms]:
//   ['session', s | null]             the authority's session changes (a restarted front: a new epoch; null: retired)
//   ['acquire-as', body, fence]       a take carrying another session's headers (null: none)
//   ['renew-as', n, fence]
//   ['reacquire', n, body]            a take with the ticket of granted lease n
//   ['acquire-given-back', body]      the ticket is given back while its hold is still being taken
//   ['raw', method, suffix]           a call that is not a ticket's
//   ['cover', n, route] | ['settle', n]   chat port S8: the call a gate lease covers, and its end
const REGISTRY = [
  { name: 'no-session-fails-closed', session: null, spec: { gate: {} }, steps: [['acquire', { model: 'm' }], ['renew-as', -1, A], ['session', A], ['acquire', { model: 'm' }], ['renew', 0], ['release', 0]] },
  { name: 'another-session-is-410', spec: { gate: {} }, steps: [['acquire-as', { model: 'm' }, B], ['acquire-as', { model: 'm' }, { epoch: A.epoch, incarnation: 2 }], ['acquire-as', { model: 'm' }, null], ['acquire', { model: 'm' }], ['renew-as', 0, B], ['renew-as', 0, null], ['renew', 0], ['release', 0]] },
  { name: 'restarted-front-new-epoch-ends-every-latch', spec: { gate: { header: 'abc123' }, diary: {} }, steps: [['acquire', { model: 'm' }], ['acquire', { model: 'e', embedding: true }], ['acquire', { diaryExchange: { user: 'u-synthetic' } }], ['session', B], ['renew', 0], ['renew-as', 0, B], ['acquire', { model: 'm' }], ['acquire-as', { model: 'm' }, B], ['renew-as', 3, B], ['release', 3]] },
  { name: 'retired-start-ends-every-latch', spec: { gate: {} }, steps: [['acquire', { model: 'm' }], ['acquire', { gate: 'chat' }], ['session', null], ['renew', 0], ['acquire', { model: 'm' }], ['release', 0]] },
  { name: 'new-incarnation-same-epoch-keeps-latches', spec: { gate: {} }, steps: [['acquire', { model: 'm' }], ['session', { epoch: A.epoch, incarnation: 2 }], ['renew', 0], ['renew-as', 0, { epoch: A.epoch, incarnation: 2 }], ['release', 0]] },
  { name: 'ticket-latched-twice-409-given-back-404', spec: { gate: {} }, steps: [['acquire', { model: 'm' }], ['reacquire', 0, { model: 'm' }], ['release', 0], ['reacquire', 0, { model: 'm' }], ['renew', 0], ['release', 0]] },
  { name: 'given-back-while-queued', spec: { gate: { wait: true, header: 'abc123' } }, steps: [['acquire-given-back', { model: 'm' }]] },
  { name: 'given-back-while-gate-waits', spec: { exchangeWait: true }, steps: [['acquire-given-back', { gate: 'chat' }]] },
  { name: 'renewed-past-ttl-then-expires', spec: { gate: {} }, steps: [['acquire', { model: 'm' }], ['wait', 25], ['renew', 0], ['wait', 25], ['renew', 0], ['wait', 25], ['renew', 0], ['wait', 250], ['renew', 0], ['release', 0]] },
  { name: 'not-a-ticket', spec: {}, steps: [['raw', 'PUT', '/XYZ'], ['raw', 'POST', '/XYZ/renew'], ['raw', 'DELETE', '/XYZ'], ['raw', 'PUT', `/${'0'.repeat(31)}`]] },
  { name: 'engine-queue-full-503', spec: { gate: { refuse: { status: 503, publicMessage: 'Too many requests are waiting for the model. Try again shortly.', code: 'queue_full' } } }, steps: [['acquire', { model: 'm' }], ['acquire', { model: 'm' }]] },
  { name: 'engine-refused-429-and-odd-code', spec: { gate: { refuse: { status: 429, publicMessage: 'Slow down.', code: 'not a header value' } } }, steps: [['acquire', { model: 'm' }]] },
  { name: 'engine-refused-409-odd-code', spec: { gate: { refuse: { status: 409, publicMessage: 'Busy.', code: 'not a header value' } } }, steps: [['acquire', { model: 'm' }]] },
  { name: 'gate-chat-grant-renew-release', spec: {}, steps: [['acquire', { gate: 'chat' }], ['renew', 0], ['release', 0], ['renew', 0]] },
  { name: 'gate-diary-grant', spec: {}, steps: [['acquire', { gate: 'diary' }], ['release', 0]] },
  { name: 'gate-chat-refused-retry-after', spec: { maintenance: TUNING }, steps: [['acquire', { gate: 'chat' }]] },
  { name: 'gate-diary-refused-no-retry-after', spec: { maintenance: { status: 503, message: 'A model is being tuned.' } }, steps: [['acquire', { gate: 'diary' }]] },
  { name: 'gate-refusal-other-status', spec: { maintenance: { status: 409, message: 'internal words' } }, steps: [['acquire', { gate: 'chat' }]] },
  { name: 'gate-unknown', spec: {}, steps: [['acquire', { gate: 'x' }], ['acquire', { gate: 'chat', model: 'm' }], ['acquire', { gate: null }]] },
  { name: 'gate-caller-leaves', spec: { exchangeWait: true }, steps: [['acquire-abort', { gate: 'chat' }]] },
  { name: 'gate-covers-one-call-of-its-route', spec: { gate: {} }, steps: [['acquire', { gate: 'chat' }], ['acquire', { model: 'm' }], ['cover', 0, 'diary'], ['cover', 1, 'chat'], ['cover', 0, 'chat'], ['cover', 0, 'chat'], ['settle', 0], ['release', 0], ['release', 1]] },
  { name: 'gate-ended-lease-waits-for-its-covered-call', spec: {}, steps: [['acquire', { gate: 'chat' }], ['cover', 0, 'chat'], ['release', 0], ['wait', 20], ['settle', 0], ['settle', 0]] },
  { name: 'gate-covered-call-never-settles', spec: {}, steps: [['acquire', { gate: 'chat' }], ['cover', 0, 'chat'], ['release', 0], ['wait', 200], ['settle', 0]] },
  { name: 'gate-covered-lease-expires-then-settles', spec: {}, steps: [['acquire', { gate: 'diary' }], ['cover', 0, 'diary'], ['wait', 110], ['renew', 0], ['settle', 0]] },
  { name: 'odd-asks', spec: {}, steps: [['acquire', null], ['acquire', 5], ['acquire', 'm'], ['acquire', []], ['acquire', { model: 'm', role: 'smart', machine: '' }], ['acquire', { model: 'm', machine: 'm1' }]] },
];

function normal(body) {
  if (!body || typeof body !== 'object') return body;
  const copy = { ...body };
  if (typeof copy.lease === 'string' && /^[0-9a-f]{32}$/.test(copy.lease)) copy.lease = '<lease>';
  return copy;
}

async function record(scenario) {
  const log = [];
  const { options, open } = holds(scenario.spec, log);
  let session = scenario.session === undefined ? A : scenario.session;
  const listeners = [];
  const authority = { current: () => session, onChange: (fn) => listeners.push(fn) };
  const routes = createAdmissionRoutes({ secret: SECRET, json, readJson, ttlMs: TTL_MS, settleMs: SETTLE_MS, log: () => {}, authority, ...options });
  const server = http.createServer(async (req, res) => { if (!await routes.handle(req, res)) { res.statusCode = 418; res.end(); } });
  await new Promise((r) => server.listen(0, '127.0.0.1', r));
  const base = `http://127.0.0.1:${server.address().port}${PREFIX}`;
  // The fence a call carries unless the step names one: the session the schedule started with (a front
  // keeps sending its own epoch and the incarnation it issued).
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
  const covers = [];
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
      // The front's ticket is given back when its caller leaves (lib.rs Pending).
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
    } else if (op === 'renew' || op === 'renew-as') {
      const id = arg < 0 ? ticket() : leases[arg];
      Object.assign(out, await call(`/${id}/renew`, 'POST', undefined, op === 'renew-as' ? extra : own));
    } else if (op === 'release') {
      Object.assign(out, await call(`/${leases[arg]}`, 'DELETE'));
    } else if (op === 'raw') {
      Object.assign(out, await call(extra, arg, arg === 'PUT' ? { model: 'm' } : undefined));
    } else if (op === 'session') {
      session = arg;
      for (const fn of listeners) fn(session);
    } else if (op === 'cover') {
      const settleCall = routes.covers({ headers: { 'x-noevia-admission-lease': leases[arg] } }, extra);
      out.covered = Boolean(settleCall);
      if (settleCall) covers[arg] = settleCall;
    } else if (op === 'settle') {
      covers[arg]();
    } else if (op === 'wait') {
      await settle(arg);
    } else throw Error(`unknown step ${op}`);
    await settle(10);
    out.holds = log.slice(seen);
    seen = log.length;
    out.open = routes.latches.size();
    steps.push(out);
  }
  await settle(SETTLE_MS + TTL_MS + 60);
  server.closeAllConnections();
  await new Promise((r) => server.close(r));
  return { name: scenario.name, spec: scenario.spec, ...(scenario.session === null ? { session: null } : {}), schedule: scenario.steps, steps, after: log.slice(seen), open: routes.latches.size() };
}

(async () => {
  const scenarios = [];
  for (const scenario of [...SCENARIOS, ...REGISTRY]) scenarios.push(await record(scenario));
  process.stdout.write(`${JSON.stringify({
    version: 2,
    recordedFrom: `core ${commit} server/inference-admission-lease.cjs (createAdmissionRoutes over loopback HTTP)`,
    node: process.version, ttlMs: TTL_MS, settleMs: SETTLE_MS, gateWaitMs: 3000,
    sessions: { own: A, other: B },
    scenarios,
  }, null, 1)}\n`);
})().catch((e) => { console.error(e); process.exit(1); });
