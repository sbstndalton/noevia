'use strict';
// Unit & rendered DOM checks for ONE-APP Step 4A: H46 same-origin /t3/tasks mount inside /next NextTasks.
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const test = require('node:test');
const { startServer, withDom } = require('./v2-dom-harness.cjs');
const { madeUp, tick } = require('../../qa/made-up-tab.cjs');

const root = path.resolve(__dirname, '../..');
const read = (rel) => fs.readFileSync(path.join(root, rel), 'utf8');

let server;
test.before(async () => { server = await startServer(); });
test.after(async () => { await server.close(); });

const settle = async (d, n = 40) => { await d.act(async () => { await tick(n); }); };
const jsonRes = (body, status = 200) => new Response(JSON.stringify(body), { status, headers: { 'content-type': 'application/json' } });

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

async function mountTasksHost(d, props) {
  (await d.ssr('/src/shared/request-cache.ts')).clearRequestCache();
  const { T3TasksHost } = await d.ssr('/src/v2/next/tasks/T3TasksHost.tsx');
  const E = d.React.createElement;
  await d.mount(E(T3TasksHost, props));
}

async function mountNextTasks(d, m, opts = {}) {
  const { id, next = true, openTab = true, beforeMount } = opts;
  (await d.ssr('/src/shared/request-cache.ts')).clearRequestCache();
  const { NovieTab } = await d.ssr('/src/v2/data/novie-tab.ts');
  const { NextTasks } = await d.ssr('/src/v2/next/tasks/NextTasks.tsx');
  const { UnfinishedProvider } = await d.ssr('/src/v2/lib/unfinished.tsx');
  const tab = new NovieTab('u1', m.deps);
  if (openTab) {
    await tab.open();
    await tick(25);
  }
  if (beforeMount) await beforeMount(tab);
  setNextFront(next);
  const E = d.React.createElement;
  await d.mount(E(UnfinishedProvider, null, E(NextTasks, { key: id ?? 'all', tab, id })));
  await settle(d);
  return tab;
}

test('t3-bridge: parseT3StatusForMode gates tasks strictly on explicit modes.includes("tasks")', async () => {
  const { parseT3StatusForMode } = await server.ssrLoadModule('/src/v2/next/menu/code/t3-bridge.ts');

  assert.deepEqual(parseT3StatusForMode(null, 'tasks'), { status: 'off' });
  assert.deepEqual(parseT3StatusForMode(undefined, 'tasks'), { status: 'off' });
  assert.deepEqual(parseT3StatusForMode({ enabled: true, ready: true }, 'tasks'), { status: 'off' });
  assert.deepEqual(parseT3StatusForMode({ enabled: true, ready: true, basePath: '/t3', modes: ['code'] }, 'tasks'), { status: 'off' });
  assert.deepEqual(parseT3StatusForMode({ enabled: true, ready: true, basePath: '/t3', modes: ['code', 'chat', 'settings'] }, 'tasks'), { status: 'off' });
  assert.deepEqual(parseT3StatusForMode({ enabled: false, ready: true, basePath: '/t3', modes: ['code', 'chat', 'settings', 'tasks'] }, 'tasks'), { status: 'off' });
  assert.deepEqual(parseT3StatusForMode({ enabled: true, ready: true, basePath: '/t3/diary', modes: ['code', 'chat', 'settings', 'tasks'] }, 'tasks'), { status: 'error' });
  assert.deepEqual(parseT3StatusForMode({ enabled: true, ready: true, basePath: '/t3/journal', modes: ['code', 'chat', 'settings', 'tasks'] }, 'tasks'), { status: 'error' });
  assert.deepEqual(parseT3StatusForMode({ enabled: true, ready: true, basePath: '//evil.example/t3', modes: ['code', 'chat', 'settings', 'tasks'] }, 'tasks'), { status: 'error' });
  assert.deepEqual(
    parseT3StatusForMode({ enabled: true, ready: false, basePath: '/t3', modes: ['code', 'chat', 'settings', 'tasks'] }, 'tasks'),
    { status: 'not-ready', basePath: '/t3', authMode: undefined, modes: ['code', 'chat', 'settings', 'tasks'] },
  );
  assert.deepEqual(
    parseT3StatusForMode({ enabled: true, ready: true, basePath: '/t3', authMode: 'noevia-session', modes: ['code', 'chat', 'settings', 'tasks'] }, 'tasks'),
    { status: 'ready', basePath: '/t3', authMode: 'noevia-session', modes: ['code', 'chat', 'settings', 'tasks'] },
  );
});

