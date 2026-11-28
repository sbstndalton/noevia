#!/usr/bin/env node
'use strict';
// #3245: Node oracle for the throughput-sweep HTTP wiring (lease take/release/watch, 409/503 mapping).
// Runs core's REAL server/routes/models.cjs createModelRoutes + server/benchmark-sweep-guard.cjs
// createSweepGuard and records every scenario's HTTP status, JSON body, Cache-Control header,
// lease lifecycle events and forwarded loader calls into tests/fixtures/sweep-wiring-node.v1.json.
//
// Usage:
//   node rs/bins/noevia-server/tests/sweep-wiring-oracle.cjs > rs/bins/noevia-server/tests/fixtures/sweep-wiring-node.v1.json
//   node rs/bins/noevia-server/tests/sweep-wiring-oracle.cjs --check rs/bins/noevia-server/tests/fixtures/sweep-wiring-node.v1.json

const crypto = require('node:crypto');
const fs = require('node:fs');
const path = require('node:path');

const CORE = process.env.NOEVIA_CORE_CHECKOUT
  ? path.resolve(process.env.NOEVIA_CORE_CHECKOUT)
  : path.resolve(__dirname, '../../../../core');
const SERVER = path.join(CORE, 'server');

const { createModelRoutes } = require(path.join(SERVER, 'routes/models.cjs'));
const rerankSettings = require(path.join(SERVER, 'rerank-settings.cjs'));
rerankSettings.install({ withSettings: (fn) => fn() });

function sha256(rel) {
  return crypto.createHash('sha256').update(fs.readFileSync(path.join(CORE, rel))).digest('hex');
}

function makeHarness({ holdImpl, loadRefusal = async () => null, loaderHandler }) {
  const events = [];
  const loaderCalls = [];
  const timers = [];
  let heldCount = 0;

  const modelManager = {
    kind: 'llamacpp',
    loadRefusal,
    holdMaintenance: async (reason, opts) => {
      events.push({ kind: 'hold_ask', reason, recovery: !!(opts && opts.recovery) });
      const res = await holdImpl(reason, opts);
      heldCount += 1;
      events.push({ kind: 'hold_granted' });
      let released = false;
      const release = () => {
        if (released) return;
        released = true;
        heldCount -= 1;
        events.push({ kind: 'hold_released' });
      };
      return release;
    },
  };

  const fetchJson = async (url, init) => {
    const parsed = new URL(url);
    const target = `${init.method || 'GET'} ${parsed.pathname}`;
    loaderCalls.push(target);
    return loaderHandler(target, init);
  };

  const routes = createModelRoutes({
    servedEmbeddingModels: () => [],
    json: (res, status, body) => { res.status = status; res.body = body; res.writableEnded = true; },
    readBody: async (req) => req._body || '',
    readJson: async (req) => JSON.parse(req._body || '{}'),
    fetchJson,
    env: { MODEL_LOADER_URL: 'http://qa-loader.invalid', MODEL_LOADER_TOKEN: 'qa-loader-token' },
    modelManager,
    currentWorkspace: () => ({}),
    service: {
      modelScanCache: new Map(),
      refreshModelScan: async () => {},
      autoRoles: () => null,
      servedCatalogue: async () => [],
      modelsInstalled: async () => [],
      deriveUserModelName: (x) => x,
      clearRoleReferences: async () => [],
      invalidateModelReads: () => {},
    },
    sweepGuardOptions: {
      setTimer: (fn) => { timers.push(fn); return { unref() {} }; },
      clearTimer: () => {},
      log: () => {},
    },
  });

  async function postSweep(payload) {
    const headers = {};
    const res = {
      status: null,
      body: null,
      writableEnded: false,
      setHeader(k, v) { headers[String(k).toLowerCase()] = String(v); },
    };
    const req = { method: 'POST', url: '/api/model-manager/benchmark/sweep', _body: JSON.stringify(payload) };
    const ctx = { path: '/api/model-manager/benchmark/sweep', url: new URL('http://localhost/api/model-manager/benchmark/sweep'), authn: { user: { id: 'qa-admin', role: 'admin' } } };
    await routes(req, res, ctx);
    return { status: res.status, body: res.body, cacheControl: headers['cache-control'] ?? null };
  }

  async function drainStartAdopt() {
    await routes.sweepAdopted;
    events.length = 0;
    loaderCalls.length = 0;
  }

  return { postSweep, drainStartAdopt, events, loaderCalls, timers, isHeld: () => heldCount > 0 };
}

