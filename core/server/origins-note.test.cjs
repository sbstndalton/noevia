'use strict';
// What this process still writes itself while a switch is off is noted by the front first (origins_op.rs): a tool call it
// sends (mcp-wiring.cjs) and a project file it saves (projects.cjs). Not noted: not written. The last test lists every
// place here that can write a file into a storage or a project, and fails when one is added. Fakes only; no network.
const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const { AsyncLocalStorage } = require('node:async_hooks');
// The real one is built elsewhere; what a file looks like is not the question here.
const sniff = require('./upload-sniff.cjs');
require.cache[require.resolve('./upload-sniff.cjs')].exports = { ...sniff, validate() {}, classify: () => 'Text', decodeText: (b) => ({ text: b.toString('utf8'), encoding: 'utf-8' }) };
const names = require('./project-file-names.cjs');
require.cache[require.resolve('./project-file-names.cjs')].exports = { ...names, resolveProjectFile: (project, name) => ({ file: project.files.find((f) => f.name === name) }) };
const { createClient } = require('./project-store-client.cjs');
const { createProjectStore } = require('./projects.cjs');
const { createMcpWiring } = require('./mcp-wiring.cjs');

const REFUSED = /could not note who wrote this file, so nothing was written/;

test('only a plain yes from the front counts as noted', async () => {
  const ask = (status, body) => createClient({ port: 12345, token: 'synthetic-store-token-0123456789abcdef', fetchImpl: async (url, init) => {
    assert.equal(url, 'http://127.0.0.1:12345/v1/origins/note');
    assert.deepEqual(JSON.parse(init.body), { user: 'u' });
    if (!status) throw new Error('gone');
    return new Response(JSON.stringify(body), { status });
  } }).originsNote({ user: 'u' });
  await ask(200, { kept: true });
  for (const [status, body] of [[0], [200, {}], [200, { kept: 'true' }], [200, { kept: false }], [404, {}], [503, { kept: true }]]) {
    await assert.rejects(ask(status, body), REFUSED);
  }
});

async function wiring(noteWrite) {
  const scope = new AsyncLocalStorage();
  const sent = [];
  const tools = ['nc_webdav_write_file', 'nc_webdav_read_file'];
  const w = createMcpWiring({
    servers: [{ id: 'nextcloud', url: 'http://nc.example.test:8000/mcp', auth: 'none' }],
    mcp: {
      resultToText: () => 'done',
      async connect() { return { session: {} }; },
      async callTool(_url, _s, name) { sent.push(name); return {}; },
      async disconnect() {},
    },
    discovery: { discover: async () => ({ version: 1, incarnation: 'qa', generation: 1, enabled: true, error: null, discoveredAt: 1, failedAt: 0, remoteFailStreak: 0,
      servers: [{ id: 'nextcloud', url: 'http://nc.example.test:8000/mcp', auth: 'none', error: null, discoveredAt: 1, toolCount: 2 }],
      offers: tools.map((name) => ({ name, server: 'nextcloud', readOnly: null, tool: { type: 'function', function: { name, description: name, parameters: { type: 'object', properties: {}, required: [] } } } })), boxes: [] }) },
    directoryMcp: { asServers: () => [], boxFor: () => null, headersFor: () => ({}), signal: () => 's' },
    mcpOAuth: { connected: () => true, tokenFor: async () => null, session: async () => null },
    directoryUrlAllowed: async () => true, credentialOriginAllowed: () => false, scope, storageFor: () => null,
    isWriteTool: (name) => name === 'nc_webdav_write_file', internal: { mintToken: () => 't' }, internalKey: 'k',
    reduceToolResult: (text) => ({ text, reduced: false }), logger: { log() {}, warn() {} }, directoryCheckMs: 0, noteWrite,
  });
  await w.discoverMcpTools(true);
  const run = (name) => scope.run({ workspace: { userId: 'user-1' }, authn: { user: { id: 'user-1' } } }, () => w.executeMcpToolCall(name, { path: 'Work/a.md', content: 'a day' }, undefined, 'nextcloud'));
  return { run, sent };
}

test('a call this process sends is noted before it is sent, and not sent otherwise', async () => {
  const noted = [];
  const w = await wiring(async (what) => { noted.push([what, w.sent.length]); });
  await w.run('nc_webdav_write_file');
  await w.run('nc_webdav_read_file');
  // The front decides what a read is: it is asked for each.
  const what = (name, write) => ({ user: 'user-1', server: 'nextcloud', auth: 'none', name, arguments: { path: 'Work/a.md', content: 'a day' }, write });
  assert.deepEqual(noted, [[what('nc_webdav_write_file', true), 0], [what('nc_webdav_read_file', false), 1]]);
  const no = await wiring(async () => { throw new Error('front down'); });
  assert.match(await no.run('nc_webdav_write_file'), REFUSED);
  assert.deepEqual(no.sent, []);
});

