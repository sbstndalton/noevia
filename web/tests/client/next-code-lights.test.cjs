'use strict';
// Client tests for Code thread lights (src/v2/next/code/lights*).
// Covers strict contract validation/refusals, off-by-default gating, Diary wall, unreachable handling,
// polling/backoff/visibility/account-switch lifecycle, merging with task lights, safe thread links,
// all 9 languages, and rendered DOM checks against a stub of the contract.
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const test = require('node:test');
const vm = require('node:vm');
const ts = require('typescript');
const { startServer, withDom } = require('./v2-dom-harness.cjs');

const root = path.resolve(__dirname, '../..');

function loadLightsModule() {
  const file = path.join(root, 'src/v2/next/code/lights.ts');
  const code = ts.transpileModule(fs.readFileSync(file, 'utf8'), {
    compilerOptions: { module: ts.ModuleKind.CommonJS, target: ts.ScriptTarget.ES2022 },
  }).outputText;
  const exports = {};
  vm.runInNewContext(code, {
    exports,
    URL,
    Set,
    Date,
    Number,
    Math,
    Array,
    require: () => { throw new Error('unexpected import in lights.ts'); },
  });
  return exports;
}

const plain = (v) => JSON.parse(JSON.stringify(v));

function loadNextMenuKeys(rel) {
  const file = path.join(root, rel);
  const src = fs.readFileSync(file, 'utf8');
  const keys = {};
  for (const m of src.matchAll(/"(nextMenu\.search\.[^"]+)":\s*"([^"]*)"/g)) keys[m[1]] = m[2];
  return keys;
}

function makeFakeEvents() {
  const map = new Map();
  return {
    addEventListener(type, fn) {
      if (!map.has(type)) map.set(type, new Set());
      map.get(type).add(fn);
    },
    removeEventListener(type, fn) {
      map.get(type)?.delete(fn);
    },
    emit(type) {
      for (const fn of [...(map.get(type) ?? [])]) fn({ type });
    },
    count(type) {
      return map.get(type)?.size ?? 0;
    },
  };
}

function makeFakeTimers() {
  let nextId = 1;
  const scheduled = new Map();
  return {
    scheduled,
    setTimer(fn, ms) {
      const id = nextId++;
      scheduled.set(id, { fn, ms });
      return id;
    },
    clearTimer(id) {
      scheduled.delete(id);
    },
    delays() {
      return [...scheduled.values()].map((t) => t.ms);
    },
    async runNext() {
      const first = scheduled.entries().next();
      if (first.done) return false;
      const [id, entry] = first.value;
      scheduled.delete(id);
      await entry.fn();
      return true;
    },
  };
}

const flush = () => new Promise((r) => setImmediate(r));
const jsonRes = (body, status = 200) =>
  new Response(JSON.stringify(body), { status, headers: { 'content-type': 'application/json' } });

const L = loadLightsModule();
const REQUIRED_I18N_KEYS = [
  'nextMenu.search.groupCode',
  'nextMenu.search.kindCode',
  'nextMenu.search.codeNeeds',
  'nextMenu.search.codeWorking',
  'nextMenu.search.codeReady',
  'nextMenu.search.failedCode',
  'nextMenu.search.moreCode.one',
  'nextMenu.search.moreCode.other',
];

const ORIGIN = 'https://code.example.test';
const STUB_BODY = {
  ok: true,
  environmentId: 'env-01',
  threads: [
    { id: 'thr-work', title: 'Export parts list', state: 'working', since: '2026-12-30T17:40:00Z' },
    { id: 'thr-need', title: 'Fix folder name script', state: 'needs', since: '2026-12-30T17:41:00Z', body: 'MUST_BE_STRIPPED', branch: 'fix/names' },
    { id: 'thr-ready', title: 'Clean up parser', state: 'ready', since: '2026-12-30T17:39:00Z' },
    { id: 'thr-need-new', title: 'Check script exit code', state: 'needs', since: '2026-12-30T17:42:00Z' },
  ],
};

