'use strict';
// Needs dav-parse.wasm: provider egress is Rust-only since #1071. Skipped without it unless DAV_PARSE_WASM_REQUIRED=1.
if (!require('node:fs').existsSync(process.env.DAV_PARSE_WASM || require('./dav-parse-wasm.cjs').DEFAULT_WASM) && process.env.DAV_PARSE_WASM_REQUIRED !== '1') {
  require('node:test').test('needs dav-parse.wasm (not built)', { skip: 'dav-parse.wasm not built' }, () => {});
  return;
}
// noevia#3194 (chat executor slice 2, step E): the turns Node itself runs for a live client are fenced by the front
// when NOEVIA_RUST_CHAT_FENCE=1 owns the fences (turn-fence-front.cjs guard()). The real chat loop (createChatHandler)
// with a scripted synthetic model and a scripted front; the executor sends its write through tool-write-fence.cjs
// exactly as every real write site does. Before this, an own-turn write was sent with no fence in scope (only a redeemed
// grant's own fence stood), so a newer turn, a revoke or a front that was gone changed nothing for it. Synthetic only.
const test = require('node:test'), assert = require('node:assert/strict');
const fs = require('node:fs'), path = require('node:path'), os = require('node:os');
const { EventEmitter } = require('node:events');
const { createChatHandler } = require('./chat.cjs');
const { createToolExchange } = require('./tool-exchange.cjs');
const { createVisionProbe } = require('./vision.cjs');
const { createApprovals } = require('../tests/server/approvals-reference.cjs');
const { createTurnRecord, saveInterruptedTurn } = require('./chat-interrupted-turn.cjs');

const TARGET = 'noevia projects/Synthetic/Text/qa-679.md';
const APPEND = { name: 'qa-679.md', text: '\nZusatz: 3' };
const sse = (obj) => Buffer.from(`data: ${JSON.stringify(obj)}\n\n`);
const say = (text) => sse({ choices: [{ delta: { content: text } }] });
const think = (text) => sse({ choices: [{ delta: { reasoning_content: text } }] });
const toolCall = (name, args, id) => sse({ choices: [{ delta: { tool_calls: [{ index: 0, id, function: { name, arguments: JSON.stringify(args) } }] } }] });
const DISCONNECT = Symbol('disconnect');
const tick = () => new Promise((r) => setImmediate(r));

// sbstndalton/noevia#1071 slice 4: the transcript is written by the Rust store; here its in-process
// stand-in (tests/server/project-store-server.cjs), with the same append-if-last rule.
const { localTranscripts } = require('../tests/server/project-store-server.cjs');
function workspaceAt(dir, userId) {
  return { userId, dir, assetDir: () => '/synthetic-only', historyPath: (id) => path.join(dir, `history-${String(id).replace(/[^a-zA-Z0-9_-]/g, '')}.json`), transcripts: localTranscripts(dir) };
}
const readStored = (ws, id) => { try { return JSON.parse(fs.readFileSync(ws.historyPath(id), 'utf8')).history; } catch { return null; } };
const store = (ws, id, history) => fs.writeFileSync(ws.historyPath(id), JSON.stringify({ history }));

/** One handler. Each scripted model turn is a list of chunks; DISCONNECT in it closes the client
 *  connection at that point (the stream then ends the way an aborted fetch does). */
