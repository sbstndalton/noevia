#!/usr/bin/env node
'use strict';
// Recorded per-call tool egress gate and cloud hold for crates/chat-egress (#844 PR-A): the contract src/lib.rs is
// replayed against.
//
//   NOEVIA_CORE_CHECKOUT=<noevia-core checkout at tests/oracle-core.ref> DAV_PARSE_WASM=<dav-parse.wasm the checkout's
//   server/dav-parse.lock pins> DAV_PARSE_WASM_REQUIRED=1 \
//     node crates/chat-egress/tests/record_egress_gate.cjs > crates/chat-egress/tests/fixtures/node-egress-gate.v1.json
//   ... node crates/chat-egress/tests/record_egress_gate.cjs --check crates/chat-egress/tests/fixtures/node-egress-gate.v1.json
//     records again and fails unless the result is byte-identical to the committed file.
//
// chat.cjs's own lines are cut out of the pinned file (each found exactly once) and run as they are:
//   provider       `let provider = routeTarget?.row ? { ...routeTarget.row, external: true } : getProvider(...)`
//   hold           `cloudHold` / `holdForCloud` (#779 F2, #1592)
//   egress         `egressToolRefusal` (#1646 P1 backstop, then provider-egress.cjs evaluateToolCall)
//   classify       `cloudUngranted`, `isPrivateTool`, `isPublicTool`
//   note           the ungranted-cloud private-tools system note (`privateStripped`)
// with the real provider-egress.cjs (its rules are noevia-rs's provider-egress crate in dav-parse.wasm, which must
// load: a fault would record the fallback text instead) and tools-mode.cjs / routing-modes.cjs. The edges are stubs:
// getProvider (the turn's own row), authService.getStorage (the account's storage connection), allToolboxes() (a
// synthetic QA catalogue), routingModes.log and console. Every input is synthetic and QA-named.
//
// What a case records:
//   gate     provider × route × tool call × storage: Node's refusal text (or null) and isPrivateTool/isPublicTool;
//            `known` is whether the catalogue offers the name (the frame's knownTools). A case where the name is
//            unknown to the catalogue and not private on an ungranted cloud route is marked
//            `difference: "unknown-tool-ungranted-cloud"`: Node lets it through (unknown is not private), Rust
//            refuses it with the P1 text (Overseer decision 2, 2026-12-03). Node's answer is recorded as it is.
//   hold     a turn's tool results in order through holdForCloud: held or not, the log entries and console lines
//   note     whether the private-tools note is added, per route and privateStripped
// Each source file's sha256 is recorded, and the wasm's, so a changed Node file needs a fresh recording. Node's
// console output goes to stderr; stdout is the fixture.

const crypto = require('node:crypto');
const fs = require('node:fs');
const path = require('node:path');

const checkout = process.env.NOEVIA_CORE_CHECKOUT;
if (!checkout) {
  process.stderr.write('Set NOEVIA_CORE_CHECKOUT to a noevia-core checkout.\n');
  process.exit(2);
}
if (!process.env.DAV_PARSE_WASM) {
  process.stderr.write('Set DAV_PARSE_WASM to the dav-parse.wasm the checkout pins (server/dav-parse.lock).\n');
  process.exit(2);
}
const root = path.resolve(checkout);
for (const k of ['log', 'info', 'warn', 'error', 'debug']) console[k] = (...a) => process.stderr.write(`${a.map(String).join(' ')}\n`);
const READ_FILES = ['server/chat.cjs', 'server/dav-parse.lock'];
const sha = (f) => crypto.createHash('sha256').update(fs.readFileSync(path.join(root, f))).digest('hex');
function sourcesRead() {
  const server = `${path.join(root, 'server')}${path.sep}`;
  const loaded = Object.keys(require.cache).filter((k) => k.startsWith(server)).map((k) => path.relative(root, k).split(path.sep).join('/'));
  if (loaded.some((k) => k.includes('node_modules/'))) throw new Error('a module from node_modules was loaded');
  return Object.fromEntries([...new Set([...READ_FILES, ...loaded])].sort().map((f) => [f, sha(f)]));
}
const serverRequire = (f) => require(path.join(root, 'server', f));
const egress = serverRequire('provider-egress.cjs');
const toolModes = serverRequire('tools-mode.cjs');
// The wasm must answer: a fault would record provider-egress.cjs's fallback text, not the crate's rules.
const davParse = serverRequire('dav-parse-wasm.cjs');
davParse.providerEgressExternal({ kind: null, external: false, baseUrl: 'http://127.0.0.1/', label: '' });
const wasmSha = crypto.createHash('sha256').update(fs.readFileSync(process.env.DAV_PARSE_WASM)).digest('hex');

