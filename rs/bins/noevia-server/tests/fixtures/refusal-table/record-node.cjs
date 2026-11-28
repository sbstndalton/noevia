'use strict';
// Records what a running stack answers for every unlisted method (of GET HEAD POST PUT PATCH DELETE
// OPTIONS) of the refusal-table route rows (residual_fallback.rs TABLE, sbstndalton/noevia port 9).
// Run against tools/front/replay-front.sh with a front from rs main, which passes these requests on,
// the answers are noevia-core's own (refusal-table/cases.json); run against the branch's front, they
// must be byte-equal (refusal-table/stack.sh compares both).
//
//   node record-node.cjs <base> <data-dir> <routes.toml> <core-head> <out.json>
//
// Roles: signed out, member, administrator, each signed-in role also without the CSRF token on
// unsafe methods. Project-scoped rows are sent for a project the administrator owns and for an id
// that does not exist, so a member's answer for someone else's project and a missing one can be
// compared (no existence leak). Only unlisted methods are sent: native dispatch takes the listed
// ones, so no request starts work. Fails loudly (exit 2) when an input is missing. Synthetic only.
const fs = require('node:fs');
const http = require('node:http');
const path = require('node:path');

const ORIGIN = 'http://127.0.0.1:18021';
const HOST = '127.0.0.1:18021';
const METHODS = ['GET', 'HEAD', 'POST', 'PUT', 'PATCH', 'DELETE', 'OPTIONS'];
const UNSAFE = ['POST', 'PUT', 'PATCH', 'DELETE'];
const ROLES = ['anon', 'member', 'member-nocsrf', 'admin', 'admin-nocsrf'];
const ROWS = require('./rows.json');
const [base, dataDir, toml, coreHead, outPath] = process.argv.slice(2);
if (!base || !dataDir || !toml || !coreHead || !outPath) { process.stderr.write('usage: record-node.cjs <base> <data-dir> <routes.toml> <core-head> <out.json>\n'); process.exit(2); }
for (const f of [toml, path.join(dataDir, 'first-run-setup-code')]) {
  if (!fs.existsSync(f)) { process.stderr.write(`record-node: missing ${f}\n`); process.exit(2); }
}
if (!/^[0-9a-f]{40}$/.test(coreHead)) { process.stderr.write('record-node: core head must be a full sha\n'); process.exit(2); }

function listed() {
  const out = new Map();
  for (const block of fs.readFileSync(toml, 'utf8').split(/^\[\[route\]\]\s*$/m).slice(1)) {
    const field = (k) => block.match(new RegExp(`^${k}\\s*=\\s*(.+)$`, 'm'))?.[1].trim();
    out.set(JSON.parse(field('path')), field('methods') ? JSON.parse(field('methods')) : []);
  }
  return out;
}

function request(method, p, headers, body) {
  const u = new URL(base);
  return new Promise((resolve, reject) => {
    const sized = body === undefined ? {} : { 'content-length': String(Buffer.byteLength(body)) };
    const req = http.request({ host: u.hostname, port: u.port, method, path: p, agent: false, headers: { host: HOST, connection: 'close', ...sized, ...headers } }, (res) => {
      const chunks = [];
      res.on('data', (c) => chunks.push(c));
      res.on('end', () => resolve({ status: res.statusCode, headers: res.headers, text: Buffer.concat(chunks).toString('utf8') }));
      res.on('error', reject);
    });
    req.setTimeout(30000, () => req.destroy(new Error(`timeout ${method} ${p}`)));
    req.on('error', reject);
    if (body !== undefined) req.write(body);
    req.end();
  });
}
function jar(res) {
  const cookies = (res.headers['set-cookie'] || []).map((c) => c.split(';')[0]);
  const csrf = cookies.find((c) => c.startsWith('cowork_csrf='))?.split('=')[1];
  if (!csrf || cookies.length < 2) throw new Error(`no session cookies (${res.status})`);
  return { cookie: cookies.join('; '), csrf };
}
const post = (p, json, extra = {}) => request('POST', p, { origin: ORIGIN, 'content-type': 'application/json', ...extra }, JSON.stringify(json));

