'use strict';
// Needs dav-parse.wasm (index.cjs checks the auth tokens with it). Skipped without it unless DAV_PARSE_WASM_REQUIRED=1.
if (!require('node:fs').existsSync(process.env.DAV_PARSE_WASM || require('./dav-parse-wasm.cjs').DEFAULT_WASM) && process.env.DAV_PARSE_WASM_REQUIRED !== '1') {
  require('node:test').test('needs dav-parse.wasm (not built)', { skip: 'dav-parse.wasm not built' }, () => {});
  return;
}
// noevia-rs#566 / noevia-core#413: the turn fence's write test (`isWriteTool`) is index.cjs's, handed to the tool
// bridge. Driven through index.cjs handleRequest as the front calls the execute bridge (loopback, the per-start
// secret), so the bridge under test is the one index.cjs wires, not a test double. In a chat whose turns this process
// fences, a write without that chat's fence runs nothing ({redeem: 'aborted'}), the coworker page save counts as a
// write (#2446), and a read-only tool is not refused by the fence. Before the classifier was handed over again, any
// call in a fenced chat threw (a 500). Synthetic accounts and data only; no network, no model.
const assert = require('node:assert/strict');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const { Readable, Writable } = require('node:stream');
const test = require('node:test');

const testDataDir = fs.mkdtempSync(path.join(os.tmpdir(), 'qa-wired-fence-'));
process.env.DIARY_AUTH_TOKEN = 'synthetic-sidecar-token';
process.env.UI_DATA_DIR = testDataDir;
require('../tests/server/project-store-server.cjs').installProjectStore(testDataDir);
process.env.LEGACY_AUTH_COMPAT = 'false';
process.env.PUBLIC_ORIGIN = 'http://localhost';

const { handleRequest } = require('./index.cjs');
const native = require('./rust-chat-native.cjs');
const turnFence = require('./turn-fence.cjs');

test.after(() => fs.rmSync(testDataDir, { recursive: true, force: true }));

async function execute(body) {
  const token = require('../tests/server/project-store-server.cjs').installedToken();
  const raw = JSON.stringify(body);
  const req = Readable.from([raw]);
  Object.assign(req, { url: native.EXECUTE_PATH, method: 'POST', complete: true, socket: { remoteAddress: '127.0.0.1' },
    headers: { host: 'localhost', 'content-type': 'application/json', 'content-length': String(Buffer.byteLength(raw)), 'x-noevia-store-token': token } });
  const chunks = [];
  const res = new Writable({ write(chunk, _e, cb) { chunks.push(Buffer.from(chunk)); cb(); } });
  Object.assign(res, { statusCode: 200, headersSent: false, setHeader() {},
    writeHead(status) { this.statusCode = status; this.headersSent = true; return this; } });
  const finished = new Promise((resolve, reject) => { res.once('finish', resolve); res.once('error', reject); });
  await handleRequest(req, res);
  await finished;
  const text = Buffer.concat(chunks).toString('utf8');
  let json = null;
  try { json = JSON.parse(text); } catch { /* not JSON */ }
  return { status: res.statusCode, json, text };
}

const USER = 'qa-wired-fence-user';
const call = (name, chat, extra = {}) => ({ user: USER, name, args: '{}', allowed: [name], routes: [], chatKey: chat,
  exchangeKey: `qa-x-${name}-${chat}`, ...extra });

test('the wired bridge fences writes in a known chat with index.cjs\'s write test', async () => {
  const chat = 'qa-wired-chat';
  const token = turnFence.start(USER, chat);
  assert.match(token, turnFence.TOKEN);
  assert.equal(turnFence.known(USER, chat), true);
  for (const name of ['drive_update_file', 'qa_unknown_tool', 'space_page_save']) {
    // No fence: refused before anything runs (unknown tools are writes; the page save is always one).
    const bare = await execute(call(name, chat));
    assert.equal(bare.status, 200, `${name}: ${bare.text.slice(0, 200)}`);
    assert.deepEqual(bare.json, { redeem: 'aborted' }, name);
    // Another chat's fence: refused too.
    const other = turnFence.start(USER, 'qa-wired-other');
    const wrong = await execute(call(name, chat, { turnFence: { chat: 'qa-wired-other', token: other } }));
    assert.deepEqual(wrong.json, { redeem: 'aborted' }, `${name} with another chat's fence`);
  }
  // A read-only tool is not a write: the fence does not refuse it (it runs or fails on its own, never a 500).
  const read = await execute(call('drive_search_files', chat, { args: JSON.stringify({ query: 'QA' }) }));
  assert.notEqual(read.status, 500, read.text.slice(0, 200));
  assert.notDeepEqual(read.json, { redeem: 'aborted' }, 'a read is not fenced');
});

test('index.cjs hands the tool bridge its write test, and the bridge has one when none is given', () => {
  const src = fs.readFileSync(path.join(__dirname, 'index.cjs'), 'utf8');
  const start = src.indexOf("require('./rust-chat-native.cjs').createToolBridge({");
  assert.ok(start > 0);
  const wired = src.slice(start, src.indexOf('});', start));
  assert.match(wired, /isWriteTool: \(name\) => require\('\.\/specialist-page-save\.cjs'\)\.neverStanding\(name\) \|\| isWriteTool\(name\)/);
  const lib = fs.readFileSync(path.join(__dirname, 'rust-chat-native.cjs'), 'utf8');
  const params = lib.slice(lib.indexOf('function createToolBridge({'), lib.indexOf('}) {', lib.indexOf('function createToolBridge({')));
  assert.match(params, /isWriteTool = \(\) => true,/, 'without one every tool is a write (fail closed)');
});
