'use strict';
// Cross-mode contract & regression tests for ONE-APP Step 5:
// - all 4 modes fail closed independently
// - all 4 URL builders reject Diary, encoded traversal, and cross-origin paths
// - NextChatGround offers "Use unified chat" after "Chat as today"
// - NextCodePage, NextChatGround, and NextTasks unmount T3 iframes & skip /api/t3/status when occluded by Settings
// - Transition race: useT3BridgeStatus refuses /api/t3/status whenever window.location.hash is #/diary
const assert = require('node:assert/strict');
const test = require('node:test');
const { startServer, withDom } = require('./v2-dom-harness.cjs');
const { madeUp, tick } = require('../../qa/made-up-tab.cjs');

let server;
test.before(async () => { server = await startServer(); });
test.after(async () => { await server.close(); });

const ALL_MODES = ['code', 'chat', 'settings', 'tasks'];
const ALL_ON = { enabled: true, ready: true, basePath: '/t3', authMode: 'noevia-session', modes: ALL_MODES };

function setNextFront(flag = true) {
  let meta = document.querySelector('meta[name="noevia-front"]');
  if (flag) {
    if (!meta) {
      meta = document.createElement('meta');
      meta.setAttribute('name', 'noevia-front');
      document.head.appendChild(meta);
    }
    meta.setAttribute('content', 'next');
    document.documentElement.setAttribute('data-front', 'next');
  } else {
    meta?.remove();
    document.documentElement.removeAttribute('data-front');
  }
}

test('t3-bridge: all 4 modes fail closed independently', async () => {
  const { parseT3StatusForMode } = await server.ssrLoadModule('/src/v2/next/menu/code/t3-bridge.ts');

  for (const activeMode of ALL_MODES) {
    const status = {
      enabled: true,
      ready: true,
      basePath: '/t3',
      authMode: 'noevia-session',
      modes: [activeMode],
    };
    for (const queryMode of ALL_MODES) {
      const parsed = parseT3StatusForMode(status, queryMode);
      if (queryMode === activeMode) {
        assert.deepEqual(parsed, {
          status: 'ready',
          basePath: '/t3',
          authMode: 'noevia-session',
          modes: [activeMode],
        }, `expected ${queryMode} ready when modes=[${activeMode}]`);
      } else {
        assert.deepEqual(parsed, { status: 'off' }, `expected ${queryMode} off when modes=[${activeMode}]`);
      }
    }
  }

  for (const mode of ALL_MODES) {
    assert.deepEqual(
      parseT3StatusForMode({ enabled: false, ready: true, basePath: '/t3', modes: ALL_MODES }, mode),
      { status: 'off' },
      `expected ${mode} off when enabled=false`,
    );
    assert.deepEqual(
      parseT3StatusForMode({ enabled: true, ready: true, basePath: '/t3/diary', modes: ALL_MODES }, mode),
      { status: 'error' },
      `expected ${mode} error when basePath targets diary`,
    );
    assert.deepEqual(
      parseT3StatusForMode({ enabled: true, ready: true, basePath: '/t3', modes: [] }, mode),
      { status: 'off' },
      `expected ${mode} off when modes=[]`,
    );
  }
});

test('t3-bridge: all 4 URL builders emit same-origin embed URLs and reject Diary / traversal / external', async () => {
  const {
    buildT3EmbedUrl,
    buildT3ChatEmbedUrl,
    buildT3ChatFullUrl,
    t3SettingsFrameUrl,
    t3TasksFrameUrl,
  } = await server.ssrLoadModule('/src/v2/next/menu/code/t3-bridge.ts');

  assert.equal(buildT3EmbedUrl('/t3'), '/t3/?embed=noevia');
  assert.equal(buildT3ChatEmbedUrl('/t3'), '/t3/?embed=noevia&room=chat');
  assert.equal(buildT3ChatFullUrl('/t3'), '/t3/?room=chat');
  assert.equal(t3SettingsFrameUrl('/t3', 'providers'), '/t3/settings?embed=noevia&section=providers');
  assert.equal(t3SettingsFrameUrl('/t3', 'schedules'), '/t3/settings?embed=noevia&section=schedules');
  assert.equal(t3TasksFrameUrl('/t3'), '/t3/tasks?embed=noevia');

  const badBases = [
    '',
    '/',
    '//evil.example/t3',
    'https://evil.example/t3',
    'javascript:alert(1)',
    '/t3/diary',
    '/t3/DIARY',
    '/t3/journal',
    '/t3/notes-to-check',
    '/t3/%64iary',
    '/t3/%2564iary',
    '/t3/../diary',
    '/t3/%2f/evil',
    '/t3\\evil',
    '/t3?a=1',
    '/t3#frag',
  ];

  for (const bad of badBases) {
    assert.equal(buildT3EmbedUrl(bad), null, `code must reject ${JSON.stringify(bad)}`);
    assert.equal(buildT3ChatEmbedUrl(bad), null, `chat must reject ${JSON.stringify(bad)}`);
    assert.equal(buildT3ChatFullUrl(bad), null, `chat full must reject ${JSON.stringify(bad)}`);
    assert.equal(t3SettingsFrameUrl(bad, 'providers'), null, `settings must reject ${JSON.stringify(bad)}`);
    assert.equal(t3TasksFrameUrl(bad), null, `tasks must reject ${JSON.stringify(bad)}`);
  }

  assert.equal(buildT3EmbedUrl('/t3', { threadId: '../diary' }), null);
  assert.equal(buildT3EmbedUrl('/t3', { fromTaskId: 'diary-1' }), null);
  assert.equal(buildT3ChatEmbedUrl('/t3', 'my-journal'), null);
  assert.equal(buildT3ChatFullUrl('/t3', 'my-journal'), null);
  assert.equal(t3SettingsFrameUrl('/t3', 'diary'), null);
  assert.equal(t3TasksFrameUrl('/t3', { taskId: 'diary-secret' }), null);
});

