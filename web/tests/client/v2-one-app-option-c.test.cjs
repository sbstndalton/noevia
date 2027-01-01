'use strict';
// Unit & jsdom tests for ONE-APP Option C (H51a / pb245) cross-origin frame handover:
// - Status parsing (Option C, backward-compat same-origin, OFF, fail-closed invalid origin/handoverPath)
// - Handover POST validation (CSRF header, pre-fetch targetPath guards, response validator, zero ticket leaks, single-use fresh mint)
// - Strict cross-origin postMessage (ev.origin === expectedOrigin && ev.source === frameWin) across ALL 4 hosts
// - "Open full screen" cross-origin fresh handover mint (Code + Chat, non-embedded targetPath)
// - Zero /api/t3/status and zero /api/t3/handover calls from Diary (#diary, #/diary, #/diary/2027-01-01), Locked Novie, and Privacy/Appearance Settings
const assert = require('node:assert/strict');
const test = require('node:test');
const { startServer, withDom } = require('./v2-dom-harness.cjs');
const { madeUp, tick } = require('../../qa/made-up-tab.cjs');

let server;
test.before(async () => { server = await startServer(); });
test.after(async () => { await server.close(); });

const FRAME_ORIGIN = 'https://next.example';
const HANDOVER_PATH = '/api/t3/handover';
const ALL_MODES = ['code', 'chat', 'settings', 'tasks'];
const OPT_C_STATUS = {
  enabled: true,
  ready: true,
  basePath: '/t3',
  origin: FRAME_ORIGIN,
  handoverPath: HANDOVER_PATH,
  authMode: 'noevia-handover',
  modes: ALL_MODES,
};
const VALID_CSRF = 'A'.repeat(43);

const jsonRes = (body, status = 200) => new Response(JSON.stringify(body), {
  status,
  headers: { 'content-type': 'application/json' },
});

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

test('option-c: safeT3Origin & safeT3HandoverPath enforce canonical allowlists', async () => {
  const { safeT3Origin, safeT3HandoverPath } = await server.ssrLoadModule('/src/v2/next/menu/code/t3-bridge.ts');

  assert.equal(safeT3Origin('https://next.example'), 'https://next.example');
  assert.equal(safeT3Origin('https://next.example/'), 'https://next.example');
  assert.equal(safeT3Origin('http://127.0.0.1:4123'), 'http://127.0.0.1:4123');

  for (const badOrigin of [
    '', 'null', '*', ' https://next.example', 'https://next.example ',
    'https://next.example/t3', 'https://next.example/t3/',
    'https://next.example?a=1', 'https://next.example?',
    'https://next.example#h', 'https://user:pass@next.example',
    'https://NEXT.example', 'https://next.example:443',
    'javascript:alert(1)', 'data:text/html,hi', 'ftp://next.example',
    'https://diary.example', 'https://next.example\n',
    'https://next.example\\evil', 'https://next.%64omain.example',
    null, undefined, 123,
  ]) {
    assert.equal(safeT3Origin(badOrigin), null, `expected origin reject for ${JSON.stringify(badOrigin)}`);
  }

  assert.equal(safeT3HandoverPath('/api/t3/handover'), '/api/t3/handover');
  assert.equal(safeT3HandoverPath('/api/v2/t3/handover'), '/api/v2/t3/handover');

  for (const badHp of [
    '', '/t3/handover', '/api/', '/api/t3/handover/', '/api//t3/handover',
    '/api/../diary', '/api/t3/../handover', '/api/t3/handover?x=1',
    '/api/t3/handover#h', '/api/t3/%68andover', '/api/t3\\handover',
    '/api/diary/handover', '/api/journal/handover', '/api/notes-to-check/handover',
    'https://evil.example/api/t3/handover', '//evil.example/api/t3/handover',
    '/api/t3/handover\n', '/api/t3/handover foo', null, undefined, 7,
  ]) {
    assert.equal(safeT3HandoverPath(badHp), null, `expected handoverPath reject for ${JSON.stringify(badHp)}`);
  }
});

