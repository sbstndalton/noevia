'use strict';
// Follow-up parity checks (STILL-DIFFERENT.md rows 6, 7, 9, 10, 11, 12, 15).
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

const answers = () => ({ handler: (p) => (p.startsWith('/api/agents/') ? new Response('{}', { status: 404 }) : undefined) });
const settle = async (d, n = 60) => { await d.act(async () => { await tick(n); }); };

test('row 6: task question card overrides .nx-group with concept padding and bottom margin', () => {
  const css = read('src/v2/next/tasks/next-tasks.css');
  assert.match(css, /html\[data-front="next"\] \.nx-group\.nxt-ask\s*\{[^}]*padding:\s*10px 14px 12px;[^}]*margin-bottom:\s*14px;/s);
});

test('row 7: task state word is yellow for needs_you, green for ready, white otherwise, muted for waiting/done, and quiet helper notes sit below the talk', async () => {
  const css = read('src/v2/next/tasks/next-tasks.css');
  assert.match(css, /\.nxt-em\s*\{[^}]*color:\s*var\(--text\);/);
  assert.match(css, /\.nxt-em\[data-state="needs_you"\]\s*\{\s*color:\s*var\(--warning\);\s*\}/);
  assert.match(css, /\.nxt-em\[data-state="ready"\]\s*\{\s*color:\s*var\(--success\);\s*\}/);
  assert.match(css, /\.nxt-em\[data-state="waiting"\],\s*\.nxt-em\[data-state="done"\]\s*\{\s*color:\s*var\(--text-muted\);\s*\}/);

  await withDom(server, answers(), async (d) => {
    const m = madeUp();
    const one = m.its.add('Sort archive notes');
    m.hers.is('Sort archive notes', 'working');
    const { NovieTab } = await d.ssr('/src/v2/data/novie-tab.ts');
    const { NextTasks } = await d.ssr('/src/v2/next/tasks/NextTasks.tsx');
    const tab = new NovieTab('u1', m.deps);
    await tab.open();
    await tick(20);
    await d.mount(d.React.createElement(NextTasks, { tab, id: one.task }));
    await settle(d);
    const talk = d.q('.nk-record');
    const later = d.q('[data-task-later]');
    const waits = d.q('[data-task-chat-waits]');
    assert.ok(talk && later && waits);
    assert.ok(talk.compareDocumentPosition(later) & 4, 'later note stands below the talk');
    assert.ok(talk.compareDocumentPosition(waits) & 4, 'chat-waits note stands below the talk');
    assert.ok(later.classList.contains('nxt-later'));
    assert.ok(waits.classList.contains('nxt-later'));

    // Ready task with talk omits redundant "What she said is below." note.
    m.hers.ends('Sort archive notes', 'Sorted into three folders.');
    await d.act(async () => { await tab.open(); await tick(40); });
    assert.equal(d.q('[data-task-later]'), null);
    assert.equal(d.q('[data-task-chat-waits]'), null);
    assert.doesNotMatch(d.q('[data-next-task]').textContent, /What she said is below\./);
    tab.close();
  });
});

test('row 9: tasks heading uses 18px top margin and search field uses --nx-placeholder and focus ring', () => {
  const css = read('src/v2/next/tasks/next-tasks.css');
  assert.match(css, /\.nxt-h2\s*\{[^}]*margin:\s*18px 0 4px;/);
  assert.match(css, /\.nxt-search::placeholder\s*\{\s*color:\s*var\(--nx-placeholder\);\s*opacity:\s*1;\s*\}/);
  assert.match(css, /\.nxt-search:focus-visible\s*\{\s*outline:\s*none;\s*box-shadow:\s*var\(--nx-focus-ring\);\s*\}/);
});

