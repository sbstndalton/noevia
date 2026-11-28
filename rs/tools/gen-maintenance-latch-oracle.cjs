'use strict';
// sbstndalton/noevia#3247 slice F: records bins/noevia-server/tests/fixtures/maintenance-latch-node.v1.json, what
// Node's maintenance latch (core server/model-maintenance-lease.cjs createLeaseRoutes, over loopback HTTP as the
// front calls it) answers synthetic schedules, and which holds and barriers it takes and gives back at each step.
// bins/noevia-server/tests/maintenance_latch_native.rs replays the same schedules against the Rust latch
// (bins/noevia-server/src/model_maint/native_latch.rs).
//
//   node tools/gen-maintenance-latch-oracle.cjs <core checkout> <core commit> > bins/noevia-server/tests/fixtures/maintenance-latch-node.v1.json
//
// Two kinds of schedule:
//   gate "scripted": the hold is a script (ok | busy | chat | fail per ask), so the table itself is recorded;
//   gate "real":     the hold and the barrier are core's own maintenance gate (inference-maintenance.cjs holdLocal and
//                    barrier, as index.cjs wires them), with ['enter'] / ['leave'] for an inference of this process.
// Synthetic only: no engine, no model, no account data. Real time with short limits; every wait has a wide margin.
const http = require('node:http');
const path = require('node:path');

const core = path.resolve(process.argv[2] || '');
const commit = String(process.argv[3] || '');
if (!process.argv[2] || !/^[0-9a-f]{40}$/.test(commit)) { console.error('usage: gen-maintenance-latch-oracle.cjs <core checkout> <core commit>'); process.exit(2); }
const { createLeaseRoutes, PREFIX } = require(path.join(core, 'server/model-maintenance-lease.cjs'));
const { createMaintenanceGate } = require(path.join(core, 'server/inference-maintenance.cjs'));
const { json } = require(path.join(core, 'server/http.cjs'));

const SECRET = 's'.repeat(40);
const LIMITS = { ttlMs: 300, hardMs: 900, maxMs: 2000, tombstones: 1024 };
const BUSY = 'Inference is busy. Wait for requests to finish before changing native presets.';
const [A, B, C, D, E] = ['a', 'b', 'c', 'd', 'e'].map((c) => c.repeat(32));
const X = '0123456789abcdef0123456789abcdef';

