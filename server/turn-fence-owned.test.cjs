'use strict';
// noevia-rs chat executor slice 2, steps E/F: with NOEVIA_RUST_CHAT_FENCE=1 (beside TURN_FENCE=1) the front is the ONLY
// holder of fence state (turn-fence-front.cjs `owned`). Node keeps no revoke records (turn-fence.cjs stays empty), the
// held approval's revoke is the FRONT's (its `check` answers closed), and only the pure time bound of a held approval is
// still weighed here. Security-critical, so each rule has a case that fails when it is broken. Its own process.
// Synthetic qa-* ids only.
const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const { EventEmitter } = require('node:events');
const front = require('./turn-fence-front.cjs');
const native = require('./rust-chat-native.cjs');
const writeFences = require('./tool-write-fence.cjs');
const turnFenceLocal = require('./turn-fence.cjs');

const SECRET = 'qa-front-secret-0123456789abcdef';
const WS = fs.mkdtempSync(path.join(require('node:os').tmpdir(), 'qa-turn-fence-owned-'));
test.after(() => fs.rmSync(WS, { recursive: true, force: true }));
const T1 = '1'.repeat(32);

/** A scripted front (turn_fence_routes.rs): newest token per chat, its own revokes with held approvals weighed there. */
function fakeFront(clock) {
  const newest = new Map(), turnOf = new Map(), revokedAt = new Map(), calls = [];
  const ctl = { down: false, openForced: null };
  const key = (u, c) => JSON.stringify([u, c]);
  const call = async (op, payload) => {
    calls.push({ op, payload: { ...payload } });
    if (ctl.down) throw new Error('ECONNREFUSED');
    const k = key(payload.user, payload.chat);
    const ok = (body) => ({ status: 200, body, capability: front.CAPABILITY });
    if (op === 'start') {
      if (turnOf.get(k) === payload.turn && newest.has(k)) return ok({ token: newest.get(k) });
      const token = require('node:crypto').randomBytes(16).toString('hex');
      newest.set(k, token); turnOf.set(k, payload.turn);
      return ok({ token });
    }
    if (op === 'check') {
      const at = payload.approvedAt;
      const revoked = at !== undefined && ((revokedAt.get(k) ?? 0) >= at || (revokedAt.get(key(payload.user, null)) ?? 0) >= at);
      return ok({ open: ctl.openForced ?? (newest.get(k) === payload.token && !revoked), windowMs: 2000 });
    }
    if (op === 'revoke') {
      revokedAt.set(k, Math.max(revokedAt.get(k) ?? 0, payload.at ?? clock.wall));
      return ok({ revoked: true });
    }
    return { status: 400, body: {}, capability: front.CAPABILITY };
  };
  return { call, calls, ctl };
}

function setup({ owned }) {
  const clock = { t: 1000, wall: 1_800_000_000_000 };
  const f = fakeFront(clock);
  const owner = front.createFrontFence({ call: f.call, monotonic: () => clock.t, wall: () => clock.wall, owned });
  front.setActiveForTest(owner);
  return { clock, f, owner };
}
const localState = () => [turnFenceLocal.size(), turnFenceLocal.revocations()];

test('the switch is strict: only "1" owns the fences, and only beside TURN_FENCE=1', () => {
  for (const [env, owned, active] of [
    [{ NOEVIA_RUST_TURN_FENCE: '1', NOEVIA_RUST_CHAT_FENCE: '1' }, true, true],
    [{ NOEVIA_RUST_TURN_FENCE: '1' }, false, true],
    [{ NOEVIA_RUST_TURN_FENCE: '1', NOEVIA_RUST_CHAT_FENCE: '0' }, false, true],
    [{ NOEVIA_RUST_TURN_FENCE: '1', NOEVIA_RUST_CHAT_FENCE: 'true' }, false, true],
    [{ NOEVIA_RUST_TURN_FENCE: '1', NOEVIA_RUST_CHAT_FENCE: ' 1' }, false, true],
    [{ NOEVIA_RUST_CHAT_FENCE: '1' }, false, false],
  ]) {
    const got = front.configure(env, { call: () => { throw new Error('never called'); } });
    assert.equal(!!got, active, JSON.stringify(env));
    assert.equal(got?.owned ?? false, owned, JSON.stringify(env));
  }
  front.setActiveForTest(null);
});

