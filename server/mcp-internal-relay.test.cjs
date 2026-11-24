'use strict';
// noevia#2987: with NOEVIA_RUST_MCP_INTERNAL=1 the Rust front owns the loopback listener and relays the tool
// calls whose executor is still this process's to POST /internal/mcp-internal/call. The relay answers exactly what
// the listener answers, only for the front's own loopback call with the store secret, and the switch is strict.
const test = require('node:test');
const assert = require('node:assert/strict');
const crypto = require('node:crypto');
const http = require('node:http');
const fs = require('node:fs');
const path = require('node:path');
const internal = require('./mcp-internal.cjs');

const KEY = crypto.randomBytes(32);
const SECRET = 'qa-store-secret-0123456789';
const DEFS = {
  demo_read: { description: 'Read.', schema: { type: 'object', properties: {}, required: [] }, handler: async (_a, ctx) => `read as ${ctx.userId}/${ctx.projectId}` },
  demo_write: { description: 'Write.', write: true, schema: { type: 'object', properties: {}, required: [] }, handler: async () => 'wrote' },
};

function serve(handler) {
  return new Promise((resolve) => {
    const s = http.createServer((req, res) => { handler(req, res).then((done) => { if (!done) { res.writeHead(418); res.end(); } }); });
    s.listen(0, '127.0.0.1', () => resolve(s));
  });
}
function post(port, pathname, { headers = {}, body = '', method = 'POST' } = {}) {
  return new Promise((resolve, reject) => {
    const r = http.request({ host: '127.0.0.1', port, path: pathname, method, headers }, (res) => {
      const chunks = []; res.on('data', (c) => chunks.push(c));
      res.on('end', () => resolve({ status: res.statusCode, type: res.headers['content-type'], text: Buffer.concat(chunks).toString('utf8') }));
    });
    r.on('error', reject); r.end(body);
  });
}
async function listenerAnswer(body, token) {
  const s = internal.startInternalServer({ port: 0, key: KEY, definitions: DEFS, log: { log() {} } });
  await new Promise((r) => s.once('listening', r));
  try { return await post(s.address().port, '/mcp', { headers: token ? { authorization: `Bearer ${token}` } : {}, body }); } finally { s.close(); }
}

test('the switch is strict ^1$', () => {
  assert.equal(internal.SWITCH, 'NOEVIA_RUST_MCP_INTERNAL');
  assert.equal(internal.relayEnabled({ NOEVIA_RUST_MCP_INTERNAL: '1' }), true);
  for (const v of [undefined, '', '0', 'true', '1 ', ' 1', 'on', 'yes']) assert.equal(internal.relayEnabled({ NOEVIA_RUST_MCP_INTERNAL: v }), false, String(v));
});

test('the relay answers byte for byte what the listener answers', async () => {
  const route = internal.relayRoute({ secret: SECRET, handle: internal.createHandler({ key: KEY, definitions: DEFS }) });
  const s = await serve(route);
  const port = s.address().port;
  try {
    const cases = [];
    const tok = (o) => internal.mintToken(KEY, o);
    const call = (name, id = 7) => JSON.stringify({ jsonrpc: '2.0', id, method: 'tools/call', params: { name, arguments: {} } });
    cases.push([call('demo_read'), tok({ uid: 'qa-u1', pid: 'qa-p1' })]);
    cases.push([call('demo_write'), tok({ uid: 'qa-u1' })]);                 // write without approval: 403
    cases.push([call('demo_write'), tok({ uid: 'qa-u1', w: 1 })]);
    cases.push([call('nope', 'x'), tok({ uid: 'qa-u1' })]);                 // unknown tool
    cases.push([call('demo_read'), tok({ discovery: true })]);             // discovery token cannot call
    cases.push([call('demo_read'), tok({ uid: 'qa-u1', ttlMs: -5 })]);     // expired
    cases.push([call('demo_read'), 'garbage']);
    cases.push(['{not json', tok({ uid: 'qa-u1' })]);
    cases.push([JSON.stringify({ jsonrpc: '2.0', id: 1, method: 'tools/list' }), tok({ discovery: true })]);
    for (const [body, token] of cases) {
      const viaListener = await listenerAnswer(body, token);
      const viaRelay = await post(port, internal.RELAY_PATH, { headers: { 'x-noevia-store-token': SECRET, authorization: `Bearer ${token}` }, body });
      assert.deepEqual(viaRelay, viaListener, body);
    }
    // One jti, one call: the relay keeps the listener's replay rule.
    const once = tok({ uid: 'qa-u1' });
    const h = { 'x-noevia-store-token': SECRET, authorization: `Bearer ${once}` };
    assert.equal((await post(port, internal.RELAY_PATH, { headers: h, body: call('demo_read') })).status, 200);
    const again = await post(port, internal.RELAY_PATH, { headers: h, body: call('demo_read') });
    assert.equal(again.status, 401);
    assert.match(again.text, /already been used/);
  } finally { s.close(); }
});

test('only the front\'s own loopback call with the store secret is answered', async () => {
  let ran = 0;
  const route = internal.relayRoute({ secret: SECRET, handle: async () => { ran += 1; return { status: 200, body: {} }; } });
  const s = await serve(route);
  const port = s.address().port;
  try {
    const body = JSON.stringify({ jsonrpc: '2.0', id: 1, method: 'tools/call', params: { name: 'demo_read' } });
    for (const headers of [{}, { 'x-noevia-store-token': 'wrong' }, { 'x-noevia-store-token': SECRET, 'x-forwarded-for': '10.0.0.9' }, { 'x-noevia-store-token': SECRET, 'x-noevia-client-ip': '10.0.0.9' }]) {
      const r = await post(port, internal.RELAY_PATH, { headers, body });
      assert.equal(r.status, 404); assert.equal(r.text, '{"error":"not found"}');
    }
    const get = await post(port, internal.RELAY_PATH, { method: 'GET', headers: { 'x-noevia-store-token': SECRET } });
    assert.equal(get.status, 404);
    assert.equal(ran, 0);
    // An empty secret trusts nobody.
    const none = await serve(internal.relayRoute({ secret: '', handle: async () => { ran += 1; return { status: 200, body: {} }; } }));
    try { assert.equal((await post(none.address().port, internal.RELAY_PATH, { headers: { 'x-noevia-store-token': '' }, body })).status, 404); } finally { none.close(); }
    assert.equal(ran, 0);
    // Another path is not the route's.
    assert.equal((await post(port, '/internal/other', { headers: { 'x-noevia-store-token': SECRET }, body })).status, 418);
  } finally { s.close(); }
});

test('index.cjs binds no listener with the switch on and wires the relay only then', () => {
  const src = fs.readFileSync(path.join(__dirname, 'index.cjs'), 'utf8');
  assert.match(src, /const MCP_INTERNAL_NATIVE = mcpInternal\.relayEnabled\(process\.env\);/);
  const block = src.slice(src.indexOf('if (MCP_INTERNAL_NATIVE) {'), src.indexOf('internalServer.headersTimeout'));
  assert.ok(block.indexOf('mcpInternal.relayRoute(') !== -1 && block.indexOf('} else {') > block.indexOf('mcpInternal.relayRoute('));
  assert.ok(block.indexOf('startInternalServer(') > block.indexOf('} else {'), 'the listener starts only in the else branch');
  assert.match(src, /if \(mcpInternalRelay && await mcpInternalRelay\(req, res\)\) return;/);
});
