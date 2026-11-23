'use strict';
// Records noevia-core's own answers for the Browser task write methods (sbstndalton/noevia#port-7)
// while Browser mode is off (features.browserExecutor is off, the production state: no engine and no
// Playwright in the image). Node's routes/browser.cjs answers the flag (404) before it reads the
// session, the project or the body, so the answers depend only on the method and the path shape.
// tests/browser_refusal.rs and browser_routes.rs replay the cases against the front's refusal.
//
//   node record-node.cjs <noevia-core checkout> > cases.json
//
// Fails loudly (exit 2) when the checkout or its files are missing. Synthetic ids only.
const fs = require('node:fs'), path = require('node:path'), { execFileSync } = require('node:child_process');
const core = path.resolve(process.argv[2] || '');
const need = (rel) => {
  const file = path.join(core, rel);
  if (!fs.existsSync(file)) { process.stderr.write(`record-node: missing ${file}\n`); process.exit(2); }
  return file;
};
const { createBrowserRoutes } = require(need('server/routes/browser.cjs'));
const { json } = require(need('server/http.cjs'));
const head = execFileSync('git', ['-C', core, 'rev-parse', 'HEAD'], { encoding: 'utf8' }).trim();

const ID = '00000000-0000-4000-8000-000000000001';
const paths = [
  '/api/projects/qa-project/browser',
  `/api/projects/qa-project/browser/${ID}`,
  `/api/projects/qa-project/browser/${ID}/act`,
  `/api/projects/qa-project/browser/${ID}/approve`,
  `/api/projects/qa-project/browser/${ID}/finish`,
  `/api/projects/qa-project/browser/${ID}/cancel`,
  `/api/projects/qa-project/browser/${ID}/unknown`,
];
const methods = ['POST', 'PUT', 'PATCH', 'DELETE', 'OPTIONS'];

function fakeRes() {
  const r = { status: null, headers: null, body: '' };
  r.writeHead = (code, headers) => { r.status = code; r.headers = headers; };
  r.end = (body) => { r.body = body; };
  return r;
}

(async () => {
  const handler = createBrowserRoutes({
    service: {}, features: { enabled: () => false }, getProject: () => null,
    workspace: () => null, json, readJson: async () => ({}),
  });
  const cases = [];
  for (const p of paths) for (const method of methods) {
    const res = fakeRes();
    const authn = { user: { id: 'qa-admin', role: 'admin' } };
    const handled = await handler({ method, url: p }, res, { path: p, authn });
    const kase = { method, path: p, handled: handled === true };
    if (handled === true) {
      kase.status = res.status;
      kase.content_type = res.headers['Content-Type'];
      kase.cache_control = res.headers['Cache-Control'];
      kase.body = res.body;
    }
    cases.push(kase);
  }
  process.stdout.write(JSON.stringify({ core_head: head, cases }, null, 2) + '\n');
})().catch((e) => { process.stderr.write(`record-node: ${e && e.stack}\n`); process.exit(1); });