test('capability gate is off unless flags.codeLights === true and continue.origin is bare https', () => {
  assert.deepEqual(plain(L.isCodeLightsCapabilityOn(null)), { on: false, origin: '' });
  assert.deepEqual(plain(L.isCodeLightsCapabilityOn({ flags: {}, continue: { origin: ORIGIN } })), { on: false, origin: '' });
  assert.deepEqual(plain(L.isCodeLightsCapabilityOn({ flags: { codeLights: false }, continue: { origin: ORIGIN } })), { on: false, origin: '' });
  assert.deepEqual(plain(L.isCodeLightsCapabilityOn({ flags: { codeLights: true }, continue: { origin: 'http://code.example.test' } })), { on: false, origin: '' });
  assert.deepEqual(plain(L.isCodeLightsCapabilityOn({ flags: { codeLights: true }, continue: { origin: `${ORIGIN}/extra` } })), { on: false, origin: '' });
  assert.deepEqual(plain(L.isCodeLightsCapabilityOn({ flags: { codeLights: true }, continue: { origin: 'https://user:pass@code.example.test' } })), { on: false, origin: '' });
  assert.deepEqual(plain(L.isCodeLightsCapabilityOn({ flags: { codeLights: true }, continue: { origin: ORIGIN } })), { on: true, origin: ORIGIN });
});

test('parseCodeLightsResponse allowlists fields, strips extra content, sorts needs -> ready -> working, newest first', () => {
  const parsed = L.parseCodeLightsResponse(STUB_BODY);
  assert.equal(parsed.ok, true);
  assert.equal(parsed.environmentId, 'env-01');
  assert.deepEqual(
    plain(parsed.threads.map((t) => [t.id, t.state])),
    [
      ['thr-need-new', 'needs'],
      ['thr-need', 'needs'],
      ['thr-ready', 'ready'],
      ['thr-work', 'working'],
    ],
  );
  for (const row of parsed.threads) {
    assert.deepEqual(plain(Object.keys(row).sort()), ['id', 'since', 'state', 'title']);
  }
});

test('parseCodeLightsResponse refuses malformed envelopes, bad IDs, and all-invalid thread lists', () => {
  for (const bad of [
    null,
    undefined,
    [],
    {},
    { ok: false, environmentId: 'env-01', threads: [] },
    { ok: true, environmentId: 'env/01', threads: [] },
    { ok: true, environmentId: 'env?01', threads: [] },
    { ok: true, environmentId: '', threads: [] },
    { ok: true, environmentId: 'env-01', threads: 'nope' },
    { ok: true, environmentId: 'env-01', threads: [{ id: 'a/b', title: 'Bad', state: 'working', since: '2026-12-30T17:40:00Z' }] },
    { ok: true, environmentId: 'env-01', threads: [{ id: 'ok', title: 'Bad', state: 'done', since: '2026-12-30T17:40:00Z' }] },
    { ok: true, environmentId: 'env-01', threads: [{ id: 'ok', title: 'Bad', state: 'working', since: 'not-a-date' }] },
    { ok: true, environmentId: 'env-01', threads: [{ id: 'ok', title: '   ', state: 'working', since: '2026-12-30T17:40:00Z' }] },
  ]) {
    assert.throws(() => L.parseCodeLightsResponse(bad), `should refuse ${JSON.stringify(bad)}`);
  }
  const empty = L.parseCodeLightsResponse({ ok: true, environmentId: 'env-01', threads: [] });
  assert.deepEqual(plain(empty.threads), []);
});

test('parseCodeLightsResponse drops duplicates, truncates long titles, and caps at 50 rows', () => {
  const many = Array.from({ length: 60 }, (_, i) => ({
    id: `t-${i}`,
    title: 'x'.repeat(200),
    state: 'working',
    since: '2026-12-30T17:40:00Z',
  }));
  many.push({ id: 't-0', title: 'dup', state: 'needs', since: '2026-12-30T17:50:00Z' });
  const parsed = L.parseCodeLightsResponse({ ok: true, environmentId: 'env-01', threads: many });
  assert.equal(parsed.threads.length, 50);
  assert.equal(parsed.threads[0].title.length, 120);
  assert.equal(new Set(parsed.threads.map((t) => t.id)).size, 50);
});

test('codeThreadHref builds encoded https thread links and refuses unsafe origins or IDs', () => {
  assert.equal(L.codeThreadHref(ORIGIN, 'env-01', 'thr:1'), `${ORIGIN}/env-01/thr%3A1`);
  assert.equal(L.codeThreadHref('http://code.example.test', 'env-01', 'thr-1'), null);
  assert.equal(L.codeThreadHref(`${ORIGIN}/foo`, 'env-01', 'thr-1'), null);
  assert.equal(L.codeThreadHref(ORIGIN, 'env/01', 'thr-1'), null);
  assert.equal(L.codeThreadHref(ORIGIN, 'env-01', '../other'), null);
  assert.equal(L.codeThreadHref(ORIGIN, 'env-01', 'a#b'), null);
});

