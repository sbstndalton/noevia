'use strict';
// Exact concept parity checks for Tasks (next/tasks-exact) against hub/design/novie-v62/index.html (data-g=d, burgundy, dark).
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const test = require('node:test');
const { startServer, withDom } = require('./v2-dom-harness.cjs');
const { madeUp, tick } = require('../../qa/made-up-tab.cjs');

const root = path.resolve(__dirname, '../..');
const read = (rel) => fs.readFileSync(path.join(root, rel), 'utf8');
const answers = () => ({ handler: (p) => (p.startsWith('/api/agents/') ? new Response('{}', { status: 404 }) : undefined) });
const settle = async (d, n = 60) => { await d.act(async () => { await tick(n); }); };

let server;
test.before(async () => { server = await startServer(); });
test.after(async () => { await server.close(); });

test('desktop columns heading uses 20px top margin, inside-task keeps concept .intask --start on desktop, first side group stays 4px', () => {
  const css = read('src/v2/next/tasks/next-tasks.css');
  assert.match(css, /html\[data-front="next"\] \.nxt\[data-inside\]\s*\{\s*--start:\s*clamp\(104px,\s*20dvh,\s*220px\);\s*\}/);
  const desktop = css.slice(css.indexOf('@media (min-width: 900px)'));
  assert.doesNotMatch(desktop, /clamp\(96px,\s*17dvh,\s*190px\)/, 'novie-v62 .desk.inth is for Code only; Tasks uses .intask 20dvh on desktop too');
  assert.match(desktop, /html\[data-front="next"\] \.nxt-cols \.nxt-h2\s*\{\s*margin-top:\s*20px;\s*\}/);
  const h2Idx = desktop.indexOf('.nxt-cols .nxt-h2');
  const firstIdx = desktop.indexOf('.nxt[data-inside] .nxt-cols > :first-child > .nxt-h2');
  assert.ok(h2Idx > -1 && firstIdx > h2Idx, 'first-child 4px override must follow .nxt-cols .nxt-h2 20px rule');
});

test('concept step toggle, step list spacing, crew grid alignment, tokenised motion, and reduced-motion guard', () => {
  const css = read('src/v2/next/tasks/next-tasks.css');
  assert.match(css, /\.nxt-worked\s*\{[^}]*margin:\s*0 0 10px;/s);
  assert.match(css, /\.nxt-step-list\s*\{[^}]*margin:\s*8px 0 12px;/s);
  assert.match(css, /\.nxt-crew\s*\{[^}]*margin:\s*2px 0 10px 22px;/s);
  assert.match(css, /\.nxt-crew > p\s*\{[^}]*grid-template-columns:\s*minmax\(0,\s*1fr\)\s*auto;/s);
  assert.match(css, /animation:\s*nxt-step-in var\(--nx-dur-in\) var\(--nx-ease-slide\)/);
  assert.match(css, /@keyframes nxt-step-in/);
  assert.match(css, /@media \(prefers-reduced-motion: reduce\)\s*\{\s*\.nxt-step-list > li\s*\{\s*animation:\s*none;\s*\}/);
  assert.match(css, /html\[data-front="next"\]\[data-motion="reduce"\] \.nxt-step-list > li\s*\{\s*animation:\s*none;\s*\}/);
});

test('Board renders group sections as direct children of .nxt-cols without display:contents span wrappers', async () => {
  await withDom(server, answers(), async (d) => {
    const m = madeUp();
    m.its.add('Compare two backup plans');
    const two = m.its.add('Photos for the first listing');
    m.hers.asks('Photos for the first listing', 'Which picture first?', ['Dark', 'Bright']);
    const { NovieTab } = await d.ssr('/src/v2/data/novie-tab.ts');
    const { NextTasks } = await d.ssr('/src/v2/next/tasks/NextTasks.tsx');
    const tab = new NovieTab('u1', m.deps);
    await tab.open();
    await tick(20);
    await d.mount(d.React.createElement(NextTasks, { tab, id: two.task }));
    await settle(d);
    const cols = d.q('.nxt-cols');
    assert.ok(cols, '.nxt-cols rendered');
    assert.equal(cols.querySelectorAll(':scope > span.contents').length, 0, 'no span.contents wrappers break :first-child selector');
    assert.equal(cols.firstElementChild?.tagName, 'SECTION', 'first child of .nxt-cols is the first visible group section');
    assert.equal(cols.firstElementChild?.getAttribute('data-task-group'), 'needs_you');
    assert.ok(cols.firstElementChild?.querySelector(':scope > .nxt-h2'), 'first group heading is direct child for 4px rule');
    tab.close();
  });
});

test('Sky wiring passes active task row step and only he presses Done on ready task', async () => {
  const src = read('src/v2/next/tasks/NextTasks.tsx');
  assert.match(src, /<Sky picture="planet" task=\{id \? state\.list\?\.rows\.find\(\(r\) => r\.task === id\) \?\? it : null\}/);

  await withDom(server, answers(), async (d) => {
    const m = madeUp();
    const one = m.its.add('Reading list');
    m.hers.ends('Reading list', 'Five short texts.');
    const { NovieTab } = await d.ssr('/src/v2/data/novie-tab.ts');
    const { NextTasks } = await d.ssr('/src/v2/next/tasks/NextTasks.tsx');
    const tab = new NovieTab('u1', m.deps);
    await tab.open();
    await tick(20);
    await d.mount(d.React.createElement(NextTasks, { tab, id: one.task }));
    await settle(d);
    assert.equal(d.q('[data-next-task]').dataset.state, 'ready', 'ready task stays ready until he presses Done');
    const doneBtn = d.q('[data-task-done]');
    assert.ok(doneBtn && !doneBtn.disabled, 'Done chip is available for him to press');
    await d.click(doneBtn);
    await settle(d);
    assert.equal(d.q('[data-next-task]').dataset.state, 'done', 'transitions to done only after his press');
    tab.close();
  });
});

test('no-waiting-line note sits inside frosted .nx-box so it cannot overlap scrolled cards (tasks-small.png)', async () => {
  await withDom(server, answers(), async (d) => {
    const m = madeUp();
    m.its.add('Compare two backup plans');
    m.hers.is('Compare two backup plans', 'working');
    const { NovieTab } = await d.ssr('/src/v2/data/novie-tab.ts');
    const { NextTasks } = await d.ssr('/src/v2/next/tasks/NextTasks.tsx');
    const tab = new NovieTab('u1', m.deps);
    await tab.open();
    await tick(20);
    await d.mount(d.React.createElement(NextTasks, { tab }));
    await settle(d);
    await d.setValue(d.q('textarea'), 'Find a quiet train to the coast in March');
    await d.click(d.q('[data-task-send]'));
    await settle(d);
    const note = d.q('[data-task-no-line]');
    const box = d.q('.nx-box[data-task-box="new"]');
    assert.ok(note, 'no-line note is still shown honestly');
    assert.ok(box && box.contains(note), 'no-line note must render inside .nx-box, never floating over scrolled cards');
    tab.close();
  });
});