// ── chat.cjs's lines ────────────────────────────────────────────────────────────────────────
const chatText = fs.readFileSync(path.join(root, 'server/chat.cjs'), 'utf8');
const once = (needle) => {
  const at = chatText.indexOf(needle);
  if (at < 0 || chatText.indexOf(needle, at + 1) >= 0) throw new Error(`chat.cjs holds ${JSON.stringify(needle.slice(0, 60))} ${at < 0 ? 'nowhere' : 'twice'}`);
  return at;
};
const blocks = {};
const cut = (key, start, end) => {
  const from = once(start);
  const to = chatText.indexOf(end, from) + end.length;
  if (to < end.length) throw new Error(`${key}: no end`);
  const text = chatText.slice(from, to);
  blocks[key] = { lines: [chatText.slice(0, from).split('\n').length, chatText.slice(0, to).split('\n').length - 1],
    sha256: crypto.createHash('sha256').update(text).digest('hex') };
  return text;
};
const HOLD = cut('hold', '    let cloudHold = null;\n    const holdForCloud = (name, text) => {\n', '      return true;\n    };\n');
const PROVIDER = cut('provider', '    let provider = routeTarget?.row ? { ...routeTarget.row, external: true } : ', ';\n');
const EGRESS = cut('egress', '    const egressToolRefusal = (userId, name, rawArgs) => (cloudUngranted() && isPrivateTool(name)\n',
  ' authService.getStorage(userId) : null }));\n');
const CLASSIFY = cut('classify', '    const cloudUngranted = () => routeTarget?.route === \'cloud\' && routeTarget.hybridUngranted === true;\n',
  '    const isPublicTool = (name) => toolModes.isPublicToolName(name, allToolboxes());\n');
const NOTE = cut('note', '    if (cloudUngranted() && privateStripped) roundMessages = withSystemNote(roundMessages, ', ');\n');
// Where the turn asks them, checked to be there: the round's gate, the pre-run gate, the two hold sites.
for (const use of ['            const refusedForEgress = egressToolRefusal(chatUser?.id || userId, tc.name, tc.args);\n',
  '      if (egressToolRefusal(chatUser?.id || userId, tool, JSON.stringify(args))) return null;\n',
  '      if (holdForCloud(call.name, result)) return null;\n', '          holdForCloud(tc.name, result);\n']) once(use);

const makeTurn = new Function('routeTarget', 'getProvider', 'wantsAuto', 'projectProvider', 'DEFAULT_PROVIDER_ID', 'egress', 'authService',
  'allToolboxes', 'toolModes', 'routingModes', 'require', 'console', 'privateStripped', 'withSystemNote',
  `${PROVIDER}${CLASSIFY}${EGRESS}${HOLD}let roundMessages = [];\n${NOTE}`
  + 'return { provider, egressToolRefusal, isPrivateTool, isPublicTool, holdForCloud, held: () => cloudHold, roundMessages };');

const viaJson = (v) => (v === undefined ? undefined : JSON.parse(JSON.stringify(v)));
const tool = (name) => ({ type: 'function', function: { name, description: 'QA', parameters: { type: 'object', properties: {} } } });
const BOXES = [
  { id: 'core', tools: [tool('read_project_file'), tool('list_files')] },
  { id: 'web-search', tools: [tool('web_search'), tool('web_fetch')] },
  { id: 'offline-wikipedia', tools: [tool('wikipedia_search')] },
  { id: 'web-crawl', tools: [tool('crawl_page')] },
  { id: 'nextcloud', tools: [tool('nc_webdav_read_file'), tool('nc_webdav_search_files'), tool('nc_webdav_list_directory')] },
  { id: 'google-drive', tools: [tool('gdrive_search')] },
  { id: 'mcp-qa', tools: [tool('mcp_qa_lookup')] },
  { id: 'diary', tools: [tool('diary_search')] },
];
const known = new Set(BOXES.flatMap((b) => b.tools.map((t) => t.function.name)));

