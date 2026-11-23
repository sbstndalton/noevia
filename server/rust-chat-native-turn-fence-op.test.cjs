'use strict';
// port-6g (noevia-rs#566): a turn the front prepared itself takes its chat's newest-turn token from the native op
// `turn-fence`, the same token chat.cjs takes for its own turn (turn-fence.cjs start), and that token fences its late
// approvals exactly as core's own: a newer turn (core's or the front's), a revoke or a missing fence runs nothing.
// Its own process (node --test runs each file alone), so turn-fence.cjs starts empty. Synthetic ids only.
const test = require('node:test');
const assert = require('node:assert/strict');
const { EventEmitter } = require('node:events');
const native = require('./rust-chat-native.cjs');
const turnFence = require('./turn-fence.cjs');

const SECRET = 'qa-front-secret-0123456789abcdef';
const OP = `${native.NATIVE_PREFIX}turn-fence`;
const WS = require('node:fs').mkdtempSync(require('node:path').join(require('node:os').tmpdir(), 'qa-turn-fence-op-'));
test.after(() => require('node:fs').rmSync(WS, { recursive: true, force: true }));
const TURN_A = 'a'.repeat(32), TURN_B = 'b'.repeat(32);

function bridge(overrides = {}) {
  const logs = [], sent = [];
  const handle = native.createToolBridge({
    secret: SECRET, json: (res, status, body) => { res.status = status; res.body = body; },
    readJson: async (req) => req.body,
    asUser: async (userId, fn) => { if (userId === 'qa-gone') throw Object.assign(Error('no such account'), { status: 404 }); return fn(); },
    getProject: (id) => (id === 'qa-project' ? { id } : null),
    executeToolCall: async (_p, name) => { sent.push(name); return `QA ${name} done`; },
    recordToolUse() {}, currentWorkspace: () => ({ dir: WS, userId: 'qa-user' }), currentUser: () => ({ id: 'qa-user' }),
    revokeChatGrant: async () => true,
    isWriteTool: (name) => name === 'qa_write',
    log: (line) => logs.push(line),
    ...overrides,
  });
  const call = async (url, body, { trusted = true, method = 'POST' } = {}) => {
    const req = new EventEmitter();
    Object.assign(req, { url, method, body, socket: { remoteAddress: trusted ? '127.0.0.1' : '10.0.0.9' }, headers: { 'x-noevia-store-token': SECRET } });
    const res = new EventEmitter();
    res.end = () => {};
    const handled = await handle(req, res);
    return { handled, status: res.status ?? res.statusCode, body: res.body };
  };
  return { call, logs, sent };
}

test('the op answers the token chat.cjs would take: the chat\'s newest, once per turn', async () => {
  const { call, logs } = bridge();
  const a = await call(OP, { user: 'qa-user', chat: 'qa-chat-1', turn: TURN_A });
  assert.equal(a.status, 200);
  assert.deepEqual(Object.keys(a.body), ['token']);
  assert.match(a.body.token, turnFence.TOKEN);
  assert.equal(turnFence.latest('qa-user', 'qa-chat-1', a.body.token), true);
  assert.equal(turnFence.known('qa-user', 'qa-chat-1'), true);
  // The same turn asking again (a retried call) gets the same token; another account's chat of that id is apart.
  assert.deepEqual((await call(OP, { user: 'qa-user', chat: 'qa-chat-1', turn: TURN_A })).body, a.body);
  assert.equal(turnFence.latest('qa-user-2', 'qa-chat-1', a.body.token), false);
  // A later turn of the front replaces it.
  const b = await call(OP, { user: 'qa-user', chat: 'qa-chat-1', turn: TURN_B });
  assert.notEqual(b.body.token, a.body.token);
  assert.equal(turnFence.latest('qa-user', 'qa-chat-1', a.body.token), false);
  // Core's own turn (chat.cjs start) replaces it as well, and the front's earlier turn never gets its token back.
  const core = turnFence.start('qa-user', 'qa-chat-1');
  const again = await call(OP, { user: 'qa-user', chat: 'qa-chat-1', turn: TURN_B });
  assert.notEqual(again.body.token, b.body.token);
  assert.notEqual(again.body.token, core);
  assert.equal(turnFence.latest('qa-user', 'qa-chat-1', core), false);
  // The chat id as chat.cjs keys it (safeChatId).
  const odd = await call(OP, { user: 'qa-user', chat: 'qa/chat.9', turn: TURN_A });
  assert.equal(turnFence.latest('qa-user', 'qachat9', odd.body.token), true);
  assert.deepEqual(logs, [], 'nothing logged');
});

