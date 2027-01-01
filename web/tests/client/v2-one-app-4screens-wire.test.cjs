'use strict';
// Unit & jsdom tests for ONE-APP 4-Screen Seamless Integration + UI-B03 cross-origin Watch in Code bridge:
// - parseWatchInCodeMessage & watchInCodeHash strict fail-closed validation (origins, IDs, Diary, traversal)
// - readCodeLinkParams Diary rejection
// - T3TasksHost cross-origin noevia:watch-in-code acceptance + spoofed parent/evil/null/wrong-source rejection
// - RunPage -> NextCodePage -> T3CodeHost Watch in Code -> Back to task round-trip (linked codeTask.id + runKey)
// - Transient handover error reset across section / taskId changes
const assert = require('node:assert/strict');
const test = require('node:test');
const { startServer, withDom } = require('./v2-dom-harness.cjs');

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
const VALID_CSRF = 'B'.repeat(43);

const jsonRes = (body, status = 200) => new Response(JSON.stringify(body), {
  status,
  headers: { 'content-type': 'application/json' },
});

test('ui-b03: parseWatchInCodeMessage & watchInCodeHash fail closed on bad origins, IDs, traversal, and Diary needles', async () => {
  const {
    WATCH_IN_CODE_MESSAGE_TYPE,
    parseWatchInCodeMessage,
    watchInCodeHash,
    readCodeLinkParams,
  } = await server.ssrLoadModule('/src/v2/next/menu/code/t3-bridge.ts');

  assert.equal(WATCH_IN_CODE_MESSAGE_TYPE, 'noevia:watch-in-code');

  assert.deepEqual(
    parseWatchInCodeMessage(
      { origin: FRAME_ORIGIN, data: { type: WATCH_IN_CODE_MESSAGE_TYPE, threadId: 'thr-42' } },
      FRAME_ORIGIN,
    ),
    { threadId: 'thr-42' },
  );
  assert.deepEqual(
    parseWatchInCodeMessage(
      { origin: FRAME_ORIGIN, data: { type: WATCH_IN_CODE_MESSAGE_TYPE, threadId: 'thr-42', taskId: 'run:run-work-1' } },
      FRAME_ORIGIN,
    ),
    { threadId: 'thr-42', taskId: 'run:run-work-1' },
  );
  assert.deepEqual(
    parseWatchInCodeMessage(
      { origin: FRAME_ORIGIN, data: { type: WATCH_IN_CODE_MESSAGE_TYPE, threadId: 'thr-42', taskId: '' } },
      FRAME_ORIGIN,
    ),
    { threadId: 'thr-42' },
  );

  // Origin rejection
  for (const [evOrigin, expected] of [
    ['https://evil.example', FRAME_ORIGIN],
    ['http://localhost:3000', FRAME_ORIGIN],
    ['null', FRAME_ORIGIN],
    ['null', 'null'],
    [FRAME_ORIGIN, '*'],
    [FRAME_ORIGIN, ''],
    ['', FRAME_ORIGIN],
  ]) {
    assert.equal(
      parseWatchInCodeMessage(
        { origin: evOrigin, data: { type: WATCH_IN_CODE_MESSAGE_TYPE, threadId: 'thr-1', taskId: 'task-1' } },
        expected,
      ),
      null,
      `expected reject for origin=${evOrigin} expected=${expected}`,
    );
  }

  // Bad payload / type
  for (const data of [
    null,
    undefined,
    'noevia:watch-in-code',
    { type: 'noevia:back-to-task', threadId: 'thr-1' },
    { type: WATCH_IN_CODE_MESSAGE_TYPE },
    { type: WATCH_IN_CODE_MESSAGE_TYPE, threadId: 123 },
    { type: WATCH_IN_CODE_MESSAGE_TYPE, threadId: '' },
    { type: WATCH_IN_CODE_MESSAGE_TYPE, threadId: 'thr-1', taskId: 456 },
    { type: WATCH_IN_CODE_MESSAGE_TYPE, threadId: 'thr-1', taskId: false },
    { type: WATCH_IN_CODE_MESSAGE_TYPE, threadId: 'thr-1', taskId: {} },
  ]) {
    assert.equal(parseWatchInCodeMessage({ origin: FRAME_ORIGIN, data }, FRAME_ORIGIN), null);
  }

  // Forbidden IDs (Diary, journal, notes-to-check, traversal, slashes, encoding, spaces, overflow)
  const badIds = [
    'diary',
    'diary-1',
    'MyDIARY',
    'journal-entry',
    'notes-to-check',
    'notes_to_check',
    '..',
    '../diary',
    'a..b',
    'a/b',
    'a\\b',
    'a?b=1',
    'a#b',
    'bad id',
    'a%2fb',
    'a\nb',
    'a'.repeat(129),
  ];
  for (const badId of badIds) {
    assert.equal(
      parseWatchInCodeMessage({ origin: FRAME_ORIGIN, data: { type: WATCH_IN_CODE_MESSAGE_TYPE, threadId: badId } }, FRAME_ORIGIN),
      null,
      `threadId reject ${JSON.stringify(badId)}`,
    );
    assert.equal(
      parseWatchInCodeMessage({ origin: FRAME_ORIGIN, data: { type: WATCH_IN_CODE_MESSAGE_TYPE, threadId: 'thr-1', taskId: badId } }, FRAME_ORIGIN),
      null,
      `taskId reject ${JSON.stringify(badId)}`,
    );
    assert.equal(watchInCodeHash(badId), null, `watchInCodeHash thread reject ${JSON.stringify(badId)}`);
    assert.equal(watchInCodeHash('thr-1', badId), null, `watchInCodeHash task reject ${JSON.stringify(badId)}`);
    assert.equal(readCodeLinkParams(`#/agents/more/code/${encodeURIComponent(badId)}`).threadId, undefined);
    assert.equal(readCodeLinkParams(`#/agents/more/code/thr-1?fromTask=${encodeURIComponent(badId)}`).fromTaskId, undefined);
  }

  assert.equal(watchInCodeHash('thr-42'), '#/agents/more/code/thr-42');
  assert.equal(watchInCodeHash('thr-42', 'run:run-work-1'), '#/agents/more/code/thr-42?fromTask=run%3Arun-work-1');
  assert.equal(watchInCodeHash('thr-42', null), '#/agents/more/code/thr-42');
  assert.equal(watchInCodeHash('thr-42', ''), '#/agents/more/code/thr-42');
});

