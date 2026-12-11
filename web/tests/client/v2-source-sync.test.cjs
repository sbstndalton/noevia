'use strict';
// Review B3: the project's linked storage folders are read again on their own while its page is open (classic's App.tsx source refresh):
// on open, on focus, and every five minutes; not while the tab is hidden or a reply is streaming; a read that leaves files out says so once.
// Also the thumbnails of image sources (projectImageUrl). jsdom through Vite SSR; not a real browser.
const test = require('node:test');
const assert = require('node:assert/strict');
const { startServer, withDom } = require('./v2-dom-harness.cjs');
const { openProject, json } = require('./v2-project-world.cjs');

let server;
test.before(async () => { server = await startServer(); });
test.after(async () => { await server.close(); });

const SYNC = /^\/api\/projects\/p1\/sources\/sync\?background=1$/;
const syncs = (d) => d.requests.filter((r) => SYNC.test(r.url) && r.method === 'POST');
const clean = { files: [], skipped: [] };

function routesFor(state) {
  return (rel, method) => {
    if (SYNC.test(rel) && method === 'POST') return state.fail ? json({ error: 'HTTP 500 /api/projects/p1/sources/sync' }, 500) : state.result;
    return undefined;
  };
}
// Module state (cool-downs, the streaming set) outlives one test's window: every test starts with none.
test.beforeEach(async () => {
  (await server.ssrLoadModule('/src/v2/data/use-source-sync.ts')).resetSourceSyncState();
  (await server.ssrLoadModule('/src/v2/data/streaming-state.ts')).resetStreamingState();
});
async function fresh(d) {
  (await d.ssr('/src/v2/data/use-source-sync.ts')).resetSourceSyncState();
  (await d.ssr('/src/v2/data/streaming-state.ts')).resetStreamingState();
}
const focus = async (d) => { await d.act(async () => { d.w.dispatchEvent(new d.w.Event('focus')); }); await d.settle(80); };

test('a project with linked folders is read when its page opens; one with none is never asked', async () => {
  await openProject(server, { project: { sourceFolders: ['Docs'] }, routes: routesFor({ result: clean }) }, async (d) => {
    assert.equal(syncs(d).length, 1, 'read once on open');
    assert.ok(d.requests.filter((r) => r.url === '/api/workspace').length >= 2, 'the workspace is read again afterwards, so new files show');
  });
  await openProject(server, { project: {}, routes: routesFor({ result: clean }) }, async (d) => {
    assert.equal(syncs(d).length, 0);
    await focus(d);
    assert.equal(syncs(d).length, 0);
  });
});

test('a second look inside the cool-down sends nothing; after it, focus reads again', async () => {
  await openProject(server, { project: { sourceFolders: ['Docs'] }, routes: routesFor({ result: clean }) }, async (d) => {
    assert.equal(syncs(d).length, 1);
    await focus(d);
    assert.equal(syncs(d).length, 1, 'focus right after a read waits out the cool-down');
    (await d.ssr('/src/v2/data/use-source-sync.ts')).resetSourceSyncState();
    await focus(d);
    assert.equal(syncs(d).length, 2, 'focus after the cool-down reads again');
  });
});

test('nothing is read while the tab is hidden, or while a reply is streaming; it resumes after', async () => {
  await openProject(server, { project: { sourceFolders: ['Docs'] }, routes: routesFor({ result: clean }) }, async (d) => {
    const before = syncs(d).length;
    await fresh(d);
    Object.defineProperty(d.w.document, 'visibilityState', { value: 'hidden', configurable: true });
    await focus(d);
    assert.equal(syncs(d).length, before, 'hidden: no request');
    Object.defineProperty(d.w.document, 'visibilityState', { value: 'visible', configurable: true });
    (await d.ssr('/src/v2/data/streaming-state.ts')).markChatStreaming('c1', true);
    await focus(d);
    assert.equal(syncs(d).length, before, 'streaming: no request');
    (await d.ssr('/src/v2/data/streaming-state.ts')).markChatStreaming('c1', false);
    await focus(d);
    assert.equal(syncs(d).length, before + 1, 'idle and visible: it reads');
  });
});

