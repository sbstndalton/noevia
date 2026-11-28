#!/usr/bin/env node
'use strict';
/**
 * Committed Node-vs-Rust differential & contract oracle for Models slices B + C
 * (sbstndalton/noevia#3247, #3279, #3280).
 *
 * Usage:
 *   NOEVIA_CORE_DIR=/path/to/noevia-core \
 *   NOEVIA_SERVER_BIN=/path/to/noevia-server \
 *   node bins/noevia-server/tests/models-slice-c-oracle.cjs
 */
const assert = require('node:assert/strict');
const crypto = require('node:crypto');
const fs = require('node:fs');
const http = require('node:http');
const net = require('node:net');
const os = require('node:os');
const path = require('node:path');
const { Readable } = require('node:stream');
const { spawn } = require('node:child_process');

const CORE_DIR = process.env.NOEVIA_CORE_DIR || process.env.CORE_DIR;
const SERVER_BIN = process.env.NOEVIA_SERVER_BIN || process.env.FRONT_BIN;
assert.ok(CORE_DIR && fs.existsSync(path.join(CORE_DIR, 'server/models.cjs')), `NOEVIA_CORE_DIR missing or invalid: ${CORE_DIR}`);
assert.ok(SERVER_BIN && fs.existsSync(SERVER_BIN), `NOEVIA_SERVER_BIN missing or invalid: ${SERVER_BIN}`);

const STORE_TOKEN = 'oracle-slice-c-token-1234567890abcdef';
const ADMIN_SESSION = 'oracle-c-admin-session-token';
const MEMBER_SESSION = 'oracle-c-member-session-token';
const START_ID = '0123456789abcdef0123456789abcdef';

function sha256(text) {
  return crypto.createHash('sha256').update(text).digest('hex');
}

function listen(server) {
  return new Promise((resolve, reject) => {
    server.once('error', reject);
    server.listen(0, '127.0.0.1', () => {
      const { port } = server.address();
      resolve({ port, base: `http://127.0.0.1:${port}`, close: () => new Promise((r) => server.close(r)) });
    });
  });
}

async function freePort() {
  const s = net.createServer();
  await new Promise((r) => s.listen(0, '127.0.0.1', r));
  const { port } = s.address();
  await new Promise((r) => s.close(r));
  return port;
}

async function httpReq(url, { method = 'GET', headers = {}, body = null } = {}) {
  const res = await fetch(url, { method, headers, body, redirect: 'manual' });
  const text = await res.text();
  let parsed = null;
  try { parsed = JSON.parse(text); } catch { parsed = text; }
  return { status: res.status, headers: res.headers, body: parsed, raw: text };
}

