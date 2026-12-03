#!/usr/bin/env node
'use strict';
// Recorded external-row and cloud-route chat turns for crates/chat-turn (#844 PR-B): the contract the native
// executor's egress gate and cloud hold are replayed against (tests/native_turns.rs `egress_*`).
//
//   NOEVIA_CORE_CHECKOUT=<noevia-core checkout at tests/oracle-core-egress.ref> DAV_PARSE_WASM=<its pinned wasm> \
//     node crates/chat-turn/tests/record_egress_turns.cjs > crates/chat-turn/tests/fixtures/node-egress-turns.v1.json
//   ... node crates/chat-turn/tests/record_egress_turns.cjs --check crates/chat-turn/tests/fixtures/node-egress-turns.v1.json
//
// The core pin: tests/oracle-core-egress.ref. Every turn runs one POST /api/chat through noevia-core's own server/chat.cjs exactly as record_turns.cjs runs it:
// this script takes record_turns.cjs's harness (everything before its case list) as it is, with six edits, each
// asserted to occur once:
//   getProvider     the case's provider rows (an external row, a cloud route's row, the default row);
//   getStorage      the account's storage connection (synthetic, no secret), as authService answers it;
//   routingModes    the routing-modes seams (enabled, settings, sensitivity, log ...), stubbed as record_modes.cjs does;
//   mcpBoxes/Tools  the QA catalogue below (a private Diary-named box, a storage box, the public boxes);
//   capabilities    the front's caps for the hand-off: `providers` and `egress-gate-v1` (and `routed-local`).
// Only the edges are stubs; provider-egress.cjs, tools-mode.cjs and routing-modes.cjs run for real, with the pinned
// dav-parse.wasm.
//
// The hand-off of these turns needs core's PR-C (rust-chat-native.cjs `egressRow`, and the `egress` frame fields),
// which is not at the pin. Until it is, this script installs a stand-in for exactly that change, in memory and
// recorded in the fixture (`standIn`): rust-chat-native.cjs lifts an external row or a cloud route's row for a front
// naming both `providers` and `egress-gate-v1` (never a machine, never the sign-in row), and chat.cjs puts the
// `egress` facts in the frame (routeCloud, hybridUngranted, privateStripped, and its own isPrivateTool/isPublicTool
// over allToolboxes()). Node's own turn (`events`, `requests`, `bridge` ...) is recorded without a hand-off, so the
// stand-in cannot change it. Re-record at PR-C's pin; never hand-edit the fixture.
//
// Each case also records `egress`: what the front builds its gate from at the cut (the runtime catalogue
// allToolboxes() as ids and tool names, provider-egress.cjs providerProjection of the row and storageProjection of the
// account's connection) and chat.cjs's own classification of every catalogue name (#887 R1 replay).
// Everything is synthetic and QA-named; no host is real and nothing touches the network.

const fs = require('node:fs');
const path = require('node:path');
const crypto = require('node:crypto');
const Module = require('node:module');

