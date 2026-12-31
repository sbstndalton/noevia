'use strict';
// Diary-place chat marking decided by tool source (Rust and Node share core/contracts/diary-tool-sources.v1.json and
// core/contracts/diary-place.v1.vectors.json). Every place, server and address is made up.
const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const {
  SOURCE_TABLE,
  classifySource,
  touchesDiaryPlace,
  isRelativeToBaseTool,
  UNMARKED_TEXT,
} = require('./diary-place.cjs');
const scope = require('./diary-scope.cjs');
const { createToolboxes, CORE_TOOLS } = require('./toolboxes.cjs');
const table = require('../contracts/diary-place.v1.vectors.json');

const PLAIN = table.storages.plain;
const READ = 'nc_webdav_read_file';

const SERVERS = {
  nc: { id: 'nextcloud', auth: 'nextcloud', directory: false, url: 'http://nextcloud-mcp:8000/mcp' },
  tavily: { id: 'tavily', auth: 'bearer', directory: false, url: 'https://mcp.tavily.com/mcp' },
  noevia: { id: 'noevia', auth: 'internal', directory: false, url: 'http://127.0.0.1:8022/mcp' },
  'dir-ext': { id: 'dir-ext', auth: 'none', directory: true, url: 'https://ext.example/mcp', fileAccess: 'sees_files' },
  'dir-pub': { id: 'dir-pub', auth: 'none', directory: true, url: 'https://ext.example/mcp', fileAccess: 'public' },
};

function legacySourceFor(name) {
  const s = name.startsWith('storage_') || name === 'project_read_file'
    ? SERVERS.noevia
    : name.startsWith('tavily_') ? SERVERS.tavily : SERVERS.nc;
  return { ...s, serverId: s.id };
}

function world(t, { storage = () => PLAIN, noFolder = false, kiwixUrl = 'http://kiwix:8080', resolveHost = async (h) => (h === 'cloud.example' ? ['93.184.216.34'] : ['8.8.8.8']) } = {}) {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'noevia-diary-place-'));
  t.after(() => fs.rmSync(dir, { recursive: true, force: true }));
  const markedAtCall = [];
  const tools = new Map([
    [READ, { serverId: 'nc' }],
    ['nc_notes_get_note', { serverId: 'nc' }],
    ['tavily_search', { serverId: 'tavily' }],
    ['storage_find_files', { serverId: 'noevia' }],
    ['project_read_file', { serverId: 'noevia' }],
    ['schedule_preview', { serverId: 'noevia' }],
    ['ext_query', { serverId: 'dir-ext' }],
    ['ext_pub_query', { serverId: 'dir-pub' }],
  ]);
  const kiwixTools = { names: new Set(['wikipedia_search', 'wikipedia_read']), execute: async () => 'wiki' };
  const driveTools = { names: new Set(['drive_search_files']), connected: () => true, execute: async () => 'drive' };
  const specialistTools = { NAME: 'space_page_save', appliesTo: () => true, execute: async () => 'saved' };
  const boxes = createToolboxes({
    workspace: () => (noFolder ? {} : { dir }),
    storageConnection: storage,
    serverRemote: (id) => id === 'tavily' || id === 'dir-ext' || id === 'dir-pub',
    serverById: (id) => (Object.hasOwn(SERVERS, id) ? SERVERS[id] : null),
    resolveHost,
    kiwixUrl,
    kiwixTools,
    driveTools,
    specialistTools,
    mcpTools: () => tools,
    executeMcp: async () => { markedAtCall.push(scope.diaryMarked(dir, 'chat-1')); return 'result'; },
  });
  const run = async (name, args, { allowed = null, raw } = {}) => {
    const outcome = {};
    return { text: await boxes.executeToolCall(null, name, raw ?? JSON.stringify(args), allowed, undefined, outcome, { chatKey: 'chat-1' }), outcome };
  };
  return { dir, run, markedAtCall, marked: () => scope.diaryMarked(dir, 'chat-1') };
}

