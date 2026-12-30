'use strict';
// Parity checks for piece E (Chat, Tasks, one task, Code's way in, Search) against the concept values.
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

const PLANS = [
  { id: 's1', kind: 'brief', title: 'Morning brief', prompt: '', rule: 'r', timezone: 'UTC', enabled: true, description: 'Every day at 7' },
];
const answers = (plans) => ({
  handler: (p, method = 'GET') => {
    if (!p.startsWith('/api/agents/')) return undefined;
    if (p === '/api/agents/schedules' && method === 'GET') return plans ? { schedules: plans } : new Response('{}', { status: 404 });
    return { runId: 'r1' };
  },
});
const settle = async (d, n = 60) => { await d.act(async () => { await tick(n); }); };

test('tasks CSS: task talk uses concept bubble/glow tokens, text shadows/halo, and side column padding', () => {
  const css = read('src/v2/next/tasks/next-tasks.css');
  assert.match(css, /\.nxt-sub\s*\{[^}]*text-shadow:\s*var\(--nx-text-halo\)/);
  assert.match(css, /\.nxt-name\s*\{[^}]*text-shadow:\s*var\(--nx-text-glow\)/);
  assert.match(css, /\.nxt-state\s*\{[^}]*display:\s*block;[^}]*text-shadow:\s*var\(--nx-text-halo\)/);
  assert.match(css, /\.nxt-line\s*\{[^}]*text-shadow:\s*var\(--nx-text-halo\)/);
  assert.match(css, /\.nxt-later\s*\{[^}]*text-shadow:\s*var\(--nx-text-halo\)/);
  assert.match(css, /\.nxt-ask > h2\s*\{[^}]*text-shadow:\s*var\(--nx-text-glow\)/);
  assert.match(css, /\.nxt-one \.nk-entry\[data-who="him"\] > \.nk-words\s*\{[^}]*background:\s*var\(--nx-me\)[^}]*box-shadow:\s*var\(--nx-edge\),\s*var\(--nx-drop\)/s);
  assert.match(css, /\.nxt-one \.nk-entry\[data-who="her"\] > \.nk-words\s*\{[^}]*text-shadow:\s*var\(--nx-text-glow\)/);
  assert.match(css, /\.nxt-beside \.nxt-board-page\s*\{\s*padding:\s*16px 18px 18px;\s*\}/);
});

test('tasks schedules and inside-task notes mark glass cards and apply quiet helper class', async () => {
  await withDom(server, answers([...PLANS]), async (d) => {
    const m = madeUp();
    const one = m.its.add('Draft checklist');
    m.hers.is('Draft checklist', 'working');
    const { NovieTab } = await d.ssr('/src/v2/data/novie-tab.ts');
    const { NextTasks } = await d.ssr('/src/v2/next/tasks/NextTasks.tsx');
    const tab = new NovieTab('u1', m.deps);
    await tab.open();
    await tick(20);
    await d.mount(d.React.createElement(NextTasks, { tab }));
    await settle(d);
    assert.ok(d.q('[data-task-group="schedule"] ul.nx-group').hasAttribute('data-sky-glass'));

    await d.mount(d.React.createElement(NextTasks, { key: one.task, tab, id: one.task }));
    await settle(d);
    assert.ok(d.q('[data-task-chat-waits]').classList.contains('nxt-later'));
    tab.close();
  });
});

test('chat and task ask place choices and HisAnswer in one wrapping row with concept padding and composer line-height', async () => {
  const hisCss = read('src/v2/next/his-answer.css');
  assert.match(hisCss, /\.nx-ask-acts\s*\{[^}]*display:\s*flex;[^}]*flex-wrap:\s*wrap/);
  assert.match(hisCss, /\.nx-his\s*\{[^}]*display:\s*inline-flex;[^}]*margin-top:\s*0/);
  assert.match(hisCss, /\.nx-his \.nx-chip-quiet\s*\{[^}]*padding-inline:\s*6px/);
  assert.match(read('src/v2/next/chat/chat.css'), /\.composer > textarea\s*\{[^}]*line-height:\s*1\.45/);
  assert.match(read('src/v2/next/chat/chat.css'), /\.nxc-ask \.nx-chip:not\(\.nx-chip-quiet\)\s*\{[^}]*padding:\s*10px 14px/);
  assert.match(read('src/v2/next/tasks/next-tasks.css'), /\.nxt-box \.nx-box-input\s*\{[^}]*line-height:\s*1\.45/);

  await withDom(server, answers(null), async (d) => {
    const m = madeUp();
    const one = m.its.add('Pick cover photo');
    m.hers.asks('Pick cover photo', 'Which picture should come first?', ['The dark one', 'The bright one']);
    const { NovieTab } = await d.ssr('/src/v2/data/novie-tab.ts');
    const { TaskAsk } = await d.ssr('/src/v2/next/chat/TaskAsk.tsx');
    const { NextTasks } = await d.ssr('/src/v2/next/tasks/NextTasks.tsx');
    const tab = new NovieTab('u1', m.deps);
    await tab.open();
    await tick(20);
    await d.mount(d.React.createElement(NextTasks, { tab, id: one.task }));
    await settle(d);
    const taskRow = d.q('[data-task-question] .nx-ask-acts');
    assert.ok(taskRow, 'task choices and HisAnswer share .nx-ask-acts');
    assert.ok(taskRow.querySelector('[data-task-choice]'));
    assert.ok(taskRow.querySelector('.nx-his'));
    assert.equal(taskRow.querySelector('.nx-his [data-task-choice]'), null);

    const row = tab.tasks.snapshot().list.rows.find((r) => r.task === one.task);
    await d.mount(d.React.createElement(TaskAsk, { tab, row }));
    await settle(d);
    const chatRow = d.q('[data-next-ask] .nx-ask-acts');
    assert.ok(chatRow, 'chat choices and HisAnswer share .nx-ask-acts');
    assert.ok(chatRow.querySelector('[data-next-choice]'));
    assert.ok(chatRow.querySelector('.nx-his'));
    assert.equal(chatRow.querySelector('.nx-his [data-next-choice]'), null);
    tab.close();
  });
});

