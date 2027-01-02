'use strict';
// Unit & jsdom tests for Option B `/next` 1-hop top-level handover (pure web/, OFF by default behind topLevel: true).
const assert = require('node:assert/strict');
const test = require('node:test');
const { startServer, withDom } = require('./v2-dom-harness.cjs');
const { tick } = require('../../qa/made-up-tab.cjs');

let server;
test.before(async () => { server = await startServer(); });
test.after(async () => { await server.close(); });

const SELF_ORIGIN = 'https://noevia.example';
const TARGET_ORIGIN = 'https://next.example';
const HANDOVER_PATH = '/api/t3/handover';
const VALID_CSRF = 'B'.repeat(43);

const TOP_LEVEL_ON = {
  enabled: true,
  ready: true,
  topLevel: true,
  basePath: '/t3',
  origin: TARGET_ORIGIN,
  handoverPath: HANDOVER_PATH,
  authMode: 'noevia-handover',
  modes: ['code', 'chat', 'settings', 'tasks'],
};

const jsonRes = (body, status = 200) => new Response(JSON.stringify(body), {
  status,
  headers: { 'content-type': 'application/json' },
});

test('option-b: parseT3StatusForMode preserves default OFF and shuts off legacy iframe hosts when topLevel is true', async () => {
  const { parseT3StatusForMode } = await server.ssrLoadModule('/src/v2/next/menu/code/t3-bridge.ts');

  const withoutFlag = parseT3StatusForMode({
    enabled: true,
    ready: true,
    basePath: '/t3',
    origin: TARGET_ORIGIN,
    handoverPath: HANDOVER_PATH,
    authMode: 'noevia-handover',
    modes: ['code'],
  }, 'code');
  assert.equal(withoutFlag.status, 'ready');
  assert.equal(withoutFlag.topLevel, undefined);
  assert.equal('topLevel' in withoutFlag, false);

  for (const falsy of [false, 1, 'true', null, {}]) {
    const res = parseT3StatusForMode({ ...TOP_LEVEL_ON, topLevel: falsy }, 'code');
    assert.equal(res.status, 'ready');
    assert.equal(res.topLevel, undefined);
    assert.equal('topLevel' in res, false);
  }

  // Coexistence guard: when topLevel === true, ALL 4 legacy iframe modes return off even with full modes list!
  for (const mode of ['code', 'chat', 'settings', 'tasks']) {
    assert.deepEqual(parseT3StatusForMode(TOP_LEVEL_ON, mode), { status: 'off' });
    assert.deepEqual(parseT3StatusForMode({ ...TOP_LEVEL_ON, ready: false }, mode), { status: 'off' });
  }
});