test('t3-bridge: t3TasksFrameUrl validates basePath, taskId, and tab and fails closed on Diary/traversal/external', async () => {
  const { t3TasksFrameUrl } = await server.ssrLoadModule('/src/v2/next/menu/code/t3-bridge.ts');

  assert.equal(t3TasksFrameUrl('/t3'), '/t3/tasks?embed=noevia');
  assert.equal(t3TasksFrameUrl('/t3/'), '/t3/tasks?embed=noevia');
  assert.equal(t3TasksFrameUrl('/t3', {}), '/t3/tasks?embed=noevia');
  assert.equal(t3TasksFrameUrl('/t3', { taskId: 'task-abc_123' }), '/t3/tasks?embed=noevia&task=task-abc_123');
  assert.equal(t3TasksFrameUrl('/t3', { taskId: 'run:42' }), '/t3/tasks?embed=noevia&task=run%3A42');
  assert.equal(t3TasksFrameUrl('/t3', { tab: 'tasks' }), '/t3/tasks?embed=noevia&tab=tasks');
  assert.equal(t3TasksFrameUrl('/t3', { tab: 'routines' }), '/t3/tasks?embed=noevia&tab=routines');
  assert.equal(t3TasksFrameUrl('/t3', { taskId: 'task-9', tab: 'routines' }), '/t3/tasks?embed=noevia&task=task-9&tab=routines');

  for (const badBase of [
    '', '/', '//evil.example/t3', 'https://evil.example/t3', 'javascript:alert(1)',
    '/t3/diary', '/t3/journal', '/t3/Notes-to-check', '/t3/100%', '/t3/%2f/evil',
    '/t3/%252f/evil', '/t3//sub', '/t3/../diary', '/t3\\evil', '/t3?a=1', '/t3#h',
  ]) {
    assert.equal(t3TasksFrameUrl(badBase), null, `expected reject for base=${JSON.stringify(badBase)}`);
  }

  for (const badTask of [
    'diary', 'DIARY-1', 'my-journal', 'notes-to-check', 'notes_to_check', 'notes.to.check',
    '../secret', 'a/b', 'a\\b', '%64iary', '%2564iary', 'task?x=1', 'task#h', 'task 1', 'x'.repeat(129),
  ]) {
    assert.equal(t3TasksFrameUrl('/t3', { taskId: badTask }), null, `expected reject for taskId=${JSON.stringify(badTask)}`);
  }

  for (const badTab of ['diary', 'settings', 'code', 'chat', '../tasks', '']) {
    assert.equal(t3TasksFrameUrl('/t3', { tab: badTab }), null, `expected reject for tab=${JSON.stringify(badTab)}`);
  }
});

test('T3TasksHost: OFF, missing tasks mode, and 404 render fallback with 0 extra DOM or iframe', async () => {
  for (const scenario of ['disabled', 'no-tasks-mode', '404']) {
    const handler = (rel) => {
      if (rel === '/api/t3/status') {
        if (scenario === 'disabled') return { enabled: false, ready: false, basePath: '/t3', modes: [] };
        if (scenario === 'no-tasks-mode') return { enabled: true, ready: true, basePath: '/t3', modes: ['code', 'chat', 'settings'] };
        return jsonRes({ error: 'not found' }, 404);
      }
      return undefined;
    };
    await withDom(server, { role: 'admin', hash: '#/agents/our-tasks', handler }, async (d) => {
      await mountTasksHost(d, {
        active: true,
        fallback: d.React.createElement('div', { 'data-native-stub': '' }, 'Native Tasks'),
      });
      await d.waitFor(() => d.q('[data-native-stub]'), { what: `${scenario} native fallback` });
      await new Promise((r) => setTimeout(r, 30));
      assert.equal(d.q('[data-t3-tasks-frame]'), null, `${scenario}: no iframe`);
      assert.equal(d.q('[data-t3-tasks-banner]'), null, `${scenario}: no banner`);
      assert.equal(d.q('[data-t3-tasks-state]'), null, `${scenario}: no error card`);
    });
  }
});