test('owned: no revoke and no turn is recorded in Node (turn-fence.cjs) by any revoke path', async () => {
  const { owner, f } = setup({ owned: true });
  const before = localState();
  const reg = require('./rust-approval-registry.cjs').createApprovalRegistry({
    approvals: async () => ({ status: 200, body: { revoked: true } }), frontFence: owner,
  });
  // 1. the user-facing revoke: confirmed only by the front, nothing recorded here
  assert.equal(await reg.revokeChatGrant('qa-user', 'qa-chat-a'), true);
  // 2. the front's own revoke acknowledged here (project deletion: account-wide, and one chat)
  assert.equal(reg.frontRevoked('qa-user', 'qa-chat-a'), true);
  assert.equal(reg.frontRevoked('qa-user', null), true);
  await new Promise((r) => setImmediate(r));
  // 3. a turn start
  assert.ok(await owner.start('qa-user', 'qa-chat-a', T1));
  // 4. the native revoke bridge
  const handle = native.createToolBridge({
    secret: SECRET, json: (res, status, body) => { res.status = status; res.body = body; },
    readJson: async (req) => req.body, asUser: async (_u, fn) => fn(),
    getProject: () => null, executeToolCall: async () => 'unused', recordToolUse() {},
    currentWorkspace: () => ({ dir: WS, userId: 'qa-user' }), currentUser: () => ({ id: 'qa-user' }),
    revokeChatGrant: reg.revokeChatGrant, isWriteTool: () => true, log: () => {},
  });
  const req = new EventEmitter();
  Object.assign(req, { url: native.REVOKE_PATH, method: 'POST', body: { user: 'qa-user', chat: 'qa-chat-a' }, socket: { remoteAddress: '127.0.0.1' }, headers: { 'x-noevia-store-token': SECRET } });
  const res = new EventEmitter(); res.end = () => {};
  await handle(req, res);
  assert.equal(res.status ?? res.statusCode, 200);
  assert.deepEqual(localState(), before, 'turn-fence.cjs holds nothing');
  // ...and the front was told each of the revokes (it is the holder)
  assert.ok(f.calls.filter((c) => c.op === 'revoke').length >= 3, JSON.stringify(f.calls.map((c) => c.op)));
});

test('not owned (TURN_FENCE alone): the same revokes ARE recorded in Node, as before (the test above can fail)', async () => {
  const { owner } = setup({ owned: false });
  const before = turnFenceLocal.revocations();
  const reg = require('./rust-approval-registry.cjs').createApprovalRegistry({
    approvals: async () => ({ status: 200, body: { revoked: true } }), frontFence: owner,
  });
  assert.equal(await reg.revokeChatGrant('qa-user', 'qa-chat-b'), true);
  assert.ok(turnFenceLocal.revocations() > before, 'Node keeps its own revoke until the switch');
});

test('owned: a held approval revoked at the front is closed by the front\'s check (Node holds no revoke to do it)', async () => {
  const { owner, clock } = setup({ owned: true });
  const token = await owner.start('qa-user', 'qa-chat-h', T1);
  const approvedAt = clock.wall - 1000;
  const open = async () => {
    const ticket = await owner.check('qa-user', 'qa-chat-h', token, approvedAt);
    return !!ticket && owner.fence(ticket, { held: { approvedAt } }).open();
  };
  assert.equal(await open(), true);
  assert.equal(await owner.revoke('qa-user', 'qa-chat-h', clock.wall), true);
  assert.equal(await open(), false, 'the front, not Node, ends it');
  // the turn itself (no held approval) is unaffected by a revoke
  const ticket = await owner.check('qa-user', 'qa-chat-h', token);
  assert.ok(ticket && owner.fence(ticket).open());
});

test('owned: the held approval\'s own time bound still applies in Node, with no state (5 minutes, 1 minute of skew)', async () => {
  const { owner, clock, f } = setup({ owned: true });
  const token = await owner.start('qa-user', 'qa-chat-t', T1);
  const before = localState();
  f.ctl.openForced = true; // the front says open; Node's time bound is what is tested
  const fenceAt = async (approvedAt) => {
    const ticket = await owner.check('qa-user', 'qa-chat-t', token, approvedAt);
    return !!ticket && owner.fence(ticket, { held: { approvedAt }, now: () => clock.wall }).open();
  };
  assert.equal(await fenceAt(clock.wall - 1000), true);
  assert.equal(await fenceAt(clock.wall - 5 * 60 * 1000 - 1), false, 'older than HELD_TTL_MS');
  assert.equal(await fenceAt(clock.wall + 60 * 1000 + 1), false, 'ahead of this clock by more than SKEW_MS');
  assert.equal(await fenceAt(0), false);
  assert.equal(await fenceAt(1.5), false);
  assert.equal(front.heldWithinTime(clock.wall - 1000, clock.wall), true);
  assert.deepEqual(localState(), before, 'a pure function: no state read or written');
});