// Steps:
//   ['acquire', body | undefined]          POST <prefix> (undefined: no body)
//   ['acquire-raw', text]                  POST <prefix> with this exact body text
//   ['renew', n] | ['release', n]          the n-th distinct latch granted in this schedule
//   ['release-ticket', t]                  DELETE <prefix>/ticket/<t>
//   ['require', t]                         POST <prefix>/recovery/<t>
//   ['complete', t, n, generation]         DELETE <prefix>/recovery/<t> {lease: latch n, generation}
//   ['complete-raw', t, text]              the same with this exact body text ("<lease:n>" names latch n)
//   ['raw', method, suffix]                any call under (or beside) the prefix
//   ['wait', ms]
//   ['enter'] | ['leave']                  gate "real" only: an inference of this process starts / ends
const SCENARIOS = [
  { name: 'grant-renew-release', steps: [['acquire', {}], ['renew', 0], ['release', 0], ['renew', 0], ['release', 0]] },
  { name: 'no-body-and-blank-bodies-are-an-empty-ask', steps: [['acquire', undefined], ['acquire-raw', ''], ['acquire-raw', '  \n\t'], ['acquire', {}]] },
  { name: 'cap-is-clamped', steps: [['acquire', { maxMs: 1 }], ['acquire', { maxMs: 1500 }], ['acquire', { maxMs: 999999 }], ['acquire', { maxMs: -5 }], ['acquire-raw', '{"maxMs":1200.0}'], ['acquire-raw', '{"maxMs":1e3}'], ['acquire', { maxMs: 0 }]] },
  { name: 'not-an-ask-is-400-and-holds-nothing', steps: [
    ['acquire-raw', '{"maxMs":1.5}'], ['acquire-raw', '{"maxMs":"5"}'], ['acquire-raw', '{"maxMs":null}'], ['acquire-raw', '{"x":1}'],
    ['acquire-raw', '[]'], ['acquire-raw', 'nope'], ['acquire-raw', '"s"'], ['acquire-raw', '5'], ['acquire-raw', 'null'],
    ['acquire-raw', '{"ticket":"abc"}'], ['acquire-raw', '{"ticket":5}'], ['acquire-raw', `{"ticket":"${A.toUpperCase()}"}`],
    ['acquire-raw', '{"recovery":"yes"}'], ['acquire-raw', '{"recovery":null}'], ['acquire-raw', '{"recovery":1}'],
    ['acquire-raw', '{"maxMs":9007199254740993}'], ['acquire-raw', '{"maxMs":1e400}'], ['acquire-raw', ' '.repeat(5000)],
    ['acquire-raw', `{"maxMs":1500,"ticket":"${A}","recovery":false,"more":true}`], ['acquire', {}]] },
  { name: 'one-ticket-is-one-latch', steps: [['acquire', { ticket: A }], ['acquire', { ticket: A }], ['acquire', { ticket: A, maxMs: 1500 }], ['release-ticket', A], ['acquire', { ticket: A }], ['renew', 0], ['release-ticket', A], ['acquire', { ticket: A }]] },
  { name: 'ticket-given-back-before-its-ask', steps: [['release-ticket', B], ['acquire', { ticket: B }], ['acquire', {}], ['acquire', { ticket: C }]] },
  { name: 'released-by-id-the-ticket-may-ask-again', steps: [['acquire', { ticket: A }], ['release', 0], ['acquire', { ticket: A }], ['renew', 0], ['renew', 1]] },
  { name: 'tombstones-saturate-and-refuse', limits: { tombstones: 2 }, steps: [['acquire', { ticket: E }], ['release-ticket', A], ['release-ticket', B], ['release-ticket', A], ['acquire', {}], ['release-ticket', C], ['acquire', {}], ['acquire', { ticket: D }], ['acquire', { ticket: A }], ['acquire', { ticket: C }], ['acquire', { ticket: E }], ['renew', 0], ['release', 0], ['acquire', { ticket: E }]] },
  { name: 'hold-refusals', holds: ['busy', 'chat', 'fail', 'ok'], steps: [['acquire', {}], ['acquire', { ticket: A }], ['acquire', {}], ['acquire', { ticket: A }], ['renew', 0]] },
  { name: 'recovery-flag-reaches-the-hold', steps: [['acquire', { recovery: true }], ['acquire', { recovery: false }], ['acquire', {}]] },
  { name: 'unrenewed-latch-ends-and-owes-a-recovery', steps: [['acquire', { ticket: A }], ['wait', 150], ['renew', 0], ['wait', 450], ['renew', 0], ['release', 0], ['acquire', {}], ['complete', A, 1, 2], ['acquire', { recovery: true }], ['complete', A, 2, 2], ['complete', A, 2, 3], ['complete', A, 2, 3], ['complete', A, 1, 2]] },
  { name: 'unticketed-latch-owes-under-its-own-id', steps: [['acquire', {}], ['wait', 450], ['acquire', { recovery: true }], ['complete', B, 1, 2], ['complete-raw', '<lease:0>', '{"lease":"<lease:1>","generation":2}'], ['complete-raw', '<lease:0>', '{"lease":"<lease:1>","generation":2}']] },
  { name: 'renewed-to-its-hard-cap-then-ends', steps: [['acquire', { ticket: A }], ['wait', 200], ['renew', 0], ['wait', 200], ['renew', 0], ['wait', 200], ['renew', 0], ['wait', 200], ['renew', 0], ['wait', 250], ['renew', 0], ['release', 0]] },
  { name: 'longer-cap-outlives-the-default', steps: [['acquire', { maxMs: 1500 }], ['wait', 250], ['renew', 0], ['wait', 250], ['renew', 0], ['wait', 250], ['renew', 0], ['wait', 250], ['renew', 0], ['wait', 250], ['renew', 0], ['wait', 450], ['renew', 0]] },
  { name: 'repair-proof-refusals', steps: [['require', A], ['require', A], ['acquire', { recovery: true }], ['complete', A, 0, 2], ['complete', B, 0, 1], ['require', B], ['complete', B, 0, 1],
    ['complete-raw', A, ''], ['complete-raw', A, '{"lease":"zz","generation":1}'], ['complete-raw', A, '{"lease":"<lease:0>","generation":0}'], ['complete-raw', A, '{"lease":"<lease:0>","generation":-1}'],
    ['complete-raw', A, '{"lease":"<lease:0>","generation":"1"}'], ['complete-raw', A, '{"lease":"<lease:0>","generation":1,"x":1}'], ['complete-raw', A, '{"lease":"<lease:0>"}'], ['complete-raw', A, '[]'],
    ['complete', A, 0, 1], ['complete', B, 0, 1], ['acquire', { recovery: true }], ['complete', B, 1, 2], ['complete', A, 1, 2]] },
  { name: 'repair-under-an-unknown-or-ended-latch', steps: [['require', A], ['complete-raw', A, `{"lease":"${X}","generation":1}`], ['acquire', { recovery: true }], ['release', 0], ['complete', A, 0, 1], ['acquire', { recovery: true }], ['wait', 450], ['complete', A, 1, 2]] },
  { name: 'recovery-keys-overflow-saturates', limits: { tombstones: 2 }, steps: [['require', A], ['require', B], ['acquire', { recovery: true }], ['require', C], ['acquire', {}], ['acquire', { recovery: true }], ['complete', A, 0, 1], ['renew', 0]] },
  { name: 'completed-recoveries-saturate', limits: { tombstones: 2 }, steps: [['require', A], ['acquire', { recovery: true }], ['complete', A, 0, 1], ['acquire', {}], ['require', B], ['acquire', { recovery: true }], ['complete', B, 2, 3], ['acquire', {}], ['require', A], ['require', C], ['acquire', { recovery: true }]] },
  { name: 'not-a-latch', steps: [['raw', 'GET', ''], ['raw', 'PUT', ''], ['raw', 'DELETE', ''], ['raw', 'POST', '/zz'], ['raw', 'POST', `/${X}/renew`], ['raw', 'DELETE', `/${X}`], ['raw', 'GET', `/${X}`], ['raw', 'DELETE', `/${X}/renew`],
    ['raw', 'POST', `/${X}`], ['raw', 'PUT', `/${X}/renew`], ['raw', 'POST', `/ticket/${X}`], ['raw', 'GET', `/ticket/${X}`], ['raw', 'DELETE', '/ticket/zz'], ['raw', 'DELETE', `/ticket/${X}/more`], ['raw', 'GET', `/recovery/${X}`], ['raw', 'PUT', `/recovery/${X}`],
    ['raw', 'POST', '/recovery/zz'], ['raw', 'DELETE', '/recovery/zz'], ['raw', 'POST', `/${X}/renew/x`], ['raw', 'POST', `/${X.toUpperCase()}/renew`], ['raw', 'POST', `/${X.slice(1)}/renew`], ['raw', 'POST', '/'], ['raw', 'POST', 'x'], ['raw', 'POST', '?x=1'], ['raw', 'DELETE', `/${X}?x=1`]] },
  // Core's own gate behind the latch: what the hold and the barrier really refuse.
  { name: 'real-gate-one-latch-at-a-time', gate: 'real', steps: [['acquire', { ticket: A }], ['acquire', { ticket: B }], ['acquire', {}], ['acquire', { ticket: A }], ['release', 0], ['acquire', { ticket: B }], ['release', 1]] },
  { name: 'real-gate-busy-while-an-inference-runs', gate: 'real', steps: [['enter'], ['acquire', {}], ['acquire', { ticket: A }], ['leave'], ['acquire', { ticket: A }], ['release', 0]] },
  { name: 'real-gate-owed-recovery-refuses-all-but-the-repair', gate: 'real', steps: [['acquire', { ticket: A }], ['wait', 450], ['acquire', {}], ['acquire', { ticket: B }], ['acquire', { recovery: true }], ['acquire', { recovery: true, ticket: C }], ['complete', A, 1, 2], ['acquire', {}], ['release', 1], ['acquire', {}], ['release', 2]] },
  { name: 'real-gate-required-recovery-refuses-until-proven', gate: 'real', steps: [['require', A], ['acquire', {}], ['acquire', { recovery: true }], ['complete', A, 0, 2], ['acquire', {}], ['complete', A, 0, 1], ['release', 0], ['acquire', {}], ['release', 1]] },
];