async function runAll() {
  const cases = [];

  // 1. Accepted sweep: lease taken -> held while active (2nd sweep gets 409) -> released once progress inactive -> next sweep 202.
  {
    let active = false;
    let progIdx = 0;
    const progReplies = [
      { ok: true, status: 200, body: { job: { active: true, unit: 'models', total: 1 } } },
      { ok: true, status: 200, body: { job: { active: false, unit: 'models', total: 1 } } },
    ];
    let held = false;
    const h = makeHarness({
      holdImpl: async () => {
        if (held) throw Object.assign(new Error('busy'), { status: 409, code: 'maintenance_held', chatActive: false });
        held = true;
        return () => {};
      },
      loaderHandler: async (target) => {
        if (target === 'GET /api/v1/benchmark/progress') {
          if (!active) return { ok: true, status: 200, body: { job: null } };
          return progReplies[Math.min(progIdx++, progReplies.length - 1)];
        }
        if (target === 'POST /api/v1/benchmark/sweep') {
          active = true;
          return { ok: true, status: 202, body: { started: true } };
        }
        return { ok: true, status: 200, body: { ok: true } };
      },
    });
    await h.drainStartAdopt();
    // Wrap holdImpl release tracking so second postSweep after release sees held=false.
    const first = await h.postSweep({ aliases: ['qa-chat'] });
    const heldAfterStart = h.isHeld();
    const secondWhileHeld = await h.postSweep({ aliases: ['qa-chat'] });
    await h.timers.shift()(); // progress active=true
    const heldAfterActivePoll = h.isHeld();
    await h.timers.shift()(); // progress active=false -> releases
    const heldAfterDonePoll = h.isHeld();
    cases.push({
      name: 'accepted_sweep_holds_until_progress_ends',
      kind: 'watch_lifecycle',
      first,
      heldAfterStart,
      secondWhileHeld,
      heldAfterActivePoll,
      heldAfterDonePoll,
      events: h.events.slice(),
      loaderCalls: h.loaderCalls.slice(),
    });
  }

  // 2. Loader refuses sweep (409, 400, 500): lease taken and released immediately, never watched.
  for (const [name, status, replyBody] of [
    ['loader_refused_409_releases_immediately', 409, { detail: 'qa: a job is running' }],
    ['loader_refused_400_releases_immediately', 400, { error: 'qa: bad sweep params' }],
    ['loader_refused_500_releases_immediately', 500, { error: 'qa: loader crash' }],
  ]) {
    const h = makeHarness({
      holdImpl: async () => {},
      loaderHandler: async (target) => {
        if (target === 'GET /api/v1/benchmark/progress') return { ok: true, status: 200, body: { job: null } };
        return { ok: false, status, body: replyBody };
      },
    });
    await h.drainStartAdopt();
    const response = await h.postSweep({ aliases: ['qa-chat'] });
    cases.push({
      name,
      kind: 'loader_refused',
      loaderStatus: status,
      loaderBody: replyBody,
      response,
      heldAfter: h.isHeld(),
      watched: h.timers.length > 0,
      events: h.events.slice(),
      loaderCalls: h.loaderCalls.slice(),
    });
  }

  // 3. Lost reply (null -> 502): lease NOT released immediately, watched until progress turns inactive.
  {
    let progIdx = 0;
    const progReplies = [
      { ok: true, status: 200, body: { job: { active: true, unit: 'models', total: 1 } } },
      { ok: true, status: 200, body: { job: { active: false, unit: 'models', total: 1 } } },
    ];
    let adopted = false;
    const h = makeHarness({
      holdImpl: async () => {},
      loaderHandler: async (target) => {
        if (target === 'GET /api/v1/benchmark/progress') {
          if (!adopted) return { ok: true, status: 200, body: { job: null } };
          return progReplies[Math.min(progIdx++, progReplies.length - 1)];
        }
        return null; // lost reply
      },
    });
    await h.drainStartAdopt();
    adopted = true;
    const response = await h.postSweep({ aliases: ['qa-chat'] });
    const heldAfterLostReply = h.isHeld();
    const watched = h.timers.length > 0;
    await h.timers.shift()();
    const heldAfterActivePoll = h.isHeld();
    await h.timers.shift()();
    const heldAfterDonePoll = h.isHeld();
    cases.push({
      name: 'lost_reply_502_keeps_lease_until_progress_ends',
      kind: 'lost_reply',
      response,
      heldAfterLostReply,
      watched,
      heldAfterActivePoll,
      heldAfterDonePoll,
      events: h.events.slice(),
      loaderCalls: h.loaderCalls.slice(),
    });
  }

  // 4. Hold refusal 409 / 503 mapping matrix: every HoldError shape Rust can produce.
  const refusalSpecs = [
    { name: 'hold_refused_busy_authority_409', holdError: { status: 409, code: 'maintenance_held', chatActive: false }, rustVariant: 'Busy' },
    { name: 'hold_refused_gate_409', holdError: { status: 409, fromGate: true }, rustVariant: 'Gate409' },
    { name: 'hold_refused_gate_503_maps_to_409', holdError: { status: 503, fromGate: true }, rustVariant: 'Gate503' },
    { name: 'hold_refused_gate_502_maps_to_409', holdError: { status: 502, fromGate: true }, rustVariant: 'Gate502' },
    { name: 'hold_refused_needs_gate_409', holdError: { status: 409 }, rustVariant: 'NeedsGate' },
    { name: 'hold_refused_authority_unavailable_503', holdError: { status: 503, code: 'maintenanceAuthorityUnavailable' }, rustVariant: 'NodeUnavailable' },
  ];
  for (const spec of refusalSpecs) {
    const h = makeHarness({
      holdImpl: async () => { throw Object.assign(new Error('refused'), spec.holdError); },
      loaderHandler: async (target) => {
        if (target === 'GET /api/v1/benchmark/progress') return { ok: true, status: 200, body: { job: null } };
        return { ok: true, status: 202, body: { started: true } };
      },
    });
    await h.drainStartAdopt();
    const response = await h.postSweep({ aliases: ['qa-chat'] });
    cases.push({
      name: spec.name,
      kind: 'hold_refusal',
      rustVariant: spec.rustVariant,
      holdError: spec.holdError,
      response,
      heldAfter: h.isHeld(),
      events: h.events.slice(),
      loaderCalls: h.loaderCalls.slice(),
    });
  }

  // 5. Guards before lease: empty aliases, >64 aliases, loadRefusal.
  {
    const h = makeHarness({
      holdImpl: async () => {},
      loaderHandler: async (target) => {
        if (target === 'GET /api/v1/benchmark/progress') return { ok: true, status: 200, body: { job: null } };
        return { ok: true, status: 200, body: { empty: true } };
      },
    });
    await h.drainStartAdopt();
    const response = await h.postSweep({ aliases: [] });
    cases.push({
      name: 'empty_aliases_skips_lease',
      kind: 'pre_lease',
      payload: { aliases: [] },
      response,
      events: h.events.slice(),
      loaderCalls: h.loaderCalls.slice(),
    });
  }
  {
    const aliases = Array.from({ length: 65 }, (_, i) => `qa-m${i}`);
    const h = makeHarness({
      holdImpl: async () => {},
      loaderHandler: async (target) => {
        if (target === 'GET /api/v1/benchmark/progress') return { ok: true, status: 200, body: { job: null } };
        return { ok: true, status: 202, body: { started: true } };
      },
    });
    await h.drainStartAdopt();
    const response = await h.postSweep({ aliases });
    cases.push({
      name: 'too_many_aliases_400_skips_lease',
      kind: 'pre_lease',
      payload: { aliases },
      response,
      events: h.events.slice(),
      loaderCalls: h.loaderCalls.slice(),
    });
  }
  {
    const refusal = { error: 'qa: does not fit', code: 'over_budget', needGib: 20 };
    const h = makeHarness({
      holdImpl: async () => {},
      loadRefusal: async (alias) => (alias === 'qa-big' ? refusal : null),
      loaderHandler: async (target) => {
        if (target === 'GET /api/v1/benchmark/progress') return { ok: true, status: 200, body: { job: null } };
        return { ok: true, status: 202, body: { started: true } };
      },
    });
    await h.drainStartAdopt();
    const response = await h.postSweep({ aliases: ['qa-chat', 'qa-big'] });
    cases.push({
      name: 'load_refusal_409_skips_lease',
      kind: 'pre_lease',
      payload: { aliases: ['qa-chat', 'qa-big'] },
      response,
      events: h.events.slice(),
      loaderCalls: h.loaderCalls.slice(),
    });
  }

  return {
    version: 1,
    generator: 'rs/bins/noevia-server/tests/sweep-wiring-oracle.cjs',
    sources: {
      'server/routes/models.cjs': sha256('server/routes/models.cjs'),
      'server/benchmark-sweep-guard.cjs': sha256('server/benchmark-sweep-guard.cjs'),
    },
    cases,
  };
}

runAll().then((doc) => {
  const text = JSON.stringify(doc, null, 2) + '\n';
  if (process.argv[2] === '--check') {
    const file = process.argv[3];
    const existing = fs.readFileSync(file, 'utf8');
    if (existing !== text) {
      process.stderr.write(`sweep-wiring-oracle mismatch against ${file}\n`);
      process.exit(1);
    }
    process.stderr.write(`sweep-wiring-oracle fixture is current (${text.length} bytes, ${doc.cases.length} cases)\n`);
    return;
  }
  process.stdout.write(text);
}).catch((err) => {
  console.error(err);
  process.exit(1);
});