test('toDotsCodeLights prefixes IDs; mergeDotsLights blocks Diary moon and prioritizes up to 8', () => {
  const code = L.toDotsCodeLights([
    { id: '1', title: 'Code needs', state: 'needs', since: '2026-12-30T17:40:00Z' },
    { id: '2', title: 'Code ready', state: 'ready', since: '2026-12-30T17:40:00Z' },
    { id: '3', title: 'Code work', state: 'working', since: '2026-12-30T17:40:00Z' },
  ]);
  assert.deepEqual(plain(code.map((c) => c.id)), ['code:1', 'code:2', 'code:3']);

  const tasks = Array.from({ length: 7 }, (_, i) => ({ id: `${i + 1}`, state: 'working' }));
  // Same raw ID "1" does not collide because Code IDs carry the "code:" prefix.
  const merged = L.mergeDotsLights('rest', tasks, code);
  assert.equal(merged.length, 8);
  assert.deepEqual(plain(merged[0]), { id: 'code:1', state: 'needs' });
  assert.deepEqual(plain(merged[1]), { id: 'code:2', state: 'ready' });
  assert.equal(merged.filter((m) => m.state === 'working').length, 6);

  // Never any light on the Diary moon picture.
  assert.deepEqual(plain(L.mergeDotsLights('moon', tasks, code)), []);
});

test('findCodeThreads matches titles only (case- and accent-normalized) and ignores empty queries', () => {
  const rows = L.parseCodeLightsResponse(STUB_BODY).threads;
  assert.deepEqual(plain(L.findCodeThreads(rows, '   ')), []);
  assert.deepEqual(plain(L.findCodeThreads(rows, 'FOLDER script').map((r) => r.id)), ['thr-need']);
  assert.deepEqual(plain(L.findCodeThreads(rows, 'MUST_BE_STRIPPED')), []);
  assert.deepEqual(plain(L.findCodeThreads(rows, 'fix/names')), []);
});

test('polling schedule uses 15 s active/search, 30 s idle, and 15 -> 30 -> 60 s error backoff', () => {
  assert.equal(L.nextCodePollDelayMs({ status: 'ready', threads: [], searchOpen: false, failures: 0 }), 30_000);
  assert.equal(L.nextCodePollDelayMs({ status: 'ready', threads: [], searchOpen: true, failures: 0 }), 15_000);
  assert.equal(
    L.nextCodePollDelayMs({ status: 'ready', threads: [{ id: 'a', title: 'A', state: 'working', since: '2026-12-30T17:40:00Z' }], searchOpen: false, failures: 0 }),
    15_000,
  );
  assert.equal(L.nextCodePollDelayMs({ status: 'error', threads: [], searchOpen: false, failures: 1 }), 15_000);
  assert.equal(L.nextCodePollDelayMs({ status: 'error', threads: [], searchOpen: false, failures: 2 }), 30_000);
  assert.equal(L.nextCodePollDelayMs({ status: 'error', threads: [], searchOpen: false, failures: 3 }), 60_000);
  assert.equal(L.nextCodePollDelayMs({ status: 'error', threads: [], searchOpen: false, failures: 9 }), 60_000);
});

test('isDiaryRoute and all 9 nextMenu locales define all Code lights keys', () => {
  assert.equal(L.isDiaryRoute('diary', '#/diary'), true);
  assert.equal(L.isDiaryRoute('chat', '#/diary/2026-12-30'), true);
  assert.equal(L.isDiaryRoute('chat', '#/chat'), false);
  assert.equal(L.isDiaryRoute('agents', '#/agents/more/search'), false);
  for (const loc of ['en-GB', 'de-DE', 'es-ES', 'fr-FR', 'it-IT', 'nb-NO', 'nl-NL', 'pt-BR', 'sv-SE']) {
    const keys = loadNextMenuKeys(`src/v2/i18n/nextMenu/${loc}.ts`);
    for (const k of REQUIRED_I18N_KEYS) assert.ok(keys[k], `${loc} missing ${k}`);
  }
});

let server;
test.before(async () => { server = await startServer(); });
test.after(async () => { await server.close(); });

