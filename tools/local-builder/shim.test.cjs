'use strict';

const assert = require('node:assert/strict');
const http = require('node:http');
const { mkdtempSync, rmSync } = require('node:fs');
const { tmpdir } = require('node:os');
const { resolve, join } = require('node:path');
const { once } = require('node:events');
const { test } = require('node:test');
const { repairToolArguments } = require('./lib/repair.cjs');
const { denied, guardDiff } = require('./lib/guard.cjs');
const { buildPack } = require('./lib/pack.cjs');
const { createShim } = require('./shim.cjs');

const samples = [
  ['{"a":9007199254740992,}', null], ['{"a":-9007199254740993,}', null],
  ['{"nested":{"a":1,"\\u0061":2,}}', null],
  ['{"a":1,"nested":{"a":2,}}', { a: 1, nested: { a: 2 } }],
  ['{"a":1,}', { a: 1 }], ['{"a":[1,2,]}', { a: [1, 2] }],
  ["{'a':'b'}", { a: 'b' }], ["{'a':'it\\'s'}", { a: "it's" }],
  ["{'a':'\"x\"'}", { a: '"x"' }], ["{'a':\"it's\"}", { a: "it's" }],
  ['{"a":"b\nc"}', { a: 'b\nc' }], ['{"a":"b\tc"}', { a: 'b\tc' }],
  ['{"a":"b\r\nc"}', { a: 'b\r\nc' }], ['{"a":[1}', { a: [1] }],
  ['{"a":1', { a: 1 }], ['{"a":[1]', { a: [1] }], ['{"a":[1', null],
  ['{"a":{"b":1}', { a: { b: 1 } }], ['{"a":[{"b":1]}', { a: [{ b: 1 }] }],
  ['before {"a":1}', { a: 1 }], ['{"a":1} after', { a: 1 }],
  ['Here it is: {"a":"{}"} done.', { a: '{}' }],
  ['~~~json\n{"a":1}\n~~~', { a: 1 }],
  [String.fromCharCode(96).repeat(3) + 'json\n{"a":1}\n' + String.fromCharCode(96).repeat(3), { a: 1 }],
  ['{"a":null,', { a: null }], ['{"a":"a,}"}', { a: 'a,}' }],
  ['{"a":', null], ['{"a":"cut', null], ['{"a":tru', null],
  ['{"a":1} {"b":2}', null], ['{"a":{"b":2} broken}', null],
  ['{"a":1]]}', null], ['[{"a":1}]', null], ['{"a":1,"b"}', null],
  ['{"a":undefined}', null], ['{"a":1} trailing [2]', null],
  ['{"a":1,"a":2,"b":}', null], ['{"a":1} {cut', null],
  ['{"a":[}', { a: [] }], ['{"a":[,]}', null], ['{"a":1e999}', null], ['{"a":{]', null],
];

test('repairs only the supported damage to tool arguments', () => {
  for (const [input, expected] of samples) {
    const result = repairToolArguments(input);
    if (expected === null) assert.equal(result.ok, false, input);
    else assert.deepEqual(JSON.parse(result.text), expected, input);
  }
});

test('denies protected paths and ambiguous or escaping paths', () => {
  const protectedPaths = ['src/Auth.ts', 'src/credentials.cjs', 'core/code-sandbox/file',
    'adapter/egress.py', 'rs/crates/render-engine/src/lib.rs', 'tools/inference_gate/file',
    'tools/walls/model-gate.py', 'deploy/file', '.github/workflows/release.yml', 'release-cutover.md',
    '.env.example', 'dir/session.pem', 'dir/id_ed25519.pub', '../escape', '/absolute', 'a\\auth\\file'];
  assert.deepEqual(denied([...protectedPaths, 'src/author.ts', 'docs/notes.md']), protectedPaths);
});

test('pack keeps the task and drops lower-priority context within the ceiling', async () => {
  const input = { task: 'fix the fixture', files: [{ path: 'src/a.js', content: 'a'.repeat(800) }],
    failingTest: 'failure output', tree: 't'.repeat(700) };
  const lstat = async () => ({ isSymbolicLink: () => false });
  const pack = await buildPack(input, { maxTokens: 100, lstat });
  assert.match(pack.text, /fix the fixture/);
  assert.match(pack.text, /failure output/);
  assert.match(pack.text, /Dropped.*tree.*src\/a.js/is);
  assert.equal(pack.estimatedTokens, Math.ceil(pack.text.length / 2.5));
  assert.ok(pack.estimatedTokens <= 100);
  assert.match((await buildPack(input, { lstat })).text, /src\/a.js/);
  assert.equal((await buildPack(input, { maxTokens: 0, lstat })).text, '');
});