test('the place decides, as in the Rust runner (all 110 legacy cases)', () => {
  let inside = 0;
  for (const row of table.cases) {
    const got = touchesDiaryPlace(row.tool, JSON.stringify(row.args), () => table.storages[row.storage], {
      source: legacySourceFor(row.tool),
      resolvedIps: ['8.8.8.8'],
    });
    assert.equal(got, row.touches, JSON.stringify(row));
    inside += got ? 1 : 0;
  }
  assert.ok(table.cases.length > 60 && inside > 30 && table.cases.length - inside > 20);
});

const IP_TOKENS = {
  '<HOME_A>': '192.168.1.9', // host-hygiene: allow private-ipv4 -- RFC 1918 synthetic test vector
  '<HOME_B>': '192.168.1.20', // host-hygiene: allow private-ipv4 -- RFC 1918 synthetic test vector
  '<PRIV_10A>': '10.0.0.1', // host-hygiene: allow private-ipv4 -- RFC 1918 synthetic test vector
  '<PRIV_10B>': '10.0.0.5', // host-hygiene: allow private-ipv4 -- RFC 1918 synthetic test vector
  '<LINK_LOCAL>': '169.254.169.254', // host-hygiene: allow link-local-ula -- RFC 3927 synthetic IMDS test vector
  '<CGNAT>': '100.64.0.1', // host-hygiene: allow cgnat-tailnet -- RFC 6598 synthetic CGNAT test vector
};
function expandIpTokens(value) {
  if (typeof value !== 'string') return value;
  let out = value;
  for (const [tok, ip] of Object.entries(IP_TOKENS)) out = out.replaceAll(tok, ip);
  return out;
}

test('all source-based contract vectors agree', () => {
  let marked = 0;
  let clear = 0;
  for (const row of table.sourceCases) {
    const source = row.source ? { ...row.source, ...(row.source.url ? { url: expandIpTokens(row.source.url) } : {}) } : null;
    const resolvedIps = Array.isArray(row.resolvedIps) ? row.resolvedIps.map(expandIpTokens) : null;
    const storageIps = Array.isArray(row.storageIps) ? row.storageIps.map(expandIpTokens) : null;
    const got = touchesDiaryPlace(row.tool, JSON.stringify(row.args), () => table.storages[row.storage], {
      source,
      resolvedIps,
      storageIps,
    });
    assert.equal(got, row.touches, JSON.stringify(row));
    if (got) marked += 1;
    else clear += 1;
  }
  assert.ok(table.sourceCases.length >= 30 && marked >= 20 && clear >= 10, `${table.sourceCases.length} ${marked} ${clear}`);
});

test('a connection that throws, or a check that fails, counts as inside', () => {
  const args = JSON.stringify({ path: 'Work/a.md' });
  assert.equal(touchesDiaryPlace(READ, args, () => { throw new Error('store down'); }, { source: SERVERS.nc }), true);
  assert.equal(touchesDiaryPlace(READ, args, () => PLAIN, { source: SERVERS.nc, wasmLoader: () => { throw new Error('module down'); } }), true);
  assert.equal(touchesDiaryPlace(READ, args, () => PLAIN, { source: SERVERS.nc }), false);
});

test('the chat is marked before the call runs, and tools that leave this server are then refused in it', async (t) => {
  for (const [name, args] of [
    [READ, { path: 'Papers/Diary/a.md' }],
    ['storage_find_files', { name: 'a' }],
    ['nc_notes_get_note', { id: 42 }],
    ['ext_query', { q: 'hello' }],
  ]) {
    const w = world(t);
    assert.equal((await w.run('tavily_search', { query: 'x' })).text, 'result');
    assert.equal((await w.run(name, args)).text, 'result');
    assert.deepEqual(w.markedAtCall, [false, true], name);
    assert.equal((await w.run('tavily_search', { query: 'x' })).text, scope.REMOTE_TOOL_TEXT);
  }
});