test('option-c: parseT3StatusForMode supports Option C, same-origin backward compat, OFF, and fails closed', async () => {
  const { parseT3StatusForMode } = await server.ssrLoadModule('/src/v2/next/menu/code/t3-bridge.ts');

  for (const mode of ALL_MODES) {
    assert.deepEqual(parseT3StatusForMode(OPT_C_STATUS, mode), {
      status: 'ready',
      basePath: '/t3',
      authMode: 'noevia-handover',
      modes: ALL_MODES,
      origin: FRAME_ORIGIN,
      handoverPath: HANDOVER_PATH,
    });
  }

  // Same-origin backward compat: origin & handoverPath omitted or null.
  assert.deepEqual(
    parseT3StatusForMode({ enabled: true, ready: true, basePath: '/t3', authMode: 'noevia-session', modes: ['code'] }, 'code'),
    { status: 'ready', basePath: '/t3', authMode: 'noevia-session', modes: ['code'] },
  );
  assert.deepEqual(
    parseT3StatusForMode({ enabled: true, ready: true, basePath: '/t3', origin: null, handoverPath: null, authMode: 'noevia-session', modes: ['code'] }, 'code'),
    { status: 'ready', basePath: '/t3', authMode: 'noevia-session', modes: ['code'] },
  );

  // OFF
  assert.deepEqual(
    parseT3StatusForMode({ enabled: false, ready: false, basePath: '/t3', authMode: 'noevia-session', modes: [] }, 'code'),
    { status: 'off' },
  );

  // Fail-closed: origin without handoverPath, invalid origin, or invalid handoverPath.
  assert.deepEqual(
    parseT3StatusForMode({ enabled: true, ready: true, basePath: '/t3', origin: FRAME_ORIGIN, modes: ALL_MODES }, 'code'),
    { status: 'error' },
  );
  assert.deepEqual(
    parseT3StatusForMode({ enabled: true, ready: true, basePath: '/t3', origin: FRAME_ORIGIN, handoverPath: null, modes: ALL_MODES }, 'code'),
    { status: 'error' },
  );
  assert.deepEqual(
    parseT3StatusForMode({ enabled: true, ready: true, basePath: '/t3', origin: 'null', handoverPath: HANDOVER_PATH, modes: ALL_MODES }, 'code'),
    { status: 'error' },
  );
  assert.deepEqual(
    parseT3StatusForMode({ enabled: true, ready: true, basePath: '/t3', origin: `${FRAME_ORIGIN}/t3`, handoverPath: HANDOVER_PATH, modes: ALL_MODES }, 'code'),
    { status: 'error' },
  );
  assert.deepEqual(
    parseT3StatusForMode({ enabled: true, ready: true, basePath: '/t3', origin: FRAME_ORIGIN, handoverPath: '/t3/handover', modes: ALL_MODES }, 'code'),
    { status: 'error' },
  );
  assert.deepEqual(
    parseT3StatusForMode({ enabled: true, ready: true, basePath: '/t3', origin: FRAME_ORIGIN, handoverPath: '/api/diary/handover', modes: ALL_MODES }, 'code'),
    { status: 'error' },
  );
});

test('option-c: buildT3FullUrl emits non-embedded URLs and rejects unsafe inputs', async () => {
  const { buildT3FullUrl } = await server.ssrLoadModule('/src/v2/next/menu/code/t3-bridge.ts');
  assert.equal(buildT3FullUrl('/t3'), '/t3/');
  assert.equal(buildT3FullUrl('/t3/', { threadId: 'thr-1' }), '/t3/threads/thr-1');
  assert.equal(buildT3FullUrl('/t3', { fromTaskId: 'task-9' }), '/t3/?fromTask=task-9');
  assert.equal(buildT3FullUrl('/t3', { threadId: 'thr-1', fromTaskId: 'task-9' }), '/t3/threads/thr-1?fromTask=task-9');
  assert.doesNotMatch(buildT3FullUrl('/t3', { threadId: 'thr-1', fromTaskId: 'task-9' }), /embed=noevia/);
  assert.equal(buildT3FullUrl('/t3/diary'), null);
  assert.equal(buildT3FullUrl('/t3', { threadId: '../diary' }), null);
  assert.equal(buildT3FullUrl('/t3', { fromTaskId: 'journal-1' }), null);
});

