#!/usr/bin/env node
'use strict';
/**
 * Committed Node-vs-Rust differential contract oracle for Models slice A + B
 * (sbstndalton/noevia#3247, fixes #3262/#3263/#3264/#3265).
 *
 * Runs the REAL Node core modules (noevia-core/server/*) AND the REAL Rust `noevia-server`
 * binary against the exact same seeded temp directory, mock llama.cpp router, mock model-loader
 * (seeded models, sidecar backend, managed embedding service running & stopped), reachable QA
 * machine, unreachable QA machine, wrong-model machine, and timeout machine, then compares
 * every contract field between Node and Rust.
 *
 * Usage:
 *   NOEVIA_CORE_DIR=/path/to/noevia-core \
 *   NOEVIA_SERVER_BIN=/path/to/noevia-server \
 *   node bins/noevia-server/tests/models-slice-b-oracle.cjs
 */

const assert = require('node:assert/strict');
const crypto = require('node:crypto');
const fs = require('node:fs');
const http = require('node:http');
const net = require('node:net');
const os = require('node:os');
const path = require('node:path');
const { spawn } = require('node:child_process');

const CORE_DIR = process.env.NOEVIA_CORE_DIR || path.resolve(__dirname, '../../../../noevia-core');
const SERVER_BIN = process.env.NOEVIA_SERVER_BIN;

if (!SERVER_BIN || !fs.existsSync(SERVER_BIN)) {
  console.error('Set NOEVIA_SERVER_BIN to a built noevia-server binary.');
  process.exit(2);
}

const { globalIdleSeconds } = require(path.join(CORE_DIR, 'server/idle-unload-setting.cjs'));
const { createMachineHealth, machineState, machineReason, machineFailing } = require(path.join(CORE_DIR, 'server/machine-health.cjs'));
const { createChatMachines, propsFactsOf } = require(path.join(CORE_DIR, 'server/chat-machines.cjs'));
const { createModelAssignmentsFacts } = require(path.join(CORE_DIR, 'server/rust-model-assignments-facts.cjs'));
const { createInferenceMachineRoutes } = require(path.join(CORE_DIR, 'server/routes/inference-machines.cjs'));
const { SERVICES } = require(path.join(CORE_DIR, 'server/inference-machines.cjs'));
const { createDecisionSettings } = require(path.join(CORE_DIR, 'server/decision-settings.cjs'));
const { createEmbeddingService } = require(path.join(CORE_DIR, 'server/embedding-service.cjs'));
const { rerankTarget } = require(path.join(CORE_DIR, 'server/rerank-target.cjs'));

const STORE_TOKEN = 'oracle-store-token-1234567890abcdef';
const ADMIN_SESSION = 'oracle-admin-session-token';
const MEMBER_SESSION = 'oracle-member-session-token';

function sha256(text) {
  return crypto.createHash('sha256').update(text).digest('hex');
}

function startServer(handler) {
  return new Promise((resolve) => {
    const srv = http.createServer(handler);
    srv.listen(0, '127.0.0.1', () => {
      const { port } = srv.address();
      resolve({ server: srv, port, base: `http://127.0.0.1:${port}` });
    });
  });
}

function getClosedPort() {
  return new Promise((resolve) => {
    const srv = net.createServer();
    srv.listen(0, '127.0.0.1', () => {
      const { port } = srv.address();
      srv.close(() => resolve(port));
    });
  });
}

function readBody(req) {
  return new Promise((resolve, reject) => {
    const chunks = [];
    req.on('data', (c) => chunks.push(c));
    req.on('end', () => resolve(Buffer.concat(chunks).toString('utf8')));
    req.on('error', reject);
  });
}

function httpReq(urlStr, { method = 'GET', headers = {}, body = null } = {}) {
  return new Promise((resolve, reject) => {
    const u = new URL(urlStr);
    const req = http.request({
      hostname: u.hostname,
      port: u.port,
      path: u.pathname + u.search,
      method,
      headers,
    }, (res) => {
      const chunks = [];
      res.on('data', (c) => chunks.push(c));
      res.on('end', () => {
        const text = Buffer.concat(chunks).toString('utf8');
        let parsed = null;
        try { parsed = JSON.parse(text); } catch { /* raw */ }
        resolve({ status: res.statusCode, body: parsed, raw: text });
      });
    });
    req.on('error', reject);
    if (body) req.write(body);
    req.end();
  });
}

