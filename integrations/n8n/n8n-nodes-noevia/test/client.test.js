'use strict';
const { test, after } = require('node:test');
const assert = require('node:assert/strict');
const http = require('node:http');
const c = require('../lib/client.js');
const { Noevia } = require('../nodes/Noevia/Noevia.node.js');

const TOKEN = 'tok_SECRET_0123456789abcdef';
const seen = [];
const servers = [];

function start(handler) {
  return new Promise((resolve) => {
    const s = http.createServer((req, res) => {
      let body = '';
      req.on('data', (d) => (body += d));
      req.on('end', () => { seen.push({ method: req.method, url: req.url, auth: req.headers.authorization, body }); handler(req, res, body); });
    });
    s.listen(0, '127.0.0.1', () => { servers.push(s); resolve({ s, url: 'http://127.0.0.1:' + s.address().port }); });
  });
}
after(() => { for (const s of servers) { s.closeAllConnections && s.closeAllConnections(); s.close(); } });

const sse = (events) => events.map((e) => 'data: ' + JSON.stringify(e) + '\n\n').join('');

test('chat.send collects SSE text and counts events', async () => {
  const { url } = await start((req, res) => {
    res.writeHead(200, { 'content-type': 'text/event-stream' });
    res.end(sse([{ type: 'meta', model: 'm' }, { type: 'delta', text: 'Hel' }, { type: 'delta', text: 'lo' }, { type: 'done' }]));
  });
  const r = await c.run('chat.send', { message: 'hi', spaceId: 's1' }, { baseUrl: url, token: TOKEN });
  assert.deepEqual(r, { text: 'Hello', events: 4 });
  const last = seen.at(-1);
  assert.equal(last.method, 'POST');
  assert.equal(last.url, '/api/chat');
  assert.equal(last.auth, 'Bearer ' + TOKEN);
  assert.deepEqual(JSON.parse(last.body), { mode: 'chat', spaceId: 's1', message: 'hi', history: [], webChip: false });
});

test('SSE parser handles CRLF, split frames and ignores junk', () => {
  const raw = 'data: {"type":"delta","text":"a"}\r\n\r\n: comment\n\ndata: not json\n\ndata: {"type":"delta","text":"b"}\n\n';
  assert.deepEqual(c.parseSse(raw, TOKEN), { text: 'ab', events: 2 });
});

test('SSE error event becomes a redacted error', async () => {
  const { url } = await start((req, res) => {
    res.writeHead(200, { 'content-type': 'text/event-stream' });
    res.end(sse([{ type: 'error', error: 'bad ' + TOKEN }]));
  });
  await assert.rejects(c.run('chat.send', { message: 'x' }, { baseUrl: url, token: TOKEN }), (e) => {
    assert.ok(!e.message.includes(TOKEN)); assert.match(e.message, /redacted/); return true;
  });
});

test('agent.run posts exactly {kind:brief}', async () => {
  const { url } = await start((req, res) => { res.writeHead(202, { 'content-type': 'application/json' }); res.end('{"runId":"run_1"}'); });
  const r = await c.run('agent.run', { kind: 'other', extra: 1 }, { baseUrl: url, token: TOKEN });
  assert.deepEqual(r, { runId: 'run_1' });
  const last = seen.at(-1);
  assert.equal(last.url, '/api/agents/runs');
  assert.deepEqual(JSON.parse(last.body), { kind: 'brief' });
});

test('brain.read GETs the page route with encoded name', async () => {
  const { url } = await start((req, res) => { res.writeHead(200, { 'content-type': 'application/json' }); res.end('{"content":"# Hi"}'); });
  const r = await c.run('brain.read', { name: 'My Page/sub' }, { baseUrl: url, token: TOKEN });
  assert.deepEqual(r, { name: 'My Page/sub', page: { content: '# Hi' } });
  assert.equal(seen.at(-1).method, 'GET');
  assert.equal(seen.at(-1).url, c.BRAIN_PAGE_ROUTE_PREFIX + 'My%20Page/sub');
});

test('brain.read rejects traversal names', async () => {
  for (const n of ['../x', 'a/../b', '', 'a?b', 'a#b']) {
    await assert.rejects(c.run('brain.read', { name: n }, { baseUrl: 'http://127.0.0.1:1', token: TOKEN }), /page name/i);
  }
});

test('unknown operations are refused', async () => {
  await assert.rejects(c.run('shell.exec', {}, { baseUrl: 'http://127.0.0.1:1', token: TOKEN }), /not allowed/);
});

test('HTTP error text and echoed token are redacted', async () => {
  const { url } = await start((req, res) => { res.writeHead(401, { 'content-type': 'application/json' }); res.end(JSON.stringify({ error: 'no Bearer ' + TOKEN + ' cookie' })); });
  await assert.rejects(c.run('agent.run', {}, { baseUrl: url, token: TOKEN }), (e) => {
    assert.ok(!e.message.includes(TOKEN)); assert.equal(e.code, 'http_401'); return true;
  });
});