test('option-c: isSafeHandoverTargetPath & validateHandoverResponse fail closed', async () => {
  const { isSafeHandoverTargetPath, validateHandoverResponse } = await server.ssrLoadModule('/src/v2/next/menu/code/t3-bridge.ts');

  assert.equal(isSafeHandoverTargetPath('/t3', '/t3'), true);
  assert.equal(isSafeHandoverTargetPath('/t3/', '/t3'), true);
  assert.equal(isSafeHandoverTargetPath('/t3/?embed=noevia', '/t3'), true);
  assert.equal(isSafeHandoverTargetPath('/t3/threads/thr-1?embed=noevia&fromTask=task-9', '/t3'), true);
  assert.equal(isSafeHandoverTargetPath('/t3/settings?embed=noevia&section=providers', '/t3'), true);
  assert.equal(isSafeHandoverTargetPath('/t3/tasks?embed=noevia&task=t-1', '/t3'), true);

  for (const badTarget of [
    '', '/other/', 'https://evil.example/t3/', '//evil.example/t3/',
    '/t3/_handover', '/t3/_handover/', '/t3/_handover?x=1', '/t3/%5fhandover',
    '/t3/threads/1#frag', '/t3/../diary', '/t3/diary', '/t3/%64iary', '/t3/%2564iary',
    '/t3/journal', '/t3/notes-to-check', '/t3\\evil', '/t3//double',
    '/t3/?x=https://evil.example', '/t3/bad\nline', `/t3/${'a'.repeat(1025)}`,
    null, undefined,
  ]) {
    assert.equal(isSafeHandoverTargetPath(badTarget, '/t3'), false, `expected targetPath reject for ${JSON.stringify(badTarget)}`);
  }

  const goodUrl = `${FRAME_ORIGIN}/t3/_handover#abcdefghijklmnopqrstuvwxyz0123456789ABCDEFG`;
  assert.deepEqual(
    validateHandoverResponse({ handoverUrl: goodUrl, frameOrigin: FRAME_ORIGIN, expiresInSec: 20, expiresAtMs: 1767277220000 }, FRAME_ORIGIN, '/t3'),
    { handoverUrl: goodUrl, frameOrigin: FRAME_ORIGIN, expiresInSec: 20, expiresAtMs: 1767277220000 },
  );
  // frameOrigin optional if omitted
  assert.deepEqual(
    validateHandoverResponse({ handoverUrl: goodUrl }, FRAME_ORIGIN, '/t3'),
    { handoverUrl: goodUrl, frameOrigin: FRAME_ORIGIN },
  );

  for (const badResp of [
    null,
    {},
    { handoverUrl: 'https://evil.example/t3/_handover#tok' },
    { handoverUrl: `${FRAME_ORIGIN}/t3/other#tok` },
    { handoverUrl: `${FRAME_ORIGIN}/t3/_handover?ticket=tok` },
    { handoverUrl: `${FRAME_ORIGIN}/t3/_handover?ticket=tok#tok` },
    { handoverUrl: `${FRAME_ORIGIN}/t3/_handover?#tok` },
    { handoverUrl: `${FRAME_ORIGIN}/t3/_handover#` },
    { handoverUrl: `${FRAME_ORIGIN}/t3/_handover` },
    { handoverUrl: `${FRAME_ORIGIN}/t3/_handover#tok\n` },
    { handoverUrl: `${FRAME_ORIGIN}/t3/_handover#bad<script>` },
    { handoverUrl: goodUrl, frameOrigin: 'https://evil.example' },
    { handoverUrl: goodUrl, frameOrigin: 'null' },
    { handoverUrl: goodUrl, frameOrigin: '' },
  ]) {
    assert.equal(validateHandoverResponse(badResp, FRAME_ORIGIN, '/t3'), null, `expected response reject for ${JSON.stringify(badResp)}`);
  }
});

