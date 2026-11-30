'use strict';
// F4 extras: warn before deleting a model that holds a chat or vision role (the server clears the roles), and wait for an
// embedding or reranking service to let go of a model it has just stopped using (the server answers 409 modelInUse until it has).
// jsdom through Vite SSR with a fetch stub (not a real browser).
const test = require('node:test');
const assert = require('node:assert/strict');
const { startServer, withDom, json } = require('./v2-dom-harness.cjs');

let server;
test.before(async () => { server = await startServer(); });
test.after(async () => { await server.close(); });

const MODELS = () => [
  { name: 'qwen-27b', sizeGB: 17.1, loaded: true, labels: ['chatSmart'], maxContext: 131072, suggested: false, source: 'cache' },
  { name: 'plain-7b', sizeGB: 4.1, loaded: false, labels: [], maxContext: 32768, suggested: false, source: 'cache' },
  { name: 'embed-small', sizeGB: 0.6, loaded: true, labels: ['embedding'], maxContext: 8192, suggested: false, sidecarProtected: true },
];

function world(over = {}) {
  const st = { models: MODELS(), roles: { fast: 'flash-9b', smart: 'qwen-27b', vision: 'qwen-27b' }, rolesStatus: 200, refuseFirst: 0, refuseAlways: false, deletes: 0,
    embedModel: 'embed-big', managed: true, assignmentsStatus: 200, ...over };
  st.handler = (rel, method, body) => {
    if (rel === '/api/models/installed') return st.models;
    if (rel === '/api/stats') return { up: true };
    if (rel === '/api/auto-roles') return st.rolesStatus === 200 ? { configured: true, roles: st.roles } : json({ error: 'Stub: HTTP 500 /api/auto-roles' }, st.rolesStatus);
    if (rel === '/api/models/assignments') return st.assignmentsStatus === 200 ? { admin: true, services: [{ id: 'embedding', model: st.embedModel, state: 'ready', canChange: true, managed: st.managed }, { id: 'reranker', model: null, state: 'off', canChange: true }] } : json({ error: 'x' }, st.assignmentsStatus);
    if (rel === '/api/models/delete' && method === 'POST') {
      st.deletes++;
      if (st.refuseAlways || st.deletes <= st.refuseFirst) return json({ error: 'refused', errorId: 'modelInUse' }, 409);
      st.models = st.models.filter((m) => m.name !== body.name);
      const cleared = Object.entries(st.roles).filter(([, v]) => v === body.name).map(([k]) => k);
      return { ok: true, rolesCleared: cleared };
    }
    if (rel === '/api/model-manager/models' && method === 'GET') return { models: [], unregistered: [] };
    return undefined;
  };
  return st;
}
const dialogButton = (d, label) => [...d.w.document.querySelectorAll('[role="alertdialog"] button')].find((b) => b.textContent.trim() === label);
async function engine(d) {
  const { invalidateModelReads } = await d.ssr('/src/shared/model-reads.ts');
  invalidateModelReads();
  const { EngineSurface } = await d.ssr('/src/v2/surfaces/Engine.tsx');
  const { ShellContext } = await d.ssr('/src/v2/shell/shell-context.tsx');
  const shell = { isMobile: false, isTablet: true, inspectorOpen: true, setInspectorOpen() {}, openHistory() {}, openSettings() {}, layout: {}, setLayout() {} };
  await d.mount(d.React.createElement(ShellContext.Provider, { value: shell }, d.React.createElement(EngineSurface)));
  await d.settle(120);
}
const pick = async (d, name) => { await d.click(d.qa('tbody tr').find((r) => r.textContent.includes(name))); await d.settle(); };
const open = async (d, name) => { await pick(d, name); await d.click(d.q(`button[aria-label="Delete ${name}"]`)); await d.settle(120); };
const deleteCalls = (d) => d.requests.filter((r) => r.url === '/api/models/delete').length;
const fast = async () => { (await server.ssrLoadModule('/src/v2/data/engine-admin.ts')).RELEASE_RETRY.waitMs = 5; };

test('a model that holds a chat or vision role: the confirm names the roles and says they are cleared and auto-routing picks another; the result keeps saying so', async () => {
  const st = world();
  await withDom(server, { role: 'admin', hash: '#/engine', handler: st.handler }, async (d) => {
    await engine(d);
    await open(d, 'qwen-27b');
    const note = d.q('[role="alertdialog"] [role="note"]');
    assert.ok(note, 'a warning shows before anything is deleted');
    assert.match(note.textContent, /uses qwen-27b for Smart and Vision/);
    assert.match(note.textContent, /those roles are cleared and auto-routing will pick another model for them/);
    assert.equal(deleteCalls(d), 0);
    await d.click(dialogButton(d, 'Delete for good'));
    await d.settle(150);
    assert.equal(deleteCalls(d), 1);
    assert.match(d.text(), /qwen-27b was deleted/);
    assert.match(d.text(), /Smart and Vision were cleared from auto-routing, which will pick another model/);
  });
});