const HARNESS = path.join(__dirname, 'record_turns.cjs');
const harnessText = fs.readFileSync(HARNESS, 'utf8');
const cut = harnessText.indexOf('\nconst CASES = [');
if (cut < 0 || harnessText.indexOf('\nconst CASES = [', cut + 1) >= 0) throw new Error('record_turns.cjs: no single case list');
let harness = harnessText.slice(0, cut + 1);
// Its shebang goes: the hash constant is put ahead of the harness.
harness = harness.replace(/^#![^\n]*\n/, '');
const EDITS = [
  ["      getProvider: () => ({ id: 'default', baseUrl: ENGINE, label: 'QA engine' }),",
    '      getProvider: (id) => qaProvider(c, id),'],
  ["diaryEnabled: () => c.diaryEnabled === true },",
    'diaryEnabled: () => c.diaryEnabled === true, getStorage: () => qaStorage(c) },'],
  ['      multimodalEnabled: () => c.imageHits !== undefined,',
    '      ...(c.routing ? { routingModes: qaRoutingModes(c, stub) } : {}),\n      multimodalEnabled: () => c.imageHits !== undefined,'],
  ['mcpBoxes: () => (c.docs ? [QA_DOCS_BOX]', 'mcpBoxes: () => (c.egress ? QA_EGRESS_BOXES : c.docs ? [QA_DOCS_BOX]'],
  ['mcpTools: () => (c.docs ? QA_DOCS_TOOLS', 'mcpTools: () => (c.egress ? QA_EGRESS_TOOLS : c.docs ? QA_DOCS_TOOLS'],
  ["'deleted', 'diary', 'diary-journal'])", "'deleted', 'diary', 'diary-journal', ...(c.caps || [])])"],
  // The stand-in is installed before chat.cjs loads (it requires rust-chat-native.cjs).
  ["const { createChatHandler } = require(path.join(server, 'chat.cjs'));",
    "installStandIn(server);\nconst { createChatHandler } = require(path.join(server, 'chat.cjs'));"],
];
for (const [from, to] of EDITS) {
  const n = harness.split(from).length - 1;
  if (n !== 1) throw new Error(`record_turns.cjs holds ${n} of ${JSON.stringify(from)}`);
  harness = harness.replace(from, () => to);
}

const body = String.raw`
// ── The PR-C stand-in (see the header) ──────────────────────────────────────────────────────
// A function (hoisted): installStandIn runs from the harness, before this part of the module is evaluated.
function standIn() { return {
  'server/rust-chat-native.cjs': [
    ['const frontRow = (t) => plainProviderRow(t) || signinRow(t);',
      "function egressRow(t) {\n  return !!t && t.providers === true && t.egressGate === true && t.providerId !== t.defaultProviderId\n    && !t.machine && !t.chatgpt && (t.routeTarget ? t.routeCloud === true : t.external === true);\n}\nconst frontRow = (t) => plainProviderRow(t) || signinRow(t) || egressRow(t);"],
    ["    routeNote: t.routeNote || '', templateGate: t.templateGate === true,",
      "    ...(t.egress && typeof t.egress === 'object' ? { egress: t.egress } : {}),\n    routeNote: t.routeNote || '', templateGate: t.templateGate === true,"],
    ['frontRow, SIGNIN_CAP,', 'frontRow, egressRow, SIGNIN_CAP,'],
  ],
  'server/chat.cjs': [
    ["          providers: handoffCaps.has('providers'),\n",
      "          providers: handoffCaps.has('providers'),\n          egressGate: handoffCaps.has('egress-gate-v1'), routeCloud: routeTarget?.route === 'cloud' && !!routeTarget.row,\n"],
    ['        frame = native.preparedTurn({\n',
      "        frame = native.preparedTurn({\n          egress: native.egressRow(refusalInput) ? (() => {\n            const names = [...new Set(allToolboxes().flatMap((b) => (b.tools || []).map((t) => t?.function?.name)).filter((n) => typeof n === 'string'))];\n            return { routeCloud: routeTarget?.route === 'cloud', hybridUngranted: cloudUngranted(), privateStripped: privateStripped === true,\n              privateTools: names.filter((n) => isPrivateTool(n)), publicTools: names.filter((n) => isPublicTool(n)) };\n          })() : undefined,\n"],
    // What the front builds its gate from (recorded beside the frame; Node's own turn never reaches this line).
    ['        frame = native.preparedTurn({\n',
      "        if (globalThis.__qaEgressSeen) globalThis.__qaEgressSeen({ catalogue: allToolboxes().map((b) => ({ id: b.id, tools: (b.tools || []).map((t) => t?.function?.name).filter((n) => typeof n === 'string') })),\n          classified: Object.fromEntries([...new Set(allToolboxes().flatMap((b) => (b.tools || []).map((t) => t?.function?.name)).filter((n) => typeof n === 'string'))].map((n) => [n, { private: isPrivateTool(n), public: isPublicTool(n) }])),\n          provider: require('./provider-egress.cjs').providerProjection(provider), storage: require('./provider-egress.cjs').storageProjection(authService.getStorage(chatUser?.id)) });\n        frame = native.preparedTurn({\n"],
  ],
}; }
function installStandIn(serverDir) {
  const Module = require('node:module');
  for (const [rel, edits] of Object.entries(standIn())) {
    const file = path.join(serverDir, '..', rel);
    if (require.cache[file]) throw new Error(rel + ' was loaded before the stand-in');
    let src = fs.readFileSync(file, 'utf8');
    for (const [from, to] of edits) {
      const n = src.split(from).length - 1;
      if (n !== 1) throw new Error(rel + ' holds ' + n + ' of ' + JSON.stringify(from));
      src = src.replace(from, () => to);
    }
    const m = new Module(file, module);
    m.filename = file;
    m.paths = Module._nodeModulePaths(path.dirname(file));
    m._compile(src, file);
    m.loaded = true;
    require.cache[file] = m;
  }
}

// ── The edges ───────────────────────────────────────────────────────────────────────────────
const QA_ROWS = {
  default: { id: 'default', baseUrl: ENGINE, label: 'QA engine' },
  'qa-external': { id: 'qa-external', label: 'QA External', baseUrl: 'https://qa-external.invalid/v1', external: true },
  'qa-cloud': { id: 'qa-cloud', label: 'QA Cloud', baseUrl: 'https://qa-cloud.invalid/v1', shared: true },
};
const qaProvider = (c, id) => structuredClone(QA_ROWS[id] || QA_ROWS.default);
// The account's storage connection (authService.getStorage, no secret): a Nextcloud with its Diary folder.
const QA_STORAGE = { kind: 'nextcloud', baseUrl: 'https://qa-files.invalid/remote.php/dav/files/qa-user', bucket: '', region: 'us-east-1',
  username: 'qa-user', corpusRoot: 'Cowork/Diary', secretConfigured: true, secretNeedsReauth: false };
const qaStorage = (c) => structuredClone(c.storage === undefined ? QA_STORAGE : c.storage);
const QA_CLOUD = { providerId: 'qa-cloud', fast: 'qa-cloud-fast', smart: 'qa-cloud-smart', code: '' };
// routing-modes seams (index.cjs routingModes), as record_modes.cjs stubs them: every answer is logged as a stub.
function qaRoutingModes(c, stub) {
  const r = c.routing;
  return {
    enabled: () => true,
    settings: () => structuredClone({ mode: r.mode, whenSensitive: r.whenSensitive || 'ask', cloud: QA_CLOUD }),
    sensitivity: async () => structuredClone(r.verdict || { flagged: false, flag: null }),
    awaitChoice: async () => ({ choice: 'aborted' }),
    setChatFlags: () => {},
    log: (entry) => { stub('routingLog', { answer: structuredClone(entry) }); },
  };
}
const EGRESS_TOOL = (name, properties) => ({ type: 'function', function: { name, description: 'QA ' + name + ': a synthetic tool.',
  parameters: { type: 'object', properties, required: Object.keys(properties) } } });
// The runtime catalogue's extra boxes (MCP discovery): a private box offering a Diary-named read, a storage box, the
// three cloud-safe public boxes, and one name offered by a private and a public box (never public).
const QA_EGRESS_BOXES = [
  { id: 'qa-notes', label: 'QA notes', source: 'mcp', server: 'qa-notes-server', reads: ['diary_search', 'qa_notes_search', 'qa_shared_lookup'],
    tools: [EGRESS_TOOL('diary_search', { query: { type: 'string' } }), EGRESS_TOOL('qa_notes_search', { query: { type: 'string' } }),
      EGRESS_TOOL('qa_shared_lookup', { term: { type: 'string' } })] },
  { id: 'qa-nextcloud', label: 'QA Nextcloud', source: 'mcp', server: 'qa-nc-server', reads: ['nc_webdav_read_file', 'nc_webdav_search'],
    tools: [EGRESS_TOOL('nc_webdav_read_file', { path: { type: 'string' } }), EGRESS_TOOL('nc_webdav_search', { query: { type: 'string' }, path: { type: 'string' } })] },
  { id: 'web-search', label: 'QA web search', source: 'mcp', server: 'qa-web-server', reads: ['web_search', 'qa_shared_lookup'],
    tools: [EGRESS_TOOL('web_search', { query: { type: 'string' } }), EGRESS_TOOL('qa_shared_lookup', { term: { type: 'string' } })] },
  { id: 'offline-wikipedia', label: 'QA wiki', source: 'mcp', server: 'qa-wiki-server', reads: ['wiki_search'],
    tools: [EGRESS_TOOL('wiki_search', { query: { type: 'string' } })] },
  { id: 'web-crawl', label: 'QA crawl', source: 'mcp', server: 'qa-crawl-server', reads: ['web_crawl'],
    tools: [EGRESS_TOOL('web_crawl', { url: { type: 'string' } })] },
];
const QA_EGRESS_TOOLS = new Map(QA_EGRESS_BOXES.flatMap((b) => b.tools.map((t) => [t.function.name, { readOnly: true, serverId: b.server }]))
  .filter(([name], k, all) => all.findIndex(([n]) => n === name) === k));

// ── The turns ───────────────────────────────────────────────────────────────────────────────
const EGRESS_CAPS = ['providers', 'egress-gate-v1'];
const EXTERNAL = (extra = {}) => ({ id: 'qa-project', name: 'QA Project', model: 'qa-external-model', routing: 'manual', provider: 'qa-external',
  toolboxes: ['core', 'qa-notes', 'qa-nextcloud'], files: [], ...extra });
const AUTO = (extra = {}) => ({ id: 'qa-project', name: 'QA Project', model: MODEL, routing: 'auto', toolboxes: ['core', 'qa-notes', 'qa-nextcloud', 'web-search'], files: [], ...extra });
const IBAN_TEXT = 'QA account for the transfer: DE89 3704 0044 0532 0130 00 (synthetic).';
const CASES = [
  { name: 'egress_external_diary_search', about: '1. An external row; the model calls diary_search (offered by a non-Diary box): refused E1 before the policy, audited external-provider-diary, not run; the next round answers.',
    egress: true, caps: EGRESS_CAPS, project: EXTERNAL(),
    rounds: [{ frames: [toolCall('diary_search', '{"query":"QA mood"}'), finish('tool_calls')] }, answer('I cannot read the Diary from here.')] },
  { name: 'egress_external_webdav_into_diary', about: '2. An external row; nc_webdav_read_file into the Diary folder: refused (the path is in the Diary folder), not run.',
    egress: true, caps: EGRESS_CAPS, project: EXTERNAL(),
    rounds: [{ frames: [toolCall('nc_webdav_read_file', '{"path":"Cowork/Diary/2026-11-13.md"}'), finish('tool_calls')] }, answer('That folder is closed to this model.')] },
  { name: 'egress_cloud_granted_iban_held_then_refused', about: '3. A granted cloud route; one round calls qa_notes_search (its result holds an IBAN: held) and diary_search (refused E1, still through the gate): no further request, paused sensitive-tool-result.',
    egress: true, caps: EGRESS_CAPS, project: AUTO(), auto: 'fast', routing: { mode: 'cloud' }, toolResults: { qa_notes_search: IBAN_TEXT },
    rounds: [{ frames: [toolCall('qa_notes_search', '{"query":"QA bank"}'), toolCall('diary_search', '{"query":"QA"}', 'qa-call-2', 1), finish('tool_calls')] }] },
  { name: 'egress_cloud_granted_diary_held', about: '4. A granted cloud route; a diary_* call: refused E1 (the row is external) and its result held by name: paused, one request only.',
    egress: true, caps: EGRESS_CAPS, project: AUTO(), auto: 'fast', routing: { mode: 'cloud' },
    rounds: [{ frames: [toolCall('diary_search', '{"query":"QA"}'), finish('tool_calls')] }] },
  { name: 'egress_cloud_ungranted_read_project_file', about: '5. An ungranted hybrid cloud route on a project with files: the private boxes and the project reader are taken off; the model calls read_project_file anyway.',
    egress: true, caps: EGRESS_CAPS, project: AUTO({ files: [{ name: 'qa-notes.txt', content: 'QA notes.' }] }), auto: 'fast', routing: { mode: 'hybrid' },
    rounds: [{ frames: [toolCall('read_project_file', '{"name":"qa-notes.txt"}'), finish('tool_calls')] }, answer('Switch to a local model for your files.')] },
  { name: 'egress_cloud_ungranted_private_stripped', about: '6. An ungranted hybrid cloud route whose project carries private boxes: they are taken off and the rounds carry the private-tools note.',
    egress: true, caps: EGRESS_CAPS, project: AUTO(), auto: 'fast', routing: { mode: 'hybrid' },
    rounds: [answer('From what I was given: nothing private.')] },
  { name: 'egress_cloud_prefetch_held', about: '7. A granted cloud route whose tool gate prefetches qa_notes_search: the result holds an IBAN, so it is not handed on and no model round starts; paused.',
    egress: true, caps: EGRESS_CAPS, project: AUTO(), auto: 'fast', routing: { mode: 'cloud' }, toolResults: { qa_notes_search: IBAN_TEXT },
    gate: { tool: 'qa_notes_search', mode: 'prefetch', args: { query: 'QA bank' } }, rounds: [] },
  { name: 'egress_cloud_first_reply_no_title', about: '8. A granted cloud route, titles wired, the chat\'s first reply: no title is asked for (off-box).',
    egress: true, caps: EGRESS_CAPS, project: AUTO(), auto: 'fast', routing: { mode: 'cloud' }, titles: { autoNamed: true },
    rounds: [answer('A cloud answer.')] },
  { name: 'egress_local_route_unchanged', about: '9. A hybrid route kept local (sensitive, whenSensitive local): a default-row turn with no egress facts, as before.',
    egress: true, caps: [...EGRESS_CAPS, 'routed-local'], project: AUTO(), auto: 'fast', routing: { mode: 'hybrid', whenSensitive: 'local', verdict: { flagged: true, flag: 'router' } },
    rounds: [{ frames: [toolCall('qa_notes_search', '{"query":"QA"}'), finish('tool_calls')] }, answer('Answered locally.')] },
];

const EXTRA_SOURCES = ['server/provider-egress.cjs', 'server/tools-mode.cjs', 'server/routing-modes.cjs'];
(async () => {
  for (const rel of EXTRA_SOURCES) SOURCES[rel] = crypto.createHash('sha256').update(fs.readFileSync(path.join(core, rel))).digest('hex');
  const cases = [];
  for (const c of CASES.filter((x) => !process.env.RECORD_ONLY || x.name === process.env.RECORD_ONLY)) {
    const turn = await runTurn(c);
    let seen = null;
    globalThis.__qaEgressSeen = (e) => { seen = e; };
    turn.handoff = await runTurn(c, { handoff: true });
    globalThis.__qaEgressSeen = null;
    turn.egress = turn.handoff.prepared?.egress ? seen : null;
    process.stderr.write(c.name + ': ' + (turn.handoff.refused || (turn.handoff.prepared ? 'prepared' : 'no frame')) + (turn.egress ? ' (egress)' : '') + '\n');
    turn.input.egressCase = { caps: c.caps, routing: c.routing || null, storage: qaStorage(c), toolResults: c.toolResults || null };
    cases.push(turn);
  }
  const tools = {};
  for (const c of cases) for (const r of c.requests) {
    if (!Array.isArray(r.body?.tools)) continue;
    const key = crypto.createHash('sha256').update(JSON.stringify(r.body.tools)).digest('hex').slice(0, 16);
    tools[key] = r.body.tools;
    r.body.tools = { $tools: key };
  }
  const fixture = {
    version: 1,
    generator: 'crates/chat-turn/tests/record_egress_turns.cjs (noevia-core server/chat.cjs handleChat, record_turns.cjs harness)',
    fixedNow: new RealDate(FIXED_NOW).toISOString(),
    sources: SOURCES,
    harness: HARNESS_SHA256,
    standIn: standIn(),
    tools,
    cases,
  };
  const text = JSON.stringify(fixture, null, 1) + '\n';
  const check = process.argv.indexOf('--check');
  if (check > 0) {
    if (fs.readFileSync(process.argv[check + 1], 'utf8') !== text) {
      process.stderr.write('the recording differs from the committed fixture: record it again\n');
      process.exit(1);
    }
    process.stderr.write('ok: ' + cases.length + ' turns recorded as committed\n');
  } else process.stdout.write(text);
  setImmediate(() => process.exit(0));
})().catch((error) => { process.stderr.write(String(error?.stack || error) + '\n'); process.exit(1); });
`;

const HARNESS_SHA256 = crypto.createHash('sha256').update(harnessText).digest('hex');
const file = path.join(__dirname, 'record_egress_turns.generated.cjs');
const m = new Module(file, module);
m.filename = file;
m.paths = Module._nodeModulePaths(__dirname);
m._compile('const HARNESS_SHA256 = ' + JSON.stringify(HARNESS_SHA256) + ';\n' + harness + body, file);
