'use strict';
// Test-only Node oracle for the front's turn fence registry (port-15, bins/noevia-server/src/turn_fence.rs). It drives
// core's own server/turn-fence.cjs and the execute, grant and revoke bridges of server/rust-chat-native.cjs (with
// tool-write-fence.cjs as the executor's outbound write) through scripted timelines on a scripted clock, and records
// every answer. Tokens and grant handles are random, so they are recorded as labels (t1, t2, ... / h1, h2, ...) in the
// order they first appear: the replay checks that the same label means the same token and a new label a new one.
// A `restart` step loads every core module afresh (a process restart: all of it is memory only).
// No model runs; synthetic qa-* ids only; nothing is logged.
//
//   node bins/noevia-server/tests/turn-fence-oracle.cjs <core-checkout> <out.json> [<expected-ref>]
//
// Fails loudly (exit 2) when the checkout, one of the modules or its commit is missing or not the expected one. The head is recorded as
// `coreRef`; tests/turn_fence_oracle.rs checks it against tests/fixtures/turn-fence-oracle.core-ref and replays
// tests/fixtures/node-turn-fence.v1.json against turn_fence.rs.
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const { EventEmitter } = require('node:events');
const { execFileSync } = require('node:child_process');

const [core, out, expected] = process.argv.slice(2);
const die = (why) => { process.stderr.write(`turn-fence oracle: ${why}\n`); process.exit(2); };
if (!core || !out) die('usage: node turn-fence-oracle.cjs <core-checkout> <out.json> [<expected-ref>]');
const server = path.join(path.resolve(core), 'server');
const MODULES = ['turn-fence.cjs', 'rust-chat-native.cjs', 'tool-write-fence.cjs', 'chat-lists.cjs', 'specialist-page-save.cjs'];
for (const m of MODULES) if (!fs.existsSync(path.join(server, m))) die(`the core checkout has no server/${m} (${server})`);
// The core head: the checkout's git head; a copy without .git (a build host's synced tree) must name it as
// <expected-ref>, and a checkout with .git must be at it when one is named.
const SHA = /^[0-9a-f]{40}$/;
if (expected !== undefined && !SHA.test(expected)) die('<expected-ref> must be a 40-hex commit');
let coreRef = '';
if (fs.existsSync(path.join(path.resolve(core), '.git'))) {
  try { coreRef = execFileSync('git', ['-C', path.resolve(core), 'rev-parse', 'HEAD'], { encoding: 'utf8' }).trim(); } catch { coreRef = ''; }
  if (!SHA.test(coreRef)) die('the core checkout has no git head to pin');
  if (expected !== undefined && coreRef !== expected) die(`the core checkout is at ${coreRef}, not ${expected}`);
} else if (expected !== undefined) coreRef = expected;
else die('the core checkout has no .git: name its commit as <expected-ref>');

// The scripted clock: Date.now (turn-fence.cjs's default and its fallback for a bad revoke time) and the bridge's now.
const BASE = 1_800_000_000_000;
let clock = BASE;
Date.now = () => clock;

const SECRET = 'qa-front-secret-0123456789abcdef';
const WS = fs.mkdtempSync(path.join(os.tmpdir(), 'qa-turn-fence-oracle-'));
process.on('exit', () => { try { fs.rmSync(WS, { recursive: true, force: true }); } catch { /* best effort */ } });

function fresh() {
  for (const k of Object.keys(require.cache)) if (k.startsWith(server + path.sep)) delete require.cache[k];
  return {
    tf: require(path.join(server, 'turn-fence.cjs')),
    native: require(path.join(server, 'rust-chat-native.cjs')),
    fenceLib: require(path.join(server, 'tool-write-fence.cjs')),
    lists: require(path.join(server, 'chat-lists.cjs')),
  };
}

// One case's world: core's modules, a tool bridge wired as the core tests wire it, labels and the executor's sends.
function world(opts) {
  const w = { labels: new Map(), byLabel: new Map(), handles: new Map(), byHandle: new Map(), sent: 0, during: null, actor: null };
  w.load = () => {
    Object.assign(w, fresh());
    const { native, fenceLib } = w;
    w.call = native.createToolBridge({
      secret: SECRET, json: (res, status, body) => { res.status = status; res.body = body; },
      readJson: async (req) => req.body,
      asUser: async (userId, fn) => { const prev = w.actor; w.actor = userId; try { return await fn(); } finally { w.actor = prev; } },
      getProject: (id) => (id === 'qa-project' ? { id } : null),
      executeToolCall: async (_p, _name, _a, _al, _s, outcome, options) => {
        try {
          return await fenceLib.run(options.writeFence, async () => {
            await new Promise((r) => setImmediate(r));
            if (w.during) { const d = w.during; w.during = null; await d(); }
            return fenceLib.send(() => { w.sent += 1; return 'QA written'; });
          });
        } catch (e) {
          if (e?.code !== fenceLib.CODE) throw e;
          outcome.notRun = true; outcome.failed = true;
          return `ERROR: ${e.message}`;
        }
      },
      recordToolUse() {}, currentWorkspace: () => ({ dir: WS, userId: w.actor }), currentUser: () => ({ id: w.actor }),
      chatWideApproved: async () => ({ ticket: 'qa-ticket', epoch: 0 }),
      redeemChatGrant: opts.noRedeem ? null : async () => ({ open: () => true, started() {} }),
      revokeChatGrant: async () => true,
      isWriteTool: (name) => (name === 'qa_read' ? false : name === 'qa_maybe' ? undefined : true),
      now: () => clock,
      log: () => { throw new Error('the oracle bridge logged'); },
    });
  };
  w.load();
  return w;
}