test('option-c: requestT3Handover sends CSRF, validates pre-fetch, handles 401/403/429/503, and leaks zero tickets', async () => {
  const secretTicket = 'SECRET_TICKET_NEVER_LEAK_0123456789abcdefgh';
  const calls = [];
  const consoleLines = [];
  const origConsole = { log: console.log, warn: console.warn, error: console.error, info: console.info };
  let respStatus = 200;

  await withDom(server, {
    role: 'admin',
    hash: '#/agents/more/code',
  }, async (d) => {
    const origFetch = global.fetch;
    global.fetch = async (input, init = {}) => {
      const rel = String(input).replace(/^https?:\/\/[^/]+/, '');
      if (rel === HANDOVER_PATH) {
        calls.push({
          method: init?.method,
          headers: init?.headers,
          body: init?.body,
          credentials: init?.credentials,
          cache: init?.cache,
        });
        if (respStatus !== 200) return jsonRes({ error: `err-${respStatus}` }, respStatus);
        return jsonRes({
          handoverUrl: `${FRAME_ORIGIN}/t3/_handover#${secretTicket}`,
          frameOrigin: FRAME_ORIGIN,
          expiresInSec: 20,
          expiresAtMs: Date.now() + 20_000,
        });
      }
      return origFetch(input, init);
    };
    document.cookie = `cowork_csrf=${VALID_CSRF}; Path=/`;
    for (const k of ['log', 'warn', 'error', 'info']) {
      console[k] = (...args) => { consoleLines.push(args.map(String).join(' ')); };
    }
    try {
      const { requestT3Handover } = await d.ssr('/src/v2/next/menu/code/t3-bridge.ts');

      // Pre-fetch rejections: ZERO POST calls.
      for (const badTarget of ['/t3/diary', '/t3/../diary', '/t3/_handover', '/t3/%64iary', '/t3/#frag']) {
        const r = await requestT3Handover({ handoverPath: HANDOVER_PATH, expectedOrigin: FRAME_ORIGIN, basePath: '/t3', targetPath: badTarget });
        assert.equal(r.ok, false);
      }
      assert.equal(calls.length, 0, 'invalid targets must not hit network');

      // Valid request sends X-CSRF-Token, same-origin credentials, no-store.
      const ok = await requestT3Handover({ handoverPath: HANDOVER_PATH, expectedOrigin: FRAME_ORIGIN, basePath: '/t3', targetPath: '/t3/?embed=noevia' });
      assert.equal(ok.ok, true);
      assert.equal(calls.length, 1);
      assert.equal(calls[0].method, 'POST');
      assert.equal(calls[0].credentials, 'same-origin');
      assert.equal(calls[0].cache, 'no-store');
      assert.equal(calls[0].headers['X-CSRF-Token'], VALID_CSRF);
      assert.deepEqual(JSON.parse(calls[0].body), { targetPath: '/t3/?embed=noevia' });

      // Error codes 401/403/429/503.
      for (const code of [401, 403, 429, 503]) {
        respStatus = code;
        const r = await requestT3Handover({ handoverPath: HANDOVER_PATH, expectedOrigin: FRAME_ORIGIN, basePath: '/t3', targetPath: '/t3/?embed=noevia' });
        assert.deepEqual(r, { ok: false, code });
      }

      // Zero leaks in console or storage.
      assert.ok(!consoleLines.join('\n').includes(secretTicket), 'ticket leaked to console');
      for (const store of [window.localStorage, window.sessionStorage]) {
        for (let i = 0; i < store.length; i += 1) {
          const k = store.key(i);
          assert.ok(!String(store.getItem(k)).includes(secretTicket), `ticket leaked to storage key ${k}`);
        }
      }
    } finally {
      global.fetch = origFetch;
      Object.assign(console, origConsole);
    }
  });
});