test('T3TasksHost: ready mounts iframe, fallback toggles cleanly, and Use unified tasks restores iframe', async () => {
  const handler = (rel) => {
    if (rel === '/api/t3/status') {
      return { enabled: true, ready: true, basePath: '/t3', authMode: 'noevia-session', modes: ['code', 'chat', 'settings', 'tasks'] };
    }
    return undefined;
  };
  await withDom(server, { role: 'admin', hash: '#/agents/our-tasks', handler }, async (d) => {
    await mountTasksHost(d, {
      active: true,
      taskId: 'task-42',
      fallback: d.React.createElement('div', { 'data-native-stub': '' }, 'Native Tasks'),
    });
    await d.waitFor(() => d.q('[data-t3-tasks-frame]'), { what: 'tasks iframe' });
    assert.equal(d.q('[data-t3-tasks-frame]').getAttribute('src'), '/t3/tasks?embed=noevia&task=task-42');
    assert.equal(d.q('[data-native-stub]'), null);

    await d.click(d.q('[data-t3-tasks-fallback-btn]'));
    await d.waitFor(() => d.q('[data-native-stub]'), { what: 'fallback rendered' });
    assert.equal(d.q('[data-t3-tasks-frame]'), null);
    assert.ok(d.q('[data-t3-tasks-use-unified]'));

    await d.click(d.q('[data-t3-tasks-use-unified]'));
    await d.waitFor(() => d.q('[data-t3-tasks-frame]'), { what: 'restored iframe' });
    assert.equal(d.q('[data-t3-tasks-frame]').getAttribute('src'), '/t3/tasks?embed=noevia&task=task-42');
  });
});

test('T3TasksHost: stopped (ready:false), 401, and 503 show honest card with Retry + fallback (never blank)', async () => {
  let mode = 'not-ready';
  const handler = (rel) => {
    if (rel === '/api/t3/status') {
      if (mode === 'not-ready') return { enabled: true, ready: false, basePath: '/t3', modes: ['code', 'chat', 'settings', 'tasks'] };
      if (mode === '401') return jsonRes({ error: 'unauthorized' }, 401);
      if (mode === '503') return jsonRes({ error: 'unavailable' }, 503);
      return { enabled: true, ready: true, basePath: '/t3', authMode: 'noevia-session', modes: ['code', 'chat', 'settings', 'tasks'] };
    }
    return undefined;
  };
  await withDom(server, { role: 'admin', hash: '#/agents/our-tasks', handler }, async (d) => {
    await mountTasksHost(d, {
      active: true,
      fallback: d.React.createElement('div', { 'data-native-stub': '' }, 'Native Tasks'),
    });
    await d.waitFor(() => d.q('[data-t3-tasks-state="not-ready"]'), { what: 'not-ready card' });
    assert.ok(d.q('[data-t3-tasks-retry]'));
    assert.ok(d.q('[data-t3-tasks-fallback-btn]'));

    mode = '401';
    await d.click(d.q('[data-t3-tasks-retry]'));
    await d.waitFor(() => d.q('[data-t3-tasks-state="auth-required"]'), { what: 'auth-required card' });

    mode = '503';
    await d.click(d.q('[data-t3-tasks-retry]'));
    await d.waitFor(() => d.q('[data-t3-tasks-state="error"]'), { what: '503 error card' });

    mode = 'ready';
    await d.click(d.q('[data-t3-tasks-retry]'));
    await d.waitFor(() => d.q('[data-t3-tasks-frame]'), { what: 'recovered iframe' });
    assert.equal(d.q('[data-t3-tasks-frame]').getAttribute('src'), '/t3/tasks?embed=noevia');
  });
});