test('one role reads in the singular; a model with no role shows no warning; an unreadable roles list says so honestly and still allows the delete', async () => {
  await withDom(server, { role: 'admin', hash: '#/engine', handler: world({ roles: { fast: 'qwen-27b' } }).handler }, async (d) => {
    await engine(d);
    await open(d, 'qwen-27b');
    assert.match(d.q('[role="alertdialog"] [role="note"]').textContent, /for Fast\. If you delete it, that role is cleared and auto-routing will pick another model for it/);
  });
  await withDom(server, { role: 'admin', hash: '#/engine', handler: world().handler }, async (d) => {
    await engine(d);
    await open(d, 'plain-7b');
    assert.equal(d.q('[role="alertdialog"] [role="note"]'), null);
    assert.doesNotMatch(d.q('[role="alertdialog"]').textContent, /could not check/);
  });
  const st = world({ rolesStatus: 500 });
  await withDom(server, { role: 'admin', hash: '#/engine', handler: st.handler }, async (d) => {
    await engine(d);
    await open(d, 'qwen-27b');
    const text = d.q('[role="alertdialog"]').textContent;
    assert.match(text, /could not check whether qwen-27b is chosen for Fast, Smart, Vision, Code or Creative/);
    assert.doesNotMatch(text, /HTTP 500|\/api\//);
    assert.ok(dialogButton(d, 'Delete for good') && !dialogButton(d, 'Delete for good').disabled);
  });
});

test('the service lets go slowly: Delete waits with a plain message and tries again until it goes through', async () => {
  await fast();
  const st = world({ refuseFirst: 3 });
  await withDom(server, { role: 'admin', hash: '#/engine', handler: st.handler }, async (d) => {
    await engine(d);
    await open(d, 'plain-7b');
    await d.click(dialogButton(d, 'Delete for good'));
    await d.settle(1);
    assert.match(d.text(), /Waiting for the service to let go of this model…/);
    await d.settle(200);
    assert.equal(deleteCalls(d), 4, 'three refusals, then the delete');
    assert.equal(st.models.some((m) => m.name === 'plain-7b'), false);
    assert.match(d.text(), /plain-7b was deleted/);
    assert.doesNotMatch(d.text(), /Waiting for the service/);
  });
});

test('a service that really uses the model is not waited for: one try, then the plain explanation', async () => {
  await fast();
  const st = world({ refuseAlways: true, embedModel: 'plain-7b' });
  await withDom(server, { role: 'admin', hash: '#/engine', handler: st.handler }, async (d) => {
    await engine(d);
    await open(d, 'plain-7b');
    await d.click(dialogButton(d, 'Delete for good'));
    await d.settle(150);
    assert.equal(deleteCalls(d), 1);
    assert.match(d.text(), /plain-7b is in use/);
    assert.match(d.text(), /Choose a different model for that service first/);
    assert.equal(dialogButton(d, 'Delete for good'), undefined);
  });
});

test('a model opened as "in use" whose service has already let go can still be deleted, waiting as needed; when the assignments cannot be read it stays explained only', async () => {
  await fast();
  const st = world({ refuseFirst: 2 });
  await withDom(server, { role: 'admin', hash: '#/engine', handler: st.handler }, async (d) => {
    await engine(d);
    await open(d, 'embed-small');
    assert.match(d.text(), /has just stopped using this model/);
    await d.click(dialogButton(d, 'Delete for good'));
    await d.settle(250);
    assert.equal(deleteCalls(d), 3);
    assert.match(d.text(), /embed-small was deleted/);
  });
  const blind = world({ assignmentsStatus: 500 });
  await withDom(server, { role: 'admin', hash: '#/engine', handler: blind.handler }, async (d) => {
    await engine(d);
    await open(d, 'embed-small');
    assert.match(d.text(), /Choose a different model for that service first/);
    assert.equal(dialogButton(d, 'Delete for good'), undefined);
    assert.equal(deleteCalls(d), 0);
  });
});

test('the wait ends after classic\'s number of tries, and "Stop waiting" ends it at once', async () => {
  const mod = await server.ssrLoadModule('/src/v2/data/engine-admin.ts');
  assert.equal(mod.RELEASE_RETRY.attempts, 12, 'about 30 seconds like classic: 12 tries, 2.5 s apart');
  const old = { ...mod.RELEASE_RETRY };
  mod.RELEASE_RETRY.attempts = 3; mod.RELEASE_RETRY.waitMs = 5;
  try {
    const st = world({ refuseAlways: true });
    await withDom(server, { role: 'admin', hash: '#/engine', handler: st.handler }, async (d) => {
      await engine(d);
      await open(d, 'plain-7b');
      await d.click(dialogButton(d, 'Delete for good'));
      await d.settle(300);
      assert.equal(deleteCalls(d), 3);
      assert.match(d.text(), /plain-7b is in use|has just stopped using/);
    });
    mod.RELEASE_RETRY.attempts = 12; mod.RELEASE_RETRY.waitMs = 60;
    const st2 = world({ refuseAlways: true });
    await withDom(server, { role: 'admin', hash: '#/engine', handler: st2.handler }, async (d) => {
      await engine(d);
      await open(d, 'plain-7b');
      await d.click(dialogButton(d, 'Delete for good'));
      await d.settle(30);
      await d.click(dialogButton(d, 'Stop waiting'));
      await d.settle(40);
      const seen = deleteCalls(d);
      await d.settle(300);
      assert.equal(deleteCalls(d), seen, 'no more tries after Stop waiting');
      assert.equal(d.q('[role="alertdialog"]'), null, 'the dialog closed');
    });
  } finally { Object.assign(mod.RELEASE_RETRY, old); }
});
