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
