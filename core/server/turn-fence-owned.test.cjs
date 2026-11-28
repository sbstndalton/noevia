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
  const ctl = { down: false, openForced: null, owns: true, revokeBody: null };
  const key = (u, c) => JSON.stringify([u, c]);
  const call = async (op, payload) => {
    calls.push({ op, payload: { ...payload } });
    if (ctl.down) throw new Error('ECONNREFUSED');
    const k = key(payload.user, payload.chat);
    const ok = (body) => ({ status: 200, body, capability: front.CAPABILITY, ...(ctl.owns ? { fenceOwner: '1' } : {}) });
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
      if (ctl.revokeBody !== null) return ok(ctl.revokeBody);
      revokedAt.set(k, Math.max(revokedAt.get(k) ?? 0, payload.at ?? clock.wall));
      return ok({ revoked: true });
    }
    return { status: 400, body: {}, capability: front.CAPABILITY };
  };
  /** Simulates a front process restart: wipes all in-memory turn tokens and revoke records. */
  const restart = ({ owns = ctl.owns } = {}) => {
    newest.clear(); turnOf.clear(); revokedAt.clear();
    ctl.owns = owns;
  };
  return { call, calls, ctl, restart };
}

/** `heard`: whether the front's ownership word has been heard once (core drops its revoke copy only after). */
async function setup({ owned, owns = true }) {
  const clock = { t: 1000, wall: 1_800_000_000_000 };
  const f = fakeFront(clock);
  const owner = front.createFrontFence({ call: f.call, monotonic: () => clock.t, wall: () => clock.wall, owned });
  f.ctl.owns = owns;
  front.setActiveForTest(owner);
  if (owned) { await owner.check('qa-prime', 'qa-prime', '0'.repeat(32)); f.calls.length = 0; }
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
    assert.equal(got?.guarding ?? false, owned, JSON.stringify(env));
    assert.equal(got?.owned ?? false, false, 'nothing heard from the front yet: not owned');
  }
  front.setActiveForTest(null);
});

test('owned: no turn is recorded in Node (turn-fence.cjs), while every revoke path keeps a local hold-window copy (#3282)', async () => {
  const { owner, f } = await setup({ owned: true });
  const beforeTurns = turnFenceLocal.size();
  const reg = require('./rust-approval-registry.cjs').createApprovalRegistry({
    approvals: async () => ({ status: 200, body: { revoked: true } }), frontFence: owner,
  });
  // 1. the user-facing revoke: confirmed by the front AND copied locally for HELD_TTL_MS
  assert.equal(await reg.revokeChatGrant('qa-user', 'qa-chat-a'), true);
  // 2. the front's own revoke acknowledged here (project deletion: account-wide, and one chat)
  assert.equal(reg.frontRevoked('qa-user', 'qa-chat-a'), true);
  assert.equal(reg.frontRevoked('qa-user', null), true);
  await new Promise((r) => setImmediate(r));
  // 3. a turn start: turn tokens remain front-only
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
  assert.equal(turnFenceLocal.size(), beforeTurns, 'turn-fence.cjs holds no turn tokens');
  assert.ok(turnFenceLocal.revocations() > 0, 'local hold-window revoke copy kept for #3282');
  // ...and the front was told each of the revokes
  assert.ok(f.calls.filter((c) => c.op === 'revoke').length >= 3, JSON.stringify(f.calls.map((c) => c.op)));
});

test('not owned (TURN_FENCE alone): the same revokes ARE recorded in Node, as before (the test above can fail)', async () => {
  const { owner } = await setup({ owned: false });
  const before = turnFenceLocal.revocations();
  const reg = require('./rust-approval-registry.cjs').createApprovalRegistry({
    approvals: async () => ({ status: 200, body: { revoked: true } }), frontFence: owner,
  });
  assert.equal(await reg.revokeChatGrant('qa-user', 'qa-chat-b'), true);
  assert.ok(turnFenceLocal.revocations() > before, 'Node keeps its own revoke until the switch');
});

