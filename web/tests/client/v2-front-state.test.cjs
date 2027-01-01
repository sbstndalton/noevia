'use strict';
// Under which names of the next front end's header her state stands ("Here", "Locked"): her own pages, and no other address the app knows. It opens the whole shell once for each, and so
// has a file of its own. Made-up servers; no network.
const test = require('node:test');
const assert = require('node:assert/strict');
const { startServer } = require('./v2-dom-harness.cjs');

let server;
test.before(async () => { server = await startServer(); });
test.after(async () => { await server.close(); });
const { app, BOTH } = require('./v2-front-app.cjs')(() => server);

const HERS = ['#/agents', '#/agents/our-tasks', '#/agents/our-tasks/t1', '#/agents/more/made'];
const said = async (hash, open = true, extra = {}) => { let of; await app({ hash, flags: { ...BOTH }, open, ...extra }, async (d) => { await d.settle(400); of = d.qa('main [data-next-her]').map((e) => e.dataset.nextHer).filter((id) => id.startsWith('next.')); }); return of; };

test('what she is doing stands under her own pages, and "Locked" under each that is covered, her screen too', async () => {
  for (const hash of HERS) assert.equal((await said(hash)).length, 1, hash);
  for (const hash of [...HERS, '#/workspace/novie-computer']) assert.deepEqual(await said(hash, false), ['next.her.locked'], `${hash}, locked`);
});

test('what she is doing stands under every page when known, never on Diary ("Private") or Code', async () => {
  const { SURFACES } = await server.ssrLoadModule('/src/v2/shell/routes.ts'), { MENU_PAGES } = await server.ssrLoadModule('/src/v2/next/menu/pages.ts');
  for (const hash of ['#/agents/more/search', '#/agents/more/earlier', '#/agents/more/channels', '#/agents/more/opens', '#/projects', '#/spaces', '#/assistants']) {
    assert.deepEqual(await said(hash, true, hash === '#/spaces' || hash === '#/assistants' ? { areas: true } : {}), ['next.her.awake'], hash);
  }
  assert.deepEqual(await said('#/diary'), [], 'diary keeps Private instead of her state');
  assert.deepEqual(await said('#/code'), [], 'code keeps its own status line');
  assert.deepEqual(await said('#/agents/more/code'), [], 'menu code keeps its own status line');
  // Every other surface and menu page (outside WhileLocked) asks quietly; locked shows no line there.
  const OTHERS = [...SURFACES.filter((x) => !['agents', 'diary', 'code'].includes(x)).map((x) => `#/${x}`), '#/settings/general', '#/agents/channels/ops', ...MENU_PAGES.filter((x) => !['code', 'made', 'opens', 'channels'].includes(x)).map((x) => `#/agents/more/${x}`)];
  for (const hash of OTHERS) assert.deepEqual(await said(hash, false), [], `${hash}, locked`);
});

test('starting directly on Search reads her state quietly under all safety conditions', async () => {
  const soon = () => new Date(Date.now() + 300000).toISOString();
  // Quiet read only: never wakes her, starts no talk, marks nothing read, asks for no unlock.
  await app({ hash: '#/agents/more/search', flags: { ...BOTH }, open: true }, async (d) => {
    await d.settle(400);
    assert.deepEqual(d.qa('main [data-next-her]').map((e) => e.dataset.nextHer), ['next.her.awake']);
    const tabReqs = d.requests.filter((r) => String(r.url ?? r).includes('/api/novie-tab'));
    assert.ok(tabReqs.length >= 1, 'asks /api/novie-tab/status by itself');
    for (const r of tabReqs) {
      const url = typeof r === 'string' ? r : r.url;
      const method = typeof r === 'string' ? 'GET' : (r.method ?? 'GET');
      assert.equal(method, 'GET', url);
      assert.equal(new URL(url, 'http://x').pathname, '/api/novie-tab/status', url);
    }
  });
  // Locked, no answer, and private time all show no line.
  assert.deepEqual(await said('#/agents/more/search', false), [], 'locked');
  assert.deepEqual(await said('#/agents/more/search', true, { status: () => new Response('{}', { status: 502 }) }), [], '502');
  assert.deepEqual(await said('#/agents/more/search', true, { status: { unlocked: true, until: soon(), novie: 'away', wakes: null, runs: [], approval: null } }), [], 'private time');
  // Hidden tab does not ask.
  await app({ hash: '#/agents/more/search', flags: { ...BOTH }, open: true, hidden: true }, async (d) => {
    await d.settle(400);
    const tabReqs = d.requests.filter((r) => String(r.url ?? r).includes('/api/novie-tab'));
    assert.equal(tabReqs.length, 0, 'hidden page does not ask');
    assert.deepEqual(d.qa('main [data-next-her]').map((e) => e.dataset.nextHer), []);
  });
  // Asleep, step, and working show accurately.
  assert.deepEqual(await said('#/agents/more/search', true, { status: { unlocked: true, until: soon(), novie: 'asleep', wakes: null, runs: [], approval: null } }), ['next.her.asleep'], 'asleep');
  assert.deepEqual(await said('#/agents/more/search', true, { status: { unlocked: true, until: soon(), novie: 'awake', wakes: null, runs: [], doing: { step: 'reading' }, approval: null } }), ['next.step.reading'], 'step');
  assert.deepEqual(await said('#/agents/more/search', true, { status: { unlocked: true, until: soon(), novie: 'awake', wakes: null, runs: ['r1'], approval: null } }), ['next.her.working'], 'working');
});

test('in her private time (no mood or step) no state line is shown under her name, on her own page or another', async () => {
  for (const hash of ['#/agents', '#/agents/more/search']) {
    await app({ hash, flags: { ...BOTH }, open: true }, async (d) => {
      const { tellHer } = await d.ssr('/src/v2/data/novie-mood.ts');
      await d.settle(200);
      await d.act(async () => { tellHer({ at: 'open', mood: null, working: false, running: false, asleepOver: false, wrote: false, stop: null, asksUntil: undefined, step: null }); });
      await d.settle(100);
      assert.deepEqual(d.qa('main [data-next-her]').map((e) => e.dataset.nextHer), [], hash);
    });
  }
});

test('right after a server start the page says so and comes by itself; today\'s page stands empty as before', async () => {
  let up = false;
  const features = () => (up ? null : new Response(JSON.stringify({ error: 'x', code: 'FEATURE_RUNTIME_CONTEXT_UNAVAILABLE' }), { status: 503, headers: { 'content-type': 'application/json' } }));
  for (const hash of ['#/agents', '#/agents/our-tasks', '#/agents/more/made']) {
    up = false;
    await app({ hash, features }, async (d) => {
      const line = await d.waitFor(() => d.q('main [data-starting][role="status"]'), { what: `the line at ${hash}` });
      assert.equal(line.textContent, 'Starting…'); assert.equal(d.q('[data-not-loaded]'), null, 'it is no failure');
      up = true;
      await d.waitFor(() => !d.q('[data-starting]'), { what: 'the page by itself', timeout: 5000 });
      assert.equal(d.q('[data-not-loaded]'), null);
    });
  }
  up = false;
  await app({ next: false, features }, async (d) => { assert.equal(d.q('[data-starting]'), null); });
  // Another failure is not a start.
  await app({ features: () => new Response('{"error":"x"}', { status: 502 }) }, async (d) => { await d.waitFor(() => d.q('[data-not-loaded]'), { what: 'the other line' }); assert.equal(d.q('[data-starting]'), null); });
});