async function accounts() {
  const code = fs.readFileSync(path.join(dataDir, 'first-run-setup-code'), 'utf8').trim();
  const setup = await post('/api/setup/complete', { setupCode: code, username: 'qa-refusal-admin', displayName: 'QA Refusal Admin', password: 'qa-refusal-Synthetic-pw-1', diaryEnabled: false });
  if (setup.status !== 201) throw new Error(`setup ${setup.status}`);
  const admin = jar(setup);
  const invite = await post('/api/admin/invitations', { role: 'member' }, { cookie: admin.cookie, 'x-csrf-token': admin.csrf });
  if (invite.status !== 201) throw new Error(`invite ${invite.status}`);
  const accept = await post('/api/auth/invitations/accept', { token: JSON.parse(invite.text).token, username: 'qa-refusal-member', displayName: 'QA Refusal Member', password: 'qa-refusal-Synthetic-pw-2', diaryEnabled: false });
  if (accept.status !== 201) throw new Error(`accept ${accept.status}`);
  const made = await post('/api/projects', { name: 'qa-refusal-project' }, { cookie: admin.cookie, 'x-csrf-token': admin.csrf });
  if (made.status !== 201 && made.status !== 200) throw new Error(`project ${made.status}`);
  const j = JSON.parse(made.text);
  const project = j.id || j.project?.id;
  if (typeof project !== 'string' || !project) throw new Error('project id missing');
  return { admin, member: jar(accept), project };
}
function headersFor(who, method, ids) {
  const h = { origin: ORIGIN };
  const acct = who.startsWith('admin') ? ids.admin : who.startsWith('member') ? ids.member : null;
  if (acct) h.cookie = acct.cookie;
  if (acct && !who.endsWith('-nocsrf')) h['x-csrf-token'] = acct.csrf;
  if (UNSAFE.includes(method)) h['content-type'] = 'application/json';
  return h;
}
// The project placeholder is the first {..} of a /api/projects/ pattern; every other one is a missing id.
function fill(pattern, project) {
  let first = pattern.startsWith('/api/projects/');
  return pattern.replace(/\{([^}]*)\}/g, (_, name) => {
    if (first) { first = false; return project; }
    return name === '*' ? 'qa-doc.pdf' : 'qa-missing-id';
  });
}
const KEEP = ['content-type', 'cache-control', 'content-length', 'x-content-type-options', 'allow', 'www-authenticate'];

(async () => {
  const routes = listed();
  const ids = await accounts();
  const out = [];
  for (const pattern of ROWS) {
    const rowListed = routes.get(pattern);
    if (!rowListed) throw new Error(`${pattern} is not a routes.toml row`);
    const shapes = pattern.startsWith('/api/projects/') ? [['owned', ids.project], ['missing', 'qa-missing-project']] : [['plain', null]];
    for (const method of METHODS.filter((m) => !rowListed.includes(m))) {
      for (const [shape, project] of shapes) {
        const p = fill(pattern, project);
        for (const who of ROLES) {
          if (who.endsWith('-nocsrf') && !UNSAFE.includes(method)) continue;
          const body = UNSAFE.includes(method) ? '{}' : undefined;
          const r = await request(method, p, headersFor(who, method, ids), body);
          const headers = {};
          for (const k of KEEP) if (r.headers[k] !== undefined) headers[k] = r.headers[k];
          out.push({ pattern, method, shape, path: p.replace(ids.project, '{project}'), who, status: r.status, headers, body: r.text });
        }
      }
    }
  }
  fs.writeFileSync(outPath, JSON.stringify({ core_head: coreHead, rows: ROWS.length, cases: out }, null, 1) + '\n');
  process.stdout.write(`record-node: ${out.length} cases -> ${outPath}\n`);
})().catch((e) => { process.stderr.write(`record-node: ${e && e.message}\n`); process.exit(1); });
