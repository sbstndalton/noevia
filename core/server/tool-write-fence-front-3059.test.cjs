'use strict';
// noevia#3059: a mixed-version contract. Core sends a delegated write's `writeFence` lease to the front, and an
// older front ignores the field and runs the write without asking about the lease. So a write is delegated only to
// a front the web supervisor confirmed lists rust-write-fence-v1 (NOEVIA_FRONT_WRITE_FENCE=1); otherwise it is
// refused before anything is sent (not run), while reads still go to the front. The fakes below are fronts that
// ignore the lease: each records what reached it, so "never sent" is checked where it matters.
const test = require('node:test');
const assert = require('node:assert/strict');
const { AsyncLocalStorage } = require('node:async_hooks');
const fence = require('./tool-write-fence.cjs');
const { createDriveTools } = require('./gdrive-tools.cjs');
const { createPageSave } = require('./specialist-page-save.cjs');
const { createMcpWiring, createCredentialOriginCheck } = require('./mcp-wiring.cjs');

async function asFront(value, fn) {
  const before = process.env[fence.FRONT_ENV];
  if (value === undefined) delete process.env[fence.FRONT_ENV]; else process.env[fence.FRONT_ENV] = value;
  try { return await fn(); } finally { if (before === undefined) delete process.env[fence.FRONT_ENV]; else process.env[fence.FRONT_ENV] = before; }
}
const OLDER = [undefined, '', '0', 'true', ' 1'];
const refusedUnfenced = (error) => error?.code === fence.CODE && error.frontUnfenced === true && /rust-write-fence-v1/.test(error.message) && /not run/.test(error.message);

test('the capability and its confirmation are the ones the supervisor and the front use', () => {
  assert.equal(fence.FRONT_CAPABILITY, 'rust-write-fence-v1');
  assert.equal(fence.FRONT_ENV, 'NOEVIA_FRONT_WRITE_FENCE');
  assert.equal(fence.frontEnforces({ NOEVIA_FRONT_WRITE_FENCE: '1' }), true);
  for (const v of OLDER) assert.equal(fence.frontEnforces(v === undefined ? {} : { NOEVIA_FRONT_WRITE_FENCE: v }), false, String(v));
  assert.equal(fence.frontEnforces(null), false);
});

test('delegate(): an unconfirmed front never sees a write, and takes no lease; a read and a confirmed front do', async () => {
  let sent = 0;
  const outbound = (lease) => { sent += 1; assert.match(lease, fence.LEASE); return { status: 200 }; };
  for (const v of OLDER) {
    const env = v === undefined ? {} : { NOEVIA_FRONT_WRITE_FENCE: v };
    assert.throws(() => fence.delegate(outbound, { write: true, env }), refusedUnfenced, String(v));
    assert.throws(() => fence.delegate(outbound, { env }), refusedUnfenced, 'a write unless told otherwise');
  }
  assert.equal(sent, 0, 'nothing reached the older front');
  assert.equal(fence.leases(), 0, 'no lease was taken for a refused write');
  await fence.delegate(outbound, { write: false, env: {} });
  assert.equal(sent, 1, 'a read still goes to the older front');
  await fence.delegate(outbound, { write: true, env: { NOEVIA_FRONT_WRITE_FENCE: '1' } });
  assert.equal(sent, 2, 'a confirmed front gets the write');
  assert.equal(fence.leases(), 0, 'the lease ends with the send');
});

test('delegate() still honours a closed approval fence before the front check passes it on', async () => {
  let sent = 0;
  await assert.rejects(async () => fence.run({ open: () => false }, () => fence.delegate(() => { sent += 1; }, { env: { NOEVIA_FRONT_WRITE_FENCE: '1' } })),
    (e) => e.code === fence.CODE && !e.frontUnfenced);
  assert.equal(sent, 0);
});

function drive() {
  const asked = [];
  const own = [];
  const account = { state: () => ({ state: 'connected' }), api: 'http://drive.test', upload: 'http://upload.test',
    async call(url) { own.push(url); return { files: [] }; }, async request(url) { own.push(url); return new Response('qa'); } };
  const tools = createDriveTools({ accounts: { forUser: () => ({ drive: account }) }, cap: 8000, now: () => 1, warn() {},
    native: { enabled: () => true, async tool(p) { asked.push(p); return { status: 200, body: { text: `older front ran ${p.name}` } }; }, async target() { return { status: 200, body: {} }; } } });
  return { tools, asked, own };
}
const member = { id: 'qa-user-1', role: 'member' };