function label(w, token, prefix = 't') {
  if (token === null || token === undefined) return null;
  const map = prefix === 't' ? w.labels : w.handles, rev = prefix === 't' ? w.byLabel : w.byHandle;
  if (!map.has(token)) { const l = `${prefix}${map.size + 1}`; map.set(token, l); rev.set(l, token); }
  return map.get(token);
}
// A token argument: {label} names one minted earlier in the case, {raw} is sent as is (any JSON value).
const tok = (w, a) => (a && typeof a === 'object' && 'label' in a ? w.byLabel.get(a.label) : a?.raw);

async function send(w, url, body) {
  const req = new EventEmitter();
  Object.assign(req, { url, method: 'POST', body, socket: { remoteAddress: '127.0.0.1' }, headers: { 'x-noevia-store-token': SECRET } });
  req.complete = true;
  const res = new EventEmitter();
  res.end = () => { res.writableEnded = true; };
  await w.call(req, res);
  res.writableEnded = true;
  return { status: res.status ?? res.statusCode, body: res.body };
}

// What one execute call came to, without its text.
function verdict(r) {
  if (r.status !== 200) return { status: r.status };
  if (r.body?.redeem) return { status: 200, redeem: r.body.redeem };
  if (r.body?.notRun === true) return { status: 200, notRun: true };
  return { status: 200, ran: true, failed: r.body?.failed === true };
}

async function step(w, s) {
  const { tf } = w;
  switch (s.op) {
    case 'clock': clock = BASE + s.at; return null;
    case 'restart': w.load(); return null;
    case 'start': return label(w, tf.start(s.user, s.chat));
    case 'startTurn': return label(w, tf.startTurn(s.user, s.chat, s.turn));
    case 'startMany': { for (let i = 0; i < s.n; i += 1) tf.start(s.user, `${s.prefix}${i}`); return null; }
    case 'known': return tf.known(s.user, s.chat);
    case 'latest': return tf.latest(s.user, s.chat, tok(w, s.token));
    case 'revoke': tf.revoke(s.user, s.chat, s.at === 'default' ? undefined : s.at); return null;
    case 'revokeMany': { for (let i = 0; i < s.n; i += 1) tf.revoke(s.user, `${s.prefix}${i}`, BASE + s.at0 + i * s.stepMs); return null; }
    case 'heldInForce': return tf.heldInForce(s.user, s.chat, s.approvedAt, BASE + s.now);
    case 'fenceOpen': {
      let innerStarted = false;
      const inner = s.inner === null ? null : { open: () => s.inner, started: () => { innerStarted = true; } };
      const deleted = s.deleted === 'throws' ? () => { throw new Error('qa'); } : () => s.deleted;
      const signal = { aborted: s.aborted };
      const held = s.held === null ? null : { approvedAt: s.held.approvedAt };
      const f = tf.fence(s.user, s.chat, tok(w, s.token), { deleted, inner, signal, held, now: () => BASE + s.now });
      const open = f.open();
      f.started();
      return { open, innerStarted };
    }
    case 'size': return { size: tf.size(), revocations: tf.revocations() };
    case 'tombstone': fs.writeFileSync(path.join(WS, 'deleted-chats.json'), JSON.stringify(s.chats)); return null;
    case 'opTurnFence': {
      const r = await send(w, `${w.native.NATIVE_PREFIX}turn-fence`, s.body);
      return { status: r.status, token: r.status === 200 ? label(w, r.body.token) : null };
    }
    case 'revokeBridge': { const r = await send(w, w.native.REVOKE_PATH, s.body); return { status: r.status, body: r.body }; }
    case 'grant': {
      const r = await send(w, w.native.GRANT_PATH, { exchangeKey: 'qa-x', binding: { qa: true }, scope: 'qa-scope', ...s.body });
      return { status: r.status, granted: r.body?.granted === true, handle: r.body?.handle ? label(w, r.body.handle, 'h') : null };
    }
    case 'grantMany': {
      let granted = 0;
      for (let i = 0; i < s.n; i += 1) {
        const r = await send(w, w.native.GRANT_PATH, { user: s.user, chat: 'qa-chat-g', exchangeKey: 'qa-x', binding: { qa: true }, scope: 'qa-scope' });
        if (r.body?.granted === true) granted += 1;
      }
      return { granted };
    }
    case 'execute': {
      const b = { user: 'qa-user', projectId: 'qa-project', name: 'qa_write', args: '{}', allowed: ['qa_write'], routes: [], exchangeKey: 'qa-x', ...s.body };
      if (s.fence) {
        b.turnFence = typeof s.fence === 'object' && !Array.isArray(s.fence) && s.fence !== null
          ? { ...s.fence, ...(s.fence.token !== undefined ? { token: tok(w, s.fence.token) } : {}) } : s.fence;
      }
      if (s.grant) b.grant = { chat: 'qa-chat-g', scope: 'qa-scope', binding: { qa: true }, ...s.grant, handle: w.byHandle.get(s.grant.handle) ?? s.grant.handle };
      if (s.during) {
        const d = s.during;
        w.during = async () => {
          if (d.op === 'abort') await send(w, w.native.ABORT_PATH, { user: b.user, exchangeKey: b.exchangeKey });
          else await step(w, d);
        };
      }
      const before = w.sent;
      const r = await send(w, w.native.EXECUTE_PATH, b);
      w.during = null;
      return { ...verdict(r), sent: w.sent - before };
    }
    default: throw new Error(`unknown step ${s.op}`);
  }
}