test('option-c: all 4 hosts mint fresh single-use tickets, reject spoofed parent/evil/null/wrong-source postMessage, and accept exact frameOrigin', async () => {
  let ticketSeq = 0;
  const issuedTickets = [];
  const mintTargets = [];

  const makeHandler = (extra) => (rel, method, body) => {
    if (rel === '/api/workspace') return { projects: [], freeChats: [] };
    if (rel === '/api/features') return { flags: { codeHarness: true, nextPage: true, tryNew: true } };
    if (rel === '/api/code/active') return { tasks: [], total: 0 };
    if (rel === '/api/t3/status') return OPT_C_STATUS;
    if (rel === HANDOVER_PATH) {
      ticketSeq += 1;
      const ticket = `ticket_${ticketSeq}_${'x'.repeat(24)}`;
      issuedTickets.push(ticket);
      mintTargets.push(body?.targetPath);
      return jsonRes({
        handoverUrl: `${FRAME_ORIGIN}/t3/_handover#${ticket}`,
        frameOrigin: FRAME_ORIGIN,
        expiresInSec: 20,
        expiresAtMs: Date.now() + 20_000,
      });
    }
    return extra ? extra(rel, method, body) : undefined;
  };

  async function verifyPostMessageWall(d, frame, startHash, backTaskId) {
    // 1. Spoofed parent origin (window.location.origin) with valid frameWin MUST be REJECTED!
    await d.act(async () => {
      window.dispatchEvent(new window.MessageEvent('message', {
        origin: window.location.origin,
        source: frame.contentWindow,
        data: { type: 'noevia:back-to-task', taskId: 'spoof-parent-origin' },
      }));
    });
    assert.equal(window.location.hash, startHash, 'spoofed parent origin MUST be rejected');

    // 2. Evil origin with valid frameWin MUST be REJECTED!
    await d.act(async () => {
      window.dispatchEvent(new window.MessageEvent('message', {
        origin: 'https://evil.example',
        source: frame.contentWindow,
        data: { type: 'noevia:back-to-task', taskId: 'spoof-evil-origin' },
      }));
    });
    assert.equal(window.location.hash, startHash, 'evil origin MUST be rejected');

    // 3. "null" origin with valid frameWin MUST be REJECTED!
    await d.act(async () => {
      window.dispatchEvent(new window.MessageEvent('message', {
        origin: 'null',
        source: frame.contentWindow,
        data: { type: 'noevia:back-to-task', taskId: 'spoof-null-origin' },
      }));
    });
    assert.equal(window.location.hash, startHash, 'null origin MUST be rejected');

    // 4. Right frameOrigin with WRONG ev.source (window / null) MUST be REJECTED!
    await d.act(async () => {
      window.dispatchEvent(new window.MessageEvent('message', {
        origin: FRAME_ORIGIN,
        source: window,
        data: { type: 'noevia:back-to-task', taskId: 'spoof-wrong-source' },
      }));
      window.dispatchEvent(new window.MessageEvent('message', {
        origin: FRAME_ORIGIN,
        source: null,
        data: { type: 'noevia:back-to-task', taskId: 'spoof-null-source' },
      }));
    });
    assert.equal(window.location.hash, startHash, 'wrong/null ev.source MUST be rejected');

    // 5. Exact frameOrigin + matching frameWin MUST succeed!
    await d.act(async () => {
      window.dispatchEvent(new window.MessageEvent('message', {
        origin: FRAME_ORIGIN,
        source: frame.contentWindow,
        data: { type: 'noevia:back-to-task', taskId: backTaskId },
      }));
    });
    assert.equal(window.location.hash, `#/agents/our-tasks/${backTaskId}`, 'exact frameOrigin + frameWin must succeed');
  }

  // 1. T3CodeHost (+ Open full screen fresh mint)
  await withDom(server, { role: 'admin', hash: '#/agents/more/code/thr-5?fromTask=task-2', handler: makeHandler() }, async (d) => {
    document.cookie = `cowork_csrf=${VALID_CSRF}; Path=/`;
    const opened = [];
    const { T3CodeHost } = await d.ssr('/src/v2/next/menu/code/T3CodeHost.tsx');
    await d.mount(d.React.createElement(T3CodeHost, {
      basePath: '/t3',
      frameOrigin: FRAME_ORIGIN,
      handoverPath: HANDOVER_PATH,
      threadId: 'thr-5',
      fromTaskId: 'task-2',
      onOpenFullScreen: (url) => opened.push(url),
    }));
    await d.waitFor(() => d.q('[data-t3-code-frame]'), { what: 'code cross-origin iframe' });
    const frame = d.q('[data-t3-code-frame]');
    assert.ok(frame.getAttribute('src').startsWith(`${FRAME_ORIGIN}/t3/_handover#ticket_`));

    // Open full screen MUST be a button (zero ticket in DOM href!) and mint a fresh non-embedded target.
    const fullBtn = d.q('[data-t3-open-full]');
    assert.equal(fullBtn.tagName, 'BUTTON');
    assert.equal(fullBtn.getAttribute('href'), null);
    await d.click(fullBtn);
    await d.waitFor(() => opened.length === 1, { what: 'code open full screen handover' });
    assert.notEqual(opened[0], frame.getAttribute('src'), 'open full screen must mint a brand-new ticket');
    assert.equal(mintTargets[mintTargets.length - 1], '/t3/threads/thr-5?fromTask=task-2');

    await verifyPostMessageWall(d, frame, '#/agents/more/code/thr-5?fromTask=task-2', 'task-code-ok');
  });

  // 2. T3ChatHost (+ Open full screen fresh mint)
  await withDom(server, { role: 'admin', hash: '#/chat', handler: makeHandler() }, async (d) => {
    document.cookie = `cowork_csrf=${VALID_CSRF}; Path=/`;
    const opened = [];
    const { T3ChatHost } = await d.ssr('/src/v2/next/rooms/T3ChatHost.tsx');
    await d.mount(d.React.createElement(T3ChatHost, {
      basePath: '/t3',
      frameOrigin: FRAME_ORIGIN,
      handoverPath: HANDOVER_PATH,
      threadId: 'thr-8',
      onUseClassic: () => {},
      onOpenFullScreen: (url) => opened.push(url),
    }));
    await d.waitFor(() => d.q('[data-t3-chat-frame]'), { what: 'chat cross-origin iframe' });
    const frame = d.q('[data-t3-chat-frame]');
    assert.ok(frame.getAttribute('src').startsWith(`${FRAME_ORIGIN}/t3/_handover#ticket_`));

    const fullBtn = d.q('[data-t3-chat-open-full]');
    assert.equal(fullBtn.tagName, 'BUTTON');
    assert.equal(fullBtn.getAttribute('href'), null);
    await d.click(fullBtn);
    await d.waitFor(() => opened.length === 1, { what: 'chat open full screen handover' });
    assert.notEqual(opened[0], frame.getAttribute('src'), 'chat open full screen must mint a brand-new ticket');
    assert.equal(mintTargets[mintTargets.length - 1], '/t3/threads/thr-8?room=chat');

    await verifyPostMessageWall(d, frame, '#/chat', 'task-chat-ok');
  });

  // 3. T3SettingsHost
  await withDom(server, { role: 'admin', hash: '#/settings/providers', handler: makeHandler() }, async (d) => {
    document.cookie = `cowork_csrf=${VALID_CSRF}; Path=/`;
    const { T3SettingsHost } = await d.ssr('/src/v2/shell/T3SettingsHost.tsx');
    await d.mount(d.React.createElement(T3SettingsHost, {
      active: true,
      section: 'providers',
      pageTitle: 'Providers',
      fallback: d.React.createElement('div', { 'data-native-stub': '' }, 'Native'),
    }));
    await d.waitFor(() => d.q('[data-t3-settings-frame]'), { what: 'settings cross-origin iframe' });
    const frame = d.q('[data-t3-settings-frame]');
    assert.ok(frame.getAttribute('src').startsWith(`${FRAME_ORIGIN}/t3/_handover#ticket_`));
    assert.equal(mintTargets[mintTargets.length - 1], '/t3/settings?embed=noevia&section=providers');

    await verifyPostMessageWall(d, frame, '#/settings/providers', 'task-settings-ok');
  });

  // 4. T3TasksHost
  await withDom(server, { role: 'admin', hash: '#/agents/our-tasks', handler: makeHandler() }, async (d) => {
    document.cookie = `cowork_csrf=${VALID_CSRF}; Path=/`;
    const { T3TasksHost } = await d.ssr('/src/v2/next/tasks/T3TasksHost.tsx');
    await d.mount(d.React.createElement(T3TasksHost, {
      active: true,
      taskId: 'task-11',
      fallback: d.React.createElement('div', { 'data-native-stub': '' }, 'Native'),
    }));
    await d.waitFor(() => d.q('[data-t3-tasks-frame]'), { what: 'tasks cross-origin iframe' });
    const frame = d.q('[data-t3-tasks-frame]');
    assert.ok(frame.getAttribute('src').startsWith(`${FRAME_ORIGIN}/t3/_handover#ticket_`));
    assert.equal(mintTargets[mintTargets.length - 1], '/t3/tasks?embed=noevia&task=task-11');

    await verifyPostMessageWall(d, frame, '#/agents/our-tasks', 'task-tasks-ok');
  });

  // Every single ticket minted across all 4 hosts + 2 full-screen opens must be globally unique.
  assert.equal(issuedTickets.length, 6);
  assert.equal(new Set(issuedTickets).size, 6, 'every handover ticket must be single-use and unique');
});