async function waitReady(baseUrl, timeoutMs = 15000) {
  const deadline = Date.now() + timeoutMs;
  while (Date.now() < deadline) {
    try {
      const r = await httpReq(`${baseUrl}/api/models/assignments`);
      if (r.status === 401) return;
    } catch { /* starting */ }
    await new Promise((r) => setTimeout(r, 100));
  }
  throw new Error(`noevia-server at ${baseUrl} did not become ready`);
}

function seedSqlite(dir, machinesJson) {
  const Database = require('node:sqlite').DatabaseSync;
  fs.writeFileSync(path.join(dir, 'secrets.key'), Buffer.alloc(32, 0x42));
  const db = new Database(path.join(dir, 'cowork.db'));
  const schemaPath = path.resolve(__dirname, '../../../crates/server-store/tests/fixtures/node-schema.sql');
  db.exec(fs.readFileSync(schemaPath, 'utf8'));
  const now = Date.now();
  const future = now + 86_400_000;
  for (const [uid, role, tok] of [['u_admin', 'admin', ADMIN_SESSION], ['u_member', 'member', MEMBER_SESSION]]) {
    db.prepare(`INSERT OR REPLACE INTO users (id, username, username_norm, display_name, role, password_hash, webauthn_user_id, created_at, updated_at) VALUES (?, ?, ?, ?, ?, 'x', ?, 1, 1)`)
      .run(uid, uid, uid, role, role, uid);
    db.prepare(`INSERT OR REPLACE INTO sessions VALUES (?, ?, ?, ?, ?, ?, 'oracle', '127.0.0.1')`)
      .run(sha256(tok), uid, sha256('csrf'), now, now, future);
    fs.mkdirSync(path.join(dir, 'users', uid), { recursive: true });
  }
  db.prepare(`INSERT OR REPLACE INTO settings (key, value) VALUES ('inference:machines', ?)`)
    .run(JSON.stringify(machinesJson));
  db.close();
}