test('a project file this process saves is noted before a byte is written', async (t) => {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'noevia-origins-'));
  t.after(() => fs.rmSync(dir, { recursive: true, force: true }));
  const project = { id: 'qa', name: 'QA', projectFolder: 'noevia projects/QA', files: [], assets: [], chats: [] };
  const workspace = { dir, userId: 'user-1', projects: [project], freeChats: [], saveProjects() {}, saveFreeChats() {}, historyPath: (id) => path.join(dir, `${id}.json`), assetDir: (id) => path.join(dir, 'assets', id) };
  const wrote = [], noted = [];
  let refuse = false;
  const store = createProjectStore({
    fs, path, rag: { indexProjectFile: async () => ({ ok: true }), deleteProjectFile() {} },
    storageClient: { isBrowsable: () => true, createFolder: async () => {}, fileVersion: async () => ({ exists: false }), writeFile: async (_c, p) => { wrote.push(p); return { created: true, etag: 'e' }; } },
    documentSources: { prune() {}, directory: () => path.join(dir, 'docs') }, authService: { getStorage: () => ({ kind: 'webdav' }) },
    currentWorkspace: () => workspace, PROJECTS: workspace.projects, FREE_CHATS: [], PROJECT_ROOT_FOLDER: 'noevia projects', createProjectFolder: async () => project.projectFolder,
    noteWrite: async (what) => { noted.push([what, wrote.length]); if (refuse) throw new Error('nothing was written'); },
  });
  await store.writeProjectTextFile(project, 'new.md', 'a day');
  const at = 'noevia projects/QA/Text/new.md';
  assert.deepEqual(noted, [[{ user: 'user-1', project: 'qa', file: at, text: 'a day' }, 0]]);
  assert.deepEqual(wrote, [at]);
  refuse = true;
  await assert.rejects(store.writeProjectTextFile(project, 'more.md', 'x'), /nothing was written/);
  assert.deepEqual(wrote, [at]);
  assert.deepEqual(project.files.map((f) => f.name), [at]);
});

test('an addition and a replacement reach the writer as the whole text that will be saved', async () => {
  const { createInternalTools } = require('./mcp-internal-tools.cjs');
  const { targetDigest } = require('./project-edit-target.cjs');
  const project = { id: 'qa', name: 'QA', files: [{ name: 'a.md', content: 'one\ntwo' }] };
  const wrote = [];
  const tools = createInternalTools({
    getProject: () => project, diary: async () => ({}), readProjectFile: async () => '', ragAvailable: () => false, search: async () => [],
    writeTextFile: async (_p, name, text, options) => { wrote.push([name, text, options.expectName]); }, storageAccount: () => null,
  });
  const ctx = { userId: 'user-1', projectId: 'qa', editTarget: targetDigest('a.md') };
  await tools.project_append_file.handler({ name: 'a.md', text: 'three' }, ctx);
  await tools.project_replace_text.handler({ name: 'a.md', find: 'two', replace: '2' }, ctx);
  assert.deepEqual(wrote, [['a.md', 'one\ntwo\nthree', 'a.md'], ['a.md', 'one\n2', 'a.md']]);
});

test('every place here that can write a file is known, and the server wires its note', () => {
  const found = {};
  for (const name of fs.readdirSync(__dirname)) {
    if (!name.endsWith('.cjs') || /test|oracle/.test(name)) continue;
    const text = fs.readFileSync(path.join(__dirname, name), 'utf8').split('\n').filter((l) => !/^\s*(\/\/|\*|\/\*)/.test(l)).join('\n');
    for (const [what, pattern] of Object.entries({ put: /method: *['"`](?:PUT|MOVE|COPY)['"`]/g, storage: /\b(?:storageImpl|storageClient|storage)\.writeFile\(/g, ingest: /\buploads\.ingest\(/g, call: /\btransport\.callTool\(/g, list: /\bproject\.files *= /g, note: /\bawait noteWrite\(/g })) {
      const n = (text.match(pattern) || []).length;
      if (n) found[`${name} ${what}`] = n;
    }
  }
  assert.deepEqual(found, {
    'browser-service.cjs note': 1,
    'embedding-service.cjs put': 1, // model settings, no file
    'mcp-wiring.cjs call': 1,
    'mcp-wiring.cjs note': 1,
    'models-ini-writer.cjs put': 1, // model settings, no file
    'projects.cjs ingest': 1,
    'projects.cjs list': 1,
    'projects.cjs note': 1,
    'storage-client.cjs put': 1, // writeFile itself
    'uploads.cjs storage': 3, // ingest itself
    'workspace.cjs list': 1, // drops broken entries as it reads
  });
  const index = fs.readFileSync(path.join(__dirname, 'index.cjs'), 'utf8');
  assert.equal(index.split('noteWrite: (what) => PROJECT_STORE.originsNote(what),').length - 1, 3);
});
