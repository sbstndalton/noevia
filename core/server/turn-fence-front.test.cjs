'use strict';
// port-15 step C: with NOEVIA_RUST_TURN_FENCE=1 the Rust front owns the turn fences and is their one token issuer
// (turn-fence-front.cjs). A scripted front stands in for noevia-rs turn_fence_routes.rs (start/check/revoke, newest
// token per chat, node-id wipe, capability header), on a fake monotonic clock. Each deliberate breakage (front down,
// check false, trust expired measured from the SEND, a newer start in flight, a failed revoke, no chat id, a Node
// restart) must end with 0 writes sent. Its own process (node --test runs each file alone). Synthetic qa-* ids only.
const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const { EventEmitter } = require('node:events');
const front = require('./turn-fence-front.cjs');
const native = require('./rust-chat-native.cjs');
const writeFences = require('./tool-write-fence.cjs');
const turnFence = require('./turn-fence.cjs');

const SECRET = 'qa-front-secret-0123456789abcdef';
const TURN_A = 'a'.repeat(32), TURN_B = 'b'.repeat(32);
const WS = fs.mkdtempSync(path.join(require('node:os').tmpdir(), 'qa-turn-fence-front-'));
test.after(() => fs.rmSync(WS, { recursive: true, force: true }));

/** A scripted front: newest token per (user, chat), node-id wipe, its own revokes; every call recorded. */
function fakeFront(clock) {
  const newest = new Map(), turnOf = new Map(), revokedAt = new Map();
  const calls = [];
  const ctl = { down: false, noCapability: false, status: 200, checkOpen: null, delayMs: 0, node: null, onCall: null };
  const key = (u, c) => JSON.stringify([u, c]);
  const call = async (op, payload, wait) => {
    calls.push({ op, payload: { ...payload }, wait });
    if (ctl.onCall) await ctl.onCall(op, payload);
    if (ctl.delayMs) clock.t += ctl.delayMs;
    if (ctl.delayMs > wait) throw Object.assign(new Error('timeout'), { name: 'TimeoutError' });
    if (ctl.down) throw new Error('ECONNREFUSED');
    if (ctl.node !== null && ctl.node !== payload.node) { newest.clear(); turnOf.clear(); }
    ctl.node = payload.node;
    const cap = ctl.noCapability ? null : front.CAPABILITY;
    if (ctl.status !== 200) return { status: ctl.status, body: { error: 'turn fence unavailable' }, capability: cap };
    const k = key(payload.user, payload.chat);
    if (op === 'start') {
      if (turnOf.get(k) === payload.turn && newest.has(k)) return { status: 200, body: { token: newest.get(k) }, capability: cap };
      const token = require('node:crypto').randomBytes(16).toString('hex');
      newest.set(k, token); turnOf.set(k, payload.turn);
      return { status: 200, body: { token }, capability: cap };
    }
    if (op === 'check') {
      const at = payload.approvedAt;
      const revoked = at !== undefined && ((revokedAt.get(k) ?? 0) >= at || (revokedAt.get(key(payload.user, null)) ?? 0) >= at);
      const open = ctl.checkOpen ?? (newest.get(k) === payload.token && !revoked);
      return { status: 200, body: { open, windowMs: 2000 }, capability: cap };
    }
    if (op === 'revoke') {
      revokedAt.set(k, Math.max(revokedAt.get(k) ?? 0, payload.at ?? Date.now()));
      return { status: 200, body: { revoked: true }, capability: cap };
    }
    return { status: 400, body: { error: 'invalid request' }, capability: cap };
  };
  return { call, calls, ctl };
}

function setup({ node } = {}) {
  const clock = { t: 1000 };
  const f = fakeFront(clock);
  const owner = front.createFrontFence({ call: f.call, monotonic: () => clock.t, ...(node ? { node } : {}) });
  front.setActiveForTest(owner);
  return { clock, f, owner };
}

/** The execute bridge, with an executor that sends its write through tool-write-fence.cjs as every real write site does
 *  (toolboxes.cjs, gdrive-tools.cjs, mcp-wiring.cjs, specialist-page-save.cjs). `beforeSend` runs inside the call. */