test('every five minutes: a one-minute tick reads again only once five minutes have passed', async () => {
  const realNow = Date.now;
  let skew = 0;
  Date.now = () => realNow() + skew; // the cool-down reads the clock it was made with, so the skew is in place before the page mounts
  const handler = (rel, method) => (SYNC.test(rel) && method === 'POST' ? clean : undefined);
  try {
    await withDom(server, { handler }, async (d) => {
      let tick; let delay;
      d.w.setInterval = (fn, ms) => { tick = fn; delay = ms; return 1; };
      d.w.clearInterval = () => {};
      await fresh(d);
      const { useSourceSync } = await d.ssr('/src/v2/data/use-source-sync.ts');
      const Probe = () => { useSourceSync({ id: 'p1', sourceFolders: ['Docs'] }, async () => {}); return null; };
      await d.mount(d.React.createElement(Probe));
      await d.settle(80);
      assert.equal(syncs(d).length, 1);
      assert.equal(delay, 60000, 'a timer ticks every minute');
      await d.act(async () => { tick(); });
      await d.settle(60);
      assert.equal(syncs(d).length, 1, 'too soon');
      skew = 6 * 60000;
      await d.act(async () => { tick(); });
      await d.settle(80);
      assert.equal(syncs(d).length, 2, 'after five minutes');
    });
  } finally { Date.now = realNow; }
});

test('files a read left out are said once, with each reason, and Dismiss keeps the note away for the session', async () => {
  const state = { result: { files: [], skipped: [{ folder: 'Docs', file: 'Docs/big.pdf', reason: 'too large' }, { folder: 'Docs', file: 'Docs/odd.bin', reason: 'unsupported type' }] } };
  await openProject(server, { project: { sourceFolders: ['Docs'] }, routes: routesFor(state) }, async (d) => {
    const note = d.q('[data-testid="source-sync-note"]');
    assert.ok(note, 'the note shows');
    assert.match(note.textContent, /2 files in the linked folders could not be read\./);
    assert.match(note.textContent, /Docs\/big\.pdf/);
    assert.match(note.textContent, /Docs\/odd\.bin/);
    await d.click(d.byText('[data-testid="source-sync-note"] button', 'Dismiss'));
    assert.equal(d.q('[data-testid="source-sync-note"]'), null);
    (await d.ssr('/src/v2/data/use-source-sync.ts')).resetSourceCooldowns();
    await focus(d);
    assert.equal(d.q('[data-testid="source-sync-note"]'), null, 'the same files are not announced again');
    // Clean up the session flag this test set, so it does not leak into the next one.
    d.w.sessionStorage.clear();
  });
});

test('a clean read after a note clears it; a failed read is a short line that is replaced by the next good read', async () => {
  const state = { result: { files: [], skipped: [{ folder: 'Docs', file: 'Docs/big.pdf', reason: 'too large' }] } };
  await openProject(server, { project: { sourceFolders: ['Docs'] }, routes: routesFor(state) }, async (d) => {
    assert.ok(d.q('[data-testid="source-sync-note"]'));
    state.result = clean;
    (await d.ssr('/src/v2/data/use-source-sync.ts')).resetSourceCooldowns();
    await focus(d);
    assert.equal(d.q('[data-testid="source-sync-note"]'), null, 'cleared');
    state.fail = true;
    (await d.ssr('/src/v2/data/use-source-sync.ts')).resetSourceCooldowns();
    await focus(d);
    assert.match(d.q('[data-testid="source-sync-note"]').textContent, /could not be refreshed just now/);
    state.fail = false;
    (await d.ssr('/src/v2/data/use-source-sync.ts')).resetSourceCooldowns();
    await focus(d);
    assert.equal(d.q('[data-testid="source-sync-note"]'), null, 'the failure line goes with the next good read');
    d.w.sessionStorage.clear();
  });
});

test('image sources show their picture: an attached image by its asset, an earlier upload by its id', async () => {
  await server.ssrLoadModule('/src/v2/lib/projects-model.ts').then((m) => {
    const project = {
      id: 'p/1', name: 'K', goal: '', instructions: '', memories: [], chats: [], createdAt: 1, updatedAt: 1,
      files: [{ name: 'Docs/photo.png', source: 'Docs', content: '', attachment: { state: 'vision', assetId: 'a1', group: 'Images', bytes: 10 } }, { name: 'Docs/notes.txt', source: 'Docs', content: 'hi' }],
      assets: [{ id: 'old1', name: 'Earlier.png', bytes: 5 }],
    };
    const rows = m.fileRows(project).rows;
    assert.equal(rows.find((r) => r.name.endsWith('photo.png')).imageSrc, '/api/projects/p%2F1/assets/a1');
    assert.equal(rows.find((r) => r.name.endsWith('notes.txt')).imageSrc, undefined);
    assert.equal(rows.find((r) => r.key === 'image:old1').imageSrc, '/api/projects/p%2F1/assets/old1');
  });
});