async function start(server, t) {
  server.listen(0, '127.0.0.1');
  await once(server, 'listening');
  t.after(() => { server.close(); server.closeAllConnections(); });
  return 'http://127.0.0.1:' + server.address().port;
}

test('shim clamps and filters requests, corrects invalid calls, and replays SSE', async t => {
  const seen = [], logs = [];
  const gate = http.createServer(async (req, res) => {
    let body = '';
    for await (const chunk of req) body += chunk;
    seen.push([req.method, req.url, body && JSON.parse(body)]);
    res.setHeader('Content-Type', 'application/json');
    if (req.method === 'GET') {
      return res.end(req.url === '/activity' ? '{"others_active":false}' : '{"synthetic":true}');
    }
    const count = seen.filter(([method]) => method === 'POST').length;
    if (count === 3) {
      res.writeHead(503, { 'Retry-After': '12' });
      return res.end('{"error":"paused"}');
    }
    const tool = { id: 'call_fixture', type: 'function', function: {
      name: 'sample', arguments: count === 1 ? '{"a":' : "{'a':1,}",
    } };
    res.end(JSON.stringify({ id: 'fixture', model: 'fixture-' + 7, created: 123, choices: [{ index: 0, message: {
      role: 'assistant', tool_calls: [tool],
    }, finish_reason: 'tool_calls' }], usage: { prompt_tokens: 7, completion_tokens: 4 } }));
  });
  const upstream = await start(gate, t);
  const base = await start(createShim({ upstream, cap: 20, reserveCorrection: () => true, log: line => logs.push(line) }), t);
  const chat = fields => fetch(base + '/v1/chat/completions', { method: 'POST', body: JSON.stringify({
    model: 'fixture-' + 7, messages: [{ role: 'user', content: 'synthetic prompt' }], ...fields,
  }) });
  const reply = await chat({ stream: true, max_tokens: 40, max_completion_tokens: 30, grammar: 'ignored',
    unknown: true, chat_template_kwargs: { fixture: true } });
  const frames = (await reply.text()).trim().split('\n\n').map(frame => frame.slice(6));
  assert.equal(frames.pop(), '[DONE]');
  assert.equal(reply.headers.get('x-local-builder-retries'), '1');
  assert.equal(JSON.parse(frames[0]).choices[0].delta.tool_calls[0].function.arguments, '{"a":1}');
  assert.equal(JSON.parse(frames[1]).choices[0].finish_reason, 'tool_calls');
  for (const frame of frames.map(JSON.parse)) {
    assert.equal(frame.id, 'fixture');
    assert.equal(frame.model, 'fixture-' + 7);
    assert.equal(frame.created, 123);
    assert.equal(frame.object, 'chat.completion.chunk');
  }
  assert.equal(JSON.parse(frames[2]).usage.prompt_tokens, 7);
  const request = seen[0][2];
  assert.deepEqual(Object.keys(request).sort(),
    ['chat_template_kwargs', 'max_completion_tokens', 'max_tokens', 'messages', 'model', 'stream']);
  assert.equal(request.max_tokens, 20);
  assert.equal(request.max_completion_tokens, 20);
  assert.equal(request.stream, false);
  assert.deepEqual(request.chat_template_kwargs, { fixture: true, enable_thinking: false });
  assert.equal(seen[2][2].messages.length, 2);
  assert.match(seen[2][2].messages[1].content, /parse error/i);
  const paused = await chat({ chat_template_kwargs: { enable_thinking: true } });
  assert.equal(paused.status, 503);
  assert.equal(paused.headers.get('retry-after'), '12');
  assert.equal(await paused.text(), '{"error":"paused"}');
  assert.equal(seen[3][2].chat_template_kwargs.enable_thinking, true);
  for (const path of ['/v1/models', '/activity']) {
    assert.equal(await (await fetch(base + path)).text(),
      path === '/activity' ? '{"others_active":false}' : '{"synthetic":true}');
  }
  for (const path of ['/slots', '/llama/load', '/props', '/v1/chat/completions']) {
    assert.equal((await fetch(base + path)).status, 404);
  }
  assert.equal((await fetch(base + '/activity', { method: 'POST' })).status, 404);
  assert.deepEqual(seen.map(([method, path]) => method + ' ' + path),
    ['POST /v1/chat/completions', 'GET /activity', 'POST /v1/chat/completions',
      'POST /v1/chat/completions', 'GET /v1/models', 'GET /activity']);
  assert.doesNotMatch(JSON.stringify(logs), /synthetic prompt|call_fixture|ignored/);
});

