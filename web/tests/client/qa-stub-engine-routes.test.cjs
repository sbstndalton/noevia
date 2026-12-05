// The v2 QA stub answers the Engine page's Auto-tune and Usage reads with the shapes the client parses.
const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const vm = require('node:vm');
const http = require('node:http');
const ts = require('typescript');

function load(rel) {
  const src = fs.readFileSync(path.join(__dirname, '../..', rel), 'utf8');
  const out = ts.transpileModule(src, { compilerOptions: { module: ts.ModuleKind.CommonJS, target: ts.ScriptTarget.ES2022 } }).outputText;
  const exported = {};
  vm.runInNewContext(out, { exports: exported, Date, Number, Array, Error });
  return exported;
}
const { parseAutotune } = load('src/v2/data/autotune-parse.ts');
const { parseUsage } = load('src/shared/settings-data.ts');

const get = (port, p, cookie) => new Promise((resolve, reject) => {
  http.get({ host: '127.0.0.1', port, path: p, headers: cookie ? { cookie } : {} }, (res) => {
    let d = ''; res.on('data', (c) => { d += c; }); res.on('end', () => resolve({ status: res.statusCode, body: d, headers: res.headers }));
  }).on('error', reject);
});
const post = (port, p, obj) => new Promise((resolve, reject) => {
  const data = JSON.stringify(obj);
  const r = http.request({ host: '127.0.0.1', port, path: p, method: 'POST', headers: { 'content-type': 'application/json', 'content-length': Buffer.byteLength(data) } }, (res) => {
    let d = ''; res.on('data', (c) => { d += c; }); res.on('end', () => resolve({ status: res.statusCode, body: d, headers: res.headers }));
  });
  r.on('error', reject); r.end(data);
});

test('stub serves Engine Auto-tune and Usage routes in the parsed shape', async (t) => {
  // In-process (the hermetic-network preload refuses connections to a child's port): capture the stub's server so the test can close it.
  const port = 31600 + Math.floor(Math.random() * 300);
  const dist = fs.mkdtempSync(path.join(os.tmpdir(), 'qa-stub-dist-'));
  const realCreate = http.createServer;
  let server;
  http.createServer = (...a) => { server = realCreate.apply(http, a); return server; };
  const savedArgv = process.argv[2];
  process.argv[2] = String(port);
  process.env.QA_DIST = dist;
  const log = console.log; console.log = () => {};
  try { require('../../qa/v2-stub-server.cjs'); } finally { http.createServer = realCreate; console.log = log; process.argv[2] = savedArgv; }
  t.after(() => { server.close(); server.closeAllConnections?.(); fs.rmSync(dist, { recursive: true, force: true }); });
  if (!server.listening) await new Promise((resolve) => server.once('listening', resolve));

  const login = await post(port, '/api/auth/login/password', { username: 'qa-v2', password: 'qa-v2-password' });
  const cookie = (login.headers['set-cookie'] || []).map((c) => c.split(';')[0]).join('; ');

  const tune = await get(port, '/api/models/autotune?model=Synthetic-Chat', cookie);
  assert.equal(tune.status, 200);
  const status = parseAutotune(JSON.parse(tune.body));
  assert.equal(status.job, null);
  assert.ok(status.history.length > 0 && status.history.every((h) => h.at > 0 && h.specLabel && typeof h.generation === 'number'));

  for (const p of ['/api/usage', '/api/usage/aggregate']) {
    const r = await get(port, p, cookie);
    assert.equal(r.status, 200, p);
    const u = parseUsage(JSON.parse(r.body));
    assert.ok(u.days.length > 0 && u.models.length > 0, p);
    assert.equal(u.aggregate !== undefined, p.endsWith('aggregate'));
  }
});