function harness(t, { approvals = createApprovals(), onPending = null, workspaces = null, openApproval = undefined, grants = null, execute = null, writeTarget = null } = {}) {
  const root = fs.mkdtempSync(path.join(os.tmpdir(), 'noevia-679-'));
  t.after(() => fs.rmSync(root, { recursive: true, force: true }));
  fs.mkdirSync(path.join(root, 'a')); fs.mkdirSync(path.join(root, 'b'));
  const a = workspaceAt(path.join(root, 'a'), 'synthetic-user-a'), b = workspaceAt(path.join(root, 'b'), 'synthetic-user-b');
  const state = { turns: [], requests: [], executed: [], res: null, workspaceCalls: 0 };
  const disconnect = () => { state.res.emit('close'); };
  const fetch = async (_url, init) => {
    state.requests.push(JSON.parse(init.body));
    const chunks = state.turns.shift() || [say('SYNTHETIC-DONE')];
    return { ok: true, body: (async function* () {
      for (const chunk of chunks) {
        if (chunk === DISCONNECT) { disconnect(); await tick(); }
        if (init.signal?.aborted) throw Object.assign(new Error('aborted'), { name: 'AbortError' });
        if (chunk !== DISCONNECT) yield chunk;
      }
    })() };
  };
  const { handleChat } = createChatHandler({
    modelManager: { enabled: true, health: async () => ({ ok: true, body: { all_models_loaded: [{ model_name: 'answer-model', loaded: true, recipe_options: { ctx_size: 32768 } }] } }) },
    reasoningEffort: require('./reasoning-effort.cjs'),
    authService: { audit() {}, diaryEnabled: () => true },
    crypto: require('node:crypto'), path, fs, fetch,
    HISTORY_CAP: 40, STORED_HISTORY_CAP: 5000, DEFAULT_PROVIDER_ID: 'default', createToolExchange,
    // Tenant pinning: the first call is the requesting account (a); anything later would be b.
    currentWorkspace: () => (workspaces ? workspaces(state.workspaceCalls++, a, b) : a),
    getProject: () => ({ id: 'synthetic-project', model: 'answer-model', assets: [] }),
    skillsIndexFor: () => [], getProvider: () => ({ id: 'default', baseUrl: 'http://fixture.invalid' }),
    providerHeaders: () => ({}), autoRoles: () => null,
    visionDescriptions: new Map(), visionProbe: createVisionProbe({ fetchImpl: fetch }),
    chatSkillRouter: { select: async () => ({ loaded: [] }) }, oauthServerIds: () => new Set(), accountReady: () => true,
    chatToolRouter: { select: async (ids) => ({ ids, routed: false }) }, DEFAULT_TOOLBOXES: [],
    CONNECTOR_BOXES: new Set(['gdrive']), connectedBoxes: () => [],
    toolPolicy: { mode: (_user, _name, write) => (write ? 'ask' : 'allow') },
    requestScope: { getStore: () => ({ workspace: { userId: 'synthetic-user-a' } }) },
    resolveTools: () => ({ tools: ['synthetic_append', 'synthetic_read'].map((name) => ({ type: 'function', function: { name, parameters: { type: 'object' } } })), dropped: [] }),
    isWriteTool: (name) => name === 'synthetic_append',
    rag: { filesContext: async () => null }, prefill: { recordSample() {} }, reduceToolResult: (text) => ({ text: String(text) }),
    diaryExtras: require('./diary-extras.cjs'),
    DIARY_BASE: 'http://fixture.invalid', TOOL_RESULT_CAP: 8000, json: () => {}, saveChats() {}, endpointApproved: () => true, diaryHeaders: () => ({}),
    lastLoadedModel: () => null, classifyFastOrSmart: async () => 'fast', servedCatalogue: async () => [], modelsInstalled: async () => [], missingRoles: () => [], staleRolesError: () => null,
    allToolboxes: () => [],
    executeToolCall: execute || (async (_p, name, args) => { state.executed.push({ name, args: JSON.parse(args) }); return name === 'synthetic_read' ? 'Zahl: 1' : `Appended 10 chars to "${TARGET}".`; }),
    grantContext: async raw => require('../tests/server/chat-grant-fixture.cjs').context(raw, { holder: { kind: 'absent' } }), chatWideApproved: () => false,
    awaitApproval: (card) => { const p = approvals.awaitApproval(card); if (onPending) onPending(card, state, disconnect); return p; },
    ...(openApproval ? { openApproval } : {}),
    ...(grants ? { chatWideApproved: grants.check, redeemChatGrant: grants.redeem, revokeChatGrant: grants.revoke } : {}),
    recordUsage() {}, recordToolUse() {},
    writeTargetFor: async (name) => { if (writeTarget) await writeTarget(name, state); return name === 'synthetic_append' ? { target: TARGET } : null; },
  });
  async function send(body) {
    const events = [], res = new EventEmitter();
    state.res = res;
    res.writeHead = () => {}; res.write = (line) => { if (line.startsWith('data: ')) events.push(JSON.parse(line.slice(6))); };
    res.end = () => { res.writableEnded = true; res.emit('finish'); };
    await handleChat({}, res, { projectId: 'synthetic-project', spaceId: 'synthetic-project', chatId: 'chat-679', ...body }, { user: { id: 'synthetic-user-a' } });
    return events;
  }
  return { state, send, a, b, approvals };
}