function bridge({ beforeSend = async () => {}, revokeChatGrant = async () => true, frontRun = null } = {}) {
  const sent = [];
  const handle = native.createToolBridge({
    secret: SECRET, json: (res, status, body) => { res.status = status; res.body = body; },
    readJson: async (req) => req.body,
    asUser: async (_u, fn) => fn(),
    getProject: (id) => (id === 'qa-project' ? { id } : null),
    executeToolCall: async (_p, name, _a, _al, _s, outcome, options) => {
      await beforeSend();
      // frontRun: the write is run by the front (noevia-rs#566): Node sends it with a lease and the front asks
      // POST FENCE_PATH {id} right before each effect it performs, each retry included; `frontRun(lease, ask)` plays the front.
      if (frontRun) {
        try {
          return await writeFences.run(options?.writeFence, () => writeFences.send((lease) => frontRun(lease, (id) => handleRef.call(native.FENCE_PATH, { id }), () => { sent.push(name); return `QA ${name} done`; })));
        } catch (e) { if (e?.code !== writeFences.CODE) throw e; outcome.notRun = true; return e.message; }
      }
      try { return await writeFences.run(options?.writeFence, () => writeFences.send(() => { sent.push(name); return `QA ${name} done`; })); }
      catch (e) { if (e?.code !== writeFences.CODE) throw e; outcome.notRun = true; return e.message; }
    },
    recordToolUse() {}, currentWorkspace: () => ({ dir: WS, userId: 'qa-user' }), currentUser: () => ({ id: 'qa-user' }),
    revokeChatGrant,
    isWriteTool: (name) => name === 'qa_write',
    log: () => {},
  });
  const call = async (url, body) => {
    const req = new EventEmitter();
    Object.assign(req, { url, method: 'POST', body, socket: { remoteAddress: '127.0.0.1' }, headers: { 'x-noevia-store-token': SECRET } });
    const res = new EventEmitter(); res.end = () => {};
    await handle(req, res);
    return { status: res.status ?? res.statusCode, body: res.body };
  };
  const handleRef = { call };
  const op = (chat, turn) => call(`${native.NATIVE_PREFIX}turn-fence`, { user: 'qa-user', chat, turn });
  const exec = (chat, extra = {}) => call(native.EXECUTE_PATH, { user: 'qa-user', projectId: 'qa-project', name: 'qa_write', args: '{}',
    allowed: ['qa_write', 'qa_read'], routes: [], chatKey: chat, exchangeKey: 'qa-x', ...extra });
  return { call, op, exec, sent };
}

test('the switch is strict and read once: only "1" makes the front the owner; off, nothing is configured', () => {
  for (const off of [{}, { [front.SWITCH]: '' }, { [front.SWITCH]: '0' }, { [front.SWITCH]: 'true' }, { [front.SWITCH]: ' 1' }]) {
    assert.equal(front.configure(off, { call: () => { throw new Error('never called'); } }), null, JSON.stringify(off));
    assert.equal(front.active(), null);
  }
  const on = front.configure({ [front.SWITCH]: '1' }, { call: async () => null });
  assert.ok(on && front.active() === on);
  assert.match(on.node, /^[0-9a-f]{32}$/);
  front.setActiveForTest(null);
});

test('one issuer: chat.cjs and the native op both take the front\'s token; Node mints none and sends the stripped id', async () => {
  const { f, owner } = setup();
  const { op } = bridge();
  const before = turnFence.size();
  const a = await op('qa/chat.1', TURN_A);
  assert.equal(a.status, 200);
  assert.match(a.body.token, turnFence.TOKEN);
  assert.equal(turnFence.size(), before, 'turn-fence.cjs minted nothing');
  assert.deepEqual(f.calls.map((c) => [c.op, c.payload.chat, c.payload.turn, c.payload.node, c.wait]), [['start', 'qachat1', TURN_A, owner.node, 2500]]);
  // The same turn again: the front answers the same token (its startTurn); a malformed turn never reaches it.
  assert.deepEqual((await op('qachat1', TURN_A)).body, a.body);
  assert.equal((await op('qachat1', 'A'.repeat(32))).status, 400);
  assert.equal(f.calls.length, 2);
  // core's own turn (chat.cjs start) goes through the same issuer.
  const own = await owner.start('qa-user', 'qachat1');
  assert.match(own, turnFence.TOKEN);
  assert.notEqual(own, a.body.token);
  assert.equal(f.calls.at(-1).op, 'start');
  // An unstripped id is refused before any call.
  assert.equal(await owner.start('qa-user', 'qa/chat'), null);
  assert.equal(await owner.check('qa-user', 'qa/chat', own), null);
  assert.equal(await owner.revoke('qa-user', 'qa/chat'), false);
  assert.equal(f.calls.length, 3);
  // Every call names the same node id.
  assert.ok(f.calls.every((c) => c.payload.node === owner.node));
});

test('a token the front issued fences a held write; it runs only inside the trust window', async () => {
  const { f } = setup();
  const { op, exec, sent } = bridge();
  const token = (await op('qa-chat-w', TURN_A)).body.token;
  const approvedAt = Date.now();
  assert.equal((await exec('qa-chat-w', { held: true, turnFence: { chat: 'qa-chat-w', token, approvedAt } })).body.text, 'QA qa_write done');
  assert.deepEqual(sent, ['qa_write']);
  // Checked at arrival and again after every await; each check names the held time and waits at most 2 s.
  const checks = f.calls.filter((c) => c.op === 'check');
  assert.equal(checks.length, 2);
  assert.ok(checks.every((c) => c.wait === 2000 && c.payload.approvedAt === approvedAt && c.payload.token === token));
});