test('a public server whose address resolves to a home IP or fails to resolve marks the chat at call time', async (t) => {
  let answer = ['8.8.8.8'];
  const w = world(t, { resolveHost: async (h) => (h === 'cloud.example' ? ['93.184.216.34'] : answer) });
  assert.equal((await w.run('tavily_search', { query: 'Papers/Diary' })).text, 'result');
  assert.equal(w.marked(), false);
  assert.equal((await w.run('ext_pub_query', { q: 'Papers/Diary' })).text, 'result');
  assert.equal(w.marked(), false);

  answer = [];
  await w.run('tavily_search', { query: 'x' });
  assert.equal(w.marked(), true, 'unresolvable public server must mark');

  const w2 = world(t, { resolveHost: async () => ['192.168.1.9'] }); // host-hygiene: allow private-ipv4 -- RFC 1918 synthetic test vector
  await w2.run('tavily_search', { query: 'x' });
  assert.equal(w2.marked(), true, 'rebinding to a home IP must mark');

  const wActiveDnsFail = world(t, { resolveHost: async (h) => (h === 'cloud.example' ? [] : ['8.8.8.8']) });
  await wActiveDnsFail.run('tavily_search', { query: 'x' });
  assert.equal(wActiveDnsFail.marked(), true, 'active storage DNS failure must mark');

  const wFormerNx = world(t, {
    storage: () => table.storages.formerEverywhere,
    resolveHost: async (h) => (h === 'cloud.example' ? ['93.184.216.34'] : h === 'other.example' ? [] : ['8.8.8.8']),
  });
  await wFormerNx.run('tavily_search', { query: 'x' });
  assert.equal(wFormerNx.marked(), false, 'expired former storage host NXDOMAIN must not mark');
});

test('harmless own tools do not mark chats, and project file tools do', async (t) => {
  const w = world(t);
  await w.run('get_current_time', {});
  await w.run('schedule_preview', { when: 'every day at 8', timeZone: 'UTC' });
  await w.run('wikipedia_search', { query: 'Papers/Diary' });
  await w.run('drive_search_files', { query: 'Papers/Diary' });
  await w.run('space_page_save', { title: 't', content: 'c' });
  assert.equal(w.marked(), false);

  await w.run('project_read_file', { name: 'Papers/Diary/a.md' });
  assert.equal(w.marked(), true, 'project-docs can hold storage copies');

  const wKiwix = world(t, { kiwixUrl: 'https://cloud.example/kiwix' });
  await wKiwix.run('wikipedia_search', { query: 'x' });
  assert.equal(wKiwix.marked(), true, 'kiwix on the storage host must mark');
});

test('the mark stays: another process reads it, and a transcript that no longer names the call changes nothing', async (t) => {
  const w = world(t);
  const ask = (chatId) => require('node:child_process').execFileSync(process.execPath, ['-e',
    'require(process.argv[1]).diaryTouched({ workspace: { dir: process.argv[2] }, chatId: process.argv[3], history: [] }).then((r) => console.log(r))',
    path.join(__dirname, 'diary-scope.cjs'), w.dir, chatId], { encoding: 'utf8' }).trim();
  const save = (history) => fs.writeFileSync(path.join(w.dir, 'history-chat-1.json'), JSON.stringify({ history }));
  save([{ role: 'user', content: 'hi' }]);
  assert.equal(ask('chat-1'), 'false');
  await w.run(READ, { path: 'Papers/Diary/a.md' });
  assert.equal(ask('chat-1'), 'true');
  save([]);
  assert.equal(ask('chat-1'), 'true');
  assert.equal(ask('chat-2'), 'false');
});