test('ui-b03: T3TasksHost accepts strict cross-origin noevia:watch-in-code and rejects spoofs', async () => {
  const startHash = '#/agents/our-tasks/run%3Arun-work-1';
  await withDom(server, {
    role: 'admin',
    hash: startHash,
    handler: (rel, method, body) => {
      if (rel === '/api/t3/status') return OPT_C_STATUS;
      if (rel === HANDOVER_PATH && method === 'POST') {
        assert.ok(body?.targetPath?.startsWith('/t3/tasks'));
        return jsonRes({
          handoverUrl: `${FRAME_ORIGIN}/t3/_handover#${'t'.repeat(24)}`,
          frameOrigin: FRAME_ORIGIN,
          expiresInSec: 20,
        });
      }
      return undefined;
    },
  }, async (d) => {
    document.cookie = `cowork_csrf=${VALID_CSRF}; Path=/`;
    const { T3TasksHost } = await d.ssr('/src/v2/next/tasks/T3TasksHost.tsx');
    await d.mount(d.React.createElement(T3TasksHost, {
      active: true,
      taskId: 'run:run-work-1',
      fallback: d.React.createElement('div', { 'data-fallback': '' }, 'fallback'),
    }));

    const frame = await d.waitFor(() => d.q('[data-t3-tasks-frame]'), { what: 'tasks frame' });

    // 1. Spoofed parent origin (window.location.origin) with valid frameWin MUST be rejected!
    await d.act(async () => {
      window.dispatchEvent(new window.MessageEvent('message', {
        origin: window.location.origin,
        source: frame.contentWindow,
        data: { type: 'noevia:watch-in-code', threadId: 'spoof-parent', taskId: 'run:run-work-1' },
      }));
    });
    assert.equal(window.location.hash, startHash, 'spoofed parent origin MUST be rejected');

    // 2. Evil origin with valid frameWin MUST be rejected!
    await d.act(async () => {
      window.dispatchEvent(new window.MessageEvent('message', {
        origin: 'https://evil.example',
        source: frame.contentWindow,
        data: { type: 'noevia:watch-in-code', threadId: 'spoof-evil', taskId: 'run:run-work-1' },
      }));
    });
    assert.equal(window.location.hash, startHash, 'evil origin MUST be rejected');

    // 3. 'null' origin with valid frameWin MUST be rejected!
    await d.act(async () => {
      window.dispatchEvent(new window.MessageEvent('message', {
        origin: 'null',
        source: frame.contentWindow,
        data: { type: 'noevia:watch-in-code', threadId: 'spoof-null', taskId: 'run:run-work-1' },
      }));
    });
    assert.equal(window.location.hash, startHash, 'null origin MUST be rejected');

    // 4. Right frameOrigin with wrong/null source MUST be rejected!
    await d.act(async () => {
      window.dispatchEvent(new window.MessageEvent('message', {
        origin: FRAME_ORIGIN,
        source: window,
        data: { type: 'noevia:watch-in-code', threadId: 'spoof-src', taskId: 'run:run-work-1' },
      }));
      window.dispatchEvent(new window.MessageEvent('message', {
        origin: FRAME_ORIGIN,
        source: null,
        data: { type: 'noevia:watch-in-code', threadId: 'spoof-null-src', taskId: 'run:run-work-1' },
      }));
    });
    assert.equal(window.location.hash, startHash, 'wrong/null source MUST be rejected');

    // 5. Diary threadId or taskId MUST be rejected even with exact frameOrigin + frameWin!
    await d.act(async () => {
      window.dispatchEvent(new window.MessageEvent('message', {
        origin: FRAME_ORIGIN,
        source: frame.contentWindow,
        data: { type: 'noevia:watch-in-code', threadId: 'diary-secret', taskId: 'run:run-work-1' },
      }));
      window.dispatchEvent(new window.MessageEvent('message', {
        origin: FRAME_ORIGIN,
        source: frame.contentWindow,
        data: { type: 'noevia:watch-in-code', threadId: 'thr-ok', taskId: '../diary' },
      }));
    });
    assert.equal(window.location.hash, startHash, 'Diary needles MUST be rejected');

    // 6. Exact frameOrigin + matching frameWin MUST navigate to Code mode with fromTask!
    await d.act(async () => {
      window.dispatchEvent(new window.MessageEvent('message', {
        origin: FRAME_ORIGIN,
        source: frame.contentWindow,
        data: { type: 'noevia:watch-in-code', threadId: 'qa-t2', taskId: 'run:run-work-1' },
      }));
    });
    assert.equal(window.location.hash, '#/agents/more/code/qa-t2?fromTask=run%3Arun-work-1');
  });
});