test('breakage 1: the front down (or no capability header, or a 5xx) -> no token, the chat is fenceless, 0 writes', async () => {
  for (const fault of [{ down: true }, { noCapability: true }, { status: 503 }]) {
    const { f } = setup();
    const { op, exec, sent } = bridge();
    Object.assign(f.ctl, fault);
    assert.equal((await op('qa-chat-d', TURN_A)).status, 400, JSON.stringify(fault));
    // The chat started (fenceless): a write without a fence, or with any token, runs nothing.
    assert.deepEqual((await exec('qa-chat-d')).body, { redeem: 'aborted' });
    assert.deepEqual((await exec('qa-chat-d', { held: true, turnFence: { chat: 'qa-chat-d', token: 'c'.repeat(32), approvedAt: Date.now() } })).body, { redeem: 'aborted' });
    assert.deepEqual(sent, [], JSON.stringify(fault));
    // No blind retry: one start call only.
    assert.equal(f.calls.filter((c) => c.op === 'start').length, 1);
  }
});

test('breakage 2: the front answers check false -> 0 writes', async () => {
  const { f } = setup();
  const { op, exec, sent } = bridge();
  const token = (await op('qa-chat-f', TURN_A)).body.token;
  f.ctl.checkOpen = false;
  assert.deepEqual((await exec('qa-chat-f', { held: true, turnFence: { chat: 'qa-chat-f', token, approvedAt: Date.now() } })).body, { redeem: 'aborted' });
  assert.deepEqual((await exec('qa-chat-f', { turnFence: { chat: 'qa-chat-f', token } })).body, { redeem: 'aborted' });
  assert.deepEqual(sent, []);
});

test('breakage 3: trust expires 2 s after Node SENT the check (monotonic), not after the reply -> 0 writes', async () => {
  const { clock, f, owner } = setup();
  const token = await owner.start('qa-user', 'qa-chat-t');
  // The reply takes 1.5 s: the window still runs from the send.
  f.ctl.delayMs = 1500;
  const sentAt = clock.t;
  const ticket = await owner.check('qa-user', 'qa-chat-t', token);
  assert.ok(ticket);
  f.ctl.delayMs = 0;
  const fence = owner.fence(ticket);
  clock.t = sentAt + 1999; assert.equal(fence.open(), true);
  clock.t = sentAt + 2000; assert.equal(fence.open(), false, 'closed at send + 2 s');
  // A reply slower than the check's 2 s timeout is closed.
  f.ctl.delayMs = 2100;
  assert.equal(await owner.check('qa-user', 'qa-chat-t', token), null);
  f.ctl.delayMs = 0;
  // Through the bridge: the executor's own work outlasts the window before its send -> refused at the send.
  const b = bridge({ beforeSend: async () => { clock.t += 2500; } });
  const t2 = (await b.op('qa-chat-t2', TURN_A)).body.token;
  const r = await b.exec('qa-chat-t2', { held: true, turnFence: { chat: 'qa-chat-t2', token: t2, approvedAt: Date.now() } });
  assert.equal(r.body.notRun, true);
  assert.deepEqual(b.sent, []);
});

test('breakage 4: a newer start in flight (or the front\'s closed push) overtakes an open reply -> never trusted, 0 writes', async () => {
  const { f, owner } = setup();
  const token = await owner.start('qa-user', 'qa-chat-n');
  // The check's open answer arrives after a newer start of the chat began: not trusted.
  f.ctl.onCall = async (op) => { if (op === 'check') { f.ctl.onCall = null; owner.start('qa-user', 'qa-chat-n'); } };
  assert.equal(await owner.check('qa-user', 'qa-chat-n', token), null);
  // The front's closed push between the send and the reply: not trusted either (user-wide too).
  const t2 = await owner.start('qa-user', 'qa-chat-n');
  for (const chat of ['qa-chat-n', null]) {
    f.ctl.onCall = async (op) => { if (op === 'check') { f.ctl.onCall = null; owner.close('qa-user', chat); } };
    assert.equal(await owner.check('qa-user', 'qa-chat-n', t2), null, String(chat));
  }
  // A ticket given before a push closes at the push.
  const ticket = await owner.check('qa-user', 'qa-chat-n', t2);
  const fence = owner.fence(ticket);
  assert.equal(fence.open(), true);
  owner.close('qa-user', 'qa-chat-other');
  assert.equal(fence.open(), true, 'another chat\'s push leaves it open');
  owner.close('qa-user', 'qa-chat-n');
  assert.equal(fence.open(), false);
  // Through the bridge: a newer turn starts while the write is on its way -> refused at the send.
  const b = bridge({ beforeSend: async () => { await b.op('qa-chat-n2', TURN_B); } });
  const t3 = (await b.op('qa-chat-n2', TURN_A)).body.token;
  const r = await b.exec('qa-chat-n2', { turnFence: { chat: 'qa-chat-n2', token: t3 } });
  assert.equal(r.body.notRun, true);
  assert.deepEqual(b.sent, []);
});