test('returned items redact token, Bearer and cookie values', async () => {
  const { url } = await start((req, res) => {
    res.writeHead(200, { 'content-type': 'application/json' });
    res.end(JSON.stringify({ a: 'x ' + TOKEN, b: 'Authorization: Bearer abc.def', cookie: 'sid=1', n: { s: 'set-cookie: sid=9' } }));
  });
  const r = await c.run('agent.run', {}, { baseUrl: url, token: TOKEN });
  const s = JSON.stringify(r);
  assert.ok(!s.includes(TOKEN) && !s.includes('abc.def') && !s.includes('sid=1') && !s.includes('sid=9'), s);
});

test('redirect to another origin is refused and not followed', async () => {
  const other = await start((req, res) => { res.writeHead(200); res.end('{}'); });
  const before = seen.length;
  const { url } = await start((req, res) => { res.writeHead(302, { location: other.url + '/steal' }); res.end(); });
  await assert.rejects(c.run('agent.run', {}, { baseUrl: url, token: TOKEN }), (e) => e.code === 'redirect_refused');
  assert.ok(!seen.slice(before).some((r) => r.url === '/steal'));
});

test('oversize response is aborted', async () => {
  const { url } = await start((req, res) => {
    res.writeHead(200, { 'content-type': 'application/json' });
    res.write('{"x":"' + 'a'.repeat(4096));
    res.end('a'.repeat(2048) + '"}');
  });
  await assert.rejects(c.run('agent.run', {}, { baseUrl: url, token: TOKEN, maxBytes: 1024 }), (e) => e.code === 'response_too_large');
});

test('default size cap is 1 MiB', () => { assert.equal(c.MAX_RESPONSE_BYTES, 1048576); });

test('request timeout aborts', async () => {
  const { url } = await start(() => { /* never answers */ });
  const t0 = Date.now();
  await assert.rejects(c.run('agent.run', {}, { baseUrl: url, token: TOKEN, timeoutMs: 150 }), (e) => e.code === 'timeout');
  assert.ok(Date.now() - t0 < 3000);
});

test('timeout is clamped to 300 s and defaults to 60 s', () => {
  assert.equal(c.DEFAULT_TIMEOUT_MS, 60000);
  assert.equal(c.MAX_TIMEOUT_MS, 300000);
});

test('bad baseUrl values are rejected', async () => {
  for (const b of ['', 'not a url', 'ftp://h/', 'file:///etc/passwd', 'http://user:pw@h:1/', 'http://u@h/', 'http://h/?a=1', 'http://h/#x']) {
    await assert.rejects(c.run('agent.run', {}, { baseUrl: b, token: TOKEN }), (e) => {
      assert.equal(e.code, 'bad_base_url'); assert.ok(!e.message.includes('pw')); return true;
    });
  }
});

test('missing token is refused', async () => {
  await assert.rejects(c.run('agent.run', {}, { baseUrl: 'http://127.0.0.1:1', token: '' }), (e) => e.code === 'no_token');
});

test('dryRun returns the redacted request and makes no call', async () => {
  const before = seen.length;
  const { url } = await start(() => { throw new Error('must not be called'); });
  const r = await c.run('chat.send', { message: 'hello' }, { baseUrl: url, token: TOKEN, dryRun: true });
  assert.equal(r.dryRun, true);
  assert.equal(r.request.url, url + '/api/chat');
  assert.match(r.request.headers.Authorization, /redacted/);
  assert.ok(!JSON.stringify(r).includes(TOKEN));
  assert.equal(seen.length, before);
});

test('node execute: happy path, dryRun and error redaction', async () => {
  const { url } = await start((req, res) => {
    if (req.url === '/api/agents/runs') { res.writeHead(500, { 'content-type': 'application/json' }); res.end(JSON.stringify({ error: 'boom ' + TOKEN })); return; }
    res.writeHead(200, { 'content-type': 'text/event-stream' }); res.end(sse([{ type: 'delta', text: 'ok' }, { type: 'done' }]));
  });
  const ctx = (params, cof = false) => ({
    getInputData: () => [{ json: {} }],
    getCredentials: async () => ({ baseUrl: url, token: TOKEN }),
    getNodeParameter: (n, i, d) => (n in params ? params[n] : d),
    continueOnFail: () => cof,
  });
  const node = new Noevia();
  const ok = await node.execute.call(ctx({ resource: 'chat', operation: 'send', message: 'hi', spaceId: 's' }));
  assert.deepEqual(ok[0][0].json, { text: 'ok', events: 2 });
  const dry = await node.execute.call(ctx({ resource: 'agent', operation: 'run', dryRun: true }));
  assert.equal(dry[0][0].json.dryRun, true);
  const soft = await node.execute.call(ctx({ resource: 'agent', operation: 'run' }, true));
  assert.ok(!JSON.stringify(soft).includes(TOKEN));
  await assert.rejects(node.execute.call(ctx({ resource: 'agent', operation: 'run' })), (e) => !e.message.includes(TOKEN));
  assert.equal(node.description.credentials[0].name, 'noeviaApi');
});
