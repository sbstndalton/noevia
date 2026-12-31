'use strict';
// Review B4: the account's saved light / dark / system choice (classic's /api/profile/appearance) carries over to v2 once per account, on
// its first load, and never overwrites a choice made in v2. jsdom through Vite SSR; not a real browser.
const test = require('node:test');
const assert = require('node:assert/strict');
const { startServer, withDom, json } = require('./v2-dom-harness.cjs');

let server;
test.before(async () => { server = await startServer(); });
test.after(async () => { await server.close(); });

const SAVED = { theme: 'light', light: 'warm', dark: 'cool' };
const world = (over = {}) => {
  const st = { saved: SAVED, status: 200, ...over };
  const handler = (rel) => (rel === '/api/profile/appearance' ? (st.status === 200 ? (st.saved === null ? new Response('null', { status: 200, headers: { 'content-type': 'application/json' } }) : st.saved) : json({ error: 'x' }, st.status)) : undefined);
  return { st, handler };
};
const run = async (d, userId = 'u1') => {
  const { importAccountAppearance } = await d.ssr('/src/v2/lib/appearance-import.ts');
  const applied = [];
  const outcome = await importAccountAppearance(userId, (c) => { applied.push(c); d.w.localStorage.setItem('noevia.v2.theme', JSON.stringify(c)); });
  return { outcome, applied };
};
const asked = (d) => d.requests.filter((r) => r.url === '/api/profile/appearance').length;

test('the first load for an account applies its saved mode, remembers that it did, and never asks again', async () => {
  const { handler } = world();
  await withDom(server, { handler }, async (d) => {
    const first = await run(d);
    assert.deepEqual(first, { outcome: 'imported', applied: ['light'] });
    assert.equal(d.w.localStorage.getItem('noevia.v2.theme'), '"light"');
    assert.equal(asked(d), 1);
    assert.deepEqual(await run(d), { outcome: 'already', applied: [] });
    assert.equal(asked(d), 1, 'no second request');
  });
});

test('a mode chosen in v2 is never overwritten, and nothing is asked', async () => {
  const { handler } = world();
  await withDom(server, { handler }, async (d) => {
    d.w.localStorage.setItem('noevia.v2.theme', '"dark"');
    assert.deepEqual(await run(d), { outcome: 'kept-local', applied: [] });
    assert.equal(asked(d), 0);
    assert.equal(d.w.localStorage.getItem('noevia.v2.theme'), '"dark"');
    // Even if the saved choice would differ, a later load still leaves it.
    assert.deepEqual(await run(d), { outcome: 'already', applied: [] });
  });
});

test('a choice made in v2 while the answer is on its way wins', async () => {
  let release;
  const gate = new Promise((r) => { release = r; });
  const handler = async (rel) => { if (rel === '/api/profile/appearance') { await gate; return SAVED; } return undefined; };
  await withDom(server, { handler }, async (d) => {
    const { importAccountAppearance } = await d.ssr('/src/v2/lib/appearance-import.ts');
    const applied = [];
    const pending = importAccountAppearance('u1', (c) => applied.push(c));
    d.w.localStorage.setItem('noevia.v2.theme', '"dark"');
    release();
    assert.equal(await pending, 'kept-local');
    assert.deepEqual(applied, []);
  });
});

test('each account is imported on its own; an account with nothing saved is left alone and not asked again', async () => {
  const { st, handler } = world();
  await withDom(server, { handler }, async (d) => {
    assert.equal((await run(d, 'u1')).outcome, 'imported');
    d.w.localStorage.removeItem('noevia.v2.theme');
    st.saved = null;
    assert.equal((await run(d, 'u2')).outcome, 'nothing-saved');
    assert.equal(d.w.localStorage.getItem('noevia.v2.theme'), null);
    assert.equal((await run(d, 'u2')).outcome, 'already');
    assert.equal(asked(d), 2);
  });
});

test('two asks for the same account at once make one request', async () => {
  let release;
  const gate = new Promise((r) => { release = r; });
  const handler = async (rel) => { if (rel === '/api/profile/appearance') { await gate; return SAVED; } return undefined; };
  await withDom(server, { handler }, async (d) => {
    const { importAccountAppearance } = await d.ssr('/src/v2/lib/appearance-import.ts');
    const applied = [];
    const first = importAccountAppearance('u1', (c) => applied.push(c));
    const second = importAccountAppearance('u1', (c) => applied.push(c));
    release();
    assert.deepEqual(await Promise.all([first, second]), ['imported', 'imported']);
    assert.deepEqual(applied, ['light'], 'applied once');
    assert.equal(asked(d), 1);
  });
});

test('a failed or odd answer applies nothing and is tried again on the next load', async () => {
  const { st, handler } = world({ status: 500 });
  await withDom(server, { handler }, async (d) => {
    assert.deepEqual(await run(d), { outcome: 'failed', applied: [] });
    st.status = 200; st.saved = { theme: 'neon' };
    assert.deepEqual(await run(d), { outcome: 'failed', applied: [] });
    st.saved = SAVED;
    assert.equal((await run(d)).outcome, 'imported');
    assert.equal(asked(d), 3);
  });
});

test('wiring: the app shell runs the import for the signed-in account through the theme setter (source check; the shell itself is covered by the Chrome pass)', () => {
  const src = require('node:fs').readFileSync(require('node:path').join(__dirname, '../../src/v2/shell/AppShell.tsx'), 'utf8');
  assert.match(src, /importAccountAppearance\(sessionUser\.id, setThemeChoice, next\)/);
  assert.match(src, /const setThemeChoice = themeState\.setTheme/);
});