test('breakage 5: a failed revoke is not confirmed, closes Node\'s copy until a fresh check, and is not retried -> 0 writes', async () => {
  const { f, owner } = setup();
  const token = await owner.start('qa-user', 'qa-chat-r');
  const ticket = await owner.check('qa-user', 'qa-chat-r', token);
  const fence = owner.fence(ticket);
  assert.equal(fence.open(), true);
  for (const fault of [{ down: true }, { status: 400 }, { noCapability: true }, { delayMs: 2600 }]) {
    Object.assign(f.ctl, fault);
    const before = f.calls.length;
    assert.equal(await owner.revoke('qa-user', 'qa-chat-r'), false, JSON.stringify(fault));
    assert.equal(f.calls.length, before + 1, 'one call, no retry');
    assert.equal(f.calls.at(-1).wait, 2500);
    Object.assign(f.ctl, { down: false, status: 200, noCapability: false, delayMs: 0 });
    assert.equal(fence.open(), false);
  }
  // A held approval answered before the (failed) revoke stays lapsed in Node's own record, whatever the front says.
  const approvedAt = Date.now() - 10;
  f.ctl.checkOpen = true;
  const held = await owner.check('qa-user', 'qa-chat-r', token, approvedAt);
  assert.equal(owner.fence(held, { held: { approvedAt } }).open(), false);
  f.ctl.checkOpen = null;
  // The user is told "revoked" only after the front's answer: the registry's revoke answers false while the front fails.
  const s = setup();
  const reg = require('./rust-approval-registry.cjs').createApprovalRegistry({
    approvals: async () => ({ status: 200, body: { revoked: true } }), frontFence: s.owner,
  });
  s.f.ctl.down = true;
  assert.equal(await reg.revokeChatGrant('qa-user', 'qa-chat-r'), false);
  s.f.ctl.down = false;
  assert.equal(await reg.revokeChatGrant('qa-user', 'qa-chat-r'), true);
  assert.deepEqual(s.f.calls.map((c) => [c.op, c.payload.chat]), [['revoke', 'qa-chat-r'], ['revoke', 'qa-chat-r']]);
  // The front's own revoke (frontRevoked, acknowledged synchronously) closes Node's trust at once and tells the front once.
  const t = await s.owner.start('qa-user', 'qa-chat-q');
  const f2 = s.owner.fence(await s.owner.check('qa-user', 'qa-chat-q', t));
  assert.equal(reg.frontRevoked('qa-user', 'qa-chat-q'), true);
  assert.equal(f2.open(), false);
  await new Promise((r) => setImmediate(r));
  assert.deepEqual(s.f.calls.at(-1).payload.chat, 'qa-chat-q');
});

test('no chat id (missing, empty or stripped to nothing) -> a write is refused; a read still runs', async () => {
  setup();
  const { exec, sent } = bridge();
  for (const chatKey of [undefined, null, '', '///', '..']) {
    assert.deepEqual((await exec(chatKey)).body, { redeem: 'aborted' }, String(chatKey));
  }
  assert.deepEqual(sent, []);
  const read = await exec(undefined, { name: 'qa_read' });
  assert.equal(read.status, 200);
  assert.notEqual(read.body.redeem, 'aborted');
});

test('a Node restart: the new process has another node id, the front wipes, the old token runs nothing', async () => {
  const s1 = setup({ node: '1'.repeat(32) });
  const token = await s1.owner.start('qa-user', 'qa-chat-x');
  assert.ok(await s1.owner.check('qa-user', 'qa-chat-x', token));
  // The new process (same scripted front): its own id, empty local state.
  const owner2 = front.createFrontFence({ call: s1.f.call, monotonic: () => s1.clock.t, node: '2'.repeat(32) });
  front.setActiveForTest(owner2);
  assert.equal(owner2.known('qa-user', 'qa-chat-x'), false);
  assert.equal(await owner2.check('qa-user', 'qa-chat-x', token), null, 'the front forgot the old process\'s token');
  const { exec, sent } = bridge();
  assert.deepEqual((await exec('qa-chat-x', { held: true, turnFence: { chat: 'qa-chat-x', token, approvedAt: Date.now() } })).body, { redeem: 'aborted' });
  assert.deepEqual(sent, []);
  // Two processes never share an id.
  assert.notEqual(front.createFrontFence({ call: s1.f.call }).node, front.createFrontFence({ call: s1.f.call }).node);
});

