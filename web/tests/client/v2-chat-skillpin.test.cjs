'use strict';
// C28: pin one reviewed skill to the next message of a project chat. The list comes from the project's skill manifests (classic's own
// hook and rules); the choice travels with the message, is saved on it, and Retry / Regenerate send the same one again.
// jsdom through Vite SSR with a fetch stub (not a real browser).
const test = require('node:test');
const assert = require('node:assert/strict');
const { startServer, withDom, json } = require('./v2-dom-harness.cjs');

let server;
test.before(async () => { server = await startServer(); });
test.after(async () => { await server.close(); });

const ID = `skill_${'a'.repeat(32)}`;
const VERSION = 'b'.repeat(64);
const PIN = `${ID}@${VERSION}`;
const manifest = { schemaVersion: 1, id: ID, status: 'enabled', resolvable: true, version: VERSION, name: 'Meal planner', versionLabel: '2', file: 'SKILL.md' };
const PROJECT = { id: 'p1', name: 'Kitchen', goal: '', instructions: '', memories: [], files: [], chats: [{ id: 'c1', title: 'Dinners', updatedAt: 1, createdAt: 1 }], createdAt: 1, updatedAt: 1 };
const sse = (...evs) => new Response(evs.map((e) => `data: ${JSON.stringify(e)}\n\n`).join(''), { status: 200, headers: { 'content-type': 'text/event-stream' } });

function world({ skills = { schemaVersion: 1, skills: [manifest] }, manifestStatus = 200, inProject = true } = {}) {
  const w = { saved: [] };
  w.handler = (rel, method, body) => {
    if (rel === '/api/workspace') return inProject ? { projects: [PROJECT], freeChats: [] } : { projects: [], freeChats: [{ id: 'c1', title: 'Dinners', updatedAt: 1, createdAt: 1 }] };
    if (rel === '/api/chats/c1/history' && method === 'GET') return { history: [{ role: 'user', content: 'Earlier' }, { role: 'assistant', content: 'Earlier answer' }], revision: 'r1' };
    if (rel === '/api/chats/c1/history' && method === 'POST') { w.saved.push(body); return { ok: true, revision: `r${w.saved.length + 1}` }; }
    if (rel === '/api/projects/p1/instruction-skills/manifests') return manifestStatus === 200 ? skills : json({ error: 'Stub: HTTP 500 /api/projects/p1/instruction-skills/manifests' }, manifestStatus);
    if (rel === '/api/chat') return sse({ type: 'delta', text: 'Done.' }, { type: 'done', model: 'm' });
    if (rel.startsWith('/api/tool-approvals')) return { pending: [] };
    if (rel.includes('/context-window')) return json({ error: 'none' }, 404);
    if (rel.includes('/context')) return { project: null };
    return undefined;
  };
  return w;
}
async function screen(d) {
  (await d.ssr('/src/v2/data/chat-draft.ts')).resetDraftClaim();
  const { ChatSurface } = await d.ssr('/src/v2/surfaces/Chat.tsx');
  const { WorkspaceProvider } = await d.ssr('/src/v2/data/workspace.tsx');
  await d.mount(d.React.createElement(WorkspaceProvider, null, d.React.createElement(ChatSurface)));
  await d.settle(250);
}
const select = (d) => d.q('select[aria-label="Skill for the next message"]');
const choose = (d, el, value) => d.act(async () => { Object.getOwnPropertyDescriptor(d.w.HTMLSelectElement.prototype, 'value').set.call(el, value); el.dispatchEvent(new d.w.Event('change', { bubbles: true })); });
const send = async (d, text) => { await d.setValue(d.q('textarea[aria-label="Message"]'), text); await d.click(d.q('button[aria-label="Send"]')); await d.settle(250); };
const chatBodies = (d) => d.requests.filter((r) => r.url === '/api/chat' && r.method === 'POST').map((r) => r.body);

test('a project chat with a reviewed skill offers it: Automatic first, the skill by name; choosing one sends it with the message and saves it on the message', async () => {
  const w = world();
  await withDom(server, { hash: '#/chat/c1', handler: w.handler }, async (d) => {
    await screen(d);
    const sel = select(d);
    assert.ok(sel, 'the picker shows');
    assert.deepEqual([...sel.options].map((o) => o.textContent), ['Automatic', 'Meal planner · v2']);
    assert.equal(sel.value, '');
    await send(d, 'Plan Friday');
    assert.equal(chatBodies(d)[0].skill, undefined, 'Automatic sends no pin');
    await choose(d, select(d), PIN);
    assert.equal(select(d).value, PIN);
    await send(d, 'Plan Saturday');
    assert.equal(chatBodies(d)[1].skill, PIN);
    assert.equal(select(d).value, '', 'the pin is for one message and resets');
    const last = w.saved[w.saved.length - 1];
    const sent = last.history.find((h) => h.content === 'Plan Saturday');
    assert.equal(sent.skill, PIN, 'saved on the message, so Retry survives a reload');
    assert.equal(last.history.find((h) => h.content === 'Plan Friday').skill, undefined);
  });
});

test('Regenerate sends the same pin the message had', async () => {
  const w = world();
  await withDom(server, { hash: '#/chat/c1', handler: w.handler }, async (d) => {
    await screen(d);
    await choose(d, select(d), PIN);
    await send(d, 'Plan Sunday');
    await d.click(d.q('button[aria-label="Regenerate"]'));
    await d.settle(250);
    const bodies = chatBodies(d);
    assert.equal(bodies.length, 2);
    assert.equal(bodies[1].message, 'Plan Sunday');
    assert.equal(bodies[1].skill, PIN);
  });
});

test('a free chat asks for no skills and shows no picker; a failed read shows no picker and the chat still works', async () => {
  const free = world({ inProject: false });
  await withDom(server, { hash: '#/chat/c1', handler: free.handler }, async (d) => {
    await screen(d);
    assert.equal(select(d), null);
    assert.equal(d.requests.some((r) => r.url.includes('instruction-skills')), false);
  });
  const broken = world({ manifestStatus: 500 });
  await withDom(server, { hash: '#/chat/c1', handler: broken.handler }, async (d) => {
    await screen(d);
    assert.equal(select(d), null);
    assert.doesNotMatch(d.text(), /HTTP 500|\/api\//);
    await send(d, 'Still works');
    assert.equal(chatBodies(d)[0].message, 'Still works');
  });
  // skills that are not enabled, reviewed and resolvable are not offered
  const hidden = world({ skills: { schemaVersion: 1, skills: [{ ...manifest, status: 'disabled' }, { ...manifest, resolvable: false }] } });
  await withDom(server, { hash: '#/chat/c1', handler: hidden.handler }, async (d) => { await screen(d); assert.equal(select(d), null); });
});