const front = require('./turn-fence-front.cjs');
const writeFences = require('./tool-write-fence.cjs');
const turnFenceLocal = require('./turn-fence.cjs');

const USER_A = 'synthetic-user-a', CHAT = 'chat-679', TURN_X = 'c'.repeat(32), TURN_Y = 'd'.repeat(32);

/** A scripted front (noevia-rs turn_fence_routes.rs): newest token per (user, chat); every call recorded. */
function fakeFront() {
  const newest = new Map(), turnOf = new Map(), calls = [];
  const ctl = { down: false, openForced: null };
  const key = (u, c) => JSON.stringify([u, c]);
  const call = async (op, payload) => {
    calls.push({ op, ...payload });
    if (ctl.down) throw new Error('ECONNREFUSED');
    const k = key(payload.user, payload.chat);
    const ok = (body) => ({ status: 200, body, capability: front.CAPABILITY, fenceOwner: "1" });
    if (op === 'start') {
      if (turnOf.get(k) === payload.turn && newest.has(k)) return ok({ token: newest.get(k) });
      const token = require('node:crypto').randomBytes(16).toString('hex');
      newest.set(k, token); turnOf.set(k, payload.turn);
      return ok({ token });
    }
    if (op === 'check') return ok({ open: ctl.openForced ?? newest.get(k) === payload.token, windowMs: 2000 });
    if (op === 'revoke') return ok({ revoked: true });
    return { status: 400, body: {}, capability: front.CAPABILITY };
  };
  return { call, calls, ctl, tokenOf: (u, c) => newest.get(key(u, c)) };
}

/** The write executor: sends through the fence as a real write site does; sent[] is what reached the "outside". */
function writer(sent) {
  return async (_p, name, args, _al, _signal, outcome, options) => {
    try {
      return await writeFences.run(options?.writeFence, () => writeFences.send(() => { sent.push(name); return `Appended 10 chars to "${TARGET}".`; }));
    } catch (e) {
      if (e?.code !== writeFences.CODE) throw e;
      outcome.notRun = true; return e.message;
    }
  };
}

const approve = (h) => (card) => { setImmediate(() => h.approvals.pendingApprovals.get(card.id).decide('approve')); };
const ASKW = { role: 'user', content: 'Append it.' };

async function liveTurn(t, { owned, beforeApprove = async () => {}, chatId = CHAT, switchOff = false, tool = 'synthetic_append' }) {
  const f = fakeFront();
  const sent = [];
  const owner = front.createFrontFence({ call: f.call, owned });
  front.setActiveForTest(switchOff ? null : owner);
  t.after(() => front.setActiveForTest(null));
  let h;
  h = harness(t, { execute: writer(sent), onPending: (card) => { Promise.resolve(beforeApprove({ f, owner })).then(() => approve(h)(card)); } });
  store(h.a, CHAT, [ASKW]);
  h.state.turns.push([toolCall(tool, tool === 'synthetic_append' ? APPEND : {}, 'call-1')], [say('SYNTHETIC-DONE')]);
  const events = await h.send({ message: ASKW.content, chatId });
  return { f, sent, owner, events, h };
}
const toolResults = (events) => events.filter((e) => e.type === 'tool_result');