test('option-c: Retry on handover failure mints a fresh POST request and recovers cleanly', async () => {
  let failCode = 403;
  let postCount = 0;
  const handler = (rel) => {
    if (rel === '/api/t3/status') return OPT_C_STATUS;
    if (rel === HANDOVER_PATH) {
      postCount += 1;
      if (failCode !== 200) return jsonRes({ error: 'nope' }, failCode);
      return jsonRes({
        handoverUrl: `${FRAME_ORIGIN}/t3/_handover#retry_ticket_${postCount}_abcdef`,
        frameOrigin: FRAME_ORIGIN,
        expiresInSec: 20,
        expiresAtMs: Date.now() + 20_000,
      });
    }
    return undefined;
  };
  await withDom(server, { role: 'admin', hash: '#/agents/more/code', handler }, async (d) => {
    const { T3CodeHost } = await d.ssr('/src/v2/next/menu/code/T3CodeHost.tsx');
    await d.mount(d.React.createElement(T3CodeHost, {
      basePath: '/t3',
      frameOrigin: FRAME_ORIGIN,
      handoverPath: HANDOVER_PATH,
    }));
    await d.waitFor(() => d.q('[data-next-code-t3="auth-required"]'), { what: '403 auth-required card' });
    assert.equal(postCount, 1);

    failCode = 503;
    await d.click(d.q('[data-next-code-t3-retry]'));
    await d.waitFor(() => d.q('[data-next-code-t3="error"]'), { what: '503 error card' });
    assert.equal(postCount, 2);

    failCode = 200;
    await d.click(d.q('[data-next-code-t3-retry]'));
    await d.waitFor(() => d.q('[data-t3-code-frame]'), { what: 'recovered cross-origin iframe' });
    assert.equal(postCount, 3);
    assert.equal(d.q('[data-t3-code-frame]').getAttribute('src'), `${FRAME_ORIGIN}/t3/_handover#retry_ticket_3_abcdef`);
  });
});