function scriptedHold(script, effects) {
  let n = 0;
  return ({ recovery = false } = {}) => {
    const outcome = script.shift() || 'ok';
    if (outcome === 'busy') { effects.push(`refused:busy:recovery=${recovery}`); throw Object.assign(new Error(BUSY), { status: 409 }); }
    if (outcome === 'chat') { effects.push(`refused:chat:recovery=${recovery}`); throw Object.assign(new Error(BUSY), { status: 409, chatActive: true }); }
    if (outcome === 'fail') { effects.push(`refused:fail:recovery=${recovery}`); throw new Error('synthetic failure'); }
    const k = n++;
    effects.push(`held#${k}:recovery=${recovery}`);
    return () => effects.push(`released#${k}`);
  };
}

async function record(scenario) {
  const limits = { ...LIMITS, ...(scenario.limits || {}) };
  const effects = [];
  const real = scenario.gate === 'real';
  let hold, barrier;
  if (real) {
    const gate = createMaintenanceGate({ log: () => {} });
    hold = (options) => gate.holdLocal(undefined, options);
    barrier = () => gate.barrier('Interrupted maintenance is being recovered.', { recovery: true });
    scenario.gateRef = gate;
  } else {
    hold = scriptedHold([...(scenario.holds || [])], effects);
    barrier = () => { effects.push('barrier'); return () => effects.push('unbarred'); };
  }
  const routes = createLeaseRoutes({ secret: SECRET, json, hold, barrier, log: () => {}, ttlMs: limits.ttlMs, hardMs: limits.hardMs, maxMs: limits.maxMs, ticketTombstones: limits.tombstones });
  const server = http.createServer(async (req, res) => { if (!await routes.handle(req, res)) { res.statusCode = 418; res.end(); } });
  await new Promise((r) => server.listen(0, '127.0.0.1', r));
  const base = `http://127.0.0.1:${server.address().port}${PREFIX}`;
  const ids = [];
  const indexOf = (id) => { let i = ids.indexOf(id); if (i < 0) { ids.push(id); i = ids.length - 1; } return i; };
  const named = (text) => String(text).replace(/<lease:(\d+)>/g, (_, n) => ids[Number(n)] || 'f'.repeat(32));
  async function call(method, suffix, body) {
    const headers = { 'x-noevia-store-token': SECRET };
    if (body !== undefined) headers['content-type'] = 'application/json';
    const res = await fetch(base + suffix, { method, headers, body });
    const text = await res.text();
    let parsed = null;
    if (text) { try { parsed = JSON.parse(text); } catch { parsed = { unreadable: text.slice(0, 80) }; } }
    if (res.status === 204) parsed = null;
    if (parsed && typeof parsed.lease === 'string' && /^[0-9a-f]{32}$/.test(parsed.lease)) parsed = { ...parsed, lease: `<lease:${indexOf(parsed.lease)}>` };
    return { status: res.status, body: parsed };
  }
  const steps = [];
  const leaves = [];
  for (const step of scenario.steps) {
    const [kind, a, b, c] = step;
    let answer = null;
    if (kind === 'acquire') answer = await call('POST', '', a === undefined ? undefined : JSON.stringify(a));
    else if (kind === 'acquire-raw') answer = await call('POST', '', a);
    else if (kind === 'renew') answer = await call('POST', `/${ids[a]}/renew`);
    else if (kind === 'release') answer = await call('DELETE', `/${ids[a]}`);
    else if (kind === 'release-ticket') answer = await call('DELETE', `/ticket/${a}`);
    else if (kind === 'require') answer = await call('POST', `/recovery/${a}`);
    else if (kind === 'complete') answer = await call('DELETE', `/recovery/${a}`, JSON.stringify({ lease: ids[b], generation: c }));
    else if (kind === 'complete-raw') answer = await call('DELETE', `/recovery/${named(a)}`, named(b));
    else if (kind === 'raw') answer = await call(a, b);
    else if (kind === 'wait') { await new Promise((r) => setTimeout(r, a)); answer = { status: 0, body: null }; }
    else if (kind === 'enter') { leaves.push(scenario.gateRef.enter()); answer = { status: 0, body: null }; }
    else if (kind === 'leave') { leaves.pop()(); answer = { status: 0, body: null }; }
    else throw new Error(`unknown step ${kind}`);
    steps.push({ step, status: answer.status, body: answer.body, ...(real ? {} : { effects: effects.splice(0) }) });
  }
  server.closeAllConnections?.();
  await new Promise((r) => server.close(r));
  return { name: scenario.name, gate: real ? 'real' : 'scripted', limits, holds: scenario.holds || [], steps };
}