test('store controller: stays off when disabled; polls when enabled; drops lights on error with backoff; pauses on Diary and hidden tab; clears on 401/stop', async () => {
  await withDom(server, { role: 'user', hash: '#/chat' }, async (d) => {
    const store = await d.ssr('/src/v2/next/code/lights-store.ts');
    const winEvents = makeFakeEvents();
    const docEvents = makeFakeEvents();
    const timers = makeFakeTimers();
    let clock = 100_000;
    let visible = true;
    let calls = 0;

    // Off by default -> zero fetches.
    const offCtrl = store.startCodeLightsController(false, {
      loadCapability: async () => ({ on: false, origin: '' }),
      fetchLights: async () => { calls++; return jsonRes(STUB_BODY); },
      now: () => clock,
      isVisible: () => visible,
      setTimer: timers.setTimer,
      clearTimer: timers.clearTimer,
      events: winEvents,
      docEvents,
    });
    await flush();
    assert.equal(calls, 0);
    assert.equal(store.getCodeLightsSnapshot().status, 'off');
    offCtrl.stop();

    // Enabled on Diary -> zero fetches until leaving Diary.
    const diaryCtrl = store.startCodeLightsController(true, {
      loadCapability: async () => ({ on: true, origin: ORIGIN }),
      fetchLights: async () => { calls++; return jsonRes(STUB_BODY); },
      now: () => clock,
      isVisible: () => visible,
      setTimer: timers.setTimer,
      clearTimer: timers.clearTimer,
      events: winEvents,
      docEvents,
    });
    await flush();
    assert.equal(calls, 0);
    assert.equal(store.getCodeLightsSnapshot().lights.length, 0);

    // Leave Diary -> fetches once and stores stripped lights.
    diaryCtrl.setOnDiary(false);
    await flush();
    await flush();
    assert.equal(calls, 1);
    assert.equal(store.getCodeLightsSnapshot().status, 'ready');
    assert.equal(store.getCodeLightsSnapshot().threads.length, 4);
    assert.equal(timers.delays().includes(15_000), true);
    diaryCtrl.stop();
    assert.equal(timers.scheduled.size, 0);

    // Upstream 503 -> drops all Code lights immediately (no stale lights) and backs off 15s -> 30s -> 60s.
    let mode = '503';
    const c2 = store.startCodeLightsController(false, {
      loadCapability: async () => ({ on: true, origin: ORIGIN }),
      fetchLights: async () => {
        calls++;
        if (mode === '503') return jsonRes({ error: 'unreachable' }, 503);
        if (mode === '401') return jsonRes({ error: 'unauthorized' }, 401);
        return jsonRes(STUB_BODY);
      },
      now: () => clock,
      isVisible: () => visible,
      setTimer: timers.setTimer,
      clearTimer: timers.clearTimer,
      events: winEvents,
      docEvents,
    });
    await flush();
    await flush();
    assert.equal(store.getCodeLightsSnapshot().status, 'error');
    assert.equal(store.getCodeLightsSnapshot().error, true);
    assert.equal(store.getCodeLightsSnapshot().lights.length, 0);
    assert.equal(store.getCodeLightsSnapshot().threads.length, 0);
    assert.deepEqual(timers.delays(), [15_000]);

    clock += 10_000;
    await timers.runNext();
    await flush();
    assert.deepEqual(timers.delays(), [30_000]);

    clock += 30_000;
    await timers.runNext();
    await flush();
    assert.deepEqual(timers.delays(), [60_000]);

    // Tab hidden -> cancels pending timer.
    visible = false;
    docEvents.emit('visibilitychange');
    assert.equal(timers.scheduled.size, 0);

    // Retry succeeds -> lights return; 401 response clears immediately.
    visible = true;
    mode = 'ok';
    c2.retry();
    await flush();
    await flush();
    assert.equal(store.getCodeLightsSnapshot().status, 'ready');

    mode = '401';
    c2.retry();
    await flush();
    await flush();
    assert.equal(store.getCodeLightsSnapshot().status, 'off');
    assert.equal(store.getCodeLightsSnapshot().lights.length, 0);
    assert.equal(timers.scheduled.size, 0);

    // 401 event also clears immediately when active.
    winEvents.emit('noevia:unauthorized');
    assert.equal(store.getCodeLightsSnapshot().status, 'off');

    c2.stop();
    assert.equal(winEvents.count('noevia:unauthorized'), 0);
    assert.equal(docEvents.count('visibilitychange'), 0);
  });
});