test('row 10: desktop open task keeps flat 24px workspace padding without -4px/+4px shifts', () => {
  const css = read('src/v2/next/tasks/next-tasks.css');
  assert.doesNotMatch(css, /\.nxt\[data-inside\] \.nxt-list\s*\{\s*margin-inline:\s*-4px;/);
  assert.match(css, /\.nxt\[data-inside\] \.nxt-board-page,\s*\.nxt\[data-inside\] \.nxt-tv\s*\{\s*padding-inline:\s*0;\s*\}/);
});

test('row 11: his bubble inside a task hides visual "You" label while keeping aria-label on the entry', async () => {
  const css = read('src/v2/next/tasks/next-tasks.css');
  assert.match(css, /\.nxt-one \.nk-entry\[data-who="him"\] > \.nk-whose\[aria-hidden\]\s*\{\s*display:\s*none;\s*\}/);
  assert.match(css, /\.nxt-one \.nk-entry\[data-who="him"\]\s*\{[^}]*max-width:\s*100%/);
  assert.match(css, /\.nxt-one \.nk-entry\[data-who="him"\] > \.nk-words\s*\{[^}]*max-width:\s*82%/);

  await withDom(server, answers(), async (d) => {
    const m = madeUp();
    const one = m.its.add('Draft checklist');
    m.hers.ends('Draft checklist', 'First draft ready.');
    const { NovieTab } = await d.ssr('/src/v2/data/novie-tab.ts');
    const { NextTasks } = await d.ssr('/src/v2/next/tasks/NextTasks.tsx');
    const tab = new NovieTab('u1', m.deps);
    await tab.open();
    await tick(20);
    await d.mount(d.React.createElement(NextTasks, { tab, id: one.task }));
    await settle(d);
    await d.setValue(d.q('textarea'), 'Add a second step');
    await d.click(d.q('[data-task-send]'));
    await settle(d);
    const his = d.q('.nk-entry[data-who="him"]');
    assert.ok(his, 'his reply entry is rendered');
    assert.match(his.getAttribute('aria-label') ?? '', /^You, /);
    tab.close();
  });
});

test('row 12: task result file cards use 20px shot radius and frosted caption tokens', () => {
  const css = read('src/v2/next/tasks/next-tasks.css');
  assert.match(css, /\.nxt-one \.nt-made > li\s*\{[^}]*border-radius:\s*var\(--nx-radius-shot\);[^}]*box-shadow:\s*var\(--nx-drop\);/s);
  assert.match(css, /\.nxt-one \.nt-made > li::after\s*\{[^}]*box-shadow:\s*var\(--nx-edge\);/s);
  assert.match(css, /\.nxt-one \.nt-made-look\s*\{[^}]*background:\s*var\(--nx-cap-bg\);[^}]*box-shadow:\s*var\(--nx-cap-edge\);[^}]*color:\s*var\(--nx-cap-fg\);/s);
  assert.match(css, /\.nxt-one \.nt-made-save\s*\{[^}]*background:\s*var\(--nx-cap-bg\);[^}]*box-shadow:\s*var\(--nx-cap-edge\);/s);
  assert.match(css, /\.nxt-one \.nt-made-what small\s*\{\s*color:\s*var\(--nx-cap-muted\);\s*\}/);
});

test('row 15: search input focus uses one accent edge instead of stacking plain and focus rings', () => {
  const css = read('src/v2/next/menu/search/search.css');
  assert.match(css, /\.nxm-find-input:focus-visible\s*\{\s*outline:\s*none;\s*box-shadow:\s*var\(--nx-focus-ring\);\s*\}/);
  assert.doesNotMatch(css, /var\(--nx-edge\),\s*var\(--nx-focus-ring\)/);
  assert.match(css, /forced-colors:\s*active/);
});

test('task question action row resets margin with /next specificity', () => {
  const css = read('src/v2/next/tasks/next-tasks.css');
  assert.match(css, /html\[data-front="next"\] \.nxt-ask \.nx-ask-acts \.nx-actions\s*\{\s*margin:\s*0;\s*\}/);
  assert.doesNotMatch(css, /\.nxt-ask \.nx-acts\b/);
});

test('shortened message of his keeps its truncation note visible', () => {
  const css = read('src/v2/next/tasks/next-tasks.css');
  assert.match(css, /\.nk-entry\[data-who="him"\] > \.nk-whose\[aria-hidden\]\s*\{\s*display:\s*none;\s*\}/);
  assert.doesNotMatch(css, /\.nk-entry\[data-who="him"\] > \.nk-whose\s*\{/);
  const tokens = read('src/v2/tokens.css');
  assert.match(tokens, /\.nt-thing-card:not\(\[data-open\]\)/);
});
