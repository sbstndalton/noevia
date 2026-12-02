'use strict';
// Needs dav-parse.wasm: provider egress is Rust-only since #1071. Skipped without it unless DAV_PARSE_WASM_REQUIRED=1.
if (!require('node:fs').existsSync(process.env.DAV_PARSE_WASM || require('./dav-parse-wasm.cjs').DEFAULT_WASM) && process.env.DAV_PARSE_WASM_REQUIRED !== '1') {
  require('node:test').test('needs dav-parse.wasm (not built)', { skip: 'dav-parse.wasm not built' }, () => {});
  return;
}
// #3570: answer from the gate's prefetch, the stage timing line and the Searching status, inside handleChat.
// Synthetic fixtures only; the model is a scripted fake, the decision service is a fake decide(),
// and executeToolCall is a fake. No network.
const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs'), os = require('node:os'), path = require('node:path');
const { EventEmitter } = require('node:events');
const { createChatHandler } = require('./chat.cjs');
const { createToolExchange } = require('./tool-exchange.cjs');
const { createVisionProbe } = require('./vision.cjs');
const { createToolGate } = require('./tool-gate.cjs');

const fn = (name, properties = {}, required = []) => ({ type: 'function', function: { name, description: `${name} (synthetic)`, parameters: { type: 'object', properties, required } } });
const BOXES = [
  { id: 'web-search', tools: [fn('tavily_search', { query: { type: 'string' } }, ['query'])] },
  { id: 'files', tools: [fn('nc_webdav_search_files', { path: { type: 'string' } }, ['path']), fn('nc_webdav_write_file', { path: { type: 'string' } }, ['path'])] },
];
const sse = (...frames) => ({ ok: true, status: 200, body: (async function* () { for (const f of frames) yield Buffer.from(`data: ${JSON.stringify(f)}\n\n`); })() });
const text = (t) => sse({ choices: [{ delta: { content: t } }] });
const call = (name, args) => sse({ choices: [{ delta: { tool_calls: [{ index: 0, id: 'c1', function: { name, arguments: JSON.stringify(args) } }] } }] });

async function run(t, { message, replies, gate, policy = () => 'allow', execute = async () => 'SYNTHETIC RESULT', boxes = BOXES, approval = 'deny' }) {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'noevia-tool-gate-')); t.after(() => fs.rmSync(dir, { recursive: true, force: true }));
  const events = [];
  const res = new EventEmitter(); res.writeHead = () => {}; res.end = () => { res.writableEnded = true; res.emit('finish'); };
  res.write = (chunk) => { for (const line of String(chunk).split('\n')) if (line.startsWith('data:')) { try { events.push(JSON.parse(line.slice(5))); } catch { /* not json */ } } };
  const bodies = [], executed = [];
  const queue = [...replies];
  const fetch = async (url, init) => {
    if (!String(url).endsWith('/chat/completions')) return { ok: false, status: 404, json: async () => ({}), text: async () => '' };
    bodies.push(JSON.parse(init.body));
    const next = queue.shift();
    return typeof next === 'function' ? next() : next || text('fallback reply');
  };
  const { handleChat } = createChatHandler({
    modelManager: { enabled: true, health: async () => ({ ok: true, body: { all_models_loaded: [{ model_name: 'answer-model', loaded: true, recipe_options: { ctx_size: 32768 } }] } }) },
    reasoningEffort: require('./reasoning-effort.cjs'), authService: { audit() {}, diaryEnabled: () => false },
    crypto: require('node:crypto'), path, fs, fetch, HISTORY_CAP: 20, DEFAULT_PROVIDER_ID: 'default', createToolExchange,
    currentWorkspace: () => ({ userId: 'synthetic-user', dir, assetDir: () => '/synthetic-only' }),
    getProject: () => ({ id: 'fixture-project', model: 'answer-model', assets: [], toolboxes: boxes.map((b) => b.id) }),
    skillsIndexFor: () => [], getProvider: () => ({ id: 'default', baseUrl: 'http://fixture.invalid' }), providerHeaders: () => ({}), autoRoles: () => null,
    visionDescriptions: new Map(), visionProbe: createVisionProbe({ fetchImpl: fetch }),
    chatSkillRouter: { select: async () => ({ loaded: [] }) }, oauthServerIds: () => new Set(), accountReady: () => false,
    chatToolRouter: { select: async (ids) => ({ ids, routed: false }) }, DEFAULT_TOOLBOXES: [], CONNECTOR_BOXES: new Set(), connectedBoxes: () => [],
    toolPolicy: { mode: (_u, name, write) => (write ? 'ask' : policy(name)) },
    requestScope: { getStore: () => ({ authn: { user: { id: 'synthetic-user', role: 'member' } }, workspace: { userId: 'synthetic-user' } }) },
    resolveTools: (project, _model, blocked) => ({ tools: boxes.filter((b) => project.toolboxes.includes(b.id)).flatMap((b) => b.tools).filter((x) => !blocked(x.function.name)), dropped: [] }),
    isWriteTool: (name) => name === 'nc_webdav_write_file',
    rag: { filesContext: async () => null }, prefill: { recordSample() {} }, reduceToolResult: (r) => ({ text: String(r) }), diaryExtras: require('./diary-extras.cjs'),
    DIARY_BASE: 'http://fixture.invalid', TOOL_RESULT_CAP: 8000, json: () => {}, saveChats() {}, endpointApproved: () => true, diaryHeaders: () => ({}),
    lastLoadedModel: () => null, classifyFastOrSmart: async () => 'fast', servedCatalogue: async () => [], modelsInstalled: async () => [], missingRoles: () => [], staleRolesError: () => null,
    allToolboxes: () => boxes, grantContext: async raw => require('../tests/server/chat-grant-fixture.cjs').context(raw, { holder: { kind: 'absent' } }), chatWideApproved: () => false, awaitApproval: async () => approval, recordUsage() {}, recordToolUse() {},
    executeToolCall: async (_p, name, args, _allowed, _signal, outcome) => { executed.push({ name, args: JSON.parse(args) }); return execute(name, outcome); },
    ...(gate === undefined ? {} : { toolGate: gate }),
  });
  await handleChat({}, res, { projectId: 'fixture-project', chatId: 'fixture-chat', message });
  return { bodies, executed, events, dir };
}