(async () => {
  const scenarios = [];
  for (const scenario of SCENARIOS) scenarios.push(await record(scenario));
  // The trust check, once: without the secret, or as a proxied request, the route is the same 404 as an unknown path.
  const routes = createLeaseRoutes({ secret: SECRET, json, hold: () => () => {}, log: () => {} });
  const server = http.createServer(async (req, res) => { if (!await routes.handle(req, res)) { res.statusCode = 418; res.end(); } });
  await new Promise((r) => server.listen(0, '127.0.0.1', r));
  const url = `http://127.0.0.1:${server.address().port}${PREFIX}`;
  const untrusted = [];
  for (const [why, headers] of [['no secret', {}], ['wrong secret', { 'x-noevia-store-token': 'x'.repeat(40) }], ['proxied', { 'x-noevia-store-token': SECRET, 'x-forwarded-for': '203.0.113.9' }], ['client ip', { 'x-noevia-store-token': SECRET, 'x-noevia-client-ip': '203.0.113.9' }]]) {
    const res = await fetch(url, { method: 'POST', headers });
    untrusted.push({ why, status: res.status, body: await res.json().catch(() => null) });
  }
  await new Promise((r) => server.close(r));
  process.stdout.write(`${JSON.stringify({ source: 'noevia-core server/model-maintenance-lease.cjs createLeaseRoutes', coreCommit: commit, prefix: PREFIX, untrusted, scenarios }, null, 1)}\n`);
  process.exit(0);
})().catch((e) => { console.error(e); process.exit(1); });