async function waitReady(base, timeoutMs = 15000) {
  const deadline = Date.now() + timeoutMs;
  while (Date.now() < deadline) {
    try {
      const r = await httpReq(`${base}/api/models/assignments`);
      if (r.status === 401) return;
    } catch { /* starting */ }
    await new Promise((r) => setTimeout(r, 100));
  }
  throw new Error(`noevia-server at ${base} did not become ready`);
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
  const tmpDir = fs.mkdtempSync(path.join(os.tmpdir(), 'noevia-models-c-oracle-'));
  const cleanup = [];

  try {
    const adminHeaders = { Cookie: `cowork_session=${ADMIN_SESSION}; cowork_csrf=csrf` };
    const memberHeaders = { Cookie: `cowork_session=${MEMBER_SESSION}; cowork_csrf=csrf` };

    const modelsIniPath = path.join(tmpDir, 'models.ini');
    fs.writeFileSync(modelsIniPath, [
      'version = 1',
      '',
      '[*]',
      'sleep-idle-seconds = 100000000000000000000',
      '',
      '[chat-small]',
      'model = /models/chat-small.gguf',
      'ctx-size = 8192',
      '',
      '[chat-stopped]',
      'model = /models/chat-stopped.gguf',
      'ctx-size = 4096',
      '',
      '[embed-gemma]',
      'model = /models/embed-gemma.gguf',
      '',
      '[rerank-mini]',
      'model = /models/rerank-mini.gguf',
      '',
    ].join('\n'));

    // 1. Fake llama.cpp router (models, pull POST /models, /models/sse)
    let routerExtraModels = [];
    let sseFinishQueue = [];
    const routerServer = await listen(http.createServer((req, res) => {
      if (req.url === '/models' && req.method === 'GET') {
        const data = [
          { id: 'chat-small', source: 'preset', status: { value: 'loaded', args: ['-m', '/models/chat-small.gguf'] }, meta: { n_ctx_train: 32768, size: 4_200_000_000 } },
          { id: 'chat-stopped', source: 'preset', status: { value: 'unloaded', args: ['-m', '/models/chat-stopped.gguf'] }, meta: { n_ctx_train: 16384, size: 8_100_000_000 } },
          { id: 'embed-gemma', source: 'preset', status: { value: 'unloaded', args: ['-m', '/models/embed-gemma.gguf', '--embeddings'] }, meta: { size: 600_000_000 } },
          { id: 'rerank-mini', source: 'preset', status: { value: 'unloaded', args: ['-m', '/models/rerank-mini.gguf', '--reranking'] }, meta: { size: 500_000_000 } },
          ...routerExtraModels,
        ];
        res.writeHead(200, { 'Content-Type': 'application/json' });
        res.end(JSON.stringify({ data }));
        return;
      }
      if (req.url === '/models' && req.method === 'POST') {
        const chunks = [];
        req.on('data', (c) => chunks.push(c));
        req.on('end', () => {
          const body = JSON.parse(Buffer.concat(chunks).toString('utf8') || '{}');
          if (String(body.model || '').includes('reject')) {
            res.writeHead(400, { 'Content-Type': 'application/json' });
            res.end(JSON.stringify({ error: 'refused by router' }));
          } else {
            if (body.model === 'org/sse-done:Q4') sseFinishQueue.push('org/sse-done:Q4');
            res.writeHead(200, { 'Content-Type': 'application/json' });
            res.end(JSON.stringify({ status: 'downloading' }));
          }
        });
        return;
      }
      if (req.url === '/models/sse') {
        res.writeHead(200, { 'Content-Type': 'text/event-stream', 'Cache-Control': 'no-cache' });
        const emit = () => {
          while (sseFinishQueue.length > 0) {
            const m = sseFinishQueue.shift();
            res.write(`data: ${JSON.stringify({ event: 'download_finished', model: m })}\n\n`);
          }
        };
        emit();
        const t = setInterval(emit, 20);
        setTimeout(() => { clearInterval(t); res.end(); }, 180);
        req.on('close', () => clearInterval(t));
        return;
      }
      res.writeHead(404, { 'Content-Type': 'application/json' });
      res.end(JSON.stringify({ error: 'not found' }));
    }));
    cleanup.push(() => routerServer.close());

    // 2. Fake model-loader (models scan, backends, embedding-service, health)
    const loaderServer = await listen(http.createServer((req, res) => {
      res.writeHead(200, { 'Content-Type': 'application/json' });
      if (req.url === '/api/v1/health') {
        res.end(JSON.stringify({ status: 'ok' }));
        return;
      }
      if (req.url === '/api/v1/idle-unload') {
        res.end(JSON.stringify({ seconds: 1800, source: 'default', fallbackSeconds: 1800, fallbackSource: 'default', defaultSeconds: 1800, minSeconds: 300, maxSeconds: 86400 }));
        return;
      }
      if (req.url === '/api/v1/models') {
        res.end(JSON.stringify({
          models: [
            { modelId: 'chat-small', sections: ['chat-small'], bytes: 4_200_000_000, shape: 'Q4_K_M' },
            { modelId: 'chat-stopped', sections: ['chat-stopped'], bytes: 8_100_000_000, shape: 'Q4_K_M' },
            { modelId: 'embed-gemma', sections: ['embed-gemma'], bytes: 600_000_000, shape: 'Q8_0' },
            { modelId: 'rerank-mini', sections: ['rerank-mini'], bytes: 500_000_000, shape: 'Q8_0' },
          ],
        }));
        return;
      }
      if (req.url === '/api/v1/backends') {
        res.end(JSON.stringify({ backends: [{ name: 'rerank', status: 'running', loaded_model: 'rerank-mini' }] }));
        return;
      }
      if (req.url === '/api/v1/embedding-service') {
        res.end(JSON.stringify({
          managed: true, enabled: true, stale: false,
          models: [{ model: 'embed-gemma', file: 'embed-gemma.gguf' }],
          running: { loaded: ['embed-gemma'] },
        }));
        return;
      }
      res.end('{}');
    }));
    cleanup.push(() => loaderServer.close());

    // 3. Fake QA machines (reachable + wrong-model + refused)
    let serveWrongModel = false;
    const qaReachable = await listen(http.createServer((req, res) => {
      res.writeHead(200, { 'Content-Type': 'application/json' });
      if (req.url === '/health') return res.end(JSON.stringify({ status: 'ok' }));
      if (req.url === '/v1/models') return res.end(JSON.stringify({ data: [{ id: serveWrongModel ? 'wrong-model-99b' : 'qa-remote-fast' }] }));
      if (req.url === '/props') return res.end(JSON.stringify({ default_generation_settings: { n_ctx: 65536 }, modalities: { vision: true }, chat_template: '<think>' }));
      res.end('{}');
    }));
    cleanup.push(() => qaReachable.close());
    const refusedPort = await freePort();

    const machinesConfig = {
      version: 1,
      machines: [
        { id: 'm_reach', name: 'QA Reachable', address: 'http://127.0.0.1' },
        { id: 'm_refuse', name: 'QA Refused', address: 'http://127.0.0.1' },
      ],
      assignments: {
        chatFast: { machine: 'm_reach', port: qaReachable.port, model: 'qa-remote-fast' },
        ocr: { machine: 'm_refuse', port: refusedPort },
      },
    };
    seedSqlite(tmpDir, machinesConfig);

    const embedBaseUrl = `http://127.0.0.1:${refusedPort}`;
    fs.writeFileSync(path.join(tmpDir, 'embedding-config.json'), JSON.stringify({
      version: 1,
      active: { model: 'embed-gemma', profile: 'embeddinggemma-2', baseUrl: embedBaseUrl },
      next: null,
      coverage: {},
    }));

    const writeWorkerStatus = (running, ageMs = 0) => {
      const now = Date.now() - ageMs;
      fs.writeFileSync(path.join(tmpDir, 'embedding-worker-status.json'), JSON.stringify({
        protocol: 'rust-embedding-worker-v1',
        start: START_ID,
        at: now,
        serviceAt: now,
        service: running
          ? { managed: true, enabled: true, stale: false, models: [{ model: 'embed-gemma', file: 'embed-gemma.gguf' }], running: { loaded: ['embed-gemma'] } }
          : { managed: true, enabled: false, stale: false, models: [], running: { loaded: [] } },
      }));
    };
    const writeIntent = (done) => {
      fs.writeFileSync(path.join(tmpDir, 'embedding-service-intent.json'), JSON.stringify({
        protocol: 'rust-embedding-service-intent-v1',
        start: START_ID,
        at: Date.now(),
        models: [{ model: 'embed-gemma', file: 'embed-gemma.gguf' }],
        done,
      }));
    };
    writeWorkerStatus(true);

    // 4. Real Core Node bridge server using actual noevia-core modules!
    const { createModelService } = require(path.join(CORE_DIR, 'server/models.cjs'));
    const { createModelFactsBridge } = require(path.join(CORE_DIR, 'server/rust-model-facts.cjs'));
    const { createIdleUnloadFacts } = require(path.join(CORE_DIR, 'server/rust-idle-unload-read-facts.cjs'));
    const { createModelAssignmentsFacts } = require(path.join(CORE_DIR, 'server/rust-model-assignments-facts.cjs'));
    const { createDownloadTracker } = require(path.join(CORE_DIR, 'server/llamacpp-downloads.cjs'));
    const { createDownloadsBridge } = require(path.join(CORE_DIR, 'server/rust-model-downloads-bridge.cjs'));
    const { createModelDownloadsFacts } = require(path.join(CORE_DIR, 'server/rust-model-downloads-read-facts.cjs'));
    const { createBridge: createForgetBridge } = require(path.join(CORE_DIR, 'server/rust-model-state-bridge.cjs'));
    const { createEmbeddingService, install: installEmbed } = require(path.join(CORE_DIR, 'server/embedding-service.cjs'));
    const { SERVICES } = require(path.join(CORE_DIR, 'server/inference-machines.cjs'));
    const { createMachineHealth } = require(path.join(CORE_DIR, 'server/machine-health.cjs'));
    const { createChatMachines } = require(path.join(CORE_DIR, 'server/chat-machines.cjs'));
    const { createInferenceMachineRoutes } = require(path.join(CORE_DIR, 'server/routes/inference-machines.cjs'));
    const { createDecisionSettings } = require(path.join(CORE_DIR, 'server/decision-settings.cjs'));
    const { rerankTarget } = require(path.join(CORE_DIR, 'server/rerank-target.cjs'));
    const { globalIdleSeconds } = require(path.join(CORE_DIR, 'server/idle-unload-setting.cjs'));

    const fetchJson = async (url, init = {}, timeoutMs = 4000) => {
      const ctrl = new AbortController();
      const t = setTimeout(() => ctrl.abort(), timeoutMs);
      try {
        const r = await fetch(url, { ...init, signal: ctrl.signal });
        const body = await r.json().catch(() => null);
        return { ok: r.ok, status: r.status, body };
      } finally { clearTimeout(t); }
    };
    const sendJson = (res, status, body) => {
      res.writeHead(status, { 'Content-Type': 'application/json' });
      res.end(JSON.stringify(body));
    };
    const readJson = async (req) => {
      const chunks = [];
      for await (const c of req) chunks.push(c);
      return JSON.parse(Buffer.concat(chunks).toString('utf8') || '{}');
    };

    const suffix = crypto.createHash('sha256').update(routerServer.base).digest('hex').slice(0, 16);
    const downloadStatePath = path.join(tmpDir, `native-downloads-${suffix}.json`);

    // Seed native-downloads-<suffix>.json with one interrupted `requested` job + one terminal `completed`
    // job to verify restart recovery parity!
    const seedDownloadFile = () => {
      fs.writeFileSync(downloadStatePath, JSON.stringify([
        { id: 'org/interrupted:Q4', model: 'org/interrupted:Q4', status: 'requested', progress: null, updatedAt: 1700000000000 },
        { id: 'org/prior-ok:Q4', model: 'org/prior-ok:Q4', status: 'completed', progress: 1, updatedAt: 1700000000100 },
      ]));
    };
    seedDownloadFile();

    const coreEnv = {
      MODEL_LOADER_URL: loaderServer.base,
      EMBEDDING_MODEL: 'embed-gemma',
      RERANK_MODEL: 'rerank-mini',
      NOEVIA_FEATURE_RAG_RERANK: '1',
      NOEVIA_START_ID: START_ID,
    };

    const nativeOwner = {
      snapshot() {
        try {
          const v = JSON.parse(fs.readFileSync(path.join(tmpDir, 'embedding-worker-status.json'), 'utf8'));
          return v.start === START_ID ? v : null;
        } catch { return null; }
      },
      kick() {},
    };
    const embedSvc = installEmbed(createEmbeddingService({
      env: coreEnv,
      fetchJson,
      nativeOwner,
      intentFile: path.join(tmpDir, 'embedding-service-intent.json'),
    }));

    let nodeTracker = createDownloadTracker({
      base: routerServer.base,
      headers: () => ({}),
      file: downloadStatePath,
    });
    const rebuildNodeTracker = () => {
      nodeTracker.close();
      nodeTracker = createDownloadTracker({
        base: routerServer.base,
        headers: () => ({}),
        file: downloadStatePath,
      });
    };

    const modelManager = {
      enabled: true,
      kind: 'llamacpp',
      requireEnabled() {},
      async presetsInRouter() { return fs.readFileSync(modelsIniPath, 'utf8'); },
      async listModels() {
        const r = await fetchJson(`${routerServer.base}/models`, { method: 'GET' });
        return {
          ok: r.ok,
          status: r.status,
          body: {
            data: (r.body?.data || []).map((m) => ({
              id: m.id,
              source: m.source,
              status: m.status,
              loaded: m.status?.value === 'loaded',
              labels: (m.status?.args || []).includes('--embeddings') ? ['embeddings'] : (m.status?.args || []).includes('--reranking') ? ['reranking'] : [],
              max_context_window: m.meta?.n_ctx_train || null,
              size: typeof m.meta?.size === 'number' ? m.meta.size / 1e9 : null,
              can_remove: true,
            })),
          },
        };
      },
      async health() {
        const r = await fetchJson(`${routerServer.base}/models`, { method: 'GET' });
        return {
          ok: true,
          status: 200,
          body: { all_models_loaded: (r.body?.data || []).filter((m) => m.status?.value === 'loaded').map((m) => ({ model_name: m.id, loaded: true })) },
        };
      },
      async downloads() {
        nodeTracker.connect();
        const r = await fetchJson(`${routerServer.base}/models`, { method: 'GET' });
        if (!r.ok) return r;
        return { ok: true, status: 200, body: { jobs: nodeTracker.snapshot(r.body.data) } };
      },
      trackDownload: {
        requested: (m) => nodeTracker.requested(m),
        rejected: (m) => nodeTracker.rejected(m),
      },
      forgetIdentity() {},
    };

    const modelService = createModelService({
      fetchJson,
      env: coreEnv,
      modelManager,
      currentWorkspace: () => ({ autoRoles: {} }),
    });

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
    const rerankEnv = { RERANK_MODEL: 'rerank-mini', RERANK_BASE_URL: routerServer.base, INFERENCE_BASE_URL: routerServer.base, NOEVIA_FEATURE_RAG_RERANK: '1' };
    const rerankView = {
      enabled: true,
      choice: 'llamacpp:rerank-mini',
      source: 'deployment',
      options: [{ id: 'llamacpp:rerank-mini', backend: 'llamacpp', model: 'rerank-mini' }],
    };
    const rerankSettings = {
      effectiveEnv: () => rerankEnv,
      read: async () => ({ env: rerankEnv, view: rerankView }),
      get: async () => rerankView,
    };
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
        ocr: () => `http://127.0.0.1:${refusedPort}`,
        documents: () => null,
        embedding: () => embedBaseUrl,
        reranker: () => { const t = rerankTarget(rerankEnv); return t.enabled ? t.baseUrl : null; },
      },
      engine: () => ({ url: loaderServer.base, path: '/api/v1/health', headers: null }),
    });

    const factsBridge = createModelFactsBridge({ secret: STORE_TOKEN, json: sendJson, readJson, inferenceBudget: { get: () => ({ budgetGib: 16 }) }, service: modelService });
    const idleBridge = createIdleUnloadFacts({ secret: STORE_TOKEN, json: sendJson, effectiveSeconds: async () => globalIdleSeconds(fs.readFileSync(modelsIniPath, 'utf8')) });
    const assignBridge = createModelAssignmentsFacts({
      secret: STORE_TOKEN,
      json: sendJson,
      readJson,
      env: coreEnv,
      modelsInstalled: () => modelService.modelsInstalled(),
      decisionSettings,
      rerankSettings,
      embeddingConfig: () => JSON.parse(fs.readFileSync(path.join(tmpDir, 'embedding-config.json'), 'utf8')),
      servedEmbeddingModels: async () => null,
      embeddingService: () => embedSvc.status(),
      workerAssigned: (k) => (k === 'ocr' ? `http://127.0.0.1:${refusedPort}` : null),
    });
    const downloadsReadBridge = createModelDownloadsFacts({ secret: STORE_TOKEN, json: sendJson, manager: () => modelManager });
    const downloadsWriteBridge = createDownloadsBridge({ secret: STORE_TOKEN, json: sendJson, readJson, modelManager });
    const forgetBridge = createForgetBridge({ secret: STORE_TOKEN, json: sendJson, readJson, service: modelService });

    const nodeSeen = [];
    const nodeServer = await listen(http.createServer(async (req, res) => {
      const chunks = [];
      for await (const c of req) chunks.push(c);
      const rawBody = Buffer.concat(chunks).toString('utf8');
      nodeSeen.push({ method: req.method, path: req.url, body: rawBody });
      const fakeReq = Object.assign(new Readable({ read() { this.push(rawBody); this.push(null); } }), {
        url: req.url,
        method: req.method,
        headers: req.headers,
        socket: req.socket,
      });

      if (req.url === '/internal/auto-roles/invalidate' && req.method === 'POST') {
        return sendJson(res, 200, { ok: true });
      }
      if (req.url === '/internal/inference-machines/probes' || req.url === '/internal/inference-machines/ready') {
        if (await machineRoutesHandler(fakeReq, res)) return;
      }
      if (await factsBridge(fakeReq, res)) return;
      if (await idleBridge(fakeReq, res)) return;
      if (await assignBridge(fakeReq, res)) return;
      if (await downloadsReadBridge(fakeReq, res)) return;
      if (await downloadsWriteBridge(fakeReq, res)) return;
      if (await forgetBridge(fakeReq, res)) return;
      sendJson(res, 404, { error: 'Not found' });
    }));
    cleanup.push(() => nodeServer.close());
    cleanup.push(() => nodeTracker.close());

    async function launchFront(switchesOn) {
      const port = await freePort();
      const storePort = await freePort();
      const env = {
        ...process.env,
        UI_HOST: '127.0.0.1',
        UI_PORT: String(port),
        NOEVIA_LEGACY_UPSTREAM: nodeServer.base,
        UI_DATA_DIR: tmpDir,
        NOEVIA_PROJECT_STORE_PORT: String(storePort),
        NOEVIA_PROJECT_STORE_TOKEN: STORE_TOKEN,
        MODEL_MANAGER_KIND: 'llamacpp',
        MODEL_MANAGER_BASE_URL: routerServer.base,
        INFERENCE_BASE_URL: routerServer.base,
        LLAMACPP_PRESET_PATH: modelsIniPath,
        MODEL_LOADER_URL: loaderServer.base,
        EMBEDDING_MODEL: 'embed-gemma',
        RERANK_MODEL: 'rerank-mini',
        RERANK_BASE_URL: routerServer.base,
        NOEVIA_FEATURE_RAG_RERANK: '1',
        NOEVIA_START_ID: START_ID,
        NOEVIA_RUST_MODEL_WRITES: 'rust',
        NOEVIA_RUST_ADMISSION_LATCH: 'rust',
        NOEVIA_RUST_AUTO_ROLES_NATIVE: '1',
        NOEVIA_RUST_MODEL_MANAGER_SCAN: '1',
        NOEVIA_RUST_MODEL_FACTS: switchesOn ? '1' : '0',
        NOEVIA_RUST_MODEL_ASSIGNMENTS_FACTS: switchesOn ? '1' : '0',
        NOEVIA_RUST_MACHINE_PROBES: switchesOn ? '1' : '0',
        NOEVIA_RUST_DOWNLOAD_TRACKER: switchesOn ? '1' : '0',
        NOEVIA_RUST_MODEL_STATE_FORGET: switchesOn ? '1' : '0',
      };
      const child = spawn(SERVER_BIN, [], { env, stdio: ['ignore', 'pipe', 'pipe'] });
      let logs = '';
      child.stdout.on('data', (d) => { logs += d; });
      child.stderr.on('data', (d) => { logs += d; });
      const base = `http://127.0.0.1:${port}`;
      const storeBase = `http://127.0.0.1:${storePort}`;
      try {
        await waitReady(base);
      } catch (e) {
        throw new Error(`${e.message}\nlogs: ${logs}`);
      }
      await httpReq(`${storeBase}/v1/inference-machines`, {
        method: 'POST',
        headers: { 'X-Noevia-Store-Token': STORE_TOKEN, 'Content-Type': 'application/json' },
        body: JSON.stringify({ op: 'session' }),
      });
      return { base, storeBase, port, logs: () => logs, stop: () => { try { child.kill('SIGTERM'); } catch {} } };
    }

    const byName = (arr) => Object.fromEntries(arr.map((m) => [m.name, m]));
    const stripTimestamps = (v) => {
      const clone = JSON.parse(JSON.stringify(v));
      for (const s of Object.values(clone.health?.services || {})) delete s.checkedAt;
      return clone;
    };
    const postHdrs = (port, tok = ADMIN_SESSION) => ({
      Cookie: `cowork_session=${tok}; cowork_csrf=csrf`,
      'X-CSRF-Token': 'csrf',
      'Content-Type': 'application/json',
      Origin: `http://127.0.0.1:${port}`,
    });

    // === PHASE 1: Slice B + #3280 in-flight embedding stale parity (OFF vs ON) ===
    const frontOff = await launchFront(false);
    cleanup.push(() => frontOff.stop());
    const frontOn = await launchFront(true);
    cleanup.push(() => frontOn.stop());

    // 1A. Idle-unload huge number
    const idleOff = await httpReq(`${frontOff.base}/api/models/idle-unload`, { headers: adminHeaders });
    const idleOn = await httpReq(`${frontOn.base}/api/models/idle-unload`, { headers: adminHeaders });
    assert.equal(idleOff.status, 200);
    assert.equal(idleOn.status, 200);
    assert.equal(idleOn.body.applied, false, 'idle-unload applied must be false for huge sleep-idle-seconds');
    assert.deepEqual(idleOn.body, idleOff.body, 'idle-unload mismatch');

    // 1B. Embedding worker snapshot aged > 15s (STALE_MS) turns card Unloaded in BOTH Node & Rust
    writeWorkerStatus(true, 16_500);
    modelService.invalidateModelReads();
    const instAgedOff = await httpReq(`${frontOff.base}/api/models/installed`, { headers: adminHeaders });
    const instAgedOn = await httpReq(`${frontOn.base}/api/models/installed`, { headers: adminHeaders });
    assert.equal(byName(instAgedOff.body)['embed-gemma'].loaded, false, 'Node must mark aged (>15s) embedding card unloaded');
    assert.equal(byName(instAgedOn.body)['embed-gemma'].loaded, false, 'Rust must mark aged (>15s) embedding card unloaded');

    // 1C. Fresh worker snapshot -> Installed + assignments (embedding running)
    writeWorkerStatus(true, 0);
    modelService.invalidateModelReads();
    const instOff = await httpReq(`${frontOff.base}/api/models/installed`, { headers: adminHeaders });
    const instOn = await httpReq(`${frontOn.base}/api/models/installed`, { headers: adminHeaders });
    assert.equal(instOff.status, 200);
    assert.equal(instOn.status, 200);
    assert.deepEqual(byName(instOn.body), byName(instOff.body), 'installed (running) mismatch');
    assert.equal(byName(instOn.body)['embed-gemma'].loaded, true);

    for (const [label, hdrs] of [['admin', adminHeaders], ['member', memberHeaders]]) {
      const aOff = await httpReq(`${frontOff.base}/api/models/assignments`, { headers: hdrs });
      const aOn = await httpReq(`${frontOn.base}/api/models/assignments`, { headers: hdrs });
      assert.equal(aOff.status, 200);
      assert.equal(aOn.status, 200);
      assert.deepEqual(aOn.body, aOff.body, `assignments (${label}) mismatch`);
      if (label === 'member') {
        const emb = aOn.body.services.find((s) => s.id === 'embedding');
        assert.equal(Object.hasOwn(emb, 'baseUrl'), false, 'member assignments must hide baseUrl');
      }
    }

    // 1D. #3280: in-flight embedding settings change (embedding-service-intent.json done:false)
    writeIntent(false);
    modelService.invalidateModelReads();
    const instStaleOff = await httpReq(`${frontOff.base}/api/models/installed`, { headers: adminHeaders });
    const instStaleOn = await httpReq(`${frontOn.base}/api/models/installed`, { headers: adminHeaders });
    assert.equal(byName(instStaleOff.body)['embed-gemma'].loaded, false, 'Node must mark embedding unloaded during in-flight change');
    assert.equal(byName(instStaleOn.body)['embed-gemma'].loaded, false, 'Rust must mark embedding unloaded during in-flight change (#3280)');
    assert.deepEqual(byName(instStaleOn.body), byName(instStaleOff.body), 'installed (#3280 in-flight stale) mismatch');
    writeIntent(true);
    modelService.invalidateModelReads();

    // 1E. Machines health + wrong-model ready check (fresh fronts after flipping serveWrongModel
    // so neither Node nor Rust serves a 30 s cached probe from before the flip)
    const mOff = await httpReq(`${frontOff.base}/api/models/machines?health=1`, { headers: adminHeaders });
    const mOn = await httpReq(`${frontOn.base}/api/models/machines?health=1`, { headers: adminHeaders });
    assert.equal(mOff.status, 200);
    assert.equal(mOn.status, 200);
    assert.deepEqual(stripTimestamps(mOn.body), stripTimestamps(mOff.body), 'machines?health=1 mismatch');

    frontOff.stop();
    frontOn.stop();

    serveWrongModel = true;
    machineHealth.clear();
    const frontWrongOff = await launchFront(false);
    cleanup.push(() => frontWrongOff.stop());
    const frontWrongOn = await launchFront(true);
    cleanup.push(() => frontWrongOn.stop());
    const wrongOff = await httpReq(`${frontWrongOff.base}/api/models/machines`, {
      method: 'POST', headers: postHdrs(frontWrongOff.port),
      body: JSON.stringify({ action: 'tune', service: 'chatFast', confirm: true }),
    });
    const wrongOn = await httpReq(`${frontWrongOn.base}/api/models/machines`, {
      method: 'POST', headers: postHdrs(frontWrongOn.port),
      body: JSON.stringify({ action: 'tune', service: 'chatFast', confirm: true }),
    });
    assert.equal(wrongOn.status, wrongOff.status);
    assert.equal(wrongOn.body.code, 'machineWrongModel');
    assert.equal(wrongOn.body.code, wrongOff.body.code);

    frontWrongOff.stop();
    frontWrongOn.stop();

    // === PHASE 2: Slice C Downloads Tracker + Model-State Forget (OFF vs ON, exact Node-absent) ===
    routerExtraModels = [{
      id: 'org/live-dl:Q4',
      source: 'cache',
      status: { value: 'downloading', progress: { a: { total: 400, done: 100 } } },
    }];
    seedDownloadFile();
    rebuildNodeTracker();
    nodeSeen.length = 0;

    const dlOff = await launchFront(false);
    cleanup.push(() => dlOff.stop());
    const dlListInitOff = await httpReq(`${dlOff.base}/api/models/downloads`, { headers: adminHeaders });
    const dlPullOkOff = await httpReq(`${dlOff.base}/api/models/pull`, {
      method: 'POST', headers: postHdrs(dlOff.port),
      body: JSON.stringify({ checkpoint: 'org/sse-done:Q4' }),
    });
    await new Promise((r) => setTimeout(r, 120));
    const dlPullRejOff = await httpReq(`${dlOff.base}/api/models/pull`, {
      method: 'POST', headers: postHdrs(dlOff.port),
      body: JSON.stringify({ checkpoint: 'org/reject-me:Q4' }),
    });
    await new Promise((r) => setTimeout(r, 80));
    const dlListAfterOff = await httpReq(`${dlOff.base}/api/models/downloads`, { headers: adminHeaders });
    const forgetOff = await httpReq(`${dlOff.storeBase}/v1/model-state/forget`, {
      method: 'POST',
      headers: { 'X-Noevia-Store-Token': STORE_TOKEN, 'Content-Type': 'application/json' },
      body: JSON.stringify({ name: 'chat-small' }),
    });
    const offNodePaths = nodeSeen.map((r) => r.path);
    dlOff.stop();

    assert.ok(offNodePaths.includes('/internal/model-downloads-read/facts'), 'OFF must call Node downloads-read');
    assert.ok(offNodePaths.includes('/internal/models/downloads/requested'), 'OFF must call Node downloads/requested');
    assert.ok(offNodePaths.includes('/internal/models/downloads/rejected'), 'OFF must call Node downloads/rejected');
    assert.ok(offNodePaths.includes('/internal/model-state/forget'), 'OFF must call Node model-state/forget');
    assert.equal(forgetOff.status, 200);
    assert.equal(forgetOff.body.nodeCleared, true);

    // Run ON against the exact same freshly seeded state file, proving 0 Node calls!
    seedDownloadFile();
    nodeSeen.length = 0;

    const dlOn = await launchFront(true);
    cleanup.push(() => dlOn.stop());
    const dlListInitOn = await httpReq(`${dlOn.base}/api/models/downloads`, { headers: adminHeaders });
    const dlPullAnonOn = await httpReq(`${dlOn.base}/api/models/pull`, {
      method: 'POST', headers: { 'Content-Type': 'application/json', Origin: `http://127.0.0.1:${dlOn.port}` },
      body: JSON.stringify({ checkpoint: 'org/sse-done:Q4' }),
    });
    const dlPullMemberOn = await httpReq(`${dlOn.base}/api/models/pull`, {
      method: 'POST', headers: postHdrs(dlOn.port, MEMBER_SESSION),
      body: JSON.stringify({ checkpoint: 'org/sse-done:Q4' }),
    });
    const dlPullOkOn = await httpReq(`${dlOn.base}/api/models/pull`, {
      method: 'POST', headers: postHdrs(dlOn.port),
      body: JSON.stringify({ checkpoint: 'org/sse-done:Q4' }),
    });
    await new Promise((r) => setTimeout(r, 120));
    const dlPullRejOn = await httpReq(`${dlOn.base}/api/models/pull`, {
      method: 'POST', headers: postHdrs(dlOn.port),
      body: JSON.stringify({ checkpoint: 'org/reject-me:Q4' }),
    });
    await new Promise((r) => setTimeout(r, 80));
    const dlListAfterOn = await httpReq(`${dlOn.base}/api/models/downloads`, { headers: adminHeaders });
    // #3301: Node's own LAST_LOADED_MODEL names the model; the ON forget must clear it through the bridge.
    modelService.clearLastLoadedModel(modelService.lastLoadedModel());
    await modelService.installedFacts({ ids: [], scan: false, firstLoaded: 'chat-small' });
    assert.equal(modelService.lastLoadedModel(), 'chat-small', 'Node must hold chat-small before the ON forget');
    const forgetCallsBeforeOn = nodeSeen.filter((r) => r.path === '/internal/model-state/forget').length;
    const forgetOn = await httpReq(`${dlOn.storeBase}/v1/model-state/forget`, {
      method: 'POST',
      headers: { 'X-Noevia-Store-Token': STORE_TOKEN, 'Content-Type': 'application/json' },
      body: JSON.stringify({ name: 'chat-small' }),
    });
    const nodeLastLoadedAfterOn = modelService.lastLoadedModel();
    const forgetCallsOn = nodeSeen.filter((r) => r.path === '/internal/model-state/forget').slice(forgetCallsBeforeOn);

    // Also run all Slice B endpoints on this ON instance so nodeSeen proves 0 calls across ALL of them!
    await httpReq(`${dlOn.base}/api/models/idle-unload`, { headers: adminHeaders });
    await httpReq(`${dlOn.base}/api/models/installed`, { headers: adminHeaders });
    await httpReq(`${dlOn.base}/api/models/assignments`, { headers: adminHeaders });
    await httpReq(`${dlOn.base}/api/models/machines?health=1`, { headers: adminHeaders });
    await httpReq(`${dlOn.base}/api/models/machines`, {
      method: 'POST', headers: postHdrs(dlOn.port),
      body: JSON.stringify({ action: 'tune', service: 'chatFast', confirm: true }),
    });
    dlOn.stop();

    assert.equal(dlPullAnonOn.status, 401, 'pull must reject anon with 401');
    assert.equal(dlPullMemberOn.status, 403, 'pull must reject member with 403');
    assert.equal(dlPullOkOn.status, dlPullOkOff.status);
    assert.deepEqual(dlPullOkOn.body, dlPullOkOff.body, 'pull accepted body mismatch');
    assert.equal(dlPullRejOn.status, dlPullRejOff.status);
    assert.deepEqual(dlListInitOn.body, dlListInitOff.body, 'initial downloads (restart recovery) mismatch');
    assert.deepEqual(dlListAfterOn.body, dlListAfterOff.body, 'post-pull downloads (SSE + rejected + active) mismatch');
    assert.equal(forgetOn.status, 200);
    assert.equal(forgetOn.body.nodeCleared, true, '#3301: NOEVIA_RUST_MODEL_STATE_FORGET=1 with Node live must clear Node (nodeCleared=true)');
    assert.equal(nodeLastLoadedAfterOn, null, "#3301: Node's LAST_LOADED_MODEL must be cleared by the ON forget");
    assert.equal(forgetCallsOn.length, 1, '#3301: exactly one Node model-state/forget call when ON');
    assert.deepEqual(JSON.parse(forgetCallsOn[0].body), { name: 'chat-small' });

    // Two-way state-file compatibility check: read Rust-written native-downloads-*.json with Node!
    const rustFileRaw = JSON.parse(fs.readFileSync(downloadStatePath, 'utf8'));
    assert.ok(Array.isArray(rustFileRaw) && rustFileRaw.length >= 4, 'Rust must persist JSON array to native-downloads-*.json');
    const nodeReadBack = createDownloadTracker({ base: routerServer.base, headers: () => ({}), file: downloadStatePath });
    const readBackSnap = nodeReadBack.snapshot([]);
    nodeReadBack.close();
    const rbByModel = Object.fromEntries(readBackSnap.map((r) => [r.model, r]));
    assert.equal(rbByModel['org/sse-done:Q4'].status, 'completed', 'Node must read Rust-written completed status');
    assert.equal(rbByModel['org/reject-me:Q4'].status, 'rejected', 'Node must read Rust-written rejected status');
    assert.equal(rbByModel['org/interrupted:Q4'].status, 'unknown', 'Node must read Rust-written unknown status');

    // Node-absent check counted by exact path AND request body!
    const forbidden = nodeSeen.filter((r) =>
      (r.path === '/internal/models/facts' && r.body.includes('"installed"')) ||
      r.path === '/internal/preset-read/facts' ||
      r.path === '/internal/idle-unload-read/facts' ||
      r.path === '/internal/model-assignments/facts' ||
      r.path === '/internal/inference-machines/probes' ||
      r.path === '/internal/inference-machines/ready' ||
      r.path === '/internal/model-downloads-read/facts' ||
      r.path === '/internal/models/downloads/requested' ||
      r.path === '/internal/models/downloads/rejected'
    );
    assert.equal(forbidden.length, 0, `Expected 0 Node bridge calls when ON, saw: ${JSON.stringify(forbidden)}`);

    console.log('ORACLE PASS: Slice B + #3280 + 15s stale + Slice C (downloads tracker + model-state forget clears a live Node #3301 + two-way disk format + 0 other Node bridge calls by body) verified.');
  } finally {
    for (const fn of cleanup) { try { await fn(); } catch { /* ignore */ } }
    fs.rmSync(tmpDir, { recursive: true, force: true });
  }
  process.exit(0);
}

run().catch((err) => {
  console.error('ORACLE FAIL:', err);
  process.exit(1);
});