test('Drive: a write is not forwarded to a front that ignores the lease; Node does not run it either', async () => {
  for (const v of OLDER) await asFront(v, async () => {
    const d = drive();
    for (const [name, args] of [['drive_create_file', { name: 'qa.txt', content: 'x' }], ['drive_update_file', { fileId: 'f1', content: 'x' }], ['drive_trash_file', { fileId: 'f1' }]]) {
      await assert.rejects(d.tools.execute(member, name, args, { chatKey: 'qa-chat', exchangeKey: 'qa-ex' }), refusedUnfenced, `${name} ${v}`);
    }
    assert.equal(d.asked.length, 0, 'nothing reached the front');
    assert.equal(d.own.length, 0, 'and this process did not write it instead');
    assert.equal(await d.tools.execute(member, 'drive_read_file', { fileId: 'f1' }), 'older front ran drive_read_file', 'a read still goes');
    assert.equal(d.asked.length, 1);
  });
  await asFront('1', async () => {
    const d = drive();
    assert.equal(await d.tools.execute(member, 'drive_trash_file', { fileId: 'f1' }), 'older front ran drive_trash_file');
    assert.match(d.asked[0].writeFence, fence.LEASE, 'the confirmed front gets the lease with the write');
  });
});

const COWORKER = { id: 'specialist-aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa', toolboxes: [] };
test('coworker page save: never forwarded to a front that ignores the lease', async () => {
  const calls = [];
  const store = { async specialistPageSave(p) { calls.push(p); return { status: 200, body: { pageId: 'p1', spaceId: 's1', title: 'T', link: '/spaces/s1/p1' } }; } };
  const ctx = { user: { id: 'qa-user-1' }, chatKey: 'specialist-chat-qa' };
  for (const v of OLDER) await asFront(v, async () => {
    await assert.rejects(createPageSave({ store }).execute(COWORKER, { title: 'T', content: 'C' }, ctx), refusedUnfenced, String(v));
  });
  assert.equal(calls.length, 0);
  await asFront('1', async () => {
    assert.deepEqual(JSON.parse(await createPageSave({ store }).execute(COWORKER, { title: 'T', content: 'C' }, ctx)).pageId, 'p1');
  });
  assert.equal(calls.length, 1);
  assert.match(calls[0].writeFence, fence.LEASE);
});

async function mcp() {
  const scope = new AsyncLocalStorage();
  const asked = [];
  const transport = [];
  const server = { id: 'noevia', url: 'http://127.0.0.1:9/mcp', auth: 'internal' };
  const names = ['project_edit_file', 'project_read_file'];
  const snapshot = { version: 1, incarnation: 'qa', generation: 1, enabled: true, error: null, discoveredAt: 1, failedAt: 0, remoteFailStreak: 0,
    servers: [{ id: server.id, url: server.url, auth: server.auth, error: null, discoveredAt: 1, toolCount: names.length }],
    offers: names.map((name) => ({ name, server: server.id, readOnly: null, tool: { type: 'function', function: { name, description: name, parameters: { type: 'object', properties: {}, required: [] } } } })), boxes: [] };
  const wiring = createMcpWiring({
    servers: [{ ...server }],
    mcp: { resultToText: (r) => r.content.map((c) => c.text).join(''), async connect(url) { transport.push(url); return { session: {} }; },
      async callTool(_u, _s, name) { transport.push(name); return { content: [{ type: 'text', text: `node ran ${name}` }] }; }, async disconnect() {} },
    discovery: { discover: async () => snapshot },
    directoryMcp: { asServers: () => [], boxFor: () => null, headersFor: () => ({}), signal: () => 's' },
    mcpOAuth: { connected: () => true, tokenFor: async () => null, session: async () => null },
    mcpKeys: { hasKey: () => false, headers: async () => ({}) },
    directoryUrlAllowed: async () => true,
    credentialOriginAllowed: createCredentialOriginCheck('https://cloud.example.test'),
    scope, storageFor: () => null, isWriteTool: (name) => name === 'project_edit_file',
    internal: { mintToken: () => 'node-minted' }, internalKey: 'k',
    reduceToolResult: (text) => ({ text, reduced: false }), resultCap: 8000, logger: { log() {}, warn() {} }, directoryCheckMs: 0,
    nativeCalls: { enabled: () => true, async call(payload) { asked.push(payload); return { status: 200, body: { text: `older front ran ${payload.name}`, reduce: false } }; } },
  });
  await wiring.discoverMcpTools(true);
  const store = { workspace: { userId: 'qa-user-1' }, authn: { user: { id: 'qa-user-1' } }, internalCallProject: null, internalEditTarget: null };
  const run = (name) => scope.run(store, () => wiring.executeMcpToolCall(name, { q: 'qa' }, undefined, server.id));
  return { run, asked, transport };
}

test('MCP: a write call is not forwarded to a front that ignores the lease, nor run by Node; a read still is', async () => {
  for (const v of OLDER) await asFront(v, async () => {
    const m = await mcp();
    await assert.rejects(m.run('project_edit_file'), refusedUnfenced, String(v));
    assert.equal(m.asked.length, 0, 'nothing reached the front');
    assert.deepEqual(m.transport, [], 'and Node did not call the server itself');
    assert.equal(await m.run('project_read_file'), 'older front ran project_read_file');
    assert.equal(m.asked.length, 1);
    assert.equal(m.asked[0].write, false);
  });
  await asFront('1', async () => {
    const m = await mcp();
    assert.equal(await m.run('project_edit_file'), 'older front ran project_edit_file');
    assert.equal(m.asked[0].write, true);
    assert.match(m.asked[0].writeFence, fence.LEASE);
  });
});