test('an ordinary folder beside it leaves no mark, nor does a call that is refused unread', async (t) => {
  const w = world(t);
  assert.equal((await w.run(READ, { path: 'Papers/Work/a.md' })).text, 'result');
  assert.match((await w.run(READ, null, { raw: '{"path":"Papers/Diary' })).text, /not valid JSON/);
  assert.match((await w.run(READ, null, { raw: '["Papers/Diary"]' })).text, /must be a JSON object/);
  assert.match((await w.run(READ, { path: 'Papers/Diary/a.md' }, { allowed: new Set() })).text, /not enabled/);
  assert.equal(w.marked(), false);
  assert.deepEqual(w.markedAtCall, [false]);
});

test('a chat that can\'t be marked gets nothing from there, and still reads elsewhere', async (t) => {
  const w = world(t, { noFolder: true });
  const r = await w.run(READ, { path: 'Papers/Diary/a.md' });
  assert.equal(r.text, UNMARKED_TEXT);
  assert.deepEqual(r.outcome, { notRun: true, failed: true });
  assert.deepEqual(w.markedAtCall, []);
  assert.equal((await w.run(READ, { path: 'Papers/Work/a.md' })).text, 'result');
});

test('guard: every tool source the app builds has an explicit decision in diary-tool-sources.v1.json', () => {
  // 1. Built-in / shipped sources.
  assert.ok(CORE_TOOLS.length >= 2, 'core tools present');
  assert.equal(SOURCE_TABLE.shippedSources['core-clock']?.kind, 'public', 'Add core-clock to core/contracts/diary-tool-sources.v1.json shippedSources');
  assert.equal(SOURCE_TABLE.shippedSources['core-read-file']?.kind, 'sees_files', 'core-read-file must stay sees_files');
  const kiwix = require('./kiwix.cjs').createKiwixTools({ baseUrl: 'http://kiwix.example:8080' });
  assert.ok(kiwix.names.size >= 2);
  assert.ok(Object.hasOwn(SOURCE_TABLE.shippedSources, kiwix.box.id), `Add ${kiwix.box.id} to diary-tool-sources.v1.json shippedSources`);
  assert.equal(SOURCE_TABLE.shippedSources[kiwix.box.id].checkNotStorageHost, true);
  assert.equal(SOURCE_TABLE.shippedSources[kiwix.box.id].checkAddress, false);
  const drive = require('./gdrive-tools.cjs').createDriveTools({ accounts: { connected: () => false } });
  assert.ok(drive.names.size >= 7);
  assert.ok(Object.hasOwn(SOURCE_TABLE.shippedSources, drive.box.id), `Add ${drive.box.id} to diary-tool-sources.v1.json shippedSources`);
  assert.ok(Object.hasOwn(SOURCE_TABLE.shippedSources, 'specialist-page-save'), 'Add specialist-page-save to diary-tool-sources.v1.json shippedSources');

  // 2. All curated boxes and internal-server tools.
  const boxes = require('./mcp-toolbox-manifest.cjs').buildToolboxManifest({ diaryMcpWrite: true, storageTools: true, scheduleTools: true });
  let ncSeen = 0;
  for (const box of boxes) {
    assert.ok(
      Object.hasOwn(SOURCE_TABLE.shippedBoxes, box.id),
      `Toolbox "${box.id}" (server "${box.server}") lacks a decision in core/contracts/diary-tool-sources.v1.json shippedBoxes`,
    );
    assert.ok(
      Object.hasOwn(SOURCE_TABLE.shippedServers, box.server),
      `Server "${box.server}" for toolbox "${box.id}" lacks a decision in core/contracts/diary-tool-sources.v1.json shippedServers`,
    );
    const srv = SOURCE_TABLE.shippedServers[box.server];
    if (srv.kind === 'public') assert.equal(srv.checkAddress, true, `Public server "${box.server}" must set checkAddress: true`);
    if (box.server === 'noevia') {
      for (const name of box.tools) {
        assert.equal(
          SOURCE_TABLE.internalTools[name],
          box.id,
          `Internal tool "${name}" in box "${box.id}" must be mapped to "${box.id}" in diary-tool-sources.v1.json internalTools`,
        );
      }
    }
    if (box.server === 'nextcloud') {
      for (const name of box.tools) {
        assert.equal(classifySource(name, SERVERS.nc, PLAIN), 'sees_files', `${name} must be sees_files`);
        ncSeen += 1;
      }
    }
  }
  assert.ok(ncSeen >= 100, `expected all nextcloud tools checked, got ${ncSeen}`);

  // 3. All in-process internal tools built by mcp-internal-tools.cjs.
  const internalDefs = require('./mcp-internal-tools.cjs').createInternalTools({
    getProject: () => null,
    diary: async () => ({}),
    diaryAppend: async () => ({}),
    readProjectFile: async () => '',
    ragAvailable: () => false,
    search: async () => [],
    writeTextFile: async () => '',
    storageTools: true,
    schedules: async () => ({ ok: true }),
  });
  for (const name of Object.keys(internalDefs)) {
    assert.ok(
      Object.hasOwn(SOURCE_TABLE.internalTools, name),
      `Internal tool "${name}" from mcp-internal-tools.cjs lacks a decision in core/contracts/diary-tool-sources.v1.json internalTools`,
    );
  }
  for (const name of ['storage_list_folder', 'storage_read_file', 'storage_find_files', 'storage_write_file', 'storage_create_folder', 'storage_delete_file']) {
    assert.equal(isRelativeToBaseTool(name, SERVERS.noevia), true, name);
  }

  // 4. Settings-list unknown server and directory unknown/missing fileAccess default to sees_files.
  const parsed = require('./mcp-servers.cjs').walkMcpServers('custom|https://public.example/mcp|none', {}, () => {});
  assert.equal(classifySource('any_tool', parsed[0], PLAIN, { resolvedIps: ['8.8.8.8'] }), 'sees_files');
  const Database = require('better-sqlite3');
  const dirMcp = require('./directory-mcp.cjs').createDirectoryMcp({ db: new Database(':memory:') });
  assert.equal(typeof dirMcp.asServers, 'function');
  for (const fa of [undefined, null, '', 'unknown', 'PUBLIC']) {
    assert.equal(
      classifySource('any_tool', { serverId: 'dir-x', directory: true, url: 'https://public.example/mcp', fileAccess: fa }, PLAIN, { resolvedIps: ['8.8.8.8'] }),
      'sees_files',
      `fileAccess=${String(fa)}`,
    );
  }

  // 5. Diary tools always stay sees_files.
  for (const name of ['diary_read_today', 'diary_read_month', 'diary_list_months', 'diary_append']) {
    assert.equal(classifySource(name, SERVERS.noevia, PLAIN), 'sees_files', name);
  }

  // 6. index.cjs hands over both storageConnection and serverById; Rust and Node share UNMARKED_TEXT and have no name-list gate.
  const indexSrc = fs.readFileSync(path.join(__dirname, 'index.cjs'), 'utf8');
  assert.match(indexSrc, /storageConnection: \(\) => \{ const id = requestScope\.getStore\(\)\?\.authn\?\.user\?\.id \|\| currentWorkspace\(\)\.userId; return id \? authService\.getStorage\(id\) : null; \},/);
  assert.match(indexSrc, /serverById: \(id\) => mcpWiring\.serverById\(id\),/);
  const jsSrc = fs.readFileSync(path.join(__dirname, 'diary-place.cjs'), 'utf8');
  assert.ok(!jsSrc.includes('NEXTCLOUD_TOOL') && !jsSrc.includes('isStorageTool'), 'old name-list gate must stay removed in diary-place.cjs');
  const rs = ['../..', '../../..'].map((up) => path.join(__dirname, up, 'rs/bins/noevia-server/src/diary_place.rs')).find((f) => fs.existsSync(f));
  const rsSrc = fs.readFileSync(rs, 'utf8');
  assert.ok(rsSrc.includes(`"${UNMARKED_TEXT}"`));
  assert.ok(!rsSrc.includes('fn is_storage_tool') && !rsSrc.includes('fn own_tool'), 'old name-list gate must stay removed in diary_place.rs');
});