const PROVIDERS = {
  default: { id: 'default', label: 'QA Local', baseUrl: 'http://127.0.0.1:8080/v1' },
  plain: { id: 'qa-plain', kind: 'openai', label: 'QA Custom', baseUrl: 'https://qa-llm.example.invalid/v1' },
  external: { id: 'qa-ext', external: true, label: 'QA Cloud', baseUrl: 'https://qa-cloud.example.invalid/v1' },
  chatgpt: { id: 'qa-chatgpt', kind: 'chatgpt-oauth', label: '', baseUrl: 'https://chatgpt.example.invalid/backend-api' },
  trial: { id: 'qa-trial', label: 'QA Trial', baseUrl: 'https://integrate.api.nvidia.com/v1' },
  nonAscii: { id: 'qa-intl', label: 'QA Wolke ü', baseUrl: 'https://qä-llm.example.invalid/v1' },
};
const ROUTES = {
  none: () => undefined,
  local: () => ({ route: 'local' }),
  cloudGranted: (row) => ({ route: 'cloud', row, hybridUngranted: false }),
  cloudUngranted: (row) => ({ route: 'cloud', row, hybridUngranted: true }),
};
const DAV = 'https://qa-cloud.example.invalid/remote.php/dav/files/qa/';
const STORAGES = {
  set: { kind: 'nextcloud', corpusRoot: 'QA Diary', baseUrl: DAV },
  noRoot: { kind: 'nextcloud', corpusRoot: '', baseUrl: DAV },
  nonAscii: { kind: 'nextcloud', corpusRoot: 'QA Tagebuch', baseUrl: 'https://qä-cloud.example.invalid/remote.php/dav/files/qa/' },
  none: null,
};
const CALLS = [
  ['diary_search', { query: 'qa' }],
  ['Diary-x', { query: 'qa' }],
  ['DIARY_search', { query: 'qa' }],
  ['nc_webdav_read_file', { path: '/QA Diary/2026-01-01.md' }],
  ['nc_webdav_read_file', { path: 'QA Diary' }],
  ['nc_webdav_read_file', { path: '/Documents/qa.md' }],
  ['nc_webdav_read_file', { path: '/Dokumente/qä-notiz.md' }],
  ['nc_webdav_search_files', { path: '/', query: 'qa' }],
  ['nc_webdav_search_files', { path: '/Documents', query: 'qa' }],
  ['nc_webdav_search_files', { query: 'qa' }],
  ['nc_webdav_read_file', { fileId: '123' }],
  ['nc_webdav_read_file', {}],
  ['nc_webdav_list_directory', {}],
  ['nc_webdav_read_file', '{bad'],
  ['read_project_file', { path: 'qa.md' }],
  ['list_files', {}],
  ['gdrive_search', { query: 'qa' }],
  ['mcp_qa_lookup', { query: 'qa' }],
  ['web_search', { query: 'qa weather' }],
  ['wikipedia_search', { query: 'qa' }],
  ['crawl_page', { url: 'https://qa.example.invalid/' }],
  ['qa_unknown_tool', { query: 'qa' }],
  ['', {}],
];