test('anything malformed, untrusted or of a gone account starts no fence (fail closed)', async () => {
  const { call } = bridge();
  const before = turnFence.size();
  for (const bad of [{ chat: '' }, { chat: '///' }, { chat: 3 }, { chat: 'x'.repeat(401) }, { turn: '' }, { turn: 'A'.repeat(32) }, { turn: 'a'.repeat(31) },
    { turn: 7 }, { turn: undefined }, { user: '' }, { user: 9 }]) {
    const r = await call(OP, { user: 'qa-user', chat: 'qa-chat-bad', turn: TURN_A, ...bad });
    assert.equal(r.status, 400, JSON.stringify(bad));
    assert.equal(r.body.token, undefined);
  }
  assert.equal((await call(OP, { user: 'qa-user', chat: 'qa-chat-bad', turn: TURN_A }, { trusted: false })).status, 404);
  assert.equal((await call(OP, { user: 'qa-user', chat: 'qa-chat-bad', turn: TURN_A }, { method: 'GET' })).status, 404);
  assert.deepEqual(await call(OP, { user: 'qa-gone', chat: 'qa-chat-bad', turn: TURN_A }), { handled: true, status: 404, body: { error: 'no such account' } });
  assert.equal(turnFence.size(), before);
  assert.equal(turnFence.known('qa-user', 'qa-chat-bad'), false);
});

test('its token fences writes, held approvals and revokes as core\'s own turn token does', async () => {
  const { call, sent } = bridge();
  const chat = 'qa-chat-w';
  const token = (await call(OP, { user: 'qa-user', chat, turn: TURN_A })).body.token;
  const exec = (extra) => call(native.EXECUTE_PATH, { user: 'qa-user', projectId: 'qa-project', name: 'qa_write', args: '{}', allowed: ['qa_write'], routes: [],
    chatKey: chat, exchangeKey: 'qa-x-w', ...extra });
  // A write carrying the turn's fence runs; one without it in this fenced chat runs nothing.
  assert.notEqual((await exec({ turnFence: { chat, token } })).body.redeem, 'aborted');
  assert.deepEqual(sent, ['qa_write']);
  assert.deepEqual((await exec({})).body, { redeem: 'aborted' });
  // A held approval (answered after the client left) runs with its time, not without.
  assert.deepEqual((await exec({ held: true, turnFence: { chat, token } })).body, { redeem: 'aborted' });
  const approvedAt = Date.now();
  assert.notEqual((await exec({ held: true, turnFence: { chat, token, approvedAt } })).body.redeem, 'aborted');
  assert.deepEqual(sent, ['qa_write', 'qa_write']);
  // The chat's grants revoked after it was answered: it lapses.
  await new Promise((r) => setTimeout(r, 2));
  assert.equal((await call(native.REVOKE_PATH, { user: 'qa-user', chat })).status, 200);
  assert.deepEqual((await exec({ held: true, turnFence: { chat, token, approvedAt } })).body, { redeem: 'aborted' });
  // An approval answered after the revoke runs again; a newer turn then ends it.
  await new Promise((r) => setTimeout(r, 2));
  const later = Date.now();
  assert.notEqual((await exec({ held: true, turnFence: { chat, token, approvedAt: later } })).body.redeem, 'aborted');
  await call(OP, { user: 'qa-user', chat, turn: TURN_B });
  assert.deepEqual((await exec({ held: true, turnFence: { chat, token, approvedAt: later } })).body, { redeem: 'aborted' });
  assert.deepEqual((await exec({ turnFence: { chat, token } })).body, { redeem: 'aborted' });
  assert.deepEqual(sent, ['qa_write', 'qa_write', 'qa_write']);
});