test('code way-in: glass card, aligned nx-mark on door off and error rows, no nested card chrome', async () => {
  const codeCss = read('src/v2/next/menu/code/code.css');
  assert.match(codeCss, /\[data-next-page="code"\] > \.nx-subtitle\s*\{\s*text-shadow:\s*var\(--nx-text-halo\)/);
  assert.match(codeCss, /background:\s*transparent;\s*box-shadow:\s*none/);
  assert.match(codeCss, /a\.nx-row\s*\{\s*text-decoration:\s*none/);

  let fail = true;
  const handler = (rel) => {
    if (rel === '/api/workspace') return { projects: [], freeChats: [] };
    if (rel === '/api/features') return fail ? new Response('{}', { status: 500 }) : { flags: { codeHarness: true } };
    if (rel === '/api/code/active') return { tasks: [], total: 0 };
    return undefined;
  };
  await withDom(server, { role: 'admin', hash: '#/agents/more/code', handler }, async (d) => {
    (await d.ssr('/src/shared/request-cache.ts')).clearRequestCache();
    const { NextCodePage } = await d.ssr('/src/v2/next/menu/code/index.tsx');
    const { WorkspaceProvider } = await d.ssr('/src/v2/data/workspace.tsx');
    const { ActiveTasksProvider } = await d.ssr('/src/v2/data/active-tasks.tsx');
    const { UnfinishedProvider } = await d.ssr('/src/v2/lib/unfinished.tsx');
    const E = d.React.createElement;
    await d.mount(E(UnfinishedProvider, null, E(WorkspaceProvider, null, E(ActiveTasksProvider, null, E(NextCodePage)))));
    await d.waitFor(() => d.q('[data-next-code-door="error"]'), { what: 'door error' });
    assert.ok(d.q('[data-next-page="code"] .nx-group').hasAttribute('data-sky-glass'));
    assert.ok(d.q('[data-next-code-door="error"] .nx-row .nx-mark'));
    assert.ok(d.q('[data-next-code-door="error"] .nx-row-acts [data-next-code-retry]').classList.contains('nx-chip'));

    fail = false;
    await d.click(d.q('[data-next-code-retry]'));
    await d.waitFor(() => d.q('[data-next-code-door="off"]'), { what: 'door off' });
    const off = d.q('[data-next-code-door="off"]');
    assert.ok(off.classList.contains('nx-row'));
    assert.ok(off.classList.contains('nx-not-yet'));
    assert.ok(off.querySelector('.nx-mark'));
  });
});

test('search page: result cards carry data-sky-glass, subtitle uses halo, focus keeps glass edge', async () => {
  const searchCss = read('src/v2/next/menu/search/search.css');
  assert.match(searchCss, /\[data-next-page="search"\] > \.nx-subtitle\s*\{\s*text-shadow:\s*var\(--nx-text-halo\)/);
  assert.match(searchCss, /\.nxm-find-input:focus-visible\s*\{\s*box-shadow:\s*var\(--nx-edge\),\s*var\(--nx-focus-ring\)/);
  assert.match(searchCss, /a\.nx-row\s*\{\s*text-decoration:\s*none/);

  const handler = (rel) => {
    if (rel === '/api/workspace') return { projects: [], freeChats: [{ id: 'c1', title: 'Lemon notes', updatedAt: 5, createdAt: 1 }] };
    if (rel === '/api/features') return { flags: { diary: true }, features: [] };
    if (rel.startsWith('/api/chats/search')) return { chats: [], truncated: false };
    if (rel.startsWith('/api/workspace/search')) return { files: [], truncated: false };
    return undefined;
  };
  await withDom(server, { role: 'admin', hash: '#/agents/more/search', handler }, async (d) => {
    (await d.ssr('/src/shared/request-cache.ts')).clearRequestCache();
    (await d.ssr('/src/shared/api.ts')).resetProjectFileTextSearch();
    const { NextSearchPage } = await d.ssr('/src/v2/next/menu/search/index.tsx');
    const { WorkspaceProvider } = await d.ssr('/src/v2/data/workspace.tsx');
    const { ActiveTasksProvider } = await d.ssr('/src/v2/data/active-tasks.tsx');
    const { AgentsAvailabilityProvider } = await d.ssr('/src/v2/data/agents-availability.tsx');
    const { UnfinishedProvider } = await d.ssr('/src/v2/lib/unfinished.tsx');
    const E = d.React.createElement;
    await d.mount(E(UnfinishedProvider, null, E(WorkspaceProvider, null, E(ActiveTasksProvider, null, E(AgentsAvailabilityProvider, null, E(NextSearchPage))))));
    await d.waitFor(() => d.q('[data-next-search-input]'), { what: 'search input' });
    await d.setValue(d.q('[data-next-search-input]'), 'lemon');
    await d.waitFor(() => d.q('[data-next-search-hit="chat:c1"]'), { what: 'chat hit' });
    assert.ok(d.q('#next-search-results .nx-group').hasAttribute('data-sky-glass'));
  });
});