const U = 'qa-user', C = 'qa-chat-1', C2 = 'qa-chat-2';
const TA = 'a'.repeat(32), TB = 'b'.repeat(32);
const L = (l) => ({ label: l }), RAW = (v) => ({ raw: v });
const HELD = 5 * 60 * 1000, SKEW = 60 * 1000;

const CASES = [
  { name: 'start: newest turn wins per account and chat', steps: [
    { op: 'start', user: U, chat: C }, { op: 'latest', user: U, chat: C, token: L('t1') }, { op: 'known', user: U, chat: C },
    { op: 'known', user: U, chat: C2 }, { op: 'known', user: 'qa-user-2', chat: C },
    { op: 'latest', user: 'qa-user-2', chat: C, token: L('t1') }, { op: 'latest', user: U, chat: C2, token: L('t1') },
    { op: 'start', user: U, chat: C }, { op: 'latest', user: U, chat: C, token: L('t1') }, { op: 'latest', user: U, chat: C, token: L('t2') },
    { op: 'start', user: U, chat: C2 }, { op: 'latest', user: U, chat: C, token: L('t2') }, { op: 'latest', user: U, chat: C2, token: L('t3') },
    { op: 'start', user: 'qa-user-2', chat: C }, { op: 'latest', user: U, chat: C, token: L('t2') }, { op: 'size' },
  ] },
  { name: 'start: no account or no chat starts nothing', steps: [
    { op: 'start', user: '', chat: C }, { op: 'start', user: U, chat: '' }, { op: 'start', user: null, chat: C }, { op: 'start', user: U, chat: null },
    { op: 'start', user: 7, chat: C }, { op: 'start', user: U, chat: 7 }, { op: 'start', user: U, chat: ['qa'] }, { op: 'size' },
    { op: 'known', user: '', chat: '' }, { op: 'known', user: U, chat: null },
  ] },
  { name: 'startTurn: idempotent only for the same turn while it is newest', steps: [
    { op: 'startTurn', user: U, chat: C, turn: TA }, { op: 'startTurn', user: U, chat: C, turn: TA }, { op: 'latest', user: U, chat: C, token: L('t1') },
    { op: 'startTurn', user: U, chat: C, turn: TB }, { op: 'latest', user: U, chat: C, token: L('t1') },
    { op: 'startTurn', user: U, chat: C, turn: TA }, { op: 'startTurn', user: U, chat: C, turn: TA },
    { op: 'start', user: U, chat: C }, { op: 'startTurn', user: U, chat: C, turn: TA }, { op: 'latest', user: U, chat: C, token: L('t4') },
    { op: 'latest', user: U, chat: C, token: L('t5') },
    { op: 'startTurn', user: U, chat: C2, turn: TA }, { op: 'startTurn', user: U, chat: C, turn: TA },
    { op: 'startTurn', user: U, chat: C, turn: 'A'.repeat(32) }, { op: 'startTurn', user: U, chat: C, turn: 'a'.repeat(31) },
    { op: 'startTurn', user: U, chat: C, turn: 'a'.repeat(33) }, { op: 'startTurn', user: U, chat: C, turn: 'g'.repeat(32) },
    { op: 'startTurn', user: U, chat: C, turn: `${'a'.repeat(32)}\n` }, { op: 'startTurn', user: U, chat: C, turn: 7 },
    { op: 'startTurn', user: U, chat: C, turn: null }, { op: 'startTurn', user: '', chat: C, turn: TA }, { op: 'startTurn', user: U, chat: '', turn: TA },
    { op: 'latest', user: U, chat: C, token: L('t5') }, { op: 'size' },
  ] },
  { name: 'latest: a malformed token is never the newest', steps: [
    { op: 'start', user: U, chat: C },
    { op: 'latest', user: U, chat: C, token: RAW('A'.repeat(32)) }, { op: 'latest', user: U, chat: C, token: RAW('a'.repeat(31)) },
    { op: 'latest', user: U, chat: C, token: RAW(7) }, { op: 'latest', user: U, chat: C, token: RAW(null) }, { op: 'latest', user: U, chat: C, token: RAW('') },
    { op: 'latest', user: '', chat: C, token: L('t1') }, { op: 'latest', user: U, chat: '', token: L('t1') },
  ] },
  { name: 'restart: nothing survives', steps: [
    { op: 'start', user: U, chat: C }, { op: 'startTurn', user: U, chat: C2, turn: TA }, { op: 'revoke', user: U, chat: C, at: BASE + 10 },
    { op: 'size' }, { op: 'restart' }, { op: 'known', user: U, chat: C }, { op: 'latest', user: U, chat: C, token: L('t1') },
    { op: 'startTurn', user: U, chat: C2, turn: TA }, { op: 'heldInForce', user: U, chat: C, approvedAt: BASE + 5, now: 20 }, { op: 'size' },
  ] },
  { name: 'cap: past CAP chats the oldest is let go', steps: [
    { op: 'startTurn', user: U, chat: 'qa-cap-turn', turn: TA },
    { op: 'startMany', user: U, prefix: 'qa-cap-', n: 9999 }, { op: 'size' }, { op: 'known', user: U, chat: 'qa-cap-turn' },
    { op: 'start', user: U, chat: 'qa-cap-0' }, { op: 'start', user: U, chat: 'qa-cap-new' }, { op: 'size' },
    { op: 'known', user: U, chat: 'qa-cap-turn' }, { op: 'known', user: U, chat: 'qa-cap-0' }, { op: 'known', user: U, chat: 'qa-cap-1' },
    { op: 'start', user: U, chat: 'qa-cap-new-2' }, { op: 'known', user: U, chat: 'qa-cap-1' }, { op: 'known', user: U, chat: 'qa-cap-2' },
    { op: 'latest', user: U, chat: 'qa-cap-0', token: L('t2') }, { op: 'startTurn', user: U, chat: 'qa-cap-turn', turn: TA }, { op: 'size' },
  ] },
  { name: 'held: lapses after HELD_TTL, refuses future answers past SKEW', steps: [
    { op: 'heldInForce', user: U, chat: C, approvedAt: BASE, now: 0 }, { op: 'heldInForce', user: U, chat: C, approvedAt: BASE, now: HELD },
    { op: 'heldInForce', user: U, chat: C, approvedAt: BASE, now: HELD + 1 }, { op: 'heldInForce', user: U, chat: C, approvedAt: BASE + SKEW, now: 0 },
    { op: 'heldInForce', user: U, chat: C, approvedAt: BASE + SKEW + 1, now: 0 },
    { op: 'heldInForce', user: U, chat: C, approvedAt: 0, now: 0 }, { op: 'heldInForce', user: U, chat: C, approvedAt: -1, now: 0 },
    { op: 'heldInForce', user: U, chat: C, approvedAt: BASE + 0.5, now: 0 }, { op: 'heldInForce', user: U, chat: C, approvedAt: null, now: 0 },
    { op: 'heldInForce', user: U, chat: C, approvedAt: String(BASE), now: 0 }, { op: 'heldInForce', user: U, chat: C, approvedAt: 2 ** 53, now: 0 },
    { op: 'heldInForce', user: U, chat: C, approvedAt: 1, now: -BASE + 2 },
  ] },
  { name: 'revoke: ends every held approval answered at or before it', steps: [
    { op: 'revoke', user: U, chat: C, at: BASE + 100 },
    { op: 'heldInForce', user: U, chat: C, approvedAt: BASE + 99, now: 200 }, { op: 'heldInForce', user: U, chat: C, approvedAt: BASE + 100, now: 200 },
    { op: 'heldInForce', user: U, chat: C, approvedAt: BASE + 101, now: 200 }, { op: 'heldInForce', user: U, chat: C2, approvedAt: BASE + 99, now: 200 },
    { op: 'heldInForce', user: 'qa-user-2', chat: C, approvedAt: BASE + 99, now: 200 },
    { op: 'revoke', user: U, chat: C, at: BASE + 50 }, { op: 'heldInForce', user: U, chat: C, approvedAt: BASE + 60, now: 200 },
    { op: 'revoke', user: U, chat: null, at: BASE + 300 }, { op: 'heldInForce', user: U, chat: C2, approvedAt: BASE + 250, now: 400 },
    { op: 'heldInForce', user: U, chat: 'qa-chat-3', approvedAt: BASE + 300, now: 400 }, { op: 'heldInForce', user: U, chat: C2, approvedAt: BASE + 301, now: 400 },
    { op: 'heldInForce', user: 'qa-user-2', chat: C2, approvedAt: BASE + 250, now: 400 }, { op: 'size' },
  ] },
  { name: 'revoke: a bad time is the clock now; a bad account or chat records nothing', steps: [
    { op: 'clock', at: 1000 },
    { op: 'revoke', user: U, chat: C, at: 0 }, { op: 'revoke', user: U, chat: C2, at: -5 }, { op: 'revoke', user: U, chat: 'qa-chat-3', at: BASE + 0.5 },
    { op: 'revoke', user: U, chat: 'qa-chat-4', at: null }, { op: 'revoke', user: U, chat: 'qa-chat-5', at: 'default' },
    { op: 'revoke', user: U, chat: 'qa-chat-6', at: String(BASE + 5000) }, { op: 'revoke', user: U, chat: 'qa-chat-7', at: 2 ** 53 },
    { op: 'heldInForce', user: U, chat: C, approvedAt: BASE + 1000, now: 1500 }, { op: 'heldInForce', user: U, chat: C, approvedAt: BASE + 1001, now: 1500 },
    { op: 'heldInForce', user: U, chat: C2, approvedAt: BASE + 1000, now: 1500 }, { op: 'heldInForce', user: U, chat: 'qa-chat-3', approvedAt: BASE + 1000, now: 1500 },
    { op: 'heldInForce', user: U, chat: 'qa-chat-4', approvedAt: BASE + 1001, now: 1500 }, { op: 'heldInForce', user: U, chat: 'qa-chat-5', approvedAt: BASE + 1000, now: 1500 },
    { op: 'heldInForce', user: U, chat: 'qa-chat-6', approvedAt: BASE + 1000, now: 1500 }, { op: 'heldInForce', user: U, chat: 'qa-chat-6', approvedAt: BASE + 1001, now: 1500 },
    { op: 'size' },
    { op: 'revoke', user: '', chat: C, at: BASE }, { op: 'revoke', user: U, chat: '', at: BASE }, { op: 'revoke', user: 7, chat: C, at: BASE },
    { op: 'revoke', user: U, chat: 7, at: BASE }, { op: 'revoke', user: null, chat: null, at: BASE }, { op: 'size' },
  ] },
  { name: 'revoke cap: the oldest live revoke raises the floor', steps: [
    { op: 'revokeMany', user: U, prefix: 'qa-rv-', n: 10001, at0: 1000, stepMs: 1 }, { op: 'size' },
    { op: 'heldInForce', user: 'qa-user-9', chat: C, approvedAt: BASE + 1000, now: 20000 },
    { op: 'heldInForce', user: 'qa-user-9', chat: C, approvedAt: BASE + 1001, now: 20000 },
    { op: 'heldInForce', user: U, chat: 'qa-rv-0', approvedAt: BASE + 1001, now: 20000 },
    { op: 'heldInForce', user: U, chat: 'qa-rv-1', approvedAt: BASE + 1001, now: 20000 },
    { op: 'heldInForce', user: U, chat: 'qa-rv-1', approvedAt: BASE + 1002, now: 20000 },
    { op: 'revoke', user: U, chat: 'qa-rv-5', at: BASE + 30000 }, { op: 'revoke', user: U, chat: 'qa-rv-new', at: BASE + 30001 }, { op: 'size' },
    { op: 'heldInForce', user: 'qa-user-9', chat: C, approvedAt: BASE + 1002, now: 30005 },
    { op: 'heldInForce', user: 'qa-user-9', chat: C, approvedAt: BASE + 1003, now: 30005 },
    { op: 'heldInForce', user: U, chat: 'qa-rv-5', approvedAt: BASE + 29000, now: 30005 },
  ] },
  { name: 'revoke cap: revokes no approval can outlive are dropped, not floored', steps: [
    { op: 'revokeMany', user: U, prefix: 'qa-old-', n: 10000, at0: 0, stepMs: 1 }, { op: 'size' },
    { op: 'revoke', user: U, chat: 'qa-late', at: BASE + 9999 + HELD + SKEW + 1 }, { op: 'size' },
    { op: 'heldInForce', user: 'qa-user-9', chat: C, approvedAt: BASE + 9999 + HELD + SKEW - 10, now: 9999 + HELD + SKEW + 5 },
    { op: 'heldInForce', user: U, chat: 'qa-old-9999', approvedAt: BASE + 9999 + HELD + SKEW - 10, now: 9999 + HELD + SKEW + 5 },
    { op: 'revokeMany', user: U, prefix: 'qa-mid-', n: 10000, at0: HELD + SKEW, stepMs: 0 }, { op: 'size' },
    { op: 'heldInForce', user: 'qa-user-9', chat: C, approvedAt: BASE + HELD + SKEW, now: HELD + SKEW + 10 },
    { op: 'heldInForce', user: 'qa-user-9', chat: C, approvedAt: BASE + HELD + SKEW + 1, now: HELD + SKEW + 10 },
  ] },
  { name: 'fence: open only for the newest turn, not deleted, not aborted, held in force, inner open', steps: [
    { op: 'start', user: U, chat: C },
    { op: 'fenceOpen', user: U, chat: C, token: L('t1'), deleted: false, aborted: false, held: null, inner: null, now: 0 },
    { op: 'fenceOpen', user: U, chat: C, token: L('t1'), deleted: true, aborted: false, held: null, inner: null, now: 0 },
    { op: 'fenceOpen', user: U, chat: C, token: L('t1'), deleted: 'throws', aborted: false, held: null, inner: null, now: 0 },
    { op: 'fenceOpen', user: U, chat: C, token: L('t1'), deleted: undefined, aborted: false, held: null, inner: null, now: 0 },
    { op: 'fenceOpen', user: U, chat: C, token: L('t1'), deleted: 0, aborted: false, held: null, inner: null, now: 0 },
    { op: 'fenceOpen', user: U, chat: C, token: L('t1'), deleted: false, aborted: true, held: null, inner: null, now: 0 },
    { op: 'fenceOpen', user: U, chat: C, token: L('t1'), deleted: false, aborted: false, held: { approvedAt: BASE }, inner: null, now: 10 },
    { op: 'fenceOpen', user: U, chat: C, token: L('t1'), deleted: false, aborted: false, held: { approvedAt: BASE }, inner: null, now: HELD + 1 },
    { op: 'fenceOpen', user: U, chat: C, token: L('t1'), deleted: false, aborted: false, held: { approvedAt: null }, inner: null, now: 10 },
    { op: 'fenceOpen', user: U, chat: C, token: L('t1'), deleted: false, aborted: false, held: null, inner: true, now: 0 },
    { op: 'fenceOpen', user: U, chat: C, token: L('t1'), deleted: false, aborted: false, held: null, inner: false, now: 0 },
    { op: 'revoke', user: U, chat: C, at: BASE + 5 },
    { op: 'fenceOpen', user: U, chat: C, token: L('t1'), deleted: false, aborted: false, held: { approvedAt: BASE }, inner: null, now: 10 },
    { op: 'fenceOpen', user: U, chat: C, token: L('t1'), deleted: false, aborted: false, held: null, inner: null, now: 10 },
    { op: 'start', user: U, chat: C },
    { op: 'fenceOpen', user: U, chat: C, token: L('t1'), deleted: false, aborted: false, held: null, inner: true, now: 0 },
    { op: 'fenceOpen', user: U, chat: C, token: RAW('nope'), deleted: false, aborted: false, held: null, inner: null, now: 0 },
  ] },
  { name: 'op turn-fence: the front-prepared turn takes core\'s token (safeChatId keyed)', steps: [
    { op: 'opTurnFence', body: { user: U, chat: C, turn: TA } }, { op: 'opTurnFence', body: { user: U, chat: C, turn: TA } },
    { op: 'opTurnFence', body: { user: U, chat: C, turn: TB } }, { op: 'start', user: U, chat: C },
    { op: 'opTurnFence', body: { user: U, chat: C, turn: TB } }, { op: 'opTurnFence', body: { user: U, chat: 'qa/chat.9', turn: TA } },
    { op: 'latest', user: U, chat: 'qachat9', token: L('t5') },
    { op: 'opTurnFence', body: { user: U, chat: '///', turn: TA } }, { op: 'opTurnFence', body: { user: U, chat: '', turn: TA } },
    { op: 'opTurnFence', body: { user: U, chat: 'x'.repeat(401), turn: TA } }, { op: 'opTurnFence', body: { user: U, chat: 'x'.repeat(400), turn: TA } },
    { op: 'opTurnFence', body: { user: U, chat: C, turn: 'A'.repeat(32) } }, { op: 'opTurnFence', body: { user: '', chat: C, turn: TA } },
    { op: 'opTurnFence', body: { user: 'u'.repeat(201), chat: C, turn: TA } }, { op: 'opTurnFence', body: { user: U, chat: C } },
    { op: 'size' },
  ] },
  { name: 'execute: a write runs only inside its chat\'s fence', steps: [
    { op: 'execute', body: { chatKey: C } },
    { op: 'start', user: U, chat: C },
    { op: 'execute', body: { chatKey: C } },
    { op: 'execute', body: { chatKey: C, name: 'qa_read', allowed: ['qa_read'] } },
    { op: 'execute', body: { chatKey: C, name: 'qa_maybe', allowed: ['qa_maybe'] } },
    { op: 'execute', body: { chatKey: C }, fence: { chat: C, token: L('t1') } },
    { op: 'execute', body: { chatKey: 'qa-chat-1!' }, fence: { chat: 'qa-chat-1?', token: L('t1') } },
    { op: 'start', user: U, chat: C },
    { op: 'execute', body: { chatKey: C }, fence: { chat: C, token: L('t1') } },
    { op: 'execute', body: { chatKey: C }, fence: { chat: C, token: RAW('0'.repeat(32)) } },
    { op: 'start', user: U, chat: C2 },
    { op: 'execute', body: { chatKey: C }, fence: { chat: C2, token: L('t3') } },
    { op: 'execute', body: { chatKey: 'qa-chat-unknown' }, fence: { chat: C2, token: L('t3') } },
    { op: 'execute', body: { chatKey: 'qa-chat-unknown' }, fence: { chat: C, token: L('t1') } },
    { op: 'execute', body: {} },
    { op: 'execute', body: { chatKey: '' } },
    { op: 'execute', body: { chatKey: '///' } },
    { op: 'execute', body: { chatKey: C, name: 'qa_read', allowed: ['qa_read'] }, fence: { chat: C, token: L('t1') } },
    { op: 'execute', body: { chatKey: 'qa-chat-other', user: 'qa-user-2' }, fence: { chat: C, token: L('t2') } },
  ] },
  { name: 'execute: a malformed fence or held is refused before anything runs', steps: [
    { op: 'start', user: U, chat: C },
    { op: 'execute', body: { chatKey: C }, fence: { chat: C } }, { op: 'execute', body: { chatKey: C }, fence: { chat: C, token: RAW('QA') } },
    { op: 'execute', body: { chatKey: C }, fence: { token: L('t1') } }, { op: 'execute', body: { chatKey: C }, fence: 'qa' },
    { op: 'execute', body: { chatKey: C }, fence: 7 }, { op: 'execute', body: { chatKey: C }, fence: [] },
    { op: 'execute', body: { chatKey: C }, fence: { chat: '', token: L('t1') } }, { op: 'execute', body: { chatKey: C }, fence: { chat: 'x'.repeat(401), token: L('t1') } },
    { op: 'execute', body: { chatKey: C }, fence: { chat: C, token: L('t1'), approvedAt: 0 } },
    { op: 'execute', body: { chatKey: C }, fence: { chat: C, token: L('t1'), approvedAt: -1 } },
    { op: 'execute', body: { chatKey: C }, fence: { chat: C, token: L('t1'), approvedAt: 1.5 } },
    { op: 'execute', body: { chatKey: C }, fence: { chat: C, token: L('t1'), approvedAt: '5' } },
    { op: 'execute', body: { chatKey: C }, fence: { chat: C, token: L('t1'), approvedAt: 2 ** 53 } },
    { op: 'execute', body: { chatKey: C, held: 'yes' }, fence: { chat: C, token: L('t1') } },
    { op: 'execute', body: { chatKey: C, held: 1 }, fence: { chat: C, token: L('t1') } },
    { op: 'execute', body: { chatKey: C, held: false }, fence: { chat: C, token: L('t1') } },
    { op: 'execute', body: { chatKey: C, held: null }, fence: { chat: C, token: L('t1'), approvedAt: null } },
    { op: 'execute', body: { chatKey: 7 }, fence: { chat: C, token: L('t1') } },
  ] },
  { name: 'execute held: an approval answered after its client left', steps: [
    { op: 'clock', at: 1000 }, { op: 'start', user: U, chat: C },
    { op: 'execute', body: { chatKey: C, held: true } },
    { op: 'execute', body: { chatKey: C, held: true }, fence: { chat: C, token: L('t1') } },
    { op: 'execute', body: { chatKey: C, held: true }, fence: { chat: C, token: L('t1'), approvedAt: null } },
    { op: 'execute', body: { chatKey: C, held: true }, fence: { chat: C, token: L('t1'), approvedAt: BASE + 900 } },
    { op: 'execute', body: { chatKey: 'qa-chat-unknown', held: true }, fence: { chat: C, token: L('t1'), approvedAt: BASE + 900 } },
    { op: 'execute', body: { held: true }, fence: { chat: C, token: L('t1'), approvedAt: BASE + 900 } },
    { op: 'execute', body: { chatKey: C, held: true }, fence: { chat: C, token: L('t1'), approvedAt: BASE + 1000 - HELD - 1 } },
    { op: 'execute', body: { chatKey: C, held: true }, fence: { chat: C, token: L('t1'), approvedAt: BASE + 1000 - HELD } },
    { op: 'execute', body: { chatKey: C, held: true }, fence: { chat: C, token: L('t1'), approvedAt: BASE + 1000 + SKEW + 1 } },
    { op: 'execute', body: { chatKey: C, held: true }, fence: { chat: C, token: L('t1'), approvedAt: BASE + 1000 + SKEW } },
    { op: 'revokeBridge', body: { user: U, chat: C } },
    { op: 'execute', body: { chatKey: C, held: true }, fence: { chat: C, token: L('t1'), approvedAt: BASE + 1000 } },
    { op: 'execute', body: { chatKey: C, held: true }, fence: { chat: C, token: L('t1'), approvedAt: BASE + 900 } },
    { op: 'clock', at: 1001 },
    { op: 'execute', body: { chatKey: C, held: true }, fence: { chat: C, token: L('t1'), approvedAt: BASE + 1001 } },
    { op: 'revoke', user: U, chat: null, at: BASE + 1001 },
    { op: 'execute', body: { chatKey: C, held: true }, fence: { chat: C, token: L('t1'), approvedAt: BASE + 1001 } },
    { op: 'revokeBridge', body: { user: U, chat: 'qa/chat-2.' } }, { op: 'heldInForce', user: U, chat: 'qachat-2', approvedAt: BASE + 1001, now: 1001 },
    { op: 'revokeBridge', body: { user: U } }, { op: 'revokeBridge', body: { user: '', chat: C } }, { op: 'size' },
  ] },
  { name: 'execute: newer turn, delete or cancel while the call is in flight closes the write', steps: [
    { op: 'clock', at: 1000 }, { op: 'start', user: U, chat: C },
    { op: 'execute', body: { chatKey: C }, fence: { chat: C, token: L('t1') }, during: { op: 'start', user: U, chat: C } },
    { op: 'execute', body: { chatKey: C }, fence: { chat: C, token: L('t2') }, during: { op: 'tombstone', chats: [C] } },
    { op: 'execute', body: { chatKey: C }, fence: { chat: C, token: L('t2') } },
    { op: 'tombstone', chats: [] },
    { op: 'execute', body: { chatKey: C }, fence: { chat: C, token: L('t2') } },
    { op: 'execute', body: { chatKey: C }, fence: { chat: C, token: L('t2') }, during: { op: 'abort' } },
    { op: 'execute', body: { chatKey: C, held: true }, fence: { chat: C, token: L('t2'), approvedAt: BASE + 999 }, during: { op: 'revokeBridge', body: { user: U, chat: C } } },
    { op: 'clock', at: 1001 },
    { op: 'execute', body: { chatKey: C, held: true }, fence: { chat: C, token: L('t2'), approvedAt: BASE + 1001 }, during: { op: 'clock', at: 1001 + HELD + 1 } },
    { op: 'clock', at: 1002 },
    { op: 'execute', body: { chatKey: C, held: true }, fence: { chat: C, token: L('t2'), approvedAt: BASE + 1002 } },
    { op: 'execute', body: { chatKey: C, name: 'qa_read', allowed: ['qa_read'] }, during: { op: 'start', user: U, chat: C } },
  ] },
  { name: 'grant handles: single use, bound to account, chat, scope and exchange', steps: [
    { op: 'grant', body: { user: U, chat: 'qa-chat-g' } },
    { op: 'execute', body: { chatKey: 'qa-chat-g' }, grant: { handle: 'h1' } },
    { op: 'execute', body: { chatKey: 'qa-chat-g' }, grant: { handle: 'h1' } },
    { op: 'grant', body: { user: U, chat: 'qa-chat-g' } },
    { op: 'execute', body: { chatKey: 'qa-chat-g', user: 'qa-user-2' }, grant: { handle: 'h2' } },
    { op: 'execute', body: { chatKey: 'qa-chat-g' }, grant: { handle: 'h2' } },
    { op: 'grant', body: { user: U, chat: 'qa-chat-g' } },
    { op: 'execute', body: { chatKey: 'qa-chat-g' }, grant: { handle: 'h3', chat: 'qa-chat-h' } },
    { op: 'grant', body: { user: U, chat: 'qa-chat-g' } },
    { op: 'execute', body: { chatKey: 'qa-chat-g' }, grant: { handle: 'h4', scope: 'qa-scope-2' } },
    { op: 'grant', body: { user: U, chat: 'qa-chat-g' } },
    { op: 'execute', body: { chatKey: 'qa-chat-g', exchangeKey: 'qa-x-2' }, grant: { handle: 'h5' } },
    { op: 'grant', body: { user: U, chat: 'qa-chat-g' } },
    { op: 'clock', at: 5 * 60 * 1000 },
    { op: 'execute', body: { chatKey: 'qa-chat-g' }, grant: { handle: 'h6' } },
    { op: 'grant', body: { user: U, chat: 'qa-chat-g' } },
    { op: 'clock', at: 10 * 60 * 1000 - 1 },
    { op: 'execute', body: { chatKey: 'qa-chat-g' }, grant: { handle: 'h7' } },
    { op: 'grant', body: { user: U, chat: 'qa-chat-g' } },
    { op: 'execute', body: { chatKey: 'qa-chat-g', name: 'space_page_save', allowed: ['space_page_save'] }, grant: { handle: 'h8' } },
    { op: 'execute', body: { chatKey: 'qa-chat-g' }, grant: { handle: 'h8' } },
    { op: 'start', user: U, chat: 'qa-chat-g' }, { op: 'grant', body: { user: U, chat: 'qa-chat-g' } },
    { op: 'execute', body: { chatKey: 'qa-chat-g' }, grant: { handle: 'h9' } },
    { op: 'execute', body: { chatKey: 'qa-chat-g' }, grant: { handle: 'h9' }, fence: { chat: 'qa-chat-g', token: L('t1') } },
    { op: 'grant', body: { user: U, chat: 'qa-chat-g' } },
    { op: 'execute', body: { chatKey: 'qa-chat-g' }, grant: { handle: 'h10' }, fence: { chat: 'qa-chat-g', token: L('t1') } },
    { op: 'execute', body: { chatKey: 'qa-chat-g' }, grant: { handle: 'f'.repeat(32) } },
    { op: 'execute', body: { chatKey: 'qa-chat-g' }, grant: { handle: 'QA' } },
    { op: 'execute', body: { chatKey: 'qa-chat-g', exchangeKey: null }, grant: { handle: 'f'.repeat(32) } },
    { op: 'grant', body: { user: U, chat: 'qa-chat-g' } }, { op: 'restart' },
    { op: 'execute', body: { chatKey: 'qa-chat-g' }, grant: { handle: 'h11' } },
    { op: 'grant', body: { user: U, chat: 'qa-chat-g', binding: 'qa' } }, { op: 'grant', body: { user: U, chat: 'qa-chat-g', exchangeKey: '' } },
    { op: 'grant', body: { user: U, chat: 'qa-chat-g', scope: 's'.repeat(201) } }, { op: 'grant', body: { user: U, chat: '' } },
  ] },
  { name: 'grant handles: room per account and in all', steps: [
    { op: 'grantMany', user: U, n: 65 },
    { op: 'grant', body: { user: 'qa-user-2', chat: 'qa-chat-g' } },
    ...Array.from({ length: 15 }, (_, i) => ({ op: 'grantMany', user: `qa-user-r${i}`, n: 64 })),
    { op: 'grant', body: { user: 'qa-user-r99', chat: 'qa-chat-g' } },
    { op: 'clock', at: 5 * 60 * 1000 },
    { op: 'grant', body: { user: 'qa-user-r99', chat: 'qa-chat-g' } },
    { op: 'grantMany', user: U, n: 65 },
  ] },
  { name: 'execute: no redeem bridge answers unavailable, never unfenced', opts: { noRedeem: true }, steps: [
    { op: 'grant', body: { user: U, chat: 'qa-chat-g' } },
    { op: 'execute', body: { chatKey: 'qa-chat-g' }, grant: { handle: 'h1' } },
    { op: 'execute', body: { chatKey: 'qa-chat-g' }, grant: { handle: 'h1' } },
  ] },
];

(async () => {
  const cases = [];
  for (const c of CASES) {
    clock = BASE;
    try { fs.rmSync(path.join(WS, 'deleted-chats.json'), { force: true }); } catch { /* none */ }
    const w = world(c.opts || {});
    const steps = [];
    for (const s of c.steps) steps.push({ ...s, out: await step(w, s) });
    cases.push({ name: c.name, ...(c.opts ? { opts: c.opts } : {}), steps });
  }
  const { tf } = fresh();
  const doc = { coreRef, base: BASE, consts: { CAP: tf.CAP, HELD_TTL_MS: tf.HELD_TTL_MS, SKEW_MS: tf.SKEW_MS }, cases };
  fs.writeFileSync(out, `${JSON.stringify(doc, null, 1)}\n`);
})().catch((e) => die(`a step failed: ${e?.stack || e}`));
