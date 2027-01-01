'use strict';
// Verification suite for pure-web same-tab logout/401 account-cache isolation,
// cross-account claimDeviceState isolation, WorkspaceProvider mobile wake freshness,
// and micro-blur wake refetch throttling (usePolled, DiaryStorage).
const test = require('node:test');
const assert = require('node:assert/strict');
const { startServer, withDom, json } = require('./v2-dom-harness.cjs');

let server;
test.before(async () => { server = await startServer(); });
test.after(async () => { await server.close(); });

function setVisibility(w, state) {
  Object.defineProperty(w.document, 'visibilityState', { configurable: true, get: () => state });
  w.document.dispatchEvent(new w.Event('visibilitychange'));
}

function makePageShowEvent(w, persisted) {
  const ev = new w.Event('pageshow');
  Object.defineProperty(ev, 'persisted', { value: persisted });
  return ev;
}

test('same-tab clearDeviceState() isolates all 7 stores (ACCOUNT_ISOLATION_CLEARED=7/7)', async () => {
  let syncCalls = 0;
  let historyCalls = 0;
  let archivedValue = 7;

  await withDom(server, {
    role: 'member',
    handler: (url, method) => {
      if (url === '/api/workspace') {
        return json({ projects: [{ id: 'p1', name: 'P1', sourceFolders: ['folder-a'] }], freeChats: [{ id: 'c-arch', title: 'Arch', updatedAt: 1, createdAt: 1 }], projectChats: {} });
      }
      if (url.startsWith('/api/projects/p1/sources/sync') && method === 'POST') {
        syncCalls += 1;
        return json({ ok: true, skipped: [] });
      }
      if (url.startsWith('/api/chats/c-arch/history')) {
        historyCalls += 1;
        if (archivedValue < 0) return json({ error: 'offline' }, 503);
        return json({ history: [], revision: 1, archived: archivedValue });
      }
      return undefined;
    },
  }, async (d) => {
    const { React, ssr, mount, settle } = d;
    const device = await ssr('/src/shared/account-device-state.ts');
    const chatTools = await ssr('/src/v2/data/chat-tools.ts');
    const loopDepth = await ssr('/src/v2/data/loop-depth.ts');
    const newChat = await ssr('/src/v2/data/new-chat.ts');
    const sourceSync = await ssr('/src/v2/data/use-source-sync.ts');
    const useChatMod = await ssr('/src/v2/data/use-chat.ts');
    const workspace = await ssr('/src/v2/data/workspace.tsx');
    const lastProj = await ssr('/src/v2/data/code-last-project.ts');
    const keptStarts = await ssr('/src/v2/data/code-kept-starts.ts');

    // Claim for user-a and seed all 7 stores
    device.claimDeviceState('user-a');

    // 1. chat-tools
    chatTools.chooseWebMode('c1', 'on');
    assert.equal(chatTools.webModeFor('c1'), 'on');
    assert.ok(d.w.sessionStorage.getItem(device.CHAT_WEB_MODES_KEY));

    // 2. loop-depth
    loopDepth.chooseLoopDepth('c1', 4);
    assert.equal(loopDepth.chosenLoopDepth('c1'), 4);

    // 3. new-chat
    newChat.queueProjectChat({ chatId: 'c-new', projectId: 'p1', text: 'hi' });
    assert.ok(newChat.peekProjectChat('c-new'));

    // 4. use-source-sync (seed cooldown & check repeat does not refetch)
    function SyncProbe() {
      sourceSync.useSourceSync({ id: 'p1', sourceFolders: ['folder-a'] }, async () => {});
      return React.createElement('span', null, 'sync');
    }
    await mount(React.createElement(SyncProbe));
    await settle(25);
    assert.equal(syncCalls, 1, 'initial sync fires once');
    await mount(React.createElement('span', null, 'idle'));
    await mount(React.createElement(SyncProbe));
    await settle(25);
    assert.equal(syncCalls, 1, 'cooldown prevents immediate second sync before clear');

    // 5. use-chat archivedCounts (seed via real fetchChatHistoryRevision inside useChat)
    let seenArchived = -1;
    function ChatProbe({ chatId }) {
      const chat = useChatMod.useChat(chatId, null, true, null);
      seenArchived = chat.archived;
      return React.createElement('span', null, String(chat.archived));
    }
    await mount(React.createElement(workspace.WorkspaceProvider, null, React.createElement(ChatProbe, { chatId: 'c-arch' })));
    await settle(30);
    assert.equal(historyCalls, 1, 'initial history loaded');
    assert.equal(seenArchived, 7, 'archivedCounts seeded to 7');

    // 6. code-last-project
    lastProj.setLastProject('proj-a');
    assert.equal(lastProj.lastProject(), 'proj-a');
    assert.equal(d.w.localStorage.getItem(device.CODE_PROJECT_KEY), JSON.stringify('proj-a'));

    // 7. code-kept-starts
    keptStarts.keepStart('user-a', 'task-1', {
      repository: 'org/repo',
      prompt: 'do something',
      capabilities: ['read'],
      domains: [],
    });
    assert.ok(d.w.localStorage.getItem(`${device.CODE_SENT_PREFIX}user-a`));
    assert.ok(keptStarts.keptStart('user-a', 'task-1'));

    // Trigger same-tab logout / 401 clear
    device.clearDeviceState();

    // Assert zero leftovers across all 7 stores
    let cleared = 0;

    // 1. chat-tools
    assert.equal(chatTools.webModeFor('c1'), 'auto');
    assert.equal(d.w.sessionStorage.getItem(device.CHAT_WEB_MODES_KEY), null);
    cleared += 1;

    // 2. loop-depth
    assert.equal(loopDepth.chosenLoopDepth('c1'), undefined);
    cleared += 1;

    // 3. new-chat
    assert.equal(newChat.peekProjectChat('c-new'), null);
    cleared += 1;

    // 4. use-source-sync (remounting immediately after clear must sync again because cooldown was wiped)
    await mount(React.createElement(SyncProbe));
    await settle(25);
    assert.equal(syncCalls, 2, 'use-source-sync cooldown cleared by clearDeviceState');
    cleared += 1;

    // 5. use-chat archivedCounts (if server fails on reload, archived starts at 0 not stale 7)
    archivedValue = -1;
    await mount(React.createElement(workspace.WorkspaceProvider, null, React.createElement(ChatProbe, { chatId: 'c-arch' })));
    await settle(30);
    assert.equal(seenArchived, 0, 'archivedCounts cleared by clearDeviceState');
    cleared += 1;

    // 6. code-last-project
    assert.equal(lastProj.lastProject(), '');
    assert.equal(d.w.localStorage.getItem(device.CODE_PROJECT_KEY), null);
    cleared += 1;

    // 7. code-kept-starts
    assert.equal(d.w.localStorage.getItem(`${device.CODE_SENT_PREFIX}user-a`), null);
    assert.equal(keptStarts.keptStart('user-a', 'task-1'), null);
    cleared += 1;

    console.log(`# ACCOUNT_ISOLATION_CLEARED=${cleared}/7`);
    assert.equal(cleared, 7);
  });
});