test('NextTasks: OFF default preserves native v67 tasks; ON mounts unified iframe on list and task pages', async () => {
  const mOff = madeUp({ tasks: true });
  await withDom(server, {
    role: 'admin',
    hash: '#/agents/our-tasks',
    handler: (p) => {
      if (p === '/api/t3/status') return { enabled: true, ready: true, basePath: '/t3', modes: ['code', 'chat', 'settings'] };
      if (p.startsWith('/api/agents/')) return { schedules: [] };
      return undefined;
    },
  }, async (d) => {
    try {
      await mountNextTasks(d, mOff);
      assert.ok(d.q('[data-next-tasks]'), 'native v67 tasks rendered when tasks mode missing');
      assert.equal(d.q('[data-t3-tasks-frame]'), null, 'no iframe when tasks mode missing');
    } finally {
      setNextFront(false);
    }
  });

  const mOn = madeUp({ tasks: true });
  await withDom(server, {
    role: 'admin',
    hash: '#/agents/our-tasks',
    handler: (p) => {
      if (p === '/api/t3/status') return { enabled: true, ready: true, basePath: '/t3', authMode: 'noevia-session', modes: ['code', 'chat', 'settings', 'tasks'] };
      if (p.startsWith('/api/agents/')) return { schedules: [] };
      return undefined;
    },
  }, async (d) => {
    try {
      await mountNextTasks(d, mOn);
      await d.waitFor(() => d.q('[data-t3-tasks-frame]'), { what: 'tasks list iframe' });
      assert.equal(d.q('[data-t3-tasks-frame]').getAttribute('src'), '/t3/tasks?embed=noevia');
    } finally {
      setNextFront(false);
    }
  });

  const mTask = madeUp({ tasks: true });
  await withDom(server, {
    role: 'admin',
    hash: '#/agents/our-tasks/task-7',
    handler: (p) => {
      if (p === '/api/t3/status') return { enabled: true, ready: true, basePath: '/t3', authMode: 'noevia-session', modes: ['code', 'chat', 'settings', 'tasks'] };
      if (p.startsWith('/api/agents/')) return { schedules: [] };
      return undefined;
    },
  }, async (d) => {
    try {
      await mountNextTasks(d, mTask, { id: 'task-7' });
      await d.waitFor(() => d.q('[data-t3-tasks-frame]'), { what: 'task detail iframe' });
      assert.equal(d.q('[data-t3-tasks-frame]').getAttribute('src'), '/t3/tasks?embed=noevia&task=task-7');
    } finally {
      setNextFront(false);
    }
  });
});