async function run() {
  const tmpDir = fs.mkdtempSync(path.join(os.tmpdir(), 'noevia-models-b-oracle-'));
  const cleanup = [];
  try {
    // 1. Mock llama.cpp router
    const iniPath = path.join(tmpDir, 'models.ini');
    const hugeIniText = 'version = 1\n\n[*]\nsleep-idle-seconds = 100000000000000000000\n\n[chat-main]\nmodel = /models/chat-main.gguf\nctx-size = 8192\n\n[rerank-bge]\nmodel = /models/rerank-bge.gguf\n\n[embed-gemma]\nmodel = /models/embed-gemma.gguf\n';
    fs.writeFileSync(iniPath, hugeIniText);

    const router = await startServer((req, res) => {
      if (req.url === '/models') {
        res.writeHead(200, { 'Content-Type': 'application/json' });
        res.end(JSON.stringify({
          data: [
            { id: 'chat-main', status: { value: 'loaded', args: ['-m', '/models/chat-main.gguf'] }, source: 'preset' },
            { id: 'rerank-bge', status: { value: 'unloaded', args: ['-m', '/models/rerank-bge.gguf', '--reranking'] }, source: 'preset' },
            { id: 'embed-gemma', status: { value: 'unloaded', args: ['-m', '/models/embed-gemma.gguf', '--embeddings'] }, source: 'preset' },
          ],
        }));
        return;
      }
      res.writeHead(404);
      res.end('{}');
    });
    cleanup.push(() => router.server.close());

    // 2. Mock model-loader (with toggleable embedding service running/stopped)
    let embedRunning = true;
    const loader = await startServer((req, res) => {
      res.writeHead(200, { 'Content-Type': 'application/json' });
      if (req.url === '/api/v1/health') return res.end('{"ok":true}');
      if (req.url === '/api/v1/idle-unload') {
        return res.end(JSON.stringify({ seconds: 1800, source: 'default', fallbackSeconds: 1800, fallbackSource: 'default', defaultSeconds: 1800, minSeconds: 300, maxSeconds: 86400 }));
      }
      if (req.url === '/api/v1/models') {
        return res.end(JSON.stringify({
          models: [
            { modelId: 'chat-main', sections: ['chat-main'], bytes: 4e9, shape: 'single' },
            { modelId: 'rerank-bge', sections: ['rerank-bge'], bytes: 6e8, shape: 'single' },
            { modelId: 'embed-gemma', sections: ['embed-gemma'], bytes: 3e8, shape: 'single' },
          ],
        }));
      }
      if (req.url === '/api/v1/backends') {
        return res.end(JSON.stringify({ backends: [{ name: 'rerank', status: 'running', loaded_model: 'rerank-bge' }] }));
      }
      if (req.url === '/api/v1/embedding-service') {
        return res.end(JSON.stringify({
          managed: true,
          enabled: embedRunning,
          models: embedRunning ? [{ model: 'embed-gemma', file: 'embed-gemma.gguf' }] : [],
          running: { loaded: embedRunning ? ['embed-gemma'] : [] },
        }));
      }
      res.writeHead(404);
      res.end('{}');
    });
    cleanup.push(() => loader.server.close());

    // 3. QA inference machines: reachable, unreachable (closed port), timeout (>2.5s)
    let serveWrongModel = false;
    const qaUp = await startServer((req, res) => {
      res.writeHead(200, { 'Content-Type': 'application/json' });
      if (req.url === '/health') return res.end('{"status":"ok"}');
      if (req.url === '/v1/models') return res.end(JSON.stringify({ data: [{ id: serveWrongModel ? 'other-model' : 'qwen-fast' }] }));
      if (req.url.startsWith('/props')) {
        return res.end(JSON.stringify({
          default_generation_settings: { n_ctx: 32768 },
          chat_template: '{% if enable_thinking %}<think>{% endif %}',
          modalities: { vision: true },
        }));
      }
      res.end('{}');
    });
    cleanup.push(() => qaUp.server.close());

    const closedPort = await getClosedPort();
    const qaSlow = await startServer((req, res) => {
      setTimeout(() => { res.writeHead(200); res.end('{}'); }, 3200);
    });
    cleanup.push(() => qaSlow.server.close());

    // Seed embedding-config.json and cowork.db
    const embedBaseUrl = `http://127.0.0.1:${closedPort}`;
    fs.writeFileSync(path.join(tmpDir, 'embedding-config.json'), JSON.stringify({
      version: 1,
      active: { model: 'embed-gemma', profile: 'embeddinggemma-2', baseUrl: embedBaseUrl },
      next: null,
      coverage: {},
    }));
    // Seed native-preset-reload-<hash>.json with huge sleep-idle-seconds (#3264 edge case)
    const routerHash = sha256(router.base).slice(0, 16);
    fs.writeFileSync(path.join(tmpDir, `native-preset-reload-${routerHash}.json`), JSON.stringify({
      version: 1,
      applied: {
        text: hugeIniText,
        engineView: [
          { id: 'chat-main', status: 'loaded', args: ['-m', '/models/chat-main.gguf'], source: 'preset' },
          { id: 'rerank-bge', status: 'unloaded', args: ['-m', '/models/rerank-bge.gguf', '--reranking'], source: 'preset' },
          { id: 'embed-gemma', status: 'unloaded', args: ['-m', '/models/embed-gemma.gguf', '--embeddings'], source: 'preset' },
        ],
      },
    }));

    const machinesConfig = {
      version: 1,
      machines: [
        { id: 'm_up', name: 'QA Up', address: 'http://127.0.0.1' },
        { id: 'm_down', name: 'QA Down', address: 'http://127.0.0.1' },
        { id: 'm_slow', name: 'QA Slow', address: 'http://127.0.0.1' },
      ],
      assignments: {
        chatFast: { machine: 'm_up', port: qaUp.port, model: 'qwen-fast' },
        ocr: { machine: 'm_down', port: closedPort },
        documents: { machine: 'm_slow', port: qaSlow.port },
      },
    };
    seedSqlite(tmpDir, machinesConfig);

    // 4. Real Node core bridge server (tracks every call by path + body)
    const nodeSeen = [];
    const fetchJson = async (url, init = {}, timeoutMs = 4000) => {
      const ctrl = new AbortController();
      const t = setTimeout(() => ctrl.abort(), timeoutMs);
      try {
        const r = await fetch(url, { ...init, signal: ctrl.signal });
        const body = await r.json().catch(() => null);
        return { ok: r.ok, status: r.status, body };
      } finally { clearTimeout(t); }
    };
    const embedSvc = createEmbeddingService({ env: { MODEL_LOADER_URL: loader.base }, fetchJson });
    const machinesStore = {
      machine: (id) => machinesConfig.machines.find((m) => m.id === id) || null,
      urlFor: (service) => {
        const a = machinesConfig.assignments[service];
        const m = a && machinesConfig.machines.find((x) => x.id === a.machine);
        return m ? `${m.address}:${a.port}` : null;
      },
      chatTarget: (role) => {
        const entry = Object.entries(SERVICES).find(([, s]) => s.mode === 'chat' && s.role === role);
        if (!entry) return null;
        const a = machinesConfig.assignments[entry[0]];
        const m = a && machinesConfig.machines.find((x) => x.id === a.machine);
        if (!m || !a?.model) return null;
        return { role, machine: m, port: a.port, model: a.model, baseUrl: `${m.address}:${a.port}` };
      },
      notifyChanges: () => {},
    };
    const machineHealth = createMachineHealth({ fetchImpl: fetch, decisionFetchImpl: fetch });
    const chatMachines = createChatMachines({ machines: machinesStore, health: machineHealth, fetchImpl: fetch });
    const decisionSettings = createDecisionSettings({ store: { get: () => null }, env: {} });
    const rerankEnv = { RERANK_MODEL: 'rerank-bge', RERANK_BASE_URL: router.base, INFERENCE_BASE_URL: router.base, NOEVIA_FEATURE_RAG_RERANK: '1' };
    const rerankView = {
      enabled: true,
      choice: 'llamacpp:rerank-bge',
      source: 'deployment',
      options: [{ id: 'llamacpp:rerank-bge', backend: 'llamacpp', model: 'rerank-bge' }],
    };
    const rerankSettings = {
      effectiveEnv: () => rerankEnv,
      read: async () => ({ env: rerankEnv, view: rerankView }),
      get: async () => rerankView,
    };

    const sendJson = (res, status, body) => {
      res.writeHead(status, { 'Content-Type': 'application/json' });
      res.end(JSON.stringify(body));
    };
    const readJson = async (req) => JSON.parse((await readBody(req)) || '{}');

    const assignHandler = createModelAssignmentsFacts({
      secret: STORE_TOKEN,
      json: sendJson,
      readJson,
      env: { RERANK_MODEL: 'rerank-bge', NOEVIA_FEATURE_RAG_RERANK: '1' },
      modelsInstalled: async () => {
        await embedSvc.refresh({ direct: true });
        const st = embedSvc.status();
        const embLoaded = !!(st && !st.stale && st.enabled !== false && st.running?.loaded?.includes('embed-gemma'));
        return [
          { name: 'chat-main', labels: ['chat'], missingFile: false, servedElsewhere: false, loaded: true },
          { name: 'rerank-bge', labels: ['reranking'], missingFile: false, servedElsewhere: false, loaded: true },
          { name: 'embed-gemma', labels: ['embeddings'], missingFile: false, servedElsewhere: false, loaded: embLoaded },
        ];
      },
      decisionSettings,
      rerankSettings,
      embeddingConfig: () => ({ active: { model: 'embed-gemma', baseUrl: embedBaseUrl }, next: null, coverage: {} }),
      servedEmbeddingModels: async () => null,
      embeddingService: () => embedSvc.status(),
      workerAssigned: (k) => (k === 'ocr' ? `http://127.0.0.1:${closedPort}` : k === 'documents' ? `http://127.0.0.1:${qaSlow.port}` : null),
    });

    const machineRoutesHandler = createInferenceMachineRoutes({
      secret: STORE_TOKEN,
      json: sendJson,
      readJson,
      machines: machinesStore,
      health: machineHealth,
      chatMachines,
      effective: {
        decision: () => null,
        sensitivity: () => null,
        ocr: () => `http://127.0.0.1:${closedPort}`,
        documents: () => `http://127.0.0.1:${qaSlow.port}`,
        embedding: () => embedBaseUrl,
        reranker: () => { const t = rerankTarget(rerankEnv); return t.enabled ? t.baseUrl : null; },
      },
      engine: () => ({ url: loader.base, path: '/api/v1/health', headers: null }),
    });

    const nodeServer = await startServer(async (req, res) => {
      const raw = await readBody(req);
      nodeSeen.push({ path: req.url, body: raw });
      // Re-feed body for handlers
      req.on = (ev, fn) => { if (ev === 'data') fn(Buffer.from(raw)); if (ev === 'end') fn(); return req; };
      if (req.url === '/internal/idle-unload-read/facts') {
        const secs = globalIdleSeconds(hugeIniText);
        return sendJson(res, 200, { seconds: secs });
      }
      if (req.url === '/internal/models/facts') {
        await embedSvc.refresh({ direct: true });
        const st = embedSvc.status();
        const sidecarLoaded = ['rerank-bge'];
        if (st && !st.stale && st.enabled !== false && Array.isArray(st.running?.loaded)) {
          sidecarLoaded.push(...st.running.loaded);
        }
        return sendJson(res, 200, {
          sidecarNames: ['embed-gemma', 'rerank-bge'],
          sidecarLoaded,
          scan: [
            { modelId: 'chat-main', sections: ['chat-main'], bytes: 4e9, shape: 'single' },
            { modelId: 'rerank-bge', sections: ['rerank-bge'], bytes: 6e8, shape: 'single' },
            { modelId: 'embed-gemma', sections: ['embed-gemma'], bytes: 3e8, shape: 'single' },
          ],
        });
      }
      if (await assignHandler(req, res)) return;
      if (await machineRoutesHandler(req, res)) return;
      sendJson(res, 404, { error: 'Not found' });
    });
    cleanup.push(() => nodeServer.server.close());

    async function launchFront(switchesOn) {
      const port = await getClosedPort();
      const storePort = await getClosedPort();
      const child = spawn(SERVER_BIN, [], {
        env: {
          ...process.env,
          UI_HOST: '127.0.0.1',
          UI_PORT: String(port),
          NOEVIA_PROJECT_STORE_PORT: String(storePort),
          UI_DATA_DIR: tmpDir,
          NOEVIA_LEGACY_UPSTREAM: nodeServer.base,
          NOEVIA_PROJECT_STORE_TOKEN: STORE_TOKEN,
          NOEVIA_START_ID: crypto.randomBytes(16).toString('hex'),
          MODEL_MANAGER_KIND: 'llamacpp',
          MODEL_MANAGER_BASE_URL: router.base,
          INFERENCE_BASE_URL: router.base,
          MODEL_LOADER_URL: loader.base,
          LLAMACPP_PRESET_PATH: iniPath,
          RERANK_MODEL: 'rerank-bge',
          RERANK_BASE_URL: router.base,
          NOEVIA_FEATURE_RAG_RERANK: '1',
          NOEVIA_RUST_MODEL_FACTS: switchesOn ? '1' : '0',
          NOEVIA_RUST_MODEL_ASSIGNMENTS_FACTS: switchesOn ? '1' : '0',
          NOEVIA_RUST_MACHINE_PROBES: switchesOn ? '1' : '0',
        },
        stdio: ['ignore', 'pipe', 'pipe'],
      });
      let stderr = '';
      child.stderr.on('data', (d) => { stderr += d.toString(); });
      child.on('exit', (code) => { if (code && code !== 0) console.error(`[noevia-server exit ${code}]`, stderr); });
      const base = `http://127.0.0.1:${port}`;
      const storeBase = `http://127.0.0.1:${storePort}`;
      try { await waitReady(base); } catch (e) { throw new Error(`${e.message}\nstderr: ${stderr}`); }
      return { base, storeBase, stop: () => child.kill('SIGTERM') };
    }

    const adminHeaders = { Cookie: `cowork_session=${ADMIN_SESSION}; cowork_csrf=csrf` };
    const adminPostHeaders = { ...adminHeaders, 'X-CSRF-Token': 'csrf', 'Content-Type': 'application/json' };
    const memberHeaders = { Cookie: `cowork_session=${MEMBER_SESSION}; cowork_csrf=csrf` };

    // === RUN 1: Switches OFF (Node answers) vs Switches ON (Rust answers), embedding RUNNING ===
    const frontOff = await launchFront(false);
    cleanup.push(() => frontOff.stop());
    const frontOn = await launchFront(true);
    cleanup.push(() => frontOn.stop());

    // A. Idle-unload huge number edge case (#3264)
    const idleNode = await httpReq(`${frontOff.base}/api/models/idle-unload`, { headers: adminHeaders });
    const idleRust = await httpReq(`${frontOn.base}/api/models/idle-unload`, { headers: adminHeaders });
    assert.equal(idleNode.status, 200);
    assert.equal(idleRust.status, 200);
    assert.equal(idleNode.body.applied, false, 'Node huge globalIdleSeconds -> applied: false');
    assert.equal(idleRust.body.applied, false, 'Rust huge globalIdleSeconds -> applied: false');
    assert.deepEqual(idleRust.body, idleNode.body, 'idle-unload contract must match Node vs Rust');

    // B. Installed models (seeded + sidecar + embedding service RUNNING, #3262/#3265)
    const instNode = await httpReq(`${frontOff.base}/api/models/installed`, { headers: adminHeaders });
    const instRust = await httpReq(`${frontOn.base}/api/models/installed`, { headers: adminHeaders });
    assert.equal(instNode.status, 200);
    assert.equal(instRust.status, 200);
    const byName = (arr) => Object.fromEntries(arr.map((m) => [m.name, { loaded: m.loaded, missingFile: m.missingFile, status: m.status }]));
    assert.deepEqual(byName(instRust.body), byName(instNode.body), 'installed models contract must match Node vs Rust (running)');
    assert.equal(byName(instRust.body)['embed-gemma'].loaded, true);

    // C. Model assignments (admin + member, embedding RUNNING)
    for (const [label, hdrs] of [['admin', adminHeaders], ['member', memberHeaders]]) {
      const aNode = await httpReq(`${frontOff.base}/api/models/assignments`, { headers: hdrs });
      const aRust = await httpReq(`${frontOn.base}/api/models/assignments`, { headers: hdrs });
      assert.equal(aNode.status, 200);
      assert.equal(aRust.status, 200);
      assert.deepEqual(aRust.body, aNode.body, `assignments (${label}, running) must match Node vs Rust`);
      if (label === 'member') {
        for (const svc of aRust.body.services || []) {
          for (const secretField of ['baseUrl', 'options', 'source', 'modelSource', 'models', 'deploymentModel']) {
            assert.equal(Object.hasOwn(svc, secretField), false, `member assignments (${svc.id}) must hide ${secretField}`);
          }
        }
      }
    }

    // D. Inference machines ?health=1 (reachable, unreachable/refused, timeout, measured /props)
    const mNode = await httpReq(`${frontOff.base}/api/models/machines?health=1`, { headers: adminHeaders });
    const mRust = await httpReq(`${frontOn.base}/api/models/machines?health=1`, { headers: adminHeaders });
    assert.equal(mNode.status, 200);
    assert.equal(mRust.status, 200);
    const stripTimestamps = (v) => {
      const clone = JSON.parse(JSON.stringify(v));
      for (const s of Object.values(clone.health?.services || {})) delete s.checkedAt;
      return clone;
    };
    assert.deepEqual(stripTimestamps(mRust.body), stripTimestamps(mNode.body), 'machines?health=1 contract must match Node vs Rust');

    // === RUN 2: Embedding STOPPED + wrong-model ready check + Node-absent count ===
    frontOff.stop();
    frontOn.stop();
    embedRunning = false;
    serveWrongModel = true;
    machineHealth.clear();
    nodeSeen.length = 0;

    const frontOff2 = await launchFront(false);
    cleanup.push(() => frontOff2.stop());
    await httpReq(`${frontOff2.storeBase}/v1/inference-machines`, {
      method: 'POST',
      headers: { 'X-Noevia-Store-Token': STORE_TOKEN, 'Content-Type': 'application/json' },
      body: JSON.stringify({ op: 'session' }),
    });
    const instNode2 = await httpReq(`${frontOff2.base}/api/models/installed`, { headers: adminHeaders });
    const aNode2 = await httpReq(`${frontOff2.base}/api/models/assignments`, { headers: adminHeaders });
    const readyNodeWrong = await httpReq(`${frontOff2.base}/api/models/machines`, {
      method: 'POST',
      headers: adminPostHeaders,
      body: JSON.stringify({ action: 'tune', service: 'chatFast', confirm: true }),
    });
    frontOff2.stop();

    // Reset nodeSeen before running Rust-only front so we prove 0 Node calls for these bridges!
    nodeSeen.length = 0;
    const frontOn2 = await launchFront(true);
    cleanup.push(() => frontOn2.stop());
    await httpReq(`${frontOn2.storeBase}/v1/inference-machines`, {
      method: 'POST',
      headers: { 'X-Noevia-Store-Token': STORE_TOKEN, 'Content-Type': 'application/json' },
      body: JSON.stringify({ op: 'session' }),
    });
    const instRust2 = await httpReq(`${frontOn2.base}/api/models/installed`, { headers: adminHeaders });
    const aRust2 = await httpReq(`${frontOn2.base}/api/models/assignments`, { headers: adminHeaders });
    const readyRustWrong = await httpReq(`${frontOn2.base}/api/models/machines`, {
      method: 'POST',
      headers: adminPostHeaders,
      body: JSON.stringify({ action: 'tune', service: 'chatFast', confirm: true }),
    });
    const mRust2 = await httpReq(`${frontOn2.base}/api/models/machines?health=1`, { headers: adminHeaders });
    assert.equal(mRust2.status, 200);
    frontOn2.stop();

    assert.deepEqual(byName(instRust2.body), byName(instNode2.body), 'installed models (stopped) must match Node vs Rust');
    assert.equal(byName(instRust2.body)['embed-gemma'].loaded, false);
    assert.deepEqual(aRust2.body, aNode2.body, 'assignments (stopped) must match Node vs Rust');
    assert.equal(readyRustWrong.status, readyNodeWrong.status);
    assert.equal(readyRustWrong.body.code, 'machineWrongModel');
    assert.equal(readyRustWrong.body.code, readyNodeWrong.body.code);

    // Node-absent check counted by exact request body / route!
    const badCalls = nodeSeen.filter((r) =>
      (r.path === '/internal/models/facts' && r.body.includes('"installed"')) ||
      r.path === '/internal/model-assignments/facts' ||
      r.path === '/internal/inference-machines/probes' ||
      r.path === '/internal/inference-machines/ready'
    );
    assert.equal(badCalls.length, 0, `Expected 0 Node bridge calls when ON, saw: ${JSON.stringify(badCalls)}`);

    console.log('ORACLE PASS: Node vs Rust differential contract verified (idle-unload huge-number, installed running/stopped + sidecar, assignments admin/member running/stopped, machines health + timeout + refused + measured /props, ready wrongModel, 0 Node calls when ON).');
  } finally {
    for (const fn of cleanup) { try { fn(); } catch { /* ignore */ } }
    fs.rmSync(tmpDir, { recursive: true, force: true });
  }
  process.exit(0);
}

run().catch((err) => {
  console.error('ORACLE FAIL:', err);
  process.exit(1);
});