test('the closed push: store token + loopback only, strict body, closes synchronously, then acks', async () => {
  const { owner } = setup();
  const route = owner.closedRoute({ secret: SECRET, json: (res, status, body) => { res.status = status; res.body = body; }, readJson: async (req) => req.body });
  const push = async (body, { remote = '127.0.0.1', token = SECRET, method = 'POST', url = front.CLOSED_PATH } = {}) => {
    const req = { url, method, body, socket: { remoteAddress: remote }, headers: { 'x-noevia-store-token': token } };
    const res = {};
    const handled = await route(req, res);
    return { handled, status: res.status, body: res.body };
  };
  assert.equal((await push({}, { url: '/internal/other' })).handled, false);
  const good = { user: 'qa-user', chat: 'qa-chat-p', protocol: front.PROTOCOL };
  assert.equal((await push(good, { remote: '10.0.0.9' })).status, 404);
  assert.equal((await push(good, { token: 'wrong' })).status, 404);
  assert.equal((await push(good, { method: 'GET' })).status, 404);
  for (const bad of [{ ...good, protocol: 'x' }, { ...good, chat: 'qa/chat' }, { ...good, chat: '' }, { ...good, user: '' }, { user: 'qa-user', protocol: front.PROTOCOL }, null, []]) {
    assert.equal((await push(bad)).status, 400, JSON.stringify(bad));
  }
  const token = await owner.start('qa-user', 'qa-chat-p');
  const fence = owner.fence(await owner.check('qa-user', 'qa-chat-p', token));
  assert.equal(fence.open(), true);
  assert.deepEqual(await push(good), { handled: true, status: 200, body: { ack: true, protocol: front.PROTOCOL } });
  assert.equal(fence.open(), false);
  const fence2 = owner.fence(await owner.check('qa-user', 'qa-chat-p', token));
  assert.deepEqual((await push({ user: 'qa-user', chat: null, protocol: front.PROTOCOL })).body, { ack: true, protocol: front.PROTOCOL });
  assert.equal(fence2.open(), false, 'user-wide');
});

test('switch off: the bridge is today\'s (turn-fence.cjs mints, no front call)', async () => {
  front.setActiveForTest(null);
  const { op, exec, sent } = bridge();
  const a = await op('qa-chat-off', TURN_A);
  assert.equal(a.status, 200);
  assert.equal(turnFence.latest('qa-user', 'qa-chat-off', a.body.token), true);
  // As today: a write with no chat id runs (unfenced), unlike under the switch.
  assert.equal((await exec(undefined)).body.text, 'QA qa_write done');
  assert.deepEqual(sent, ['qa_write']);
});

// ---- noevia#3195: a front-run write's effect (after its credentials, connections and retries) can come after the trust window ----
/** A front that runs the write: `effects` offsets (ms after the execute bridge's own check) at which it performs an effect, asking the
 *  lease right before each; it performs the effect only on {open: true}. Answers the lease answers it saw. */
function frontEffects(clock, effects, { between = async () => {} } = {}) {
  const asked = [];
  const run = async (lease, ask, effect) => {
    let result = null;
    for (const at of effects) {
      clock.t += at;
      await between(asked.length);
      const answer = await ask(lease);
      asked.push(answer.body.open);
      if (answer.body.open === true) result = effect();
    }
    return result ?? 'not run';
  };
  return { run, asked };
}
const heldBody = (chat, token) => ({ held: true, turnFence: { chat, token, approvedAt: Date.now() } });

test('#3195: a front-run write whose effect comes after the trust window runs when the front still says open (a fresh check, no longer window)', async () => {
  for (const mode of ['held', 'inturn']) {
    const { clock, f } = setup();
    const fe = frontEffects(clock, [2500]);
    const b = bridge({ frontRun: fe.run });
    const token = (await b.op('qa-chat-r', TURN_A)).body.token;
    const checksBefore = f.calls.filter((c) => c.op === 'check').length;
    const r = await b.exec('qa-chat-r', mode === 'held' ? heldBody('qa-chat-r', token) : { turnFence: { chat: 'qa-chat-r', token } });
    assert.deepEqual(b.sent, ['qa_write'], mode);
    assert.deepEqual(fe.asked, [true], mode);
    assert.equal(r.body.notRun, undefined, mode);
    // the bridge's own two checks, then ONE fresh check for the late effect, with the very same token and held time
    const checks = f.calls.filter((c) => c.op === 'check');
    assert.equal(checks.length - checksBefore, 3, mode);
    const last = checks[checks.length - 1];
    assert.equal(last.payload.token, token);
    assert.equal(last.wait, front.CHECK_TIMEOUT_MS);
    assert.equal('approvedAt' in last.payload, mode === 'held');
    // the window itself did not grow: the ticket the renewal made is trusted for the usual 2 s from ITS send
    assert.equal(front.WINDOW_MS, 2000);
  }
});