function turn(routeKey, providerKey, storageKey, { privateStripped = false, logs = [], lines = [] } = {}) {
  const row = viaJson(PROVIDERS[providerKey]);
  const routeTarget = viaJson(ROUTES[routeKey](row));
  const storage = viaJson(STORAGES[storageKey]);
  const routingModes = { log: (entry) => { logs.push(viaJson(entry)); } };
  const fakeConsole = { log: (...a) => lines.push(a.map(String).join(' ')) };
  const requireRelative = (f) => serverRequire(f.replace(/^\.\//, ''));
  const authService = { getStorage: () => viaJson(storage) };
  return makeTurn(routeTarget, () => viaJson(row), false, null, 'default', egress, authService, () => viaJson(BOXES), toolModes,
    routingModes, requireRelative, fakeConsole, privateStripped, (msgs, note) => [...msgs, { role: 'system', content: note }]);
}

// ── gate ────────────────────────────────────────────────────────────────────────────────────
const gate = [];
for (const providerKey of Object.keys(PROVIDERS)) {
  for (const routeKey of Object.keys(ROUTES)) {
    for (const storageKey of Object.keys(STORAGES)) {
      const t = turn(routeKey, providerKey, storageKey);
      for (const [name, rawArgs] of CALLS) {
        const args = typeof rawArgs === 'string' ? rawArgs : JSON.stringify(rawArgs);
        const refusal = t.egressToolRefusal('qa-user', name, args);
        const c = { provider: providerKey, route: routeKey, storage: storageKey, name, args, refusal: refusal ?? null,
          private: t.isPrivateTool(name), public: t.isPublicTool(name), known: known.has(name) };
        if (routeKey === 'cloudUngranted' && !c.known && !c.private) c.difference = 'unknown-tool-ungranted-cloud';
        gate.push(c);
      }
    }
  }
}
// No user id: Node reads no storage connection at all.
for (const providerKey of ['external', 'default']) {
  const t = turn('none', providerKey, 'set');
  for (const [name, rawArgs] of CALLS.slice(3, 6)) {
    const args = JSON.stringify(rawArgs);
    gate.push({ provider: providerKey, route: 'none', storage: 'none', noUser: true, name, args,
      refusal: t.egressToolRefusal(null, name, args) ?? null, private: t.isPrivateTool(name), public: t.isPublicTool(name), known: known.has(name) });
  }
}

// ── hold ────────────────────────────────────────────────────────────────────────────────────
const hold = [];
const holdCase = (routeKey, calls) => {
  const logs = [];
  const lines = [];
  const t = turn(routeKey, 'external', 'set', { logs, lines });
  const results = calls.map(([name, text]) => ({ name, text, held: t.holdForCloud(name, text), public: t.isPublicTool(name) }));
  hold.push({ route: routeKey, calls: results, held: t.held(), logs, lines });
};
const TEXT = { plain: 'QA weather is fine', secret: 'password=hunter22', health: 'diagnosed with diabetes', iban: 'DE89370400440532013000',
  card: '4111111111111111' };
const SEQ = [
  [['web_search', TEXT.plain], ['nc_webdav_read_file', TEXT.iban], ['web_search', TEXT.secret], ['diary_search', TEXT.plain]],
  [['diary_search', TEXT.plain], ['web_search', TEXT.secret]],
  [['Diary-x', ''], ['web_search', TEXT.card]],
  [['web_search', TEXT.health], ['wikipedia_search', TEXT.health], ['crawl_page', TEXT.health]],
  [['qa_unknown_tool', TEXT.health]],
  [['read_project_file', TEXT.health], ['gdrive_search', TEXT.plain]],
  [['mcp_qa_lookup', TEXT.card], ['web_search', TEXT.plain]],
  [['web_search', TEXT.plain], ['list_files', TEXT.plain]],
  [['diaryread', TEXT.plain], ['xdiary_read', TEXT.plain], ['DIARY_x', TEXT.plain]],
];
for (const routeKey of Object.keys(ROUTES)) for (const calls of SEQ) holdCase(routeKey, calls);

// ── note ────────────────────────────────────────────────────────────────────────────────────
const note = [];
for (const routeKey of Object.keys(ROUTES)) {
  for (const privateStripped of [false, true]) {
    const t = turn(routeKey, 'external', 'set', { privateStripped });
    note.push({ route: routeKey, privateStripped, messages: t.roundMessages });
  }
}

// ── Output ──────────────────────────────────────────────────────────────────────────────────
const sources = sourcesRead();
const lines = (list) => list.map((x) => JSON.stringify(x)).join(',\n');
const text = `{"version":1,"generator":"crates/chat-egress/tests/record_egress_gate.cjs",\n"node":${JSON.stringify(process.version)},\n`
  + `"sources":${JSON.stringify(sources)},\n"wasm":${JSON.stringify(wasmSha)},\n"blocks":${JSON.stringify(blocks)},\n`
  + `"providers":${JSON.stringify(PROVIDERS)},\n"storages":${JSON.stringify(STORAGES)},\n"boxes":${JSON.stringify(BOXES)},\n`
  + `"gate":[\n${lines(gate)}\n],\n"hold":[\n${lines(hold)}\n],\n"note":[\n${lines(note)}\n]}\n`;
const refused = gate.filter((c) => c.refusal).length;
const diffs = gate.filter((c) => c.difference).length;
const counts = `${gate.length} gate (${refused} refused, ${diffs} named differences), ${hold.length} hold (${hold.filter((c) => c.held).length} held), ${note.length} note`;
const check = process.argv.indexOf('--check');
if (check > 0) {
  const committed = fs.readFileSync(process.argv[check + 1], 'utf8');
  if (committed !== text) { process.stderr.write('the recording differs from the committed fixture: record it again\n'); process.exit(1); }
  process.stderr.write(`ok: ${counts} recorded as committed\n`);
} else {
  process.stderr.write(`recorded: ${counts}\n`);
  process.stdout.write(text);
}