test('option-b: parseT3TopLevelStatus fails closed on OFF, not-ready, same-origin, and invalid fields', async () => {
  const { parseT3TopLevelStatus } = await server.ssrLoadModule('/src/v2/next/menu/code/t3-bridge.ts');

  assert.deepEqual(parseT3TopLevelStatus(TOP_LEVEL_ON, SELF_ORIGIN), {
    basePath: '/t3',
    origin: TARGET_ORIGIN,
    handoverPath: HANDOVER_PATH,
  });

  // Omitted/null basePath defaults to /t3.
  assert.deepEqual(
    parseT3TopLevelStatus({ ...TOP_LEVEL_ON, basePath: undefined }, SELF_ORIGIN),
    { basePath: '/t3', origin: TARGET_ORIGIN, handoverPath: HANDOVER_PATH },
  );
  assert.deepEqual(
    parseT3TopLevelStatus({ ...TOP_LEVEL_ON, basePath: null }, SELF_ORIGIN),
    { basePath: '/t3', origin: TARGET_ORIGIN, handoverPath: HANDOVER_PATH },
  );

  for (const bad of [
    null,
    undefined,
    'invalid',
    { ...TOP_LEVEL_ON, enabled: false },
    { ...TOP_LEVEL_ON, ready: false },
    { ...TOP_LEVEL_ON, topLevel: undefined },
    { ...TOP_LEVEL_ON, topLevel: false },
    { ...TOP_LEVEL_ON, topLevel: 'true' },
    { ...TOP_LEVEL_ON, topLevel: 1 },
    { ...TOP_LEVEL_ON, basePath: '' },
    { ...TOP_LEVEL_ON, basePath: '/diary' },
    { ...TOP_LEVEL_ON, basePath: '//evil.example/t3' },
    { ...TOP_LEVEL_ON, origin: SELF_ORIGIN }, // same-origin MUST reject!
    { ...TOP_LEVEL_ON, origin: `${SELF_ORIGIN}/` }, // same-origin with trailing slash MUST reject!
    { ...TOP_LEVEL_ON, origin: undefined },
    { ...TOP_LEVEL_ON, origin: null },
    { ...TOP_LEVEL_ON, origin: 'null' },
    { ...TOP_LEVEL_ON, origin: `${TARGET_ORIGIN}/t3` },
    { ...TOP_LEVEL_ON, handoverPath: undefined },
    { ...TOP_LEVEL_ON, handoverPath: null },
    { ...TOP_LEVEL_ON, handoverPath: '/t3/handover' },
    { ...TOP_LEVEL_ON, handoverPath: '/api/diary/handover' },
  ]) {
    assert.equal(parseT3TopLevelStatus(bad, SELF_ORIGIN), null, `expected reject for ${JSON.stringify(bad)}`);
  }

  // Missing currentOrigin with no window fails closed.
  assert.equal(parseT3TopLevelStatus(TOP_LEVEL_ON, ''), null);
  assert.equal(parseT3TopLevelStatus(TOP_LEVEL_ON, 'null'), null);
});

test('option-b: mapNextHashToT3TopLevelTarget maps all routes without embed=noevia and blocks Diary wall', async () => {
  const { mapNextHashToT3TopLevelTarget } = await server.ssrLoadModule('/src/v2/next/menu/code/t3-bridge.ts');

  const cases = [
    ['#/chat', '/t3/?room=chat'],
    ['#/chat/abc-123', '/t3/?room=chat'],
    ['#/code', '/t3/'],
    ['#/code?thread=thr-42', '/t3/threads/thr-42'],
    ['#/agents/more/code', '/t3/'],
    ['#/agents/more/code?thread=thr_99', '/t3/threads/thr_99'],
    ['#/agents/more/code/thr-path', '/t3/threads/thr-path'],
    ['#/agents/tasks', '/t3/tasks'],
    ['#/agents/our-tasks', '/t3/tasks'],
    ['#/tasks', '/t3/tasks'],
    ['#/agents/more/made', '/t3/make'],
    ['#/make', '/t3/make'],
    ['#/workspace/novie-computer', '/t3/novie-computer'],
    ['#/novie-computer', '/t3/novie-computer'],
    ['#/agents', '/t3/novie'],
    ['#/settings/usage', '/t3/usage'],
    ['#/settings', '/t3/settings'],
    ['#/settings/providers', '/t3/settings'],
    ['', '/t3/'],
    ['#', '/t3/'],
    ['#/', '/t3/'],
    ['#/other-safe-place', '/t3/'],
  ];

  for (const [hash, expected] of cases) {
    const got = mapNextHashToT3TopLevelTarget('/t3', hash);
    assert.equal(got, expected, `hash ${JSON.stringify(hash)} -> expected ${expected}, got ${got}`);
    assert.doesNotMatch(got, /embed=noevia/);
  }

  // HARD DIARY WALL & forbidden/unsafe hashes
  for (const forbidden of [
    '#diary',
    '#/diary',
    '#/diary/',
    '#/diary/2027-01-01',
    '#/diary?entry=1',
    '#/%64iary',
    '#/%2564iary',
    '#/DIARY/2027-01-01',
    '#/notes-to-check',
    '#/notes_to_check',
    '#/journal',
    '#/agents?from=diary',
    '#/code?thread=../diary',
    '#/code?thread=a%2fb',
    '#/chat\n',
    '#/code\\evil',
    '#/code%ZZbad',
  ]) {
    assert.equal(
      mapNextHashToT3TopLevelTarget('/t3', forbidden),
      null,
      `expected null for forbidden hash ${JSON.stringify(forbidden)}`,
    );
  }

  // Invalid basePath fails closed.
  assert.equal(mapNextHashToT3TopLevelTarget('/diary', '#/tasks'), null);
  assert.equal(mapNextHashToT3TopLevelTarget('//evil.example/t3', '#/tasks'), null);
});