test('#3195: every retry that comes after the window asks the front again; each effect needs its own open answer', async () => {
  const { clock, f } = setup();
  const fe = frontEffects(clock, [500, 2600, 2600, 100]);
  const b = bridge({ frontRun: fe.run });
  const token = (await b.op('qa-chat-r2', TURN_A)).body.token;
  const before = f.calls.filter((c) => c.op === 'check').length;
  await b.exec('qa-chat-r2', heldBody('qa-chat-r2', token));
  assert.deepEqual(fe.asked, [true, true, true, true]);
  // the bridge's own two checks; 500 ms: still inside its window (no fresh check); 2.6 s and 2.6 s later: one fresh check each;
  // +100 ms: inside the renewed window (none)
  assert.equal(f.calls.filter((c) => c.op === 'check').length - before, 2 + 2);
});

test('#3195: a renewal is never a way round a close: a revoke, a newer turn or the closed push after the check, an aborted call, a deleted chat', async () => {
  // each case has its own chat (a revoke is remembered process-wide by turn-fence.cjs); the account revoke goes last
  const faults = {
    'a revoke of the chat': (owner, chat) => owner.revoke('qa-user', chat, Date.now()),
    'a newer turn started': (owner, chat) => owner.start('qa-user', chat, TURN_B),
    "the front's closed push": (owner, chat) => owner.close('qa-user', chat),
    'a revoke of the account': (owner) => owner.revoke('qa-user', null, Date.now()),
  };
  for (const [name, fault] of Object.entries(faults)) {
    const chat = 'qa-chat-c-' + name.replace(/\W+/g, '-');
    const { clock, f, owner } = setup();
    const fe = frontEffects(clock, [2500], { between: async () => { await fault(owner, chat); } });
    const b = bridge({ frontRun: fe.run });
    const token = (await b.op(chat, TURN_A)).body.token;
    const before = f.calls.filter((c) => c.op === 'check').length;
    await b.exec(chat, heldBody(chat, token));
    assert.deepEqual(fe.asked, [false], name);
    assert.deepEqual(b.sent, [], name);
    // closed: the front was not even asked for a renewal (only the bridge's own two checks, before the fault)
    assert.equal(f.calls.filter((c) => c.op === 'check').length - before, 2, name);
  }
  await new Promise((r) => setTimeout(r, 5)); // the account revoke's time is behind every later held approval's
});

test('#3195: the front closed or silent at the renewal -> not renewed, 0 writes (closed, down, no capability, 5xx, slower than the check timeout)', async () => {
  const faults = { closed: { checkOpen: false }, down: { down: true }, noCapability: { noCapability: true }, status: { status: 503 }, slow: { delayMs: 2100 } };
  for (const [name, fault] of Object.entries(faults)) {
    const { clock, f } = setup();
    const fe = frontEffects(clock, [2500], { between: async () => { Object.assign(f.ctl, fault); } });
    const b = bridge({ frontRun: fe.run });
    const token = (await b.op('qa-chat-s', TURN_A)).body.token;
    await b.exec('qa-chat-s', heldBody('qa-chat-s', token));
    assert.deepEqual(fe.asked, [false], name);
    assert.deepEqual(b.sent, [], name);
  }
});

test('#3195: the held approval still ends with its own time: a revoke answered after it, or its 5 minutes, refuse the late effect', async () => {
  const { clock, f, owner } = setup();
  const token = await owner.start('qa-user', 'qa-chat-h');
  const approvedAt = Date.now();
  const ticket = await owner.check('qa-user', 'qa-chat-h', token, approvedAt);
  let wall = approvedAt + 10;
  const fence = owner.fence(ticket, { held: { approvedAt }, now: () => wall });
  clock.t += 2500; assert.equal(fence.open(), false);
  assert.equal(await fence.renew(), true); assert.equal(fence.open(), true);
  // five minutes after the answer the held approval lapses; the front agrees (a fresh check says closed) and so does Node's own reading
  clock.t += 2500; wall = approvedAt + front.WINDOW_MS + 5 * 60 * 1000;
  f.ctl.checkOpen = false;
  assert.equal(await fence.renew(), false); assert.equal(fence.open(), false);
});