test('owned: a held approval revoked at the front is closed by the front\'s check (Node holds no revoke to do it)', async () => {
  const { owner, clock } = await setup({ owned: true });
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
  const { owner, clock, f } = await setup({ owned: true });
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

test('owned: a front that cannot confirm the revoke leaves it unconfirmed, Node trust closed, and the revoke KEPT locally (nothing else holds it)', async () => {
  const { owner, f } = await setup({ owned: true });
  const token = await owner.start('qa-user', 'qa-chat-f', T1);
  const ticket = await owner.check('qa-user', 'qa-chat-f', token);
  const fence = owner.fence(ticket);
  assert.equal(fence.open(), true);
  const before = turnFenceLocal.revocations();
  f.ctl.down = true;
  assert.equal(await owner.revoke('qa-user', 'qa-chat-f'), false, 'not confirmed to the user');
  assert.equal(fence.open(), false, 'Node trust closed at once');
  assert.equal(turnFenceLocal.revocations(), before + 1, 'the front did not confirm it: core stores the revoke itself');
  assert.equal(owner.owned, false);
});

test('owned: guard() answers a write fence only on a fresh open from the front; not owned it answers nothing', async () => {
  const on = await setup({ owned: true });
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

  const off = await setup({ owned: false });
  assert.equal(await off.owner.guard('qa-user', 'qa-chat-g', Promise.resolve('x'.repeat(32))), undefined);
  assert.equal(off.f.calls.length, 0, 'not owned: nothing asked');
});

test('a write through the guard\'s fence is sent only while it is open (tool-write-fence send)', async () => {
  const { owner, clock } = await setup({ owned: true });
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

test('one-sided CHAT_FENCE (core on, front off): the front never says it owns, so Node KEEPS its revoke copy and revokes still apply', async () => {
  // core: owned switch on; the scripted front is TURN_FENCE-only (no ownership word on any answer).
  const { owner, clock, f } = await setup({ owned: true, owns: false });
  assert.equal(owner.guarding, true);
  const t = await owner.start('qa-u', 'qa-c', T1);
  assert.equal(owner.owned, false, 'no word from the front: Node does not believe the front owns the fences');
  const ticket = await owner.check('qa-u', 'qa-c', t, clock.wall - 500);
  assert.ok(ticket);
  clock.wall += 100;
  const before = localState();
  assert.equal(await owner.revoke('qa-u', 'qa-c'), true);
  assert.notDeepEqual(localState(), before, 'the revoke IS recorded in Node (turn-fence.cjs), as with TURN_FENCE alone');
  assert.equal(turnFenceLocal.heldInForce('qa-u', 'qa-c', clock.wall - 500, clock.wall), false, 'Node\'s own copy lapses the held approval');
  // The write fence of a held approval also consults Node's copy (the front is not the only record).
  const t2 = await owner.check('qa-u', 'qa-c', t);
  const fence = owner.fence(t2, { held: { approvedAt: clock.wall - 500 } });
  assert.equal(fence.open(), false, 'held approval answered before the revoke does not write');
  void f;
});

test('core on + front off: EVERY revoke path (grant registry, front relay, native bridge) still records in Node', async () => {
  const { owner, f } = await setup({ owned: true, owns: false });
  const reg = require('./rust-approval-registry.cjs').createApprovalRegistry({
    approvals: async () => ({ status: 200, body: { revoked: true } }), frontFence: owner,
  });
  let n = turnFenceLocal.revocations();
  const grew = (label) => { const now = turnFenceLocal.revocations(); assert.ok(now > n, label); n = now; };
  assert.equal(await reg.revokeChatGrant('qa-user', 'qa-one-a'), true);
  grew('the user-facing revoke');
  assert.equal(reg.frontRevoked('qa-user', 'qa-one-b'), true);
  grew('the front\'s relay (unretried) must not be the only record');
  assert.equal(reg.frontRevoked('qa-user', null), true);
  await new Promise((r) => setImmediate(r));
  const handle = native.createToolBridge({
    secret: SECRET, json: (res, status, body) => { res.status = status; res.body = body; },
    readJson: async (req) => req.body, asUser: async (_u, fn) => fn(),
    getProject: () => null, executeToolCall: async () => 'unused', recordToolUse() {},
    currentWorkspace: () => ({ dir: WS, userId: 'qa-user' }), currentUser: () => ({ id: 'qa-user' }),
    revokeChatGrant: reg.revokeChatGrant, isWriteTool: () => true, log: () => {},
  });
  const req = new EventEmitter();
  Object.assign(req, { url: native.REVOKE_PATH, method: 'POST', body: { user: 'qa-user', chat: 'qa-one-c' }, socket: { remoteAddress: '127.0.0.1' }, headers: { 'x-noevia-store-token': SECRET } });
  const res = new EventEmitter(); res.end = () => {};
  const before = turnFenceLocal.revocations();
  await handle(req, res);
  assert.equal(res.status ?? res.statusCode, 200);
  assert.ok(turnFenceLocal.revocations() > before, 'the native revoke bridge');
  void f;
});

test('the ownership word is read from the latest answer: heard once drops the copy, a later answer without it keeps it again', async () => {
  const { owner, clock, f } = await setup({ owned: true });
  assert.equal(owner.owned, true);
  f.ctl.owns = false;
  await owner.start('qa-u', 'qa-c', T1);
  assert.equal(owner.owned, false, 'the front stopped saying it (restarted with the switch off): keep the copy');
  clock.wall += 1;
  await owner.revoke('qa-u', 'qa-c');
  assert.ok(turnFenceLocal.revocations() > 0, 'the revoke is recorded in Node');
  assert.equal(turnFenceLocal.heldInForce('qa-u', 'qa-c', clock.wall - 5, clock.wall), false);
  f.ctl.owns = true;
  await owner.start('qa-u', 'qa-c2', T1);
  assert.equal(owner.owned, true);
});

test('a front that is only heard failing says nothing: not owned', async () => {
  const f = fakeFront({ wall: 1_800_000_000_000 });
  f.ctl.down = true;
  const owner = front.createFrontFence({ call: f.call, owned: true });
  assert.equal(await owner.start('qa-u', 'qa-c', T1), null);
  assert.equal(owner.owned, false);
});

test('the front owned the fences, then went down or came back without the switch: core keeps its copy on every revoke path and held approvals lapse', async () => {
  for (const mode of ['down', 'switch-off']) {
    const { owner, clock, f } = await setup({ owned: true });
    assert.equal(owner.owned, true, 'heard the word');
    if (mode === 'down') f.ctl.down = true; else f.ctl.owns = false;
    const reg = require('./rust-approval-registry.cjs').createApprovalRegistry({
      approvals: async () => ({ status: 200, body: { revoked: true } }), frontFence: owner,
    });
    const at = Date.now() - 1; // a held approval answered before the revokes (the registry stamps real time)
    const later = () => Date.now() + 5;
    let n = turnFenceLocal.revocations();
    const grew = (label) => { const now = turnFenceLocal.revocations(); assert.ok(now > n, `${mode}: ${label}`); n = now; };
    await reg.revokeChatGrant(`qa-${mode}`, 'qa-r1');
    grew('grant registry');
    assert.equal(turnFenceLocal.heldInForce(`qa-${mode}`, 'qa-r1', at, later()), false, `${mode}: held approval lapses`);
    // The flag was true again for the next path: the front relay (its call is asynchronous).
    if (mode === 'switch-off') { f.ctl.owns = true; await owner.start(`qa-${mode}`, 'qa-s', T1); f.ctl.owns = false; }
    else { f.ctl.down = false; await owner.start(`qa-${mode}`, 'qa-s', T1); f.ctl.down = true; }
    reg.frontRevoked(`qa-${mode}`, 'qa-r2');
    await new Promise((r) => setTimeout(r, 20));
    grew('front relay');
    assert.equal(turnFenceLocal.heldInForce(`qa-${mode}`, 'qa-r2', at, later()), false, `${mode}: relay: held approval lapses`);
    // The native bridge.
    if (mode === 'down') f.ctl.down = false; else f.ctl.owns = true;
    await owner.start(`qa-${mode}`, 'qa-t', T1);
    assert.equal(owner.owned, true);
    if (mode === 'down') f.ctl.down = true; else f.ctl.owns = false;
    const handle = native.createToolBridge({
      secret: SECRET, json: (res, status, body) => { res.status = status; res.body = body; },
      readJson: async (req) => req.body, asUser: async (_u, fn) => fn(),
      getProject: () => null, executeToolCall: async () => 'unused', recordToolUse() {},
      currentWorkspace: () => ({ dir: WS, userId: `qa-${mode}` }), currentUser: () => ({ id: `qa-${mode}` }),
      revokeChatGrant: reg.revokeChatGrant, isWriteTool: () => true, log: () => {},
    });
    const req = new EventEmitter();
    Object.assign(req, { url: native.REVOKE_PATH, method: 'POST', body: { user: `qa-${mode}`, chat: 'qa-r3' }, socket: { remoteAddress: '127.0.0.1' }, headers: { 'x-noevia-store-token': SECRET } });
    const res = new EventEmitter(); res.end = () => {};
    await handle(req, res);
    grew('native bridge');
    assert.equal(turnFenceLocal.heldInForce(`qa-${mode}`, 'qa-r3', at, later()), false, `${mode}: bridge: held approval lapses`);
  }
});


test('#3282 (R1): front restart within HELD_TTL_MS (with CHAT_FENCE off OR on) drops turn tokens AND still lapses a revoked held approval', async () => {
  for (const restartOwns of [false, true]) {
    const user = `qa-r1-${restartOwns ? 'on' : 'off'}`;
    const chat = 'qa-chat-r1';
    const { owner, clock, f } = await setup({ owned: true });
    assert.equal(owner.owned, true);
    const tok1 = await owner.start(user, chat, T1);
    assert.ok(tok1);
    const approvedAt = clock.wall - 1000;
    // Before revoke: held approval is open.
    const tBefore = await owner.check(user, chat, tok1, approvedAt);
    assert.ok(tBefore && owner.fence(tBefore, { held: { approvedAt } }).open());
    // Revoke while front owns the fences.
    assert.equal(await owner.revoke(user, chat, clock.wall), true);
    assert.equal(owner.owned, true);

    // Front restarts 30 s later (inside HELD_TTL_MS = 5 min), losing all in-memory state.
    clock.wall += 30_000;
    clock.t += 30_000;
    f.restart({ owns: restartOwns });

    // 1. Old turn token is dropped by the front restart (check returns null / closed).
    assert.equal(await owner.check(user, chat, tok1, approvedAt), null, `restart(owns=${restartOwns}): old token must be dropped`);
    assert.equal(owner.owned, restartOwns);

    // 2. Even if a fresh turn starts on the restarted front (whose memory has NO revoke record) and the front
    // answers open:true, Node's local hold-window copy still lapses the held approval answered before the revoke!
    const tok2 = await owner.start(user, chat, '2'.repeat(32));
    assert.ok(tok2);
    const tAfter = await owner.check(user, chat, tok2, approvedAt);
    assert.ok(tAfter, 'restarted front forgot the revoke and answered open');
    assert.equal(
      owner.fence(tAfter, { held: { approvedAt } }).open(),
      false,
      `restart(owns=${restartOwns}): local hold-window copy must still lapse held approval answered before revoke`,
    );
    assert.equal(
      turnFenceLocal.heldInForce(user, chat, approvedAt, clock.wall),
      false,
      `restart(owns=${restartOwns}): turnFenceLocal must still hold the revoke`,
    );

    // 3. A brand-new held approval answered AFTER the revoke is still allowed on the new turn.
    const freshApprovedAt = clock.wall - 100;
    const tFresh = await owner.check(user, chat, tok2, freshApprovedAt);
    assert.ok(tFresh && owner.fence(tFresh, { held: { approvedAt: freshApprovedAt } }).open());
  }
});

test('#3282 (R1): frontRevoked and native revoke bridge also survive a front restart inside HELD_TTL_MS', async () => {
  const user = 'qa-r1-paths';
  const { owner, clock, f } = await setup({ owned: true });
  const reg = require('./rust-approval-registry.cjs').createApprovalRegistry({
    approvals: async () => ({ status: 200, body: { revoked: true } }),
    frontFence: owner,
    fenceNow: () => clock.wall,
  });
  const approvedAt = clock.wall - 500;
  // Front relay revoke (e.g., chat delete) while owned=true: must record locally SYNCHRONOUSLY before any microtask.
  assert.equal(reg.frontRevoked(user, 'qa-chat-relay'), true);
  assert.equal(turnFenceLocal.heldInForce(user, 'qa-chat-relay', approvedAt, clock.wall), false, 'frontRevoked must record locally synchronously');
  // Native bridge revoke while owned=true.
  const handle = native.createToolBridge({
    secret: SECRET, json: (res, status, body) => { res.status = status; res.body = body; },
    readJson: async (req) => req.body, asUser: async (_u, fn) => fn(),
    getProject: () => null, executeToolCall: async () => 'unused', recordToolUse() {},
    currentWorkspace: () => ({ dir: WS, userId: user }), currentUser: () => ({ id: user }),
    revokeChatGrant: async () => true, isWriteTool: () => true, log: () => {}, now: () => clock.wall,
  });
  const req = new EventEmitter();
  Object.assign(req, { url: native.REVOKE_PATH, method: 'POST', body: { user, chat: 'qa-chat-bridge' }, socket: { remoteAddress: '127.0.0.1' }, headers: { 'x-noevia-store-token': SECRET } });
  const res = new EventEmitter(); res.end = () => {};
  await handle(req, res);
  assert.equal(res.status ?? res.statusCode, 200);

  // Restart front with CHAT_FENCE off inside the hold window.
  clock.wall += 60_000;
  clock.t += 60_000;
  f.restart({ owns: false });
  assert.equal(turnFenceLocal.heldInForce(user, 'qa-chat-relay', approvedAt, clock.wall), false, 'relay revoke survived restart');
  assert.equal(turnFenceLocal.heldInForce(user, 'qa-chat-bridge', approvedAt, clock.wall), false, 'bridge revoke survived restart');
});

test('#3283 (R2): front 200 with OWNER_HEADER and revoked !== true still records the revoke locally', async () => {
  for (const [label, badBody] of [['revoked-false', { revoked: false }], ['missing-revoked', {}], ['revoked-string', { revoked: 'true' }]]) {
    const user = `qa-r2-${label}`;
    const chat = 'qa-chat-r2';
    const { owner, clock, f } = await setup({ owned: true });
    const token = await owner.start(user, chat, T1);
    assert.ok(token);
    const approvedAt = clock.wall - 500;
    assert.equal(owner.owned, true);

    // Front answers 200 + x-noevia-fence-owner: 1, but revoked !== true (and did NOT record it in front memory).
    f.ctl.revokeBody = badBody;
    const confirmed = await owner.revoke(user, chat, clock.wall);
    assert.equal(confirmed, false, `${label}: revoke() must return false when body.revoked !== true`);
    assert.equal(owner.owned, true, `${label}: front still sent OWNER_HEADER`);
    f.ctl.revokeBody = null;

    // Even though the front did not record the revoke and answers open:true, Node recorded it locally!
    assert.equal(
      turnFenceLocal.heldInForce(user, chat, approvedAt, clock.wall + 100),
      false,
      `${label}: revoke must be recorded locally even on 200+OWNER_HEADER with revoked!==true`,
    );
    const ticket = await owner.check(user, chat, token, approvedAt);
    assert.ok(ticket, 'front had no record and answered open');
    assert.equal(
      owner.fence(ticket, { held: { approvedAt } }).open(),
      false,
      `${label}: write fence must close via local revoke copy`,
    );
  }
});
