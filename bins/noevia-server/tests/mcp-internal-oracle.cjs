'use strict';
// Test-only Node half of tests/mcp_internal_server.rs `the_front_listener_answers_what_cores_listener_answers`
// (noevia#2987). Loads core's REAL server/mcp-internal.cjs and server/mcp-internal-tools.cjs from a core checkout and
// starts, on 127.0.0.1:
//   - core's own listener (startInternalServer), and
//   - core's relay route (relayRoute, what core serves on its main port with NOEVIA_RUST_MCP_INTERNAL=1),
// both over ONE set of definitions built with deterministic synthetic ports (qa-* ids, fixed texts; no account, no
// Diary, no storage, no network). The Rust test sends every request to core's listener and to the front's listener
// (which relays to the route here) and compares the answers byte for byte.
//
//   node mcp-internal-oracle.cjs <core-checkout> <key-hex> <store-secret>
// Prints ONE line of JSON {listener, relay, editTarget}, then serves until stdin closes.
const path = require('node:path');
const http = require('node:http');
const { AsyncLocalStorage } = require('node:async_hooks');

const [core, keyHex, secret] = process.argv.slice(2);
if (!core || !keyHex || !secret) { console.error('usage: node mcp-internal-oracle.cjs <core> <key-hex> <secret>'); process.exit(2); }
const server = path.join(path.resolve(core), 'server');
const internal = require(path.join(server, 'mcp-internal.cjs'));
const { createInternalTools } = require(path.join(server, 'mcp-internal-tools.cjs'));
const { targetDigest } = require(path.join(server, 'project-edit-target.cjs'));
const key = Buffer.from(keyHex, 'hex');
const scope = new AsyncLocalStorage();

const project = () => ({
  id: 'qa-p1', name: 'QA project',
  files: [
    { name: 'qa-notes.md', content: 'alpha beta alpha\n' },
    { name: 'qa-plan.txt', content: 'one two' },
  ],
});
const writes = [];
const definitions = createInternalTools({
  cap: 120,
  getProject: (id) => (id === 'qa-p1' ? project() : null),
  diary: async (endpoint) => {
    if (scope.getStore() !== 'qa-u1') throw new Error('the Diary add-on is not enabled for this account');
    if (endpoint === '/day') return { day: '2026-01-02', standing: 'QA standing note', today_log: 'QA wrote a line' };
    if (endpoint === '/months') return { months: ['2026-01', { month: '2025-12' }] };
    if (endpoint.startsWith('/day?month=2025-11')) return {};
    if (endpoint.startsWith('/day?month=')) return { log: `QA log for ${decodeURIComponent(endpoint.slice(11))}` };
    throw new Error(`diary sidecar 404`);
  },
  diaryAppend: async ({ text }) => (text.includes('queue') ? { queued: true, day: '2026-01-02' } : { day: '2026-01-02' }),
  readProjectFile: async (p, args) => `READ ${p.id}:${args.name} offset=${args.offset ?? '-'}`,
  ragAvailable: () => true,
  search: async (_pid, query) => (query === 'none' ? [] : [{ file: 'qa-notes.md', body: `hit for ${query}` }, { file: 'gone.md', body: 'stale' }]),
  writeTextFile: async (p, name, text, opts) => { writes.push({ p: p.id, name, len: text.length, opts: !!opts }); },
  storageTools: true,
  storageAccount: () => null,
});
const runAs = (userId, fn) => {
  if (userId === 'qa-gone') throw new Error('that account no longer exists');
  return scope.run(userId, fn);
};
const silent = { log() {} };
const listener = internal.startInternalServer({ port: 0, key, definitions, runAs, log: silent });
const route = internal.relayRoute({ secret, handle: internal.createHandler({ key, definitions, runAs }) });
const relay = http.createServer((req, res) => { route(req, res).then((done) => { if (!done) { res.writeHead(404); res.end(); } }); });
let up = 0;
const ready = () => {
  up += 1;
  if (up < 2) return;
  process.stdout.write(`${JSON.stringify({ listener: listener.address().port, relay: relay.address().port, editTarget: targetDigest('qa-notes.md', null) })}\n`);
};
listener.once('listening', ready);
relay.listen(0, '127.0.0.1', ready);
process.stdin.resume();
process.stdin.on('end', () => process.exit(0));
