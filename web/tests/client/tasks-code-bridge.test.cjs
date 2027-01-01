'use strict';
// H30: Tasks -> Code Agent -> Watched-in-Tasks + Channels per Work Type client unit tests.
// Uses only web/ paths (never climbs out of web/) so test-inputs-in-image.test.cjs passes.
const test = require('node:test');
const assert = require('node:assert/strict');
const { startServer, withDom } = require('./v2-dom-harness.cjs');

let server;
test.before(async () => { server = await startServer(); });
test.after(async () => { await server.close(); });

test('WORK_TYPE_CHANNELS maps canonical work types and channels consistently without touching reserved slugs', async () => {
  await withDom(server, { role: 'admin', hash: '#/agents' }, async (d) => {
    const channels = await d.ssr('/src/v2/data/agents-channels.ts');
    assert.deepEqual(
      channels.WORK_TYPE_CHANNELS.map((c) => [c.workType, c.channel]),
      [
        ['code', 'code'],
        ['research', 'research'],
        ['writing', 'writing'],
        ['ops', 'ops'],
        ['general', 'tasks'],
      ],
    );
    assert.equal(channels.channelForWorkType('code'), 'code');
    assert.equal(channels.channelForWorkType('research'), 'research');
    assert.equal(channels.channelForWorkType('writing'), 'writing');
    assert.equal(channels.channelForWorkType('ops'), 'ops');
    assert.equal(channels.channelForWorkType('general'), 'tasks');
    assert.equal(channels.channelForWorkType('unknown'), 'tasks');

    assert.equal(channels.workTypeForChannel('code'), 'code');
    assert.equal(channels.workTypeForChannel('RESEARCH'), 'research');
    assert.equal(channels.workTypeForChannel('writing'), 'writing');
    assert.equal(channels.workTypeForChannel('ops'), 'ops');
    assert.equal(channels.workTypeForChannel('custom-channel'), 'general');

    // Reserved channel slugs remain strictly unchanged so user #code / #ops channels stay valid.
    assert.equal(channels.isValidChannelName('code'), true);
    assert.equal(channels.isValidChannelName('ops'), true);
    assert.equal(channels.isValidChannelName('brief'), false);
    assert.equal(channels.isValidChannelName('tasks'), false);
  });
});

test('tasks-panel-model deduplicates a Code task linked to a Task run and projects live status, channel, approval, and result', async () => {
  await withDom(server, { role: 'admin', hash: '#/agents' }, async (d) => {
    const { buildTasksPanelGroups } = await d.ssr('/src/v2/surfaces/tasks-panel-model.ts');
    const now = Date.now();
    const runs = [
      {
        id: 'run-code-1',
        title: 'Implement H30 bridge',
        channel: 'code',
        workType: 'code',
        state: 'running',
        elapsed: '12s',
        bucket: 'active',
        archived: false,
        codeTask: {
          id: 'ct-linked',
          projectId: 'proj-h30',
          status: 'waiting_approval',
          stage: 'edit',
          approvalDetail: 'edit_file: src/bridge.rs',
        },
      },
      {
        id: 'run-code-done',
        title: 'Ship typed channels',
        channel: 'code',
        workType: 'code',
        state: 'done',
        elapsed: '45s',
        bucket: 'finished',
        archived: false,
        codeTask: {
          id: 'ct-done',
          projectId: 'proj-h30',
          status: 'completed',
          resultSummary: 'Added canonical channels for code, research, writing, and ops.',
        },
      },
    ];
    const activeCodeTasks = [
      {
        id: 'ct-linked',
        projectId: 'proj-h30',
        projectName: 'H30 App',
        title: 'Implement H30 bridge',
        status: 'waiting_approval',
        stage: 'edit',
        updatedAt: now - 5_000,
        approvalAction: 'write file',
      },
      {
        id: 'ct-standalone',
        projectId: 'proj-other',
        projectName: 'Other Repo',
        title: 'Standalone code task',
        status: 'running',
        stage: 'test',
        updatedAt: now - 2_000,
        approvalAction: null,
      },
    ];

    const groups = buildTasksPanelGroups(runs, [], { codeTasks: activeCodeTasks });
    assert.deepEqual(
      groups.important.map((item) => ({
        id: item.id,
        source: item.source,
        channel: item.channel,
        ring: item.ring,
        codeTaskId: item.codeTask?.id,
      })),
      [
        {
          id: 'run-code-1',
          source: 'run',
          channel: 'code',
          ring: 'needs-input',
          codeTaskId: 'ct-linked',
        },
        {
          id: 'code-ct-standalone',
          source: 'code',
          channel: 'Other Repo',
          ring: 'running',
          codeTaskId: 'ct-standalone',
        },
        {
          id: 'run-code-done',
          source: 'run',
          channel: 'code',
          ring: 'ready-for-review',
          codeTaskId: 'ct-done',
        },
      ],
    );

    // Linked run keeps source='run' (opens inline in Tasks) and exposes approval + result excerpt.
    assert.equal(groups.important[0].approvalDetail, 'edit_file: src/bridge.rs');
    assert.ok(groups.important[2].excerpt);
    assert.match(groups.important[2].excerpt.lines[0], /canonical channels/);
  });
});