test('NextChatGround: "Chat as today" shows "Use unified chat" banner and restores iframe', async () => {
  const handler = (rel) => {
    if (rel === '/api/workspace') return { projects: [], freeChats: [] };
    if (rel === '/api/t3/status') return ALL_ON;
    return undefined;
  };
  await withDom(server, { role: 'admin', hash: '#/chat', handler }, async (d) => {
    (await d.ssr('/src/shared/request-cache.ts')).clearRequestCache();
    const { NextChatGround } = await d.ssr('/src/v2/next/rooms/ChatSky.tsx');
    const { WorkspaceProvider } = await d.ssr('/src/v2/data/workspace.tsx');
    const { UnfinishedProvider } = await d.ssr('/src/v2/lib/unfinished.tsx');
    const E = d.React.createElement;
    await d.mount(
      E(UnfinishedProvider, null,
        E(WorkspaceProvider, null,
          E(NextChatGround, null, E('div', { 'data-classic-chat-stub': '' }, 'Classic Chat')))),
    );
    await d.waitFor(() => d.q('[data-t3-chat-frame]'), { what: 'unified chat iframe' });
    await d.click(d.q('[data-next-chat-today]'));
    await d.waitFor(() => d.q('[data-classic-chat-stub]'), { what: 'classic chat stub' });
    assert.equal(d.q('[data-t3-chat-frame]'), null);
    const btn = d.q('[data-t3-chat-use-unified]');
    assert.ok(btn, 'expected Use unified chat button');
    await d.click(btn);
    await d.waitFor(() => d.q('[data-t3-chat-frame]'), { what: 'restored unified chat iframe' });
    assert.equal(d.q('[data-t3-chat-frame]').getAttribute('src'), '/t3/?embed=noevia&room=chat');
  });
});