test('option-c: ZERO /api/t3/status and ZERO /api/t3/handover on Diary (#diary, #/diary, #/diary/2027-01-01), Locked Novie, and Privacy/Appearance Settings', async () => {
  for (const hash of ['#diary', '#/diary', '#/diary/2027-01-01']) {
    let statusCalls = 0;
    let handoverCalls = 0;
    await withDom(server, {
      role: 'admin',
      hash,
      handler: (rel) => {
        if (rel === '/api/t3/status') { statusCalls += 1; return OPT_C_STATUS; }
        if (rel === HANDOVER_PATH) { handoverCalls += 1; return jsonRes({ handoverUrl: `${FRAME_ORIGIN}/t3/_handover#never` }); }
        return undefined;
      },
    }, async (d) => {
      try {
        setNextFront(true);
        (await d.ssr('/src/shared/request-cache.ts')).clearRequestCache();
        const { NextCodePage } = await d.ssr('/src/v2/next/menu/code/index.tsx');
        const { UnfinishedProvider } = await d.ssr('/src/v2/lib/unfinished.tsx');
        await d.mount(d.React.createElement(UnfinishedProvider, null, d.React.createElement(NextCodePage)));
        await tick(35);
        assert.equal(statusCalls, 0, `${hash}: expected 0 /api/t3/status calls`);
        assert.equal(handoverCalls, 0, `${hash}: expected 0 /api/t3/handover calls`);
        assert.equal(d.q('[data-t3-code-frame]'), null, `${hash}: expected 0 iframe`);
      } finally {
        setNextFront(false);
      }
    });
  }

  // Locked Novie
  {
    let statusCalls = 0;
    let handoverCalls = 0;
    const m = madeUp({ tasks: true });
    m.lock();
    await withDom(server, {
      role: 'admin',
      hash: '#/agents/our-tasks',
      handler: (rel) => {
        if (rel === '/api/t3/status') { statusCalls += 1; return OPT_C_STATUS; }
        if (rel === HANDOVER_PATH) { handoverCalls += 1; return jsonRes({ handoverUrl: `${FRAME_ORIGIN}/t3/_handover#never` }); }
        if (rel.startsWith('/api/agents/')) return { schedules: [] };
        return undefined;
      },
    }, async (d) => {
      try {
        setNextFront(true);
        (await d.ssr('/src/shared/request-cache.ts')).clearRequestCache();
        const { NovieTab } = await d.ssr('/src/v2/data/novie-tab.ts');
        const { NextTasks } = await d.ssr('/src/v2/next/tasks/NextTasks.tsx');
        const { UnfinishedProvider } = await d.ssr('/src/v2/lib/unfinished.tsx');
        const tab = new NovieTab('u1', m.deps);
        await tab.open();
        await tick(25);
        assert.equal(tab.snapshot().at, 'locked');
        await d.mount(d.React.createElement(UnfinishedProvider, null, d.React.createElement(NextTasks, { tab })));
        await tick(35);
        assert.equal(statusCalls, 0, 'locked Novie: expected 0 /api/t3/status calls');
        assert.equal(handoverCalls, 0, 'locked Novie: expected 0 /api/t3/handover calls');
        assert.equal(d.q('[data-t3-tasks-frame]'), null, 'locked Novie: expected 0 iframe');
      } finally {
        setNextFront(false);
      }
    });
  }

  // Privacy & Appearance Settings
  for (const hash of ['#/settings/privacy', '#/settings/appearance']) {
    let statusCalls = 0;
    let handoverCalls = 0;
    await withDom(server, {
      role: 'admin',
      hash,
      handler: (rel) => {
        if (rel === '/api/features') return { flags: { nextPage: true, tryNew: true } };
        if (rel === '/api/t3/status') { statusCalls += 1; return OPT_C_STATUS; }
        if (rel === HANDOVER_PATH) { handoverCalls += 1; return jsonRes({ handoverUrl: `${FRAME_ORIGIN}/t3/_handover#never` }); }
        return undefined;
      },
    }, async (d) => {
      try {
        setNextFront(true);
        (await d.ssr('/src/shared/request-cache.ts')).clearRequestCache();
        const { SettingsPage } = await d.ssr('/src/v2/shell/SettingsPage.tsx');
        const { useTheme } = await d.ssr('/src/v2/shell/theme.ts');
        const { useLayout } = await d.ssr('/src/v2/shell/layout.ts');
        const { UnfinishedProvider } = await d.ssr('/src/v2/lib/unfinished.tsx');
        function Wrap() {
          return d.React.createElement(SettingsPage, { themeState: useTheme(), layoutState: useLayout(), onResetUi: () => {} });
        }
        await d.mount(d.React.createElement(UnfinishedProvider, null, d.React.createElement(Wrap)));
        await d.waitFor(() => d.q('[data-settings-page]'), { what: `${hash} page` });
        await tick(35);
        assert.equal(statusCalls, 0, `${hash}: expected 0 /api/t3/status calls`);
        assert.equal(handoverCalls, 0, `${hash}: expected 0 /api/t3/handover calls`);
        assert.equal(d.q('[data-t3-settings-frame]'), null, `${hash}: expected 0 iframe`);
      } finally {
        setNextFront(false);
      }
    });
  }
});