test('CodeThreadsSearchGroup: off renders nothing; ready renders matching thread links; error renders honest notice and retry', async () => {
  await withDom(server, { role: 'user', hash: '#/agents/more/search' }, async (d) => {
    const store = await d.ssr('/src/v2/next/code/lights-store.ts');
    const ui = await d.ssr('/src/v2/next/code/lights-ui.tsx');
    const E = d.React.createElement;

    store.resetCodeLights();
    await d.mount(E(ui.CodeThreadsSearchGroup, { query: 'folder' }));
    assert.equal(d.q('[data-next-code-lights-group]'), null);
    assert.equal(d.q('[data-next-code-lights-error]'), null);

    const parsed = L.parseCodeLightsResponse(STUB_BODY);
    store.setCodeLightsSnapshot({
      status: 'ready',
      enabled: true,
      origin: ORIGIN,
      environmentId: parsed.environmentId,
      threads: parsed.threads,
      lights: L.toDotsCodeLights(parsed.threads),
      error: false,
      lastAttemptAt: 1,
    });
    await d.waitFor(() => d.q('[data-next-code-light-hit="thr-need"]'), { what: 'code thread search hit' });
    const hit = d.q('[data-next-code-light-hit="thr-need"]');
    assert.equal(hit.getAttribute('href'), `${ORIGIN}/env-01/thr-need`);
    assert.equal(hit.querySelector('.nx-mark').getAttribute('data-state'), 'needs');
    assert.match(hit.textContent, /Fix folder name script/);
    assert.match(hit.textContent, /Code thread · Needs you/);

    // Error state shows unreachable notice and Retry button, never hits.
    store.setCodeLightsSnapshot({
      status: 'error',
      enabled: true,
      origin: ORIGIN,
      environmentId: '',
      threads: [],
      lights: [],
      error: true,
      lastAttemptAt: 2,
    });
    await d.waitFor(() => d.q('[data-next-code-lights-error]'), { what: 'code lights error' });
    assert.equal(d.q('[data-next-code-lights-group]'), null);
    assert.match(d.q('[data-next-code-lights-error]').textContent, /Code threads can’t be reached right now\./);
    assert.ok(d.q('[data-next-code-lights-retry]'));

    store.resetCodeLights();
  });
});

test('flag off: KeepsCodeLights, Search, and useSkyWithCodeLights change nothing and make zero code-lights requests', async () => {
  const seenUrls = [];
  const handler = (rel) => {
    seenUrls.push(rel);
    if (rel === '/api/workspace') return { projects: [], freeChats: [] };
    if (rel === '/api/features') return { flags: { codeLights: false }, continue: { origin: ORIGIN }, features: [] };
    if (rel.startsWith('/api/chats/search')) return { chats: [], truncated: false };
    if (rel.startsWith('/api/workspace/search')) return { files: [], truncated: false };
    if (rel === '/api/code/threads/lights') return STUB_BODY;
    return undefined;
  };
  await withDom(server, { role: 'user', hash: '#/agents/more/search', handler }, async (d) => {
    (await d.ssr('/src/shared/request-cache.ts')).clearRequestCache();
    (await d.ssr('/src/shared/api.ts')).resetProjectFileTextSearch();
    const store = await d.ssr('/src/v2/next/code/lights-store.ts');
    const ui = await d.ssr('/src/v2/next/code/lights-ui.tsx');
    const { NextSearchPage } = await d.ssr('/src/v2/next/menu/search/index.tsx');
    const { WorkspaceProvider } = await d.ssr('/src/v2/data/workspace.tsx');
    const { ActiveTasksProvider } = await d.ssr('/src/v2/data/active-tasks.tsx');
    const { AgentsAvailabilityProvider } = await d.ssr('/src/v2/data/agents-availability.tsx');
    const { UnfinishedProvider } = await d.ssr('/src/v2/lib/unfinished.tsx');
    const E = d.React.createElement;
    const baseTasks = [{ id: 't1', state: 'working' }];
    let skyOut = null;
    function SkyProbe() {
      skyOut = ui.useSkyWithCodeLights('rest', baseTasks, false, true);
      return null;
    }

    store.resetCodeLights();
    await d.mount(
      E(
        UnfinishedProvider,
        null,
        E(
          WorkspaceProvider,
          null,
          E(
            ActiveTasksProvider,
            null,
            E(
              AgentsAvailabilityProvider,
              null,
              E(d.React.Fragment, null, E(ui.KeepsCodeLights, { userId: 'u1' }), E(SkyProbe), E(NextSearchPage)),
            ),
          ),
        ),
      ),
    );
    await d.waitFor(() => d.q('[data-next-search-input]'), { what: 'search input' });
    await d.setValue(d.q('[data-next-search-input]'), 'folder');
    await d.waitFor(() => d.q('[data-next-search-empty]'), { what: 'empty search result' });
    assert.equal(seenUrls.includes('/api/code/threads/lights'), false, `unexpected code lights fetch: ${seenUrls.join(', ')}`);
    assert.equal(store.getCodeLightsSnapshot().status, 'off');
    assert.equal(store.getCodeLightsSnapshot().enabled, false);
    assert.equal(d.q('[data-next-code-lights-group]'), null);
    assert.equal(d.q('[data-next-code-lights-error]'), null);
    assert.equal(d.q('[data-next-code-light-hit]'), null);
    assert.equal(skyOut.tasks, baseTasks, 'returns exact same taskLights reference when flag is off');
    assert.equal(skyOut.known, false, 'keeps exact same known flag when flag is off');
  });
});