test('shim surfaces a cut response without replaying or retrying it', async t => {
  let calls = 0;
  const gate = http.createServer((req, res) => {
    calls++;
    res.writeHead(200, { 'Content-Type': 'application/json', Connection: 'close' });
    res.end('{"choices":[');
  });
  const upstream = await start(gate, t);
  const base = await start(createShim({ upstream, log() {} }), t);
  const reply = await fetch(base + '/v1/chat/completions', {
    method: 'POST', body: '{"messages":[],"stream":true}',
  });
  assert.equal(reply.status, 502);
  assert.equal(calls, 1);
});

test('Unix gate refusals pass through and invalid calls get only two corrections', async t => {
  const dir = mkdtempSync(join(tmpdir(), 'shim-'));
  const socket = resolve(dir, 'gate');
  let calls = 0;
  const gate = http.createServer(async (req, res) => {
    if (req.method === 'GET') return res.end('{"others_active":false}');
    calls++;
    for await (const _chunk of req) { /* drain the fake request */ }
    if (calls <= 2) {
      res.writeHead(calls === 1 ? 409 : 429, { 'Retry-After': '9' });
      return res.end('refused');
    }
    res.end(JSON.stringify({ id: 'fixture', model: 'fixture-' + 7, created: 123,
      choices: [{ index: 0, finish_reason: 'tool_calls', message: { tool_calls: [
        { id: 'fixture-call', function: { arguments: '{"unfinished":' } },
      ] } }] }));
  });
  gate.listen(socket);
  await once(gate, 'listening');
  t.after(() => gate.close(() => rmSync(dir, { recursive: true, force: true })));
  const base = await start(createShim({ upstream: socket, reserveCorrection: () => true, log() {} }), t);
  const chat = () => fetch(base + '/v1/chat/completions', { method: 'POST', body: '{"messages":[]}' });
  for (const status of [409, 429]) {
    const reply = await chat();
    assert.equal(reply.status, status);
    assert.equal(await reply.text(), 'refused');
    assert.equal(reply.headers.get('retry-after'), '9');
  }
  assert.equal((await chat()).status, 422);
  assert.equal(calls, 5);
});

test('protects named files, direct symlinks, and both sides of a diff rename', () => {
  const protectedFiles = ['SECURITY.md', 'docs/CODEOWNERS', '.github/config', 'src/AGENTS.md', 'CLAUDE.md'];
  assert.deepEqual(denied([...protectedFiles, 'Cargo.lock', 'package-lock.json']), protectedFiles);
  assert.deepEqual(denied(['src/link'], { symlinks: ['src/link'] }), ['src/link']);
  const z = (...parts) => parts.join('\0') + '\0';
  const raw = ':100644 100644 abcd abcd R100';
  for (const [from, to] of [['src/note', 'SECURITY.md'], ['SECURITY.md', 'src/note']]) {
    assert.deepEqual(guardDiff(z('R100', from, to), z(raw, from, to)), ['SECURITY.md']);
  }
  assert.deepEqual(guardDiff(z('A', 'src/link'), z(':000000 120000 0000 abcd A', 'src/link')), ['src/link']);
  assert.deepEqual(guardDiff(z('T', 'src/link'), z(':120000 100644 abcd efab T', 'src/link')), ['src/link']);
  assert.throws(() => guardDiff(z('A', 'src/link'), ''), /diff/);
});

test('preserves valid arguments byte for byte, including large integers and duplicate keys', async t => {
  const text = '{ "a": 9007199254740993, "a": 2 } ';
  const gate = http.createServer((req, res) => res.end(JSON.stringify({
    id: 'fixture', model: 'fixture-' + 7, created: 123, choices: [{ index: 0, finish_reason: 'tool_calls',
      message: { tool_calls: [{ id: 'fixture-call', function: { arguments: text } }] } }],
  })));
  const base = await start(createShim({ upstream: await start(gate, t), log() {} }), t);
  const reply = await fetch(base + '/v1/chat/completions', { method: 'POST', body: '{"messages":[]}' });
  assert.equal((await reply.json()).choices[0].message.tool_calls[0].function.arguments, text);
});