test('cross-account claimDeviceState(user-b) drops user-a storage and keeps user-b storage', async () => {
  await withDom(server, { role: 'member', handler: () => undefined }, async (d) => {
    const device = await d.ssr('/src/shared/account-device-state.ts');

    // Seed under user-a
    device.claimDeviceState('user-a');
    d.w.localStorage.setItem(device.CODE_PROJECT_KEY, JSON.stringify('proj-a'));
    d.w.localStorage.setItem(`${device.CODE_SENT_PREFIX}user-a`, JSON.stringify([{ id: 't1' }]));
    d.w.sessionStorage.setItem(device.CHAT_WEB_MODES_KEY, JSON.stringify({ c1: 'on' }));

    // Switch to user-b: all user-a entries must be cleared
    device.claimDeviceState('user-b');
    assert.equal(d.w.localStorage.getItem(device.CODE_PROJECT_KEY), null, 'user-a codeProject cleared');
    assert.equal(d.w.localStorage.getItem(`${device.CODE_SENT_PREFIX}user-a`), null, 'user-a codeSent cleared');
    assert.equal(d.w.sessionStorage.getItem(device.CHAT_WEB_MODES_KEY), null, 'user-a chat-web-modes cleared');

    // Seed under user-b and re-claim as user-b: user-b entries must persist
    d.w.localStorage.setItem(device.CODE_PROJECT_KEY, JSON.stringify('proj-b'));
    d.w.localStorage.setItem(`${device.CODE_SENT_PREFIX}user-b`, JSON.stringify([{ id: 't2' }]));
    d.w.sessionStorage.setItem(device.CHAT_WEB_MODES_KEY, JSON.stringify({ c2: 'off' }));

    device.claimDeviceState('user-b');
    assert.equal(d.w.localStorage.getItem(device.CODE_PROJECT_KEY), JSON.stringify('proj-b'), 'user-b codeProject persists');
    assert.equal(d.w.localStorage.getItem(`${device.CODE_SENT_PREFIX}user-b`), JSON.stringify([{ id: 't2' }]), 'user-b codeSent persists');
    assert.equal(d.w.sessionStorage.getItem(device.CHAT_WEB_MODES_KEY), JSON.stringify({ c2: 'off' }), 'user-b chat-web-modes persists');
  });
});