test('option-b: NextTopLevelHandover is OFF when topLevel omitted/false and rejects invalid handoverUrl', async () => {
  // 1. topLevel omitted -> zero handover POST, zero DOM overlay, zero navigate.
  {
    let statusCalls = 0;
    let handoverCalls = 0;
    const navs = [];
    await withDom(server, {
      role: 'admin',
      hash: '#/tasks',
      handler: (rel) => {
        if (rel === '/api/t3/status') {
          statusCalls += 1;
          return { ...TOP_LEVEL_ON, topLevel: undefined };
        }
        if (rel === HANDOVER_PATH) {
          handoverCalls += 1;
          return jsonRes({ handoverUrl: `${TARGET_ORIGIN}/t3/_handover#never` });
        }
        return undefined;
      },
    }, async (d) => {
      const { NextTopLevelHandover } = await d.ssr('/src/v2/next/NextTopLevelHandover.tsx');
      await d.mount(d.React.createElement(NextTopLevelHandover, {
        surface: 'agents',
        onNavigate: (u) => navs.push(u),
      }));
      await tick(35);
      assert.equal(statusCalls, 1);
      assert.equal(handoverCalls, 0);
      assert.deepEqual(navs, []);
      assert.equal(d.q('[data-next-toplevel-handover]'), null);
    });
  }

  // 2. Invalid handoverUrl (wrong origin / query ticket / missing hash) -> error card, zero navigate.
  for (const badUrl of [
    'https://evil.example/t3/_handover#valid_ticket_123456',
    `${TARGET_ORIGIN}/t3/_handover?ticket=valid_ticket_123456`,
    `${TARGET_ORIGIN}/t3/tasks#valid_ticket_123456`,
    `${TARGET_ORIGIN}/t3/_handover#`,
  ]) {
    const navs = [];
    await withDom(server, {
      role: 'admin',
      hash: '#/tasks',
      handler: (rel) => {
        if (rel === '/api/t3/status') return TOP_LEVEL_ON;
        if (rel === HANDOVER_PATH) return jsonRes({ handoverUrl: badUrl, frameOrigin: TARGET_ORIGIN });
        return undefined;
      },
    }, async (d) => {
      const { NextTopLevelHandover } = await d.ssr('/src/v2/next/NextTopLevelHandover.tsx');
      await d.mount(d.React.createElement(NextTopLevelHandover, {
        surface: 'agents',
        onNavigate: (u) => navs.push(u),
      }));
      await d.waitFor(() => d.q('[data-next-toplevel-handover="error"]'), { what: 'error card on invalid handoverUrl' });
      assert.deepEqual(navs, []);
      assert.match(d.q('[data-next-toplevel-handover="error"]').textContent, /Couldn't open Noevia right now\./);
      assert.equal(d.q('[data-next-toplevel-handover="error"]').textContent.includes('valid_ticket_123456'), false);
    });
  }
});

test('option-b: NextTopLevelHandover ZERO fetches on Diary (#/diary, #/diary/2027-01-01, #/%64iary, #/notes-to-check, surface=diary)', async () => {
  const cases = [
    { hash: '#/diary', surface: 'diary' },
    { hash: '#/diary/2027-01-01', surface: 'diary' },
    { hash: '#/%64iary', surface: 'chat' },
    { hash: '#/notes-to-check', surface: 'chat' },
    { hash: '#/agents', surface: 'diary' },
  ];

  for (const c of cases) {
    let statusCalls = 0;
    let handoverCalls = 0;
    const navs = [];
    await withDom(server, {
      role: 'admin',
      hash: c.hash,
      handler: (rel) => {
        if (rel === '/api/t3/status') { statusCalls += 1; return TOP_LEVEL_ON; }
        if (rel === HANDOVER_PATH) { handoverCalls += 1; return jsonRes({ handoverUrl: `${TARGET_ORIGIN}/t3/_handover#never` }); }
        return undefined;
      },
    }, async (d) => {
      const { NextTopLevelHandover } = await d.ssr('/src/v2/next/NextTopLevelHandover.tsx');
      await d.mount(d.React.createElement(NextTopLevelHandover, {
        surface: c.surface,
        onNavigate: (u) => navs.push(u),
      }));
      await tick(35);
      assert.equal(statusCalls, 0, `${c.hash}/${c.surface}: expected 0 /api/t3/status calls`);
      assert.equal(handoverCalls, 0, `${c.hash}/${c.surface}: expected 0 /api/t3/handover calls`);
      assert.deepEqual(navs, []);
      assert.equal(d.q('[data-next-toplevel-handover]'), null);
    });
  }
});

test('option-b: NextTopLevelHandover performs 1-hop navigate, recovers on 503 Retry, and leaks zero tickets', async () => {
  const secretTicket = 'OPT_B_SECRET_TICKET_NEVER_LEAK_0123456789abcd';
  const navs = [];
  const postedTargets = [];
  const consoleLines = [];
  const origConsole = { log: console.log, warn: console.warn, error: console.error, info: console.info };
  let handoverStatus = 503;

  await withDom(server, {
    role: 'admin',
    hash: '#/tasks',
    handler: (rel, method, body) => {
      if (rel === '/api/t3/status') return TOP_LEVEL_ON;
      if (rel === HANDOVER_PATH && method === 'POST') {
        postedTargets.push(body?.targetPath);
        if (handoverStatus !== 200) return jsonRes({ error: `boom-${secretTicket}` }, handoverStatus);
        return jsonRes({
          handoverUrl: `${TARGET_ORIGIN}/t3/_handover#${secretTicket}`,
          frameOrigin: TARGET_ORIGIN,
          expiresInSec: 20,
        });
      }
      return undefined;
    },
  }, async (d) => {
    document.cookie = `cowork_csrf=${VALID_CSRF}; Path=/`;
    for (const k of ['log', 'warn', 'error', 'info']) {
      console[k] = (...args) => { consoleLines.push(args.map(String).join(' ')); };
    }
    try {
      const { NextTopLevelHandover } = await d.ssr('/src/v2/next/NextTopLevelHandover.tsx');
      await d.mount(d.React.createElement(NextTopLevelHandover, {
        surface: 'agents',
        onNavigate: (u) => navs.push(u),
      }));

      await d.waitFor(() => d.q('[data-next-toplevel-handover="error"]'), { what: '503 error fallback' });
      assert.deepEqual(postedTargets, ['/t3/tasks']);
      assert.deepEqual(navs, []);
      const errText = d.q('[data-next-toplevel-handover="error"]').textContent;
      assert.match(errText, /Couldn't open Noevia right now\./);
      assert.equal(errText.includes(secretTicket), false, 'error UI must never leak ticket');

      // Recover on Retry (manual click only, no auto-retry).
      await tick(35);
      assert.equal(postedTargets.length, 1, 'must not auto-retry on 503');
      handoverStatus = 200;
      await d.click(d.q('[data-next-toplevel-handover-retry]'));
      await d.waitFor(() => navs.length === 1, { what: '1-hop navigate after retry' });
      assert.equal(navs[0], `${TARGET_ORIGIN}/t3/_handover#${secretTicket}`);
      assert.deepEqual(postedTargets, ['/t3/tasks', '/t3/tasks']);

      // Zero leaks in DOM, console, localStorage, sessionStorage.
      assert.equal(document.body.textContent.includes(secretTicket), false, 'ticket leaked to DOM');
      assert.equal(consoleLines.join('\n').includes(secretTicket), false, 'ticket leaked to console');
      for (const store of [window.localStorage, window.sessionStorage]) {
        for (let i = 0; i < store.length; i += 1) {
          const k = store.key(i);
          assert.equal(String(store.getItem(k)).includes(secretTicket), false, `ticket leaked to storage ${k}`);
        }
      }
    } finally {
      Object.assign(console, origConsole);
    }
  });
});

test('pb250: isNextTopLevelHandoverBlocked enforces Diary, Noevia-exclusive Settings, and locked Novie Tasks walls', async () => {
  const { isNextTopLevelHandoverBlocked } = await server.ssrLoadModule('/src/v2/next/menu/code/t3-bridge.ts');

  // Hard Diary wall
  for (const [surface, hash] of [
    ['diary', '#/agents'],
    ['chat', '#/diary'],
    ['chat', '#/diary/2027-01-01'],
    ['chat', '#/%64iary'],
    ['chat', '#/notes-to-check'],
    ['settings', '#/journal'],
    ['chat', '#/code?thread=../diary'],
  ]) {
    assert.equal(isNextTopLevelHandoverBlocked({ surface, hash, herAt: 'open' }), true, `expected blocked for diary ${surface} ${hash}`);
  }

  // Noevia-exclusive Settings panes (exact, subpaths, trailing/repeated slashes, query/fragment, uppercase)
  for (const hash of [
    '#/settings/privacy',
    '#/settings/privacy/',
    '#/settings/privacy/keys',
    '#/SETTINGS//PRIVACY/?tab=1#top',
    '#/settings/appearance',
    '#/settings/appearance/theme',
    '#/SETTINGS/APPEARANCE/',
    '#/settings/about',
    '#/settings/about/licenses',
    '#/settings/about#notices',
    '#/settings/account',
    '#/settings/account/security',
    '#/SETTINGS/ACCOUNT?from=menu',
  ]) {
    assert.equal(isNextTopLevelHandoverBlocked({ surface: 'settings', hash, herAt: 'open' }), true, `expected blocked for exclusive settings ${hash}`);
    assert.equal(isNextTopLevelHandoverBlocked({ surface: 'settings', hash, herAt: 'locked' }), true, `expected blocked for exclusive settings (locked) ${hash}`);
  }

  // Locked Novie Tasks wall: blocked unless herAt === 'open'
  for (const hash of ['#/agents/our-tasks', '#/agents/our-tasks/task-1', '#/agents/tasks', '#/AGENTS//OUR-TASKS/?tab=open']) {
    for (const herAt of [undefined, null, 'checking', 'locked', 'unreachable']) {
      assert.equal(
        isNextTopLevelHandoverBlocked({ surface: 'agents', hash, herAt }),
        true,
        `expected blocked for ${hash} with herAt=${String(herAt)}`,
      );
    }
    assert.equal(
      isNextTopLevelHandoverBlocked({ surface: 'agents', hash, herAt: 'open' }),
      false,
      `expected allowed for ${hash} with herAt=open`,
    );
  }

  // Allowed hashes (even while Novie is locked/checking)
  for (const hash of [
    '',
    '#',
    '#/',
    '#/chat',
    '#/code',
    '#/tasks',
    '#/agents',
    '#/settings',
    '#/settings/providers',
    '#/settings/schedules',
    '#/settings/models',
    '#/settings/notices',
    '#/settings/usage',
    '#/settings/accounts-ai',
    '#/settings/accounts-ai#providers',
    '#/settings/agents-automation',
    '#/settings/engine',
  ]) {
    assert.equal(
      isNextTopLevelHandoverBlocked({ surface: 'agents', hash, herAt: 'locked' }),
      false,
      `expected allowed for ${JSON.stringify(hash)} while locked`,
    );
    assert.equal(
      isNextTopLevelHandoverBlocked({ surface: 'agents', hash, herAt: 'open' }),
      false,
      `expected allowed for ${JSON.stringify(hash)} while open`,
    );
  }
});

test('pb250-r3 B1: isNextTopLevelHandoverBlocked closes percent-encoding and over-encoding bypasses', async () => {
  const { isNextTopLevelHandoverBlocked } = await server.ssrLoadModule('/src/v2/next/menu/code/t3-bridge.ts');

  // Percent-encoded and double-encoded exclusive Settings panes -> always blocked.
  for (const hash of [
    '#/settings/%70rivacy',
    '#/settings/%2570rivacy',
    '#/settings/privacy%3Fx=1',
    '#/settings/%61ppearance',
    '#/settings/%2561bout',
    '#/settings/%61ccount',
    '#/settings/%252525252570rivacy', // over-encoded -> fail closed
    '#/settings/%ZZbad', // malformed URIError -> fail closed
  ]) {
    assert.equal(
      isNextTopLevelHandoverBlocked({ surface: 'settings', hash, herAt: 'open' }),
      true,
      `expected blocked (open) for ${hash}`,
    );
    assert.equal(
      isNextTopLevelHandoverBlocked({ surface: 'settings', hash, herAt: 'locked' }),
      true,
      `expected blocked (locked) for ${hash}`,
    );
  }

  // Percent-encoded locked Novie Tasks panes -> blocked while locked, allowed when open.
  for (const hash of ['#/agents/%6fur-tasks', '#/agents/%74asks']) {
    for (const herAt of [undefined, null, 'checking', 'locked', 'unreachable']) {
      assert.equal(
        isNextTopLevelHandoverBlocked({ surface: 'agents', hash, herAt }),
        true,
        `expected blocked for ${hash} with herAt=${String(herAt)}`,
      );
    }
    assert.equal(
      isNextTopLevelHandoverBlocked({ surface: 'agents', hash, herAt: 'open' }),
      false,
      `expected allowed for ${hash} with herAt=open`,
    );
  }

  // Plain allowed routes remain unblocked.
  for (const hash of ['#/chat', '#/code', '#/tasks', '#/agents', '#/settings', '#/settings/providers']) {
    assert.equal(
      isNextTopLevelHandoverBlocked({ surface: 'agents', hash, herAt: 'locked' }),
      false,
      `expected allowed for ${hash}`,
    );
  }
});

test('pb250-r3 B2: NextTopLevelHandover resets startedRef on StrictMode double-mount and mid-flight abort', async () => {
  // 1. <StrictMode> double-mount must complete handover cleanly instead of stranding.
  {
    let statusCalls = 0;
    const postedTargets = [];
    const navs = [];
    await withDom(server, {
      role: 'admin',
      hash: '#/chat',
      handler: (rel, method, body) => {
        if (rel === '/api/t3/status') {
          statusCalls += 1;
          return TOP_LEVEL_ON;
        }
        if (rel === HANDOVER_PATH && method === 'POST') {
          postedTargets.push(body?.targetPath);
          return jsonRes({ handoverUrl: `${TARGET_ORIGIN}/t3/_handover#strict_mode_ticket`, frameOrigin: TARGET_ORIGIN });
        }
        return undefined;
      },
    }, async (d) => {
      document.cookie = `cowork_csrf=${VALID_CSRF}; Path=/`;
      const { NextTopLevelHandover } = await d.ssr('/src/v2/next/NextTopLevelHandover.tsx');
      await d.mount(d.React.createElement(
        d.React.StrictMode,
        null,
        d.React.createElement(NextTopLevelHandover, { surface: 'chat', onNavigate: (u) => navs.push(u) }),
      ));
      await d.waitFor(() => navs.length === 1, { what: 'StrictMode handover completion' });
      assert.equal(navs[0], `${TARGET_ORIGIN}/t3/_handover#strict_mode_ticket`);
      assert.ok(statusCalls >= 1, 'expected at least 1 status fetch under StrictMode');
      assert.deepEqual(postedTargets, ['/t3/?room=chat']);
    });
  }

  // 2. Allowed (#/chat, fetch pending) -> blocked (#/settings/privacy, aborts) -> allowed (#/settings/providers) completes.
  {
    let statusCalls = 0;
    let firstSignal = null;
    let resolveFirstFetch = null;
    const postedTargets = [];
    const navs = [];
    await withDom(server, {
      role: 'admin',
      hash: '#/chat',
      handler: (rel, method, body) => {
        if (rel === HANDOVER_PATH && method === 'POST') {
          postedTargets.push(body?.targetPath);
          return jsonRes({ handoverUrl: `${TARGET_ORIGIN}/t3/_handover#midflight_recover_ticket`, frameOrigin: TARGET_ORIGIN });
        }
        return undefined;
      },
    }, async (d) => {
      const origFetch = global.fetch;
      global.fetch = async (input, init = {}) => {
        const rel = String(input).replace(/^https?:\/\/[^/]+/, '');
        if (rel === '/api/t3/status') {
          statusCalls += 1;
          if (statusCalls === 1) {
            firstSignal = init.signal || null;
            return new Promise((resolve) => {
              resolveFirstFetch = () => resolve(jsonRes(TOP_LEVEL_ON));
            });
          }
          return jsonRes(TOP_LEVEL_ON);
        }
        return origFetch(input, init);
      };
      try {
        document.cookie = `cowork_csrf=${VALID_CSRF}; Path=/`;
        const { NextTopLevelHandover } = await d.ssr('/src/v2/next/NextTopLevelHandover.tsx');
        await d.mount(d.React.createElement(NextTopLevelHandover, {
          surface: 'chat',
          onNavigate: (u) => navs.push(u),
        }));
        await d.waitFor(() => statusCalls === 1, { what: 'first pending /api/t3/status fetch' });
        assert.ok(firstSignal, 'expected AbortSignal on /api/t3/status fetch');
        assert.equal(firstSignal.aborted, false, 'first fetch should still be in flight');

        // Navigate to blocked exclusive settings pane mid-flight -> aborts run 1.
        await d.act(async () => {
          window.location.hash = '#/settings/privacy';
          window.dispatchEvent(new window.HashChangeEvent('hashchange'));
        });
        assert.equal(firstSignal.aborted, true, 'switching to blocked route must abort in-flight fetch');
        assert.deepEqual(navs, []);
        if (resolveFirstFetch) resolveFirstFetch();
        await tick(25);
        assert.deepEqual(navs, [], 'aborted first fetch must never navigate');

        // Navigate back to allowed route -> must fetch again and complete handover.
        await d.act(async () => {
          window.location.hash = '#/settings/providers';
          window.dispatchEvent(new window.HashChangeEvent('hashchange'));
        });
        await d.waitFor(() => navs.length === 1, { what: 'handover after returning from blocked route' });
        assert.equal(statusCalls, 2, 'expected second /api/t3/status fetch after returning to allowed route');
        assert.deepEqual(postedTargets, ['/t3/settings']);
        assert.equal(navs[0], `${TARGET_ORIGIN}/t3/_handover#midflight_recover_ticket`);
      } finally {
        global.fetch = origFetch;
      }
    });
  }
});

test('pb250: NextTopLevelHandover zero fetches on exclusive Settings & locked Novie Tasks, unblocks cleanly when eligible or unlocked', async () => {
  const { tellHer } = await server.ssrLoadModule('/src/v2/data/novie-mood.ts');
  const closedHer = (at) => ({ at, mood: null, working: false, running: false, asleepOver: false, wrote: false, stop: null });

  // 1. All 4 Noevia-exclusive settings panes -> 0 /api/t3/status, 0 /api/t3/handover, 0 navigate.
  for (const hash of ['#/settings/privacy', '#/settings/appearance', '#/settings/about', '#/settings/account']) {
    let statusCalls = 0;
    let handoverCalls = 0;
    const navs = [];
    await withDom(server, {
      role: 'admin',
      hash,
      handler: (rel) => {
        if (rel === '/api/t3/status') { statusCalls += 1; return TOP_LEVEL_ON; }
        if (rel === HANDOVER_PATH) { handoverCalls += 1; return jsonRes({ handoverUrl: `${TARGET_ORIGIN}/t3/_handover#never` }); }
        return undefined;
      },
    }, async (d) => {
      const { NextTopLevelHandover } = await d.ssr('/src/v2/next/NextTopLevelHandover.tsx');
      await d.mount(d.React.createElement(NextTopLevelHandover, { surface: 'settings', onNavigate: (u) => navs.push(u) }));
      await tick(35);
      assert.equal(statusCalls, 0, `${hash}: expected 0 /api/t3/status`);
      assert.equal(handoverCalls, 0, `${hash}: expected 0 /api/t3/handover`);
      assert.deepEqual(navs, []);
    });
  }

  // 2. Navigating from blocked #/settings/privacy -> allowed #/settings/providers triggers handover once.
  {
    let statusCalls = 0;
    const postedTargets = [];
    const navs = [];
    await withDom(server, {
      role: 'admin',
      hash: '#/settings/privacy',
      handler: (rel, method, body) => {
        if (rel === '/api/t3/status') { statusCalls += 1; return TOP_LEVEL_ON; }
        if (rel === HANDOVER_PATH && method === 'POST') {
          postedTargets.push(body?.targetPath);
          return jsonRes({ handoverUrl: `${TARGET_ORIGIN}/t3/_handover#settings_ok_ticket`, frameOrigin: TARGET_ORIGIN });
        }
        return undefined;
      },
    }, async (d) => {
      document.cookie = `cowork_csrf=${VALID_CSRF}; Path=/`;
      const { NextTopLevelHandover } = await d.ssr('/src/v2/next/NextTopLevelHandover.tsx');
      await d.mount(d.React.createElement(NextTopLevelHandover, { surface: 'settings', onNavigate: (u) => navs.push(u) }));
      await tick(35);
      assert.equal(statusCalls, 0, 'blocked initial mount makes 0 status calls');

      window.location.hash = '#/settings/providers';
      window.dispatchEvent(new window.HashChangeEvent('hashchange'));
      await d.waitFor(() => navs.length === 1, { what: 'handover after leaving exclusive settings pane' });
      assert.equal(statusCalls, 1);
      assert.deepEqual(postedTargets, ['/t3/settings']);
    });
  }

  // 3. Locked Novie on #/agents/our-tasks makes 0 calls, then unlocking (herAt='open') runs ONCE and targets /t3/tasks.
  {
    let statusCalls = 0;
    const postedTargets = [];
    const navs = [];
    await withDom(server, {
      role: 'admin',
      hash: '#/agents/our-tasks',
      handler: (rel, method, body) => {
        if (rel === '/api/t3/status') { statusCalls += 1; return TOP_LEVEL_ON; }
        if (rel === HANDOVER_PATH && method === 'POST') {
          postedTargets.push(body?.targetPath);
          return jsonRes({ handoverUrl: `${TARGET_ORIGIN}/t3/_handover#tasks_unlock_ticket`, frameOrigin: TARGET_ORIGIN });
        }
        return undefined;
      },
    }, async (d) => {
      const moodMod = await d.ssr('/src/v2/data/novie-mood.ts');
      moodMod.tellHer(closedHer('locked'));
      document.cookie = `cowork_csrf=${VALID_CSRF}; Path=/`;
      const { NextTopLevelHandover } = await d.ssr('/src/v2/next/NextTopLevelHandover.tsx');
      await d.mount(d.React.createElement(NextTopLevelHandover, { surface: 'agents', onNavigate: (u) => navs.push(u) }));
      await tick(35);
      assert.equal(statusCalls, 0, 'locked Novie on our-tasks makes 0 status calls');
      assert.deepEqual(postedTargets, []);

      moodMod.tellHer(closedHer('open'));
      await d.waitFor(() => navs.length === 1, { what: 'handover after Novie unlock' });
      assert.equal(statusCalls, 1);
      assert.deepEqual(postedTargets, ['/t3/tasks']);
      moodMod.tellHer(closedHer('checking'));
    });
  }

  tellHer(closedHer('checking'));
});