test('agents-api enrichRunsWithCode and enrichRunDetailWithCode parse additive workType and codeTask fields cleanly', async () => {
  await withDom(server, { role: 'admin', hash: '#/agents' }, async (d) => {
    const api = await d.ssr('/src/v2/data/agents-api.ts');
    const parse = await d.ssr('/src/v2/data/agents-parse.ts');
    const model = await d.ssr('/src/v2/lib/run-detail-model.ts');

    const rawList = {
      runs: [
        {
          id: 'run-1',
          title: 'Fix router bug',
          channel: 'code',
          state: 'running',
          elapsedMs: 5000,
          bucket: 'active',
          archived: false,
          workType: 'code',
          codeTask: {
            id: 'ct-1',
            projectId: 'proj-1',
            channel: 'code',
            status: 'running',
            stage: 'edit',
            diffSummary: { toolCalls: 2, filesChanged: 1, linesChanged: 18, changedFiles: ['src/lib.rs'] },
          },
        },
      ],
    };
    const runs = api.enrichRunsWithCode(rawList, parse.parseRuns(rawList));
    assert.equal(runs.length, 1);
    assert.equal(runs[0].workType, 'code');
    assert.equal(runs[0].codeTask.id, 'ct-1');
    assert.equal(runs[0].codeTask.projectId, 'proj-1');
    assert.equal(runs[0].codeTask.diffSummary.filesChanged, 1);

    const rawDetail = {
      id: 'run-1',
      title: 'Fix router bug',
      channel: 'code',
      kind: 'task',
      state: 'done',
      archived: false,
      steps: [{ id: 's1', label: 'Edit file', state: 'done' }],
      tools: [],
      steerable: false,
      steers: [],
      outputs: [],
      attachments: [],
      workType: 'code',
      resultSummary: 'Fixed router bug cleanly.',
      codeTask: {
        id: 'ct-1',
        projectId: 'proj-1',
        channel: 'code',
        status: 'completed',
        resultSummary: 'Fixed router bug cleanly.',
        diffSummary: { toolCalls: 3, filesChanged: 2, linesChanged: 30, changedFiles: ['src/lib.rs', 'src/routes.rs'] },
      },
    };
    const detail = api.enrichRunDetailWithCode(rawDetail, model.parseRunDetail(rawDetail));
    assert.ok(detail);
    assert.equal(detail.workType, 'code');
    assert.equal(detail.resultSummary, 'Fixed router bug cleanly.');
    assert.equal(detail.codeTask.status, 'completed');
    assert.deepEqual(detail.codeTask.diffSummary.changedFiles, ['src/lib.rs', 'src/routes.rs']);
  });
});

test('TasksPanel keeps linked run click inline via onOpenRun and submits workType when scoped to #code', async () => {
  const runPosts = [];
  const handler = async (rel, method, body) => {
    if (rel === '/api/features') return { flags: { agents: true, codeHarness: true }, features: [] };
    if (rel.startsWith('/api/code/active')) return { tasks: [], total: 0 };
    if (rel === '/api/agents/runs' && method === 'POST') {
      runPosts.push(body);
      return { runId: 'r-code-new', channel: 'code', workType: 'code' };
    }
    return undefined;
  };
  await withDom(server, { role: 'admin', hash: '#/agents', handler }, async (d) => {
    const { TasksPanel } = await d.ssr('/src/v2/surfaces/TasksPanel.tsx');
    const { ActiveTasksProvider } = await d.ssr('/src/v2/data/active-tasks.tsx');
    const { TooltipProvider } = await d.ssr('/src/v2/components/ui/tooltip.tsx');

    if (!globalThis.DOMRect) {
      globalThis.DOMRect = class { constructor(x = 0, y = 0, w = 0, h = 0) { this.x = x; this.y = y; this.width = w; this.height = h; this.top = y; this.left = x; this.right = x + w; this.bottom = y + h; } };
    }
    if (!globalThis.window.DOMRect) globalThis.window.DOMRect = globalThis.DOMRect;

    const openedRuns = [];
    const cancelledRuns = [];
    const E = d.React.createElement;
    await d.mount(
      E(TooltipProvider, null,
        E(ActiveTasksProvider, null,
          E(TasksPanel, {
            runs: [
              {
                id: 'run-linked-inline',
                title: 'Patch bridge route',
                channel: 'code',
                workType: 'code',
                state: 'running',
                elapsed: '8s',
                bucket: 'active',
                archived: false,
                codeTask: { id: 'ct-inline', projectId: 'proj-h30', status: 'running', stage: 'edit' },
              },
            ],
            feedItems: [],
            channelName: 'code',
            onOpenRun: (id) => { openedRuns.push(id); },
            onCancelRun: async (id) => { cancelledRuns.push(id); },
            onArchiveRun: async () => {},
            onRefresh: async () => {},
          }))),
    );
    await d.settle(80);

    const openBtn = d.q('[data-tasks-row-open="run-linked-inline"]');
    assert.ok(openBtn, 'linked code run row must render in #code');
    await d.click(openBtn);
    await d.settle(30);
    assert.deepEqual(openedRuns, ['run-linked-inline'], 'linked run must open RunDetail inline in Tasks via onOpenRun');
    assert.equal(d.w.location.hash, '#/agents', 'must not navigate away to #/projects');

    const input = d.q('[data-tasks-add-input]');
    await d.setValue(input, 'Fix lint issue in router');
    await d.click(d.q('[data-tasks-add-submit]'));
    await d.waitFor(() => d.q('[data-tasks-add-started]'), { what: 'quick-add started notice' });
    assert.equal(runPosts.length, 1);
    assert.equal(runPosts[0].channel, 'code');
    assert.equal(runPosts[0].workType, 'code');
    assert.equal(runPosts[0].prompt, 'Fix lint issue in router');
  });
});
