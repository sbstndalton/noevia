'use strict';
const test = require('node:test');
const assert = require('node:assert/strict');
const { navigation } = require('../../src/v2/shell/nav-list.ts');
const { startServer } = require('./v2-dom-harness.cjs');
let server;
test.before(async () => { server = await startServer(); });
test.after(async () => { await server.close(); });
const { app, moves, quiet } = require('./v2-front-app.cjs')(() => server);
const day = ['diary', 'classic', 'novie', 'code', 'settings'];
const own = ['agent', 'tasks', 'back', 'made', 'screen'];
const ids = (d) => d.qa('[data-next-bar] > button').map((b) => b.dataset.nextPlace);

test('NAV-1231 center Back replaces Novie for every peer and nested task', () => {
  const who = { novie: true, novieKnown: true, code: true, diary: true, count: 2 };
  for (const [page, sub, app, lit] of [
    ['agents', [], null, 'agent'], ['agents', ['our-tasks', 't'], null, 'tasks'],
    ['agents', ['more', 'made'], null, 'made'], [null, [], 'novie-computer', 'screen'],
    ['agents', ['more', 'code'], null, 'code'], ['settings', [], null, 'settings'],
  ]) {
    const nav = navigation('next', who, { page, sub, app, locked: true });
    assert.deepEqual(nav.bar.map((x) => x.id), own.includes(lit) ? own : day);
    assert.deepEqual(nav.bar.filter((x) => x.lit).map((x) => x.id), [lit]);
    assert.ok(nav.bar.every((x) => !x.count));
  }
});

test('the same center button enters and exits Novie across Tasks and Make', async () => {
  await app({ hash: '#/chat' }, async (d) => {
    await quiet(d);
    assert.deepEqual(ids(d), day);
    const center = d.qa('[data-next-bar] > button')[2];
    await moves(d, '#/agents', () => d.click(center));
    assert.deepEqual(ids(d), own);
    assert.equal(d.q('[data-next-place="back"]'), center);
    assert.ok(center.querySelector('svg'));
    await moves(d, '#/agents/our-tasks', () => d.click(d.q('[data-next-place="tasks"]')));
    await moves(d, '#/agents/more/made', () => d.click(d.q('[data-next-place="made"]')));
    await d.waitFor(() => d.q('[data-make-owner="hers"] [data-make-shelf]'));
    assert.ok(d.q('[data-make-owner="his"]'));
    assert.equal(d.qa('[data-make-owner="his"] [data-make-shelf], [data-make-shelf] :is(li,article), [data-next-made-output]').length, 0);
    await moves(d, '#/chat', () => d.click(center));
    assert.deepEqual(ids(d), day);
  });
});

test('current mode only, empty channels, locked Make mounts no private lists', async () => {
  for (const open of [false, true]) await app({ phone: false, hash: '#/agents/more/made', open }, async (d) => {
    await quiet(d);
    assert.deepEqual(d.qa('[data-next-side] .vrail [data-next-place]').map((e) => e.dataset.nextPlace), ['back', 'agent', 'tasks', 'made', 'screen']);
    assert.equal(d.qa('[data-next-side] .vlist [data-next-place], [data-channel-groups], [data-next-line^="channel:"]').length, 0);
    if (!open) assert.equal(d.qa('[data-make-owner], [data-next-menu-foot], [data-context-mode], [data-side-wait]').length, 0);
  });
});

test('context uses fresh matching engine slots and running mode only', async () => {
  const { contextOf } = await server.ssrLoadModule('/src/v2/next/side/context.ts');
  const brain = { running: 'split', setting: 'single', state: 'ready', model: { id: 'test' } };
  const row = { model: 'test', slots: [{ id: 0, contextUsed: 1, contextSize: 4 }, { id: 1, contextUsed: 3, contextSize: 4 }] };
  const devices = { machines: [], measuredAt: new Date().toISOString(), activity: [row] };
  assert.deepEqual(contextOf(brain, devices), { mode: 'split', slots: [{ id: 0, percent: 25 }, { id: 1, percent: 75 }] });
  assert.equal(contextOf({ ...brain, running: 'single' }, devices).mode, 'single');
  for (const running of [null, undefined, 'unknown']) assert.equal(contextOf({ ...brain, running }, devices), null);
  for (const activity of [[], [row, row], [{ ...row, model: 'other' }], [{ ...row, sharedContext: true }], [{ ...row, slots: [{ id: 0, contextSize: 4 }] }]]) {
    assert.equal(contextOf(brain, { ...devices, activity }), null);
  }
  assert.equal(contextOf(brain, devices, Date.now() + 60000), null);
});