test('#3195: an aborted call, a deleted chat and a closed inner fence are not renewed (and the front is not asked)', async () => {
  for (const [name, opts] of Object.entries({
    aborted: () => ({ signal: AbortSignal.abort() }),
    deleted: () => ({ deleted: () => true }),
    inner: () => ({ inner: { open: () => false, started() {} } }),
  })) {
    const { clock, f, owner } = setup();
    const token = await owner.start('qa-user', 'qa-chat-i');
    const ticket = await owner.check('qa-user', 'qa-chat-i', token);
    const fence = owner.fence(ticket, opts());
    clock.t += 2500;
    const before = f.calls.length;
    assert.equal(await fence.renew(), false, name);
    assert.equal(fence.open(), false, name);
    assert.equal(f.calls.length, before, name);
  }
  // a fence with no ticket (the first check failed) has nothing to renew
  const { owner } = setup();
  const nothing = owner.fence(null);
  assert.equal(await nothing.renew(), false);
});

test('#3195: the lease route: unknown, malformed or ended leases are closed without asking the front; an open one answers at once', async () => {
  const { f } = setup();
  const b = bridge();
  for (const id of [undefined, 7, 'x', 'z'.repeat(32), 'a'.repeat(32)]) {
    const r = await b.call(native.FENCE_PATH, { id });
    assert.deepEqual(r.body, { open: false }, String(id));
  }
  assert.equal(f.calls.filter((c) => c.op === 'check').length, 0);
  assert.equal(writeFences.leases(), 0);
  assert.equal(await writeFences.leaseRenew(undefined), false);
  assert.equal(await writeFences.leaseRenew('a'.repeat(32)), false);
  // a fence without renew() (a grant's redeemed fence, a Node-only fence) stays as it was: closed once its own window ended
  let t = 0; const inner = { open: () => t < 2, started() {}, };
  await writeFences.run(inner, () => writeFences.send(async (lease) => { t = 3; assert.equal(writeFences.leaseOpen(lease), false); assert.equal(await writeFences.leaseRenew(lease), false); }));
});

test('#3195: the window is still the window: Node\'s own send after it, and a fence not renewed, stay refused (breakage 3 kept)', async () => {
  const { clock } = setup();
  const b = bridge({ beforeSend: async () => { clock.t += 2500; } });
  const t = (await b.op('qa-chat-k', TURN_A)).body.token;
  const r = await b.exec('qa-chat-k', heldBody('qa-chat-k', t));
  assert.equal(r.body.notRun, true);
  assert.deepEqual(b.sent, []);
});

test('#3232: concurrent lease renewals for the same chat/token/approvedAt merge into one front check, and never merge across approvedAt', async () => {
  const clock = { t: 1000 };
  const f = fakeFront();
  const gates = [];
  const baseCall = f.call;
  const owner = front.createFrontFence({
    call: async (op, payload, wait) => {
      if (op === 'check' && gates.length > 0) {
        const gate = gates.shift();
        await gate.promise;
      }
      return baseCall(op, payload, wait);
    },
    monotonic: () => clock.t,
    fences: turnFence,
  });
  const defer = () => { let resolve; const promise = new Promise((r) => { resolve = r; }); return { promise, resolve }; };

  const token = await owner.start('qa-user', 'qa-chat-m1');
  const approvedAt = Date.now();
  const tA = await owner.check('qa-user', 'qa-chat-m1', token, approvedAt);
  const tB = await owner.check('qa-user', 'qa-chat-m1', token, approvedAt);
  const tOther = await owner.check('qa-user', 'qa-chat-m1', token, approvedAt + 1);
  const fA = owner.fence(tA, { held: { approvedAt } });
  const fB = owner.fence(tB, { held: { approvedAt } });
  const fOther = owner.fence(tOther, { held: { approvedAt: approvedAt + 1 } });

  clock.t += 2500;
  assert.equal(fA.open(), false);
  assert.equal(fB.open(), false);
  const checksBefore = f.calls.filter((c) => c.op === 'check').length;

  // Same (user, chat, token, approvedAt): three concurrent renewals on two fences -> ONE front check.
  const g1 = defer();
  const g2 = defer();
  gates.push(g1, g2);
  const p1 = fA.renew();
  const p2 = fA.renew();
  const p3 = fB.renew();
  // Different approvedAt on the same chat/token -> NOT merged (distinct front check).
  const pOther = fOther.renew();
  assert.equal(owner.inFlightRenewals(), 2);

  g1.resolve();
  g2.resolve();
  assert.deepEqual(await Promise.all([p1, p2, p3, pOther]), [true, true, true, true]);
  assert.equal(f.calls.filter((c) => c.op === 'check').length - checksBefore, 2);
  assert.equal(fA.open(), true);
  assert.equal(fB.open(), true);
  assert.equal(fOther.open(), true);
  assert.equal(owner.inFlightRenewals(), 0);

  // Once the renewed window expires again, a subsequent renewal issues a fresh check (not stuck on a cached promise).
  clock.t += 2500;
  assert.equal(fA.open(), false);
  const afterMerge = f.calls.filter((c) => c.op === 'check').length;
  assert.equal(await fA.renew(), true);
  assert.equal(f.calls.filter((c) => c.op === 'check').length - afterMerge, 1);
});