test('ui-b03: RunPage -> NextCodePage -> T3CodeHost Watch in Code -> Back to task round-trip', async () => {
  const sampleRun = {
    id: 'run-work-1',
    channel: 'backend-api',
    title: 'Update sidebar active width token',
    state: 'running',
    archived: false,
    createdAt: Date.now() - 120000,
    updatedAt: Date.now() - 2000,
    codeTask: {
      id: 'qa-t2',
      projectId: 'proj-qa1',
      channel: 'backend-api',
      status: 'running',
      stage: 'test',
      agent: 'codex',
      model: 'synth',
      branch: 'feat/rail',
    },
  };

  const sampleChannel = {
    id: 'c1',
    name: 'backend-api',
    createdAt: Date.now() - 86400000,
    projectId: 'proj-qa1',
    memoryNamespace: 'chan:self:1',
    personaPrompt: '',
    workerLane: 'lane_1',
  };

  const makeHandler = () => (rel) => {
    const pathOnly = rel.split('?')[0];
    if (pathOnly === '/api/channels') return { channels: [sampleChannel] };
    if (pathOnly === '/api/agents/runs') return { runs: [sampleRun] };
    if (pathOnly === '/api/agents/runs/run-work-1') {
      return { ...sampleRun, goal: sampleRun.title, model: 'synth', steerable: false, steps: [], steers: [], outputs: [], attachments: [] };
    }
    if (pathOnly === '/api/agents/feed') return { items: [] };
    if (pathOnly === '/api/agents/summary') return { running: 1, waiting: 0 };
    if (pathOnly === '/api/code/active') return { tasks: [], total: 0 };
    if (pathOnly === '/api/code/door') return { enabled: false };
    if (pathOnly === '/api/t3/status') {
      return { enabled: true, ready: true, basePath: '/t3', authMode: 'noevia-session', modes: ALL_MODES };
    }
    return undefined;
  };

  const wrapWithRuns = async (d, child) => {
    const { AgentsAvailabilityOverride } = await d.ssr('/src/v2/data/agents-availability.tsx');
    const { TaskRuns } = await d.ssr('/src/v2/next/tasks/task-runs.tsx');
    const { ShellContext } = await d.ssr('/src/v2/shell/shell-context.tsx');
    const { DEFAULT_LAYOUT } = await d.ssr('/src/v2/shell/layout-model.ts');
    const shell = {
      isMobile: false,
      isTablet: false,
      inspectorOpen: false,
      setInspectorOpen: () => {},
      openSettings: () => {},
      layout: DEFAULT_LAYOUT,
      setLayout: () => {},
    };
    return d.React.createElement(
      ShellContext.Provider,
      { value: shell },
      d.React.createElement(
        AgentsAvailabilityOverride,
        { value: { available: true, settled: true } },
        d.React.createElement(TaskRuns, { enabled: true, account: 'qa-v2' }, child),
      ),
    );
  };

  // Step A: RunPage keeps exact href '#/agents/more/code/run-work-1' (v2-v67-live-next compatibility).
  await withDom(server, { role: 'admin', hash: '#/agents/our-tasks/run%3Arun-work-1', handler: makeHandler() }, async (d) => {
    const { RunPage } = await d.ssr('/src/v2/next/tasks/RunPage.tsx');
    await d.mount(await wrapWithRuns(d, d.React.createElement(RunPage, { id: 'run-work-1' })));
    const watchLink = await d.waitFor(() => d.q('.nx-tp-code-bar a'), { what: 'RunPage Watch in Code link' });
    assert.equal(watchLink.getAttribute('href'), '#/agents/more/code/run-work-1');
  });

  // Step B: NextCodePage at '#/agents/more/code/run-work-1' resolves linked.id ('qa-t2') + runKey(run.id) ('run:run-work-1').
  await withDom(server, { role: 'admin', hash: '#/agents/more/code/run-work-1', handler: makeHandler() }, async (d) => {
    const { NextCodePage } = await d.ssr('/src/v2/next/menu/code/index.tsx');
    await d.mount(await wrapWithRuns(d, d.React.createElement(NextCodePage)));
    const frame = await d.waitFor(() => d.q('[data-t3-code-frame]'), { what: 'code frame' });
    await d.waitFor(() => frame.getAttribute('src') === '/t3/threads/qa-t2?embed=noevia&fromTask=run%3Arun-work-1', { what: 'resolved linked threadId + fromTask' });
    const backBtn = await d.waitFor(() => d.q('[data-t3-back-to-task]'), { what: 'Back to task button' });
    await d.click(backBtn);
    assert.equal(window.location.hash, '#/agents/our-tasks/run%3Arun-work-1');
  });

  // Step C: NextCodePage at '#/agents/more/code/thr-99?fromTask=run%3Arun-work-1' (from T3TasksHost Watch in Code) resolves exact thread + fromTask.
  await withDom(server, { role: 'admin', hash: '#/agents/more/code/thr-99?fromTask=run%3Arun-work-1', handler: makeHandler() }, async (d) => {
    const { NextCodePage } = await d.ssr('/src/v2/next/menu/code/index.tsx');
    await d.mount(await wrapWithRuns(d, d.React.createElement(NextCodePage)));
    const frame = await d.waitFor(() => d.q('[data-t3-code-frame]'), { what: 'code frame from watch-in-code' });
    assert.equal(frame.getAttribute('src'), '/t3/threads/thr-99?embed=noevia&fromTask=run%3Arun-work-1');
    const backBtn = await d.waitFor(() => d.q('[data-t3-back-to-task]'), { what: 'Back to task button' });
    await d.click(backBtn);
    assert.equal(window.location.hash, '#/agents/our-tasks/run%3Arun-work-1');
  });
});