function fakeGate({ enabled = true, decide = async () => ({ selected: 'none', scores: { none: 1 }, source: 'configured' }) } = {}) {
  const logs = [];
  const gate = createToolGate({ enabled: () => enabled, decide, isWriteTool: (n) => n === 'nc_webdav_write_file', log: (e) => logs.push(e) });
  return { gate, logs };
}


const SEARCH_ONLY = [BOXES[0]];
const WITH_WRITE = [BOXES[0], { id: 'files', tools: [fn('nc_webdav_write_file', { path: { type: 'string' } }, ['path'])] }];
const ASK = 'Can you search for the latest synthetic widget news?';
const toolNames = (body) => (body.tools || []).map((x) => x.function.name);

function withLog(t) {
  const lines = [];
  t.mock.method(console, 'log', (...a) => { lines.push(a.join(' ')); });
  return lines;
}
function withFlag(t, value) {
  const was = process.env.NOEVIA_ANSWER_FROM_PREFETCH;
  if (value === undefined) delete process.env.NOEVIA_ANSWER_FROM_PREFETCH; else process.env.NOEVIA_ANSWER_FROM_PREFETCH = value;
  t.after(() => { if (was === undefined) delete process.env.NOEVIA_ANSWER_FROM_PREFETCH; else process.env.NOEVIA_ANSWER_FROM_PREFETCH = was; });
}

test('a usable search prefetch with no write tool: one model request, no tools, the call it writes anyway is not run', async (t) => {
  withFlag(t, undefined); const lines = withLog(t);
  const { gate } = fakeGate();
  const r = await run(t, { message: ASK, gate, boxes: SEARCH_ONLY, replies: [call('tavily_search', { query: 'more' }), text('never asked')] });
  assert.equal(r.bodies.length, 1, 'no extra model round');
  assert.equal('tools' in r.bodies[0], false, 'no tools offered');
  assert.equal(r.executed.length, 1, 'only the prefetch ran');
  assert.ok(lines.some((l) => /^\[stages\] .*rounds\.skipped=3\b/.test(l)), lines.join('\n'));
});

test('an empty search prefetch gets ONE model-chosen tool round, then the answer', async (t) => {
  withFlag(t, undefined); const lines = withLog(t);
  const { gate } = fakeGate();
  let n = 0;
  const r = await run(t, { message: ASK, gate, boxes: SEARCH_ONLY, execute: async () => (n++ === 0 ? '' : 'SYNTHETIC RESULT'),
    replies: [call('tavily_search', { query: 'again' }), call('tavily_search', { query: 'a third' }), text('the answer')] });
  assert.equal(r.bodies.length, 2, 'a tool round, then the answer');
  assert.ok(toolNames(r.bodies[0]).includes('tavily_search'));
  assert.equal('tools' in r.bodies[1], false, 'the answer is asked for with no tools');
  assert.equal(r.executed.length, 2);
  assert.ok(lines.some((l) => /rounds\.skipped=2\b/.test(l)));
});

test('an errored search prefetch gets ONE extra round (the tool is required once), then the answer', async (t) => {
  withFlag(t, undefined);
  const { gate } = fakeGate();
  let n = 0;
  const r = await run(t, { message: ASK, gate, boxes: SEARCH_ONLY, execute: async (_n, outcome) => { if (n++ === 0) { outcome.failed = true; return 'ERROR: synthetic outage'; } return 'SYNTHETIC RESULT'; },
    replies: [call('tavily_search', { query: 'again' }), call('tavily_search', { query: 'a third' }), text('the answer')] });
  assert.deepEqual(r.bodies[0].tool_choice, { type: 'function', function: { name: 'tavily_search' } });
  assert.equal(r.bodies.length, 2, 'the required round, then the answer');
  assert.equal('tools' in r.bodies[1], false);
});