test('#3232: a close while a merged renewal is in flight closes all joined waiters', async () => {
  const clock = { t: 1000 };
  const f = fakeFront();
  let releaseCheck = null;
  let holdNext = false;
  const baseCall = f.call;
  const owner = front.createFrontFence({
    call: async (op, payload, wait) => {
      if (op === 'check' && holdNext) {
        holdNext = false;
        await new Promise((r) => { releaseCheck = r; });
      }
      return baseCall(op, payload, wait);
    },
    monotonic: () => clock.t,
    fences: turnFence,
  });
  const token = await owner.start('qa-user', 'qa-chat-mc');
  const ticket = await owner.check('qa-user', 'qa-chat-mc', token);
  const f1 = owner.fence(ticket);
  const f2 = owner.fence(ticket);
  clock.t += 2500;
  holdNext = true;
  const p1 = f1.renew();
  const p2 = f2.renew();
  assert.equal(owner.inFlightRenewals(), 1);
  // A close arrives before the front answers: both waiters fail closed.
  owner.close('qa-user', 'qa-chat-mc');
  releaseCheck();
  assert.deepEqual(await Promise.all([p1, p2]), [false, false]);
  assert.equal(f1.open(), false);
  assert.equal(f2.open(), false);
  assert.equal(owner.inFlightRenewals(), 0);
});

test('#3232: concurrent renewals across distinct chats are capped (fail closed at cap, merged waiters still succeed, slot frees after)', async () => {
  const clock = { t: 1000 };
  const f = fakeFront();
  const gates = [];
  const baseCall = f.call;
  const owner = front.createFrontFence({
    call: async (op, payload, wait) => {
      if (op === 'check' && gates.length > 0) {
        const gate = gates.shift();
        await gate.promise;
      }
      return baseCall(op, payload, wait);
    },
    monotonic: () => clock.t,
    fences: turnFence,
    maxConcurrentRenewals: 2,
  });
  const defer = () => { let resolve; const promise = new Promise((r) => { resolve = r; }); return { promise, resolve }; };

  const fences = [];
  for (const chat of ['qa-chat-cap1', 'qa-chat-cap2', 'qa-chat-cap3']) {
    const token = await owner.start('qa-user', chat);
    const ticket = await owner.check('qa-user', chat, token);
    fences.push(owner.fence(ticket));
  }
  clock.t += 2500;
  const checksBefore = f.calls.filter((c) => c.op === 'check').length;

  const g1 = defer();
  const g2 = defer();
  gates.push(g1, g2);
  const p1 = fences[0].renew();
  const p2 = fences[1].renew();
  // Same key as p1 still merges even at the cap:
  const p1dup = fences[0].renew();
  // 3rd distinct chat exceeds maxConcurrentRenewals=2: fails closed immediately without calling the front.
  const r3 = await fences[2].renew();
  assert.equal(r3, false);
  assert.equal(fences[2].open(), false);
  assert.equal(owner.inFlightRenewals(), 2);

  g1.resolve();
  g2.resolve();
  assert.deepEqual(await Promise.all([p1, p1dup, p2]), [true, true, true]);
  assert.equal(f.calls.filter((c) => c.op === 'check').length - checksBefore, 2);
  assert.equal(owner.inFlightRenewals(), 0);

  // After slots free, the 3rd chat renews normally.
  assert.equal(await fences[2].renew(), true);
  assert.equal(fences[2].open(), true);
});

test('every write executor sends through tool-write-fence.cjs send() (a bypass fails this)', () => {
  // noevia#3059: a write delegated to the front goes through delegate() (send() behind the front capability check).
  const sites = [['toolboxes.cjs', /fence\.send\(/], ['gdrive-tools.cjs', /writeFence\.delegate\(\(lease\) => askNative\('tool'/], ['mcp-wiring.cjs', /tool-write-fence\.cjs'\)\.send\(/],
    ['mcp-wiring.cjs', /writeFence\.delegate\(\(lease\) => nativeCalls\.call/], ['specialist-page-save.cjs', /writeFence\.delegate\(\(lease\) => store\.specialistPageSave/],
    ['gdrive-broker.cjs', /tool-write-fence\.cjs'\)\.send\(outbound\)/]];
  for (const [file, re] of sites) assert.match(fs.readFileSync(path.join(__dirname, file), 'utf8'), re, file);
});