test('owned: a front that cannot confirm the revoke leaves it unconfirmed and Node trust closed, with nothing recorded locally', async () => {
  const { owner, f } = setup({ owned: true });
  const token = await owner.start('qa-user', 'qa-chat-f', T1);
  const ticket = await owner.check('qa-user', 'qa-chat-f', token);
  const fence = owner.fence(ticket);
  assert.equal(fence.open(), true);
  const before = turnFenceLocal.revocations();
  f.ctl.down = true;
  assert.equal(await owner.revoke('qa-user', 'qa-chat-f'), false, 'not confirmed to the user');
  assert.equal(fence.open(), false, 'Node trust closed at once');
  assert.equal(turnFenceLocal.revocations(), before, 'and no local copy kept');
});

test('owned: guard() answers a write fence only on a fresh open from the front; not owned it answers nothing', async () => {
  const on = setup({ owned: true });
  const token = Promise.resolve(await on.owner.start('qa-user', 'qa-chat-g', T1));
  const fence = await on.owner.guard('qa-user', 'qa-chat-g', token);
  assert.ok(fence && fence.open());
  assert.equal(on.f.calls.filter((c) => c.op === 'check').length, 1);
  // refusals: no chat, an unstripped chat, no token, a malformed token, a closed front, a superseded turn, an aborted call
  assert.equal(await on.owner.guard('qa-user', '', token), null);
  assert.equal(await on.owner.guard('qa-user', 'qa/chat', token), null);
  assert.equal(await on.owner.guard('qa-user', 'qa-chat-g', Promise.resolve(null)), null);
  assert.equal(await on.owner.guard('qa-user', 'qa-chat-g', Promise.resolve('nope')), null);
  assert.equal(await on.owner.guard('qa-user', 'qa-chat-g', Promise.reject(new Error('start failed'))), null);
  const ac = new AbortController(); ac.abort();
  assert.equal(await on.owner.guard('qa-user', 'qa-chat-g', token, { signal: ac.signal }), null);
  await on.owner.start('qa-user', 'qa-chat-g', '2'.repeat(32));
  assert.equal(await on.owner.guard('qa-user', 'qa-chat-g', token), null, 'a newer turn supersedes it');
  on.f.ctl.down = true;
  assert.equal(await on.owner.guard('qa-user', 'qa-chat-g', token), null);
  // another account's chat is never open for this token
  on.f.ctl.down = false;
  assert.equal(await on.owner.guard('qa-other', 'qa-chat-g', token), null);
  // the inner fence (a redeemed grant) stays inside
  const inner = { open: () => false, started() {} };
  const t2 = Promise.resolve(await on.owner.start('qa-user', 'qa-chat-i', T1));
  assert.equal(await on.owner.guard('qa-user', 'qa-chat-i', t2, { inner }), null);

  const off = setup({ owned: false });
  assert.equal(await off.owner.guard('qa-user', 'qa-chat-g', Promise.resolve('x'.repeat(32))), undefined);
  assert.equal(off.f.calls.length, 0, 'not owned: nothing asked');
});

test('a write through the guard\'s fence is sent only while it is open (tool-write-fence send)', async () => {
  const { owner, clock } = setup({ owned: true });
  const token = Promise.resolve(await owner.start('qa-user', 'qa-chat-w', T1));
  const fence = await owner.guard('qa-user', 'qa-chat-w', token);
  const sent = [];
  await writeFences.run(fence, async () => { await writeFences.send(() => sent.push('first')); });
  assert.deepEqual(sent, ['first']);
  // trust runs out 2 s after the check was SENT: the next send is refused (the front-run renewal is #3195's)
  clock.t += 2500;
  await assert.rejects(writeFences.run(fence, async () => { await writeFences.send(() => sent.push('late')); }), (e) => e.code === writeFences.CODE);
  assert.deepEqual(sent, ['first']);
});