test('NextTasks: hard pre-RPC wall blocks /api/t3/status & iframe for !isNext, locked, private, sleep, Stop, and Diary', async () => {
  const cases = [
    { name: 'not-next', hash: '#/agents/our-tasks', next: false, openTab: true },
    { name: 'locked', hash: '#/agents/our-tasks', next: true, openTab: true, lock: true },
    { name: 'diary-hash', hash: '#/diary', next: true, openTab: true },
    {
      name: 'private-own',
      hash: '#/agents/our-tasks',
      next: true,
      openTab: true,
      patch: (tab) => { tab.doing = () => ({ kind: 'own', since: Date.now() }); },
    },
    {
      name: 'private-night',
      hash: '#/agents/our-tasks',
      next: true,
      openTab: true,
      patch: (tab) => { tab.doing = () => ({ kind: 'night', since: Date.now() }); },
    },
    {
      name: 'sleep-mood',
      hash: '#/agents/our-tasks',
      next: true,
      openTab: true,
      patch: (tab) => {
        const orig = tab.snapshot.bind(tab);
        let prev, out;
        tab.snapshot = () => { const cur = orig(); if (cur !== prev) { prev = cur; out = { ...cur, mood: 'asleep' }; } return out; };
      },
    },
    {
      name: 'sleep-until',
      hash: '#/agents/our-tasks',
      next: true,
      openTab: true,
      patch: (tab) => {
        const orig = tab.snapshot.bind(tab);
        const until = new Date(Date.now() + 60_000).toISOString();
        let prev, out;
        tab.snapshot = () => { const cur = orig(); if (cur !== prev) { prev = cur; out = { ...cur, live: { ...(cur.live ?? {}), asleepUntil: until } }; } return out; };
      },
    },
    {
      name: 'stop-active',
      hash: '#/agents/our-tasks',
      next: true,
      openTab: true,
      patch: (tab) => {
        const orig = tab.snapshot.bind(tab);
        let prev, out;
        tab.snapshot = () => { const cur = orig(); if (cur !== prev) { prev = cur; out = { ...cur, live: { ...(cur.live ?? {}), stopping: true } }; } return out; };
      },
    },
  ];

  for (const c of cases) {
    let statusCalls = 0;
    const m = madeUp({ tasks: true });
    if (c.lock) m.lock();
    await withDom(server, {
      role: 'admin',
      hash: c.hash,
      handler: (p) => {
        if (p === '/api/t3/status') {
          statusCalls += 1;
          return { enabled: true, ready: true, basePath: '/t3', authMode: 'noevia-session', modes: ['code', 'chat', 'settings', 'tasks'] };
        }
        if (p.startsWith('/api/agents/')) return { schedules: [] };
        return undefined;
      },
    }, async (d) => {
      try {
        const tab = await mountNextTasks(d, m, {
          next: c.next,
          openTab: c.openTab,
          beforeMount: c.patch,
        });
        if (c.lock) assert.equal(tab.snapshot().at, 'locked', 'locked case must actually be locked');
        else assert.equal(tab.snapshot().at, 'open', `${c.name}: tab must be open`);
        await new Promise((r) => setTimeout(r, 40));
        assert.equal(statusCalls, 0, `${c.name}: expected 0 /api/t3/status calls`);
        assert.equal(d.q('[data-t3-tasks-frame]'), null, `${c.name}: expected 0 iframe`);
      } finally {
        setNextFront(false);
      }
    });
  }
});

test('all 10 nextTasks locales cover nextTasks.unified.* keys with zero T3 jargon and CSS passes strict audit', () => {
  const enGb = read('src/v2/i18n/nextTasks/en-GB.ts');
  const enUs = read('src/v2/i18n/nextTasks/en-US.ts');
  assert.match(enUs, /from '\.\/en-GB'/);
  const keys = [...enGb.matchAll(/"(nextTasks\.unified\.[^"]+)":/g)].map((m) => m[1]);
  for (const req of [
    'nextTasks.unified.title',
    'nextTasks.unified.frameTitle',
    'nextTasks.unified.fallbackBtn',
    'nextTasks.unified.useUnifiedBtn',
    'nextTasks.unified.fallbackBanner',
    'nextTasks.unified.loading',
    'nextTasks.unified.starting',
    'nextTasks.unified.unavailable',
    'nextTasks.unified.authRequired',
    'nextTasks.unified.retry',
  ]) {
    assert.ok(keys.includes(req), `en-GB missing ${req}`);
  }
  for (const loc of ['en-GB', 'de-DE', 'es-ES', 'fr-FR', 'it-IT', 'nb-NO', 'nl-NL', 'pt-BR', 'sv-SE']) {
    const body = read(`src/v2/i18n/nextTasks/${loc}.ts`);
    for (const k of keys) {
      const m = body.match(new RegExp(`"${k.replaceAll('.', '\\.')}":\\s*"([^"]+)"`));
      assert.ok(m, `${loc} missing ${k}`);
      assert.doesNotMatch(m[1], /\bT3\b/i, `${loc} ${k} must not contain raw T3 jargon`);
    }
  }

  const css = read('src/v2/next/tasks/t3-tasks-host.css');
  assert.doesNotMatch(css, /#[0-9a-fA-F]{3,8}\b|\brgba?\(|\bhsla?\(|\boklch\(/, 'no literal colors');
  assert.doesNotMatch(css, /box-shadow\s*:/, 'no IACVT composed box-shadow');
  assert.match(css, /min-height:\s*max\(44px,\s*var\(--tap/);
  assert.match(css, /forced-colors:\s*active/);
  assert.match(css, /outline:\s*2px solid CanvasText/);
  assert.match(css, /outline-offset:\s*-2px/);
});