test('occlusion wall & diary transition guard: Code, Chat, and Tasks stay silent while occluded or on #/diary', async () => {
  // 1. Code
  let codeCalls = 0;
  await withDom(server, {
    role: 'admin',
    hash: '#/agents/more/code',
    handler: (rel) => {
      if (rel === '/api/t3/status') { codeCalls += 1; return ALL_ON; }
      return undefined;
    },
  }, async (d) => {
    try {
      setNextFront(true);
      (await d.ssr('/src/shared/request-cache.ts')).clearRequestCache();
      const { SurfaceOccludedContext } = await d.ssr('/src/v2/shell/surface-occluded.ts');
      const { NextCodePage } = await d.ssr('/src/v2/next/menu/code/index.tsx');
      const { UnfinishedProvider } = await d.ssr('/src/v2/lib/unfinished.tsx');
      const E = d.React.createElement;
      const mountCode = (occluded) => d.mount(
        E(UnfinishedProvider, null,
          E(SurfaceOccludedContext.Provider, { value: occluded }, E(NextCodePage))),
      );
      await mountCode(false);
      await d.waitFor(() => d.q('[data-t3-code-frame]'), { what: 'code iframe visible' });
      const before = codeCalls;
      await mountCode(true);
      await new Promise((r) => setTimeout(r, 30));
      assert.equal(d.q('[data-t3-code-frame]'), null, 'code iframe must unmount when occluded');
      assert.equal(codeCalls, before, 'code must not re-fetch /api/t3/status while occluded');
    } finally {
      setNextFront(false);
    }
  });

  // 2. Chat
  let chatCalls = 0;
  await withDom(server, {
    role: 'admin',
    hash: '#/chat',
    handler: (rel) => {
      if (rel === '/api/workspace') return { projects: [], freeChats: [] };
      if (rel === '/api/t3/status') { chatCalls += 1; return ALL_ON; }
      return undefined;
    },
  }, async (d) => {
    (await d.ssr('/src/shared/request-cache.ts')).clearRequestCache();
    const { SurfaceOccludedContext } = await d.ssr('/src/v2/shell/surface-occluded.ts');
    const { NextChatGround } = await d.ssr('/src/v2/next/rooms/ChatSky.tsx');
    const { WorkspaceProvider } = await d.ssr('/src/v2/data/workspace.tsx');
    const { UnfinishedProvider } = await d.ssr('/src/v2/lib/unfinished.tsx');
    const E = d.React.createElement;
    const mountChat = (occluded) => d.mount(
      E(UnfinishedProvider, null,
        E(WorkspaceProvider, null,
          E(SurfaceOccludedContext.Provider, { value: occluded },
            E(NextChatGround, null, E('div', { 'data-classic-chat-stub': '' }, 'Classic Chat'))))),
    );
    await mountChat(false);
    await d.waitFor(() => d.q('[data-t3-chat-frame]'), { what: 'chat iframe visible' });
    const before = chatCalls;
    await mountChat(true);
    await new Promise((r) => setTimeout(r, 30));
    assert.equal(d.q('[data-t3-chat-frame]'), null, 'chat iframe must unmount when occluded');
    assert.equal(chatCalls, before, 'chat must not re-fetch /api/t3/status while occluded');
  });

  // 3. Tasks
  let tasksCalls = 0;
  const m = madeUp({ tasks: true });
  await withDom(server, {
    role: 'admin',
    hash: '#/agents/our-tasks',
    handler: (rel) => {
      if (rel === '/api/t3/status') { tasksCalls += 1; return ALL_ON; }
      if (rel.startsWith('/api/agents/')) return { schedules: [] };
      return undefined;
    },
  }, async (d) => {
    try {
      setNextFront(true);
      (await d.ssr('/src/shared/request-cache.ts')).clearRequestCache();
      const { SurfaceOccludedContext } = await d.ssr('/src/v2/shell/surface-occluded.ts');
      const { NovieTab } = await d.ssr('/src/v2/data/novie-tab.ts');
      const { NextTasks } = await d.ssr('/src/v2/next/tasks/NextTasks.tsx');
      const { UnfinishedProvider } = await d.ssr('/src/v2/lib/unfinished.tsx');
      const tab = new NovieTab('u1', m.deps);
      await tab.open();
      await tick(25);
      const E = d.React.createElement;
      const mountTasks = (occluded) => d.mount(
        E(UnfinishedProvider, null,
          E(SurfaceOccludedContext.Provider, { value: occluded }, E(NextTasks, { tab }))),
      );
      await mountTasks(false);
      await d.waitFor(() => d.q('[data-t3-tasks-frame]'), { what: 'tasks iframe visible' });
      const before = tasksCalls;
      await mountTasks(true);
      await new Promise((r) => setTimeout(r, 30));
      assert.equal(d.q('[data-t3-tasks-frame]'), null, 'tasks iframe must unmount when occluded');
      assert.equal(tasksCalls, before, 'tasks must not re-fetch /api/t3/status while occluded');
    } finally {
      setNextFront(false);
    }
  });

  // 4. Transition race: even if NextCodePage renders with occluded=false while live hash is #/diary, 0 calls fire.
  let diaryRaceCalls = 0;
  await withDom(server, {
    role: 'admin',
    hash: '#/diary',
    handler: (rel) => {
      if (rel === '/api/t3/status') { diaryRaceCalls += 1; return ALL_ON; }
      return undefined;
    },
  }, async (d) => {
    try {
      setNextFront(true);
      (await d.ssr('/src/shared/request-cache.ts')).clearRequestCache();
      const { SurfaceOccludedContext } = await d.ssr('/src/v2/shell/surface-occluded.ts');
      const { NextCodePage } = await d.ssr('/src/v2/next/menu/code/index.tsx');
      const { UnfinishedProvider } = await d.ssr('/src/v2/lib/unfinished.tsx');
      const E = d.React.createElement;
      await d.mount(
        E(UnfinishedProvider, null,
          E(SurfaceOccludedContext.Provider, { value: false }, E(NextCodePage))),
      );
      await new Promise((r) => setTimeout(r, 30));
      assert.equal(diaryRaceCalls, 0, 'must never call /api/t3/status on #/diary during transition');
      assert.equal(d.q('[data-t3-code-frame]'), null, 'must never mount code iframe on #/diary');
    } finally {
      setNextFront(false);
    }
  });
});