test('WorkspaceProvider refreshes on >=30s hidden wake and persisted pageshow only', async () => {
  let workspaceReads = 0;
  await withDom(server, {
    role: 'member',
    handler: (url) => {
      if (url === '/api/workspace') {
        workspaceReads += 1;
        return json({ projects: [], freeChats: [], projectChats: {} });
      }
      return undefined;
    },
  }, async (d) => {
    const { React, ssr, mount, settle } = d;
    const origNow = Date.now;
    let fakeNow = 1_000_000;
    Date.now = () => fakeNow;
    try {
      const workspace = await ssr('/src/v2/data/workspace.tsx');
      await mount(React.createElement(workspace.WorkspaceProvider, null, React.createElement('span', null, 'ws')));
      await settle(25);
      const base = workspaceReads;
      assert.ok(base >= 1, 'initial workspace load happened');

      // Short hide (2s): must NOT refresh
      setVisibility(d.w, 'hidden');
      fakeNow += 2_000;
      setVisibility(d.w, 'visible');
      await settle(25);
      const shortExtra = workspaceReads - base;
      assert.equal(shortExtra, 0, 'short hidden wake skips refresh');

      // Long hide (35s): must trigger exactly 1 refresh
      setVisibility(d.w, 'hidden');
      fakeNow += 35_000;
      setVisibility(d.w, 'visible');
      await settle(25);
      const longExtra = workspaceReads - base - shortExtra;
      assert.equal(longExtra, 1, 'long hidden wake refreshes once');

      // Non-persisted pageshow: must NOT refresh
      d.w.dispatchEvent(makePageShowEvent(d.w, false));
      await settle(25);
      assert.equal(workspaceReads - base - shortExtra - longExtra, 0, 'non-persisted pageshow skips refresh');

      // Persisted pageshow (bfcache restore): must trigger 1 refresh
      d.w.dispatchEvent(makePageShowEvent(d.w, true));
      await settle(25);
      const pageshowExtra = workspaceReads - base - shortExtra - longExtra;
      assert.equal(pageshowExtra, 1, 'persisted pageshow refreshes once');

      console.log(`# WORKSPACE_WAKE: short_extra=${shortExtra} long_extra=${longExtra} pageshow_extra=${pageshowExtra}`);
    } finally {
      Date.now = origNow;
    }
  });
});

test('usePolled and DiaryStorage throttle micro-blur double wake refetches', async () => {
  let storageReads = 0;
  await withDom(server, {
    role: 'member',
    handler: (url) => {
      if (url === '/api/diary/storage-status') {
        storageReads += 1;
        return json({ mode: 'managed', backup: 'complete', lastBackedUp: null });
      }
      if (url === '/api/diary/storage-kind') {
        return json({ kind: 'local' });
      }
      return undefined;
    },
  }, async (d) => {
    const { React, ssr, mount, settle } = d;
    const origNow = Date.now;
    let fakeNow = 2_000_000;
    Date.now = () => fakeNow;
    try {
      // 1. usePolled(load, 60_000)
      const { usePolled } = await ssr('/src/v2/data/poll.ts');
      let loadCalls = 0;
      function PollProbe() {
        usePolled(() => { loadCalls += 1; return Promise.resolve({ ok: true }); }, 60_000);
        return React.createElement('span', null, 'poll');
      }
      await mount(React.createElement(PollProbe));
      await settle(25);
      assert.equal(loadCalls, 1, 'initial poll loaded');

      // Micro-blur: hidden 2s -> visible: 0 extra calls
      setVisibility(d.w, 'hidden');
      fakeNow += 2_000;
      setVisibility(d.w, 'visible');
      await settle(25);
      const pollShortExtra = loadCalls - 1;
      assert.equal(pollShortExtra, 0, 'usePolled skips immediate refresh within 10s');

      // Real away: hidden 12s -> visible: 1 immediate call
      setVisibility(d.w, 'hidden');
      fakeNow += 12_000;
      setVisibility(d.w, 'visible');
      await settle(25);
      const pollLongExtra = loadCalls - 1 - pollShortExtra;
      assert.equal(pollLongExtra, 1, 'usePolled refreshes immediately after >=10s');

      // 2. DiaryStorage useStorageHealth double-wake throttle
      const { useStorageHealth } = await ssr('/src/v2/surfaces/DiaryStorage.tsx');
      function DiaryProbe() {
        useStorageHealth(0);
        return React.createElement('span', null, 'diary');
      }
      storageReads = 0;
      await mount(React.createElement(DiaryProbe));
      await settle(25);
      assert.equal(storageReads, 1, 'initial storage read happened');

      // Advance past 5s throttle window, then fire visibilitychange + focus within 50ms
      fakeNow += 6_000;
      setVisibility(d.w, 'visible');
      await settle(10);
      fakeNow += 50;
      d.w.dispatchEvent(new d.w.Event('focus'));
      await settle(25);
      const diaryDoublePolls = storageReads - 1;
      assert.equal(diaryDoublePolls, 1, 'visibilitychange + focus within 50ms polls once, not twice');

      // After another >= 5s, it polls again
      fakeNow += 5_500;
      d.w.dispatchEvent(new d.w.Event('focus'));
      await settle(25);
      assert.equal(storageReads, 3, 'polls again after >=5s');

      console.log(`# WAKE_THROTTLE: poll_short_extra=${pollShortExtra} poll_long_extra=${pollLongExtra} diary_double_polls=${diaryDoublePolls}`);
    } finally {
      Date.now = origNow;
    }
  });
});