test('flag off (NOEVIA_ANSWER_FROM_PREFETCH=0, off, false): today\'s rounds, tools offered every round', async (t) => {
  for (const value of ['0', 'off', 'FALSE']) {
    withFlag(t, value);
    const { gate } = fakeGate();
    const usable = await run(t, { message: ASK, gate, boxes: SEARCH_ONLY, replies: [call('tavily_search', { query: 'more' }), text('answer')] });
    assert.equal(usable.bodies.length, 2, value);
    assert.ok(toolNames(usable.bodies[1]).includes('tavily_search'), `${value}: tools offered in round 2`);
    let n = 0;
    const empty = await run(t, { message: ASK, gate: fakeGate().gate, boxes: SEARCH_ONLY, execute: async () => (n++ === 0 ? '' : 'SYNTHETIC RESULT'),
      replies: [call('tavily_search', { query: 'again' }), call('tavily_search', { query: 'third' }), text('answer')] });
    assert.equal(empty.bodies.length, 3, `${value}: up to three rounds again`);
  }
});

test('read then act: a usable search prefetch on a turn with a write tool keeps the action round and the write runs', async (t) => {
  withFlag(t, undefined); const lines = withLog(t);
  const { gate } = fakeGate();
  const r = await run(t, { message: ASK, gate, boxes: WITH_WRITE, approval: 'approve',
    replies: [call('nc_webdav_write_file', { path: '/Synthetic/note.txt' }), text('saved')] });
  const first = toolNames(r.bodies[0]);
  assert.ok(first.includes('nc_webdav_write_file'), `the write tool is still offered: ${first}`);
  assert.equal(first.includes('tavily_search'), false, 'the search tool is gone after the prefetch');
  assert.ok(r.executed.some((e) => e.name === 'nc_webdav_write_file'), 'the write ran');
  assert.ok(lines.some((l) => /rounds\.skipped=1\b/.test(l) && !/rounds\.skipped=3/.test(l)), 'logs what was really skipped: ' + lines.join('\n'));
});

test('the Searching status is sent before the prefetch, and the stage line carries names and milliseconds only', async (t) => {
  withFlag(t, undefined); const lines = withLog(t);
  const { gate } = fakeGate();
  const r = await run(t, { message: ASK, gate, boxes: SEARCH_ONLY, replies: [text('the SECRETWORD answer')] });
  const at = (pred) => r.events.findIndex(pred);
  const searching = at((e) => e.type === 'status' && e.id === 'searching');
  assert.ok(searching >= 0 && searching < at((e) => e.type === 'tool' && e.name === 'tavily_search'), 'before the prefetch\'s tool event');
  assert.equal(r.events[searching].text, 'Searching…');
  const stage = lines.filter((l) => l.startsWith('[stages]'));
  assert.equal(stage.length, 1, 'one line per reply');
  for (const part of ['prepare=', 'prefetch=', 'round0=']) assert.ok(stage[0].includes(part), `${part} in ${stage[0]}`);
  assert.match(stage[0], /^\[stages\]( [\w.]+=\d+)+$/, 'names and whole milliseconds only');
});

test('answer-from-prefetch plan: scope, writes, flag', () => {
  const a = require('./answer-from-prefetch.cjs');
  const usable = { prefetched: true, empty: false, writesOffered: false, env: {} };
  assert.deepEqual(a.plan({ tool: 'tavily_search', ...usable }), { finalPass: true, toolRounds: 3, dropSearchTools: false, skipped: 3 });
  assert.deepEqual(a.plan({ tool: 'tavily_extract', ...usable, writesOffered: true }), { finalPass: false, toolRounds: 2, dropSearchTools: true, skipped: 1 });
  assert.equal(a.plan({ tool: 'drive_read_file', ...usable }).skipped, 0, 'a file read is not shortcut');
  assert.deepEqual(a.plan({ tool: 'tavily_search', prefetched: true, empty: true, writesOffered: false, env: {} }), { finalPass: false, toolRounds: 1, dropSearchTools: false, skipped: 2 });
  assert.equal(a.plan({ tool: 'tavily_search', prefetched: false, empty: false, writesOffered: true, env: {} }).skipped, 0, 'an errored search with writes offered keeps its rounds');
  for (const v of ['0', 'off', 'false', ' OFF ']) assert.equal(a.plan({ tool: 'tavily_search', ...usable, env: { NOEVIA_ANSWER_FROM_PREFETCH: v } }).skipped, 0, v);
  assert.equal(a.enabled({}), true); assert.equal(a.enabled({ NOEVIA_ANSWER_FROM_PREFETCH: '1' }), true);
});

test('stage timing line: names and whole milliseconds, nothing when nothing was timed', () => {
  const s = require('./stage-timing.cjs').createStages();
  assert.equal(s.line(), null);
  s.add('prepare', 812.4); s.add('round0.first', 0); s.add('tool.web_search', 6400.6); s.add('round1', -5); s.add('first', NaN);
  assert.equal(s.line(), '[stages] prepare=812 round0.first=0 tool.web_search=6401 round1=0 first=0');
});