test('#3194 owned: a live-client write is sent only after the front said open for THIS turn\'s token', async (t) => {
  const { f, sent, events } = await liveTurn(t, { owned: true });
  assert.deepEqual(sent, ['synthetic_append'], 'the approved write was sent once');
  const start = f.calls.find((c) => c.op === 'start');
  const checks = f.calls.filter((c) => c.op === 'check');
  assert.ok(start && checks.length >= 1, 'the front was asked before the write was sent: ' + JSON.stringify(f.calls.map((c) => c.op)));
  assert.equal(checks[checks.length - 1].token, f.tokenOf(USER_A, CHAT), 'the check carries the token the turn started with');
  assert.equal(checks[checks.length - 1].chat, CHAT);
  assert.equal(checks[checks.length - 1].user, USER_A);
  assert.equal(toolResults(events)[0]?.applied, true);
});

test('#3194 owned: a newer turn in the chat started while the card was open: the older live turn\'s write is NOT sent', async (t) => {
  const { f, sent, events } = await liveTurn(t, { owned: true, beforeApprove: async ({ owner }) => { await owner.start(USER_A, CHAT, TURN_Y); } });
  assert.deepEqual(sent, [], 'a superseded turn writes nothing');
  assert.ok(f.calls.some((c) => c.op === 'check'), 'it was the front that closed it');
  const r = toolResults(events)[0];
  assert.equal(r?.notRun, true, JSON.stringify(r));
  assert.notEqual(r?.applied, true);
});

test('#3194 owned: a front that does not answer closes the write (fail closed)', async (t) => {
  const { sent, events } = await liveTurn(t, { owned: true, beforeApprove: async ({ f }) => { f.ctl.down = true; } });
  assert.deepEqual(sent, []);
  assert.equal(toolResults(events)[0]?.notRun, true);
});

test('#3194 owned: a turn whose start failed has no fence, so its writes are refused', async (t) => {
  const f = fakeFront(); f.ctl.down = true;
  const sent = [];
  front.setActiveForTest(front.createFrontFence({ call: f.call, owned: true }));
  t.after(() => front.setActiveForTest(null));
  let h;
  h = harness(t, { execute: writer(sent), onPending: (card) => approve(h)(card) });
  store(h.a, CHAT, [ASKW]);
  h.state.turns.push([toolCall('synthetic_append', APPEND, 'call-1')], [say('SYNTHETIC-DONE')]);
  const events = await h.send({ message: ASKW.content });
  assert.deepEqual(sent, []);
  assert.equal(toolResults(events)[0]?.notRun, true);
});

test('#3194 owned: a write in a turn with no chat id is refused (nothing to fence it by)', async (t) => {
  const { sent, events, f } = await liveTurn(t, { owned: true, chatId: '' });
  assert.deepEqual(sent, []);
  assert.equal(f.calls.filter((c) => c.op === 'check').length, 0, 'no check can be asked without a chat');
  assert.equal(toolResults(events)[0]?.notRun, true);
});

test('#3194 owned: a read tool is not fenced (no front check)', async (t) => {
  const { f, events } = await liveTurn(t, { owned: true, tool: 'synthetic_read' });
  assert.equal(f.calls.filter((c) => c.op === 'check').length, 0);
  assert.equal(toolResults(events)[0]?.name, 'synthetic_read');
});

test('#3194 not owned (TURN_FENCE alone) and switch off: the own turn writes exactly as before, and asks nothing', async (t) => {
  for (const mode of [{ owned: false }, { owned: false, switchOff: true }]) {
    const { f, sent } = await liveTurn(t, mode);
    assert.deepEqual(sent, ['synthetic_append'], JSON.stringify(mode));
    assert.equal(f.calls.filter((c) => c.op === 'check').length, 0, JSON.stringify(mode));
  }
});

test('#3194 owned: Node keeps no fence state of its own for the turn (turn-fence.cjs stays empty)', async (t) => {
  // (an earlier case ran with the switch off, which uses turn-fence.cjs: count from here)
  const before = [turnFenceLocal.size(), turnFenceLocal.revocations()];
  await liveTurn(t, { owned: true });
  assert.deepEqual([turnFenceLocal.size(), turnFenceLocal.revocations()], before);
});