test('incomplete completions produce a fixed 502 without retries or DONE', async t => {
  const complete = { id: 'fixture', model: 'fixture-' + 7, created: 123 };
  const choice = { index: 0, message: { content: 'sample' }, finish_reason: 'stop' };
  const replies = [
    { ...complete, id: undefined, choices: [choice] },
    { ...complete, model: undefined, choices: [choice] },
    { ...complete, created: undefined, choices: [choice] },
    { ...complete, choices: [{ ...choice, message: undefined }] },
    { ...complete, choices: [{ ...choice, finish_reason: undefined }] },
    { ...complete, choices: [{ ...choice, index: undefined }] },
    { ...complete, choices: [{ ...choice, message: { tool_calls: [{ function: { arguments: '{}' } }] } }] },
  ];
  let calls = 0;
  const gate = http.createServer((req, res) => res.end(JSON.stringify(replies[calls++])));
  const base = await start(createShim({ upstream: await start(gate, t), log() {} }), t);
  for (const _ of replies) {
    const reply = await fetch(base + '/v1/chat/completions', { method: 'POST', body: '{"messages":[],"stream":true}' });
    assert.equal(reply.status, 502);
    assert.equal(await reply.text(), '{"error":{"message":"upstream completion was incomplete"}}');
  }
  assert.equal(calls, replies.length);
});

test('a standalone shim cannot make an unbudgeted correction', async t => {
  let calls = 0;
  const gate = http.createServer((req, res) => {
    calls++;
    res.end(JSON.stringify({ id: 'fixture', model: 'fixture-' + 7, created: 123,
      choices: [{ index: 0, finish_reason: 'tool_calls',
        message: { tool_calls: [{ id: 'fixture-call', function: { arguments: '{"a":' } }] } }] }));
  });
  const base = await start(createShim({ upstream: await start(gate, t), log() {} }), t);
  const reply = await fetch(base + '/v1/chat/completions', { method: 'POST', body: '{"messages":[]}' });
  assert.equal(reply.status, 429);
  assert.equal(reply.headers.get('x-local-builder-retries'), '0');
  assert.equal(calls, 1);
});

test('pack checks ancestors with lstat and refuses watchdog paths and gitlinks', async () => {
  const paths = ['src/linked/item'];
  await assert.rejects(async () => buildPack({ task: 'fixture', paths, files: [{ path: paths[0], content: 'fixture' }] },
    { lstat: async path => ({ isSymbolicLink: () => path === 'src/linked' }) }), { code: 'DENIED' });
  assert.deepEqual(denied(['tools/home-agent/watch.py']), ['tools/home-agent/watch.py']);
  assert.deepEqual(guardDiff('A\0vendor/dependency\0', ':000000 160000 0000 abcd A\0vendor/dependency\0'),
    ['vendor/dependency']);
});

test('the builder never edits its own guard, the host-hygiene kit or git hook setup', () => {
  const blocked = ['tools/local-builder/lib/guard.cjs', 'tools/local-builder/lib/deny.json', 'tools/host-hygiene/check.sh',
    'sub/tools/host-hygiene/rules.json', '.githooks/pre-commit', '.husky/pre-push', 'scripts/install-hooks.sh',
    'tools/setup-git-hooks.sh', 'hooks-init.sh', 'scripts/pre-commit-check.sh', 'x/commit-msg'];
  assert.deepEqual(denied(blocked), blocked);
  const renamed = guardDiff('R100\0src/note.txt\0tools/local-builder/lib/guard.cjs\0',
    ':100644 100644 aaaa bbbb R100\0src/note.txt\0tools/local-builder/lib/guard.cjs\0');
  assert.deepEqual(renamed, ['tools/local-builder/lib/guard.cjs']);
  const allowed = ['rs/crates/example/src/lib.rs', 'web/src/store/steer.test.ts', 'tools/embed-parity-check.cjs'];
  assert.deepEqual(denied(allowed), []);
});

test('malformed JSON repair preserves numeric lexemes', () => {
  const text = '{"a":1e-400,"b":-0,"c":1.0,"d":1E5}';
  assert.deepEqual(repairToolArguments("notes " + text.slice(0, -1) + ',}'), { ok: true, text });
});

test('corrective calls yield to owner activity and activity failures', async t => {
  for (const available of [true, false]) {
    const calls = [];
    const gate = http.createServer((req, res) => {
      calls.push(req.url);
      if (req.method === 'GET') {
        res.statusCode = available ? 200 : 503;
        return res.end('{"others_active":true}');
      }
      res.end(JSON.stringify({ id: 'fixture', model: 'fixture-' + 7, created: 123,
        choices: [{ index: 0, finish_reason: 'tool_calls',
          message: { tool_calls: [{ id: 'call', function: { arguments: '{"a":' } }] } }] }));
    });
    const base = await start(createShim({ upstream: await start(gate, t), log() {}, reserveCorrection: () => true }), t);
    const reply = await fetch(base + '/v1/chat/completions', { method: 'POST', body: '{"messages":[]}' });
    assert.equal(reply.status, 503);
    assert.equal(reply.headers.get('x-local-builder-completions'), '1');
    assert.deepEqual(calls, ['/v1/chat/completions', '/activity']);
  }
});
