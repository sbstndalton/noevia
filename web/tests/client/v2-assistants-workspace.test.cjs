'use strict';
// Regression test for Assistants chat lookup when GET /api/workspace omits hidden `specialist-*` projects.
const test = require('node:test');
const assert = require('node:assert/strict');
const { startServer, withDom } = require('./v2-dom-harness.cjs');
const { makeWorld, mountShell } = require('./v2-spaces-world.cjs');

let server;
test.before(async () => { server = await startServer(); });
test.after(async () => { await server.close(); });

const json = (body, status = 200) => new Response(JSON.stringify(body), { status, headers: { 'content-type': 'application/json' } });

function makeHiddenWorld({ failChats = false } = {}) {
  const now = Date.now();
  // Match noevia-rs: GET /api/workspace excludes internal `specialist-*` projects.
  const world = makeWorld({ workspace: { projects: [], freeChats: [] } });
  world.specialists[0].projectId = 'specialist-cw1';
  const chats = [
    { id: 'ch1', title: 'Tidy the notes', updatedAt: now - 60000 },
    { id: 'ch2', title: 'Plan the week', updatedAt: now - 7200000 },
  ];
  let shouldFail = failChats;
  const base = world.handler;
  world.handler = (rel, method, body) => {
    const p = new URL(rel, 'http://x').pathname;
    if (p === '/api/projects/specialist-cw1/chats' && method === 'GET') {
      world.calls.push({ method, url: rel, body });
      if (shouldFail) {
        shouldFail = false;
        return json({ error: 'boom' }, 500);
      }
      return { chats };
    }
    return base(rel, method, body);
  };
  return world;
}

test('assistant page loads its chats from GET /api/projects/:id/chats even when /api/workspace hides specialist-* projects', async () => {
  const world = makeHiddenWorld();
  await withDom(server, { role: 'admin', hash: '#/assistants/cw1', handler: world.handler }, async (d) => {
    await mountShell(d);
    assert.match(d.text(), /Chats with Writer/);
    assert.match(d.text(), /Tidy the notes/);
    assert.match(d.text(), /Plan the week/);
    assert.ok(world.calls.some((c) => c.method === 'GET' && c.url === '/api/projects/specialist-cw1/chats'), 'fetched project chats directly');
  });
});

test('assistant page shows a clear notice with retry when loading project chats fails', async () => {
  const world = makeHiddenWorld({ failChats: true });
  await withDom(server, { role: 'admin', hash: '#/assistants/cw1', handler: world.handler }, async (d) => {
    await mountShell(d);
    assert.match(d.text(), /Could not load chats/);
    await d.click(d.byText('main button', 'Try again'));
    await d.settle(200);
    assert.match(d.text(), /Chats with Writer/);
    assert.match(d.text(), /Tidy the notes/);
  });
});