test('4-screens: T3SettingsHost & T3TasksHost clear transient handover error when section/taskId changes', async () => {
  await withDom(server, {
    role: 'admin',
    hash: '#/settings/providers',
    handler: (rel, method, body) => {
      if (rel === '/api/t3/status') return OPT_C_STATUS;
      if (rel === HANDOVER_PATH && method === 'POST') {
        if (String(body?.targetPath || '').includes('section=providers')) {
          return jsonRes({ error: 'transient' }, 502);
        }
        return jsonRes({
          handoverUrl: `${FRAME_ORIGIN}/t3/_handover#${'s'.repeat(24)}`,
          frameOrigin: FRAME_ORIGIN,
          expiresInSec: 20,
        });
      }
      return undefined;
    },
  }, async (d) => {
    document.cookie = `cowork_csrf=${VALID_CSRF}; Path=/`;
    const { T3SettingsHost } = await d.ssr('/src/v2/shell/T3SettingsHost.tsx');
    await d.mount(d.React.createElement(T3SettingsHost, {
      active: true,
      section: 'providers',
      pageTitle: 'Providers',
      fallback: d.React.createElement('div', null, 'fb'),
    }));
    await d.waitFor(() => d.q('[data-t3-settings-state="error"]'), { what: 'settings error for providers' });

    await d.mount(d.React.createElement(T3SettingsHost, {
      active: true,
      section: 'schedules',
      pageTitle: 'Schedules',
      fallback: d.React.createElement('div', null, 'fb'),
    }));
    const frame = await d.waitFor(() => d.q('[data-t3-settings-frame]'), { what: 'settings frame recovers on section change' });
    assert.equal(frame.getAttribute('src'), `${FRAME_ORIGIN}/t3/_handover#${'s'.repeat(24)}`);
  });

  await withDom(server, {
    role: 'admin',
    hash: '#/agents/our-tasks/task-bad',
    handler: (rel, method, body) => {
      if (rel === '/api/t3/status') return OPT_C_STATUS;
      if (rel === HANDOVER_PATH && method === 'POST') {
        if (String(body?.targetPath || '').includes('task=task-bad')) {
          return jsonRes({ error: 'transient' }, 502);
        }
        return jsonRes({
          handoverUrl: `${FRAME_ORIGIN}/t3/_handover#${'k'.repeat(24)}`,
          frameOrigin: FRAME_ORIGIN,
          expiresInSec: 20,
        });
      }
      return undefined;
    },
  }, async (d) => {
    document.cookie = `cowork_csrf=${VALID_CSRF}; Path=/`;
    const { T3TasksHost } = await d.ssr('/src/v2/next/tasks/T3TasksHost.tsx');
    await d.mount(d.React.createElement(T3TasksHost, {
      active: true,
      taskId: 'task-bad',
      fallback: d.React.createElement('div', null, 'fb'),
    }));
    await d.waitFor(() => d.q('[data-t3-tasks-state="error"]'), { what: 'tasks error for task-bad' });

    await d.mount(d.React.createElement(T3TasksHost, {
      active: true,
      taskId: 'task-good',
      fallback: d.React.createElement('div', null, 'fb'),
    }));
    const frame = await d.waitFor(() => d.q('[data-t3-tasks-frame]'), { what: 'tasks frame recovers on taskId change' });
    assert.equal(frame.getAttribute('src'), `${FRAME_ORIGIN}/t3/_handover#${'k'.repeat(24)}`);
  });
});
