'use strict';
// The composer's Deep Loop switch (Looped Depth): shown only when the model that will answer advertises a loop adapter (absent, not disabled, otherwise),
// Off by default, one choice per chat, and the next turn sends `loop_depth` (1 = Off) exactly when the switch is shown. jsdom through Vite SSR with a
// fetch stub (not a real browser; the 44 px phone targets are measured in the browser proof of the PR).
const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const { startServer, withDom, json } = require('./v2-dom-harness.cjs');

let server;
test.before(async () => { server = await startServer(); });
test.after(async () => { await server.close(); });

const LOOP3 = { available: true, maxDepth: 3, defaultDepth: 1 };
const model = (name, extra = {}) => ({ name, sizeGB: 20, loaded: false, labels: [], maxContext: 131072, suggested: false, chatCapable: true, servable: true, ...extra });
const MODELS = [
  model('Qwen4-35B-A3B-UD-Q4_K_XL', { loopAdapter: LOOP3 }),
  model('Qwen4-35B-A3B-UD-Q6_K_XL', { loopAdapter: { available: true, maxDepth: 2, defaultDepth: 1 } }),
  model('Plain-Model-9B', {}),
  model('Off-Model-9B', { loopAdapter: { available: false, maxDepth: 3, defaultDepth: 1 } }),
];
const PROJECT = { id: 'p1', name: 'Kitchen', goal: '', instructions: '', memories: [], files: [], chats: [{ id: 'pc1', title: 'Dinners', updatedAt: 2, createdAt: 2 }], routing: 'manual', model: 'Qwen4-35B-A3B-UD-Q4_K_XL', createdAt: 1, updatedAt: 1 };
const FREE = [
  { id: 'fl', title: 'Looped', updatedAt: 9, createdAt: 1, routing: 'manual', model: 'Qwen4-35B-A3B-UD-Q4_K_XL' },
  { id: 'fl2', title: 'Looped two', updatedAt: 8, createdAt: 1, routing: 'manual', model: 'Qwen4-35B-A3B-UD-Q4_K_XL' },
  { id: 'fp', title: 'Plain', updatedAt: 7, createdAt: 1, routing: 'manual', model: 'Plain-Model-9B' },
  { id: 'fo', title: 'Off adapter', updatedAt: 6, createdAt: 1, routing: 'manual', model: 'Off-Model-9B' },
  { id: 'fa', title: 'Auto', updatedAt: 5, createdAt: 1, routing: 'auto' },
  { id: 'fn', title: 'No choice', updatedAt: 4, createdAt: 1 },
  { id: 'f2', title: 'Two max', updatedAt: 3, createdAt: 1, routing: 'manual', model: 'Qwen4-35B-A3B-UD-Q6_K_XL' },
];
const sse = (...evs) => new Response(evs.map((e) => `data: ${JSON.stringify(e)}\n\n`).join(''), { status: 200, headers: { 'content-type': 'text/event-stream' } });

function handler(rel, method) {
  if (rel === '/api/workspace') return { projects: [PROJECT], freeChats: FREE };
  if (rel === '/api/features') return { flags: { perChatModel: true } };
  if (rel === '/api/models/installed') return MODELS;
  if (rel === '/api/auto-roles') return { configured: true, roles: {}, machineModels: [] };
  if (rel === '/api/providers') return { providers: [] };
  if (rel.split('?')[0] === '/api/reasoning-settings') return { default: 'default', effort: 'default', mode: 'real', admin: true };
  const hist = /^\/api\/chats\/(\w+)\/history$/.exec(rel);
  if (hist && method === 'GET') return { history: [{ role: 'user', content: 'Earlier' }, { role: 'assistant', content: 'Earlier answer' }], revision: 'r1' };
  if (hist && method === 'POST') return { ok: true, revision: `r${Date.now()}` };
  if (rel.startsWith('/api/toolboxes/permitted')) return { mode: 'chat', boxes: [] };
  if (rel === '/api/chat') return sse({ type: 'delta', text: 'Done.' }, { type: 'done', model: 'm' });
  if (rel.startsWith('/api/tool-approvals')) return { pending: [] };
  if (rel.includes('/context-window')) return json({ error: 'none' }, 404);
  if (rel.includes('/context')) return { project: null };
  return undefined;
}

async function mountChat(d) {
  (await d.ssr('/src/v2/data/chat-draft.ts')).resetDraftClaim();
  (await d.ssr('/src/shared/request-cache.ts')).clearRequestCache();
  (await d.ssr('/src/v2/data/loop-depth.ts')).resetLoopDepths();
  const { ChatSurface } = await d.ssr('/src/v2/surfaces/Chat.tsx');
  const { WorkspaceProvider } = await d.ssr('/src/v2/data/workspace.tsx');
  await d.mount(d.React.createElement(WorkspaceProvider, null, d.React.createElement(ChatSurface)));
  await d.settle(350);
}
const group = (d) => d.q('[role="radiogroup"][aria-label="Deep Loop"]');
const segs = (d) => d.qa('[role="radiogroup"][aria-label="Deep Loop"] [role="radio"]');
const chatPosts = (d) => d.requests.filter((r) => r.url === '/api/chat' && r.method === 'POST' && !r.body?.compactOnly);
async function send(d, text) {
  const before = chatPosts(d).length;
  await d.setValue(d.q('textarea[aria-label="Message"]'), text);
  await d.click(d.q('button[aria-label="Send"]'));
  await d.waitFor(() => chatPosts(d).length === before + 1, { what: `/api/chat POST for "${text}"` });
  await d.waitFor(() => d.q('button[aria-label="Send"]') && !d.q('button[aria-label="Stop"]'), { what: 'reply finished' });
  return chatPosts(d).at(-1).body;
}
const goto = async (d, hash) => { await d.act(async () => { d.w.location.hash = hash; d.w.dispatchEvent(new d.w.HashChangeEvent('hashchange')); }); await d.settle(350); };

test('the switch is shown for a model whose row says the loop adapter is available, Off by default, named and explained', async () => {
  await withDom(server, { hash: '#/chat/fl', handler }, async (d) => {
    await mountChat(d);
    await d.waitFor(() => group(d), { what: 'the Deep Loop switch' });
    assert.deepEqual(segs(d).map((s) => s.textContent), ['Off', '2x', '3x']);
    assert.deepEqual(segs(d).map((s) => s.getAttribute('aria-checked')), ['true', 'false', 'false'], 'Off is the default');
    assert.deepEqual(segs(d).map((s) => s.getAttribute('aria-label')), ['Deep Loop off', 'Deep Loop 2x', 'Deep Loop 3x']);
    assert.match(group(d).getAttribute('title'), /middle layers.*deeper reasoning.*Slower/);
    const hint = d.q(`#${group(d).getAttribute('aria-describedby')}`);
    assert.match(hint.textContent, /deeper reasoning/, 'the explanation is also read out');
    assert.deepEqual(segs(d).map((s) => s.tabIndex), [0, -1, -1], 'one tab stop: the checked segment');
    for (const s of segs(d)) assert.match(s.className, /phone:min-h-touch/);
    assert.match(segs(d)[0].className, /phone:min-w-touch/);
  });
});

test('the switch is absent, not disabled, when the active model has no loop adapter, the adapter is not available, or the chat is on Auto', async () => {
  for (const chat of ['fp', 'fo', 'fa', 'fn']) {
    await withDom(server, { hash: `#/chat/${chat}`, handler }, async (d) => {
      await mountChat(d);
      await d.waitFor(() => d.q('textarea[aria-label="Message"]'), { what: 'the composer' });
      await d.settle(300);
      assert.equal(group(d), null, `${chat}: no switch`);
      assert.equal(d.q('[data-loop-switch]'), null, `${chat}: nothing of it in the page`);
      assert.equal(d.qa('[role="radio"]').filter((r) => /Deep Loop/.test(r.getAttribute('aria-label') ?? '')).length, 0);
    });
  }
});

test('a project chat whose project runs the looped model shows the switch; one that runs another model does not', async () => {
  await withDom(server, { hash: '#/chat/pc1', handler }, async (d) => {
    await mountChat(d);
    await d.waitFor(() => group(d), { what: 'the switch on a project chat' });
    assert.equal(segs(d).length, 3);
  });
  const other = (rel, method) => (rel === '/api/workspace' ? { projects: [{ ...PROJECT, model: 'Plain-Model-9B' }], freeChats: FREE } : handler(rel, method));
  await withDom(server, { hash: '#/chat/pc1', handler: other }, async (d) => {
    await mountChat(d);
    await d.settle(400);
    assert.equal(group(d), null);
  });
});

test('the adapter\'s own depth limit decides the segments', async () => {
  await withDom(server, { hash: '#/chat/f2', handler }, async (d) => {
    await mountChat(d);
    await d.waitFor(() => group(d), { what: 'the switch' });
    assert.deepEqual(segs(d).map((s) => s.textContent), ['Off', '2x']);
  });
});

test('every turn of a chat that shows the switch sends loop_depth: 1 when Off, then the chosen depth; a chat without the switch sends none', async () => {
  await withDom(server, { hash: '#/chat/fl', handler }, async (d) => {
    await mountChat(d);
    await d.waitFor(() => group(d), { what: 'the switch' });
    let body = await send(d, 'Hello');
    assert.equal(body.loop_depth, 1, 'Off is sent as 1, so an engine default can never switch loops on behind an Off switch');
    await d.click(segs(d)[1]);
    assert.deepEqual(segs(d).map((s) => s.getAttribute('aria-checked')), ['false', 'true', 'false']);
    body = await send(d, 'Think harder');
    assert.equal(body.loop_depth, 2);
    await d.click(segs(d)[2]);
    body = await send(d, 'Think much harder');
    assert.equal(body.loop_depth, 3);
    await d.click(segs(d)[0]);
    body = await send(d, 'Back to normal');
    assert.equal(body.loop_depth, 1);
  });
  await withDom(server, { hash: '#/chat/fp', handler }, async (d) => {
    await mountChat(d);
    await d.settle(300);
    const body = await send(d, 'No loop here');
    assert.equal('loop_depth' in body, false, 'no field at all');
  });
});

test('the choice belongs to one chat, and the arrow keys, Home and End move and choose', async () => {
  await withDom(server, { hash: '#/chat/fl', handler }, async (d) => {
    await mountChat(d);
    await d.waitFor(() => group(d), { what: 'the switch' });
    const press = async (key) => d.act(async () => { d.w.document.activeElement.dispatchEvent(new d.w.KeyboardEvent('keydown', { key, bubbles: true, cancelable: true })); });
    segs(d)[0].focus();
    await press('ArrowRight');
    assert.equal(segs(d)[1].getAttribute('aria-checked'), 'true');
    assert.equal(d.w.document.activeElement, segs(d)[1], 'focus follows the choice');
    await press('End');
    assert.equal(segs(d)[2].getAttribute('aria-checked'), 'true');
    await press('ArrowRight');
    assert.equal(segs(d)[2].getAttribute('aria-checked'), 'true', 'stops at the end');
    await press('ArrowLeft');
    assert.equal(segs(d)[1].getAttribute('aria-checked'), 'true');
    await press('Home');
    assert.equal(segs(d)[0].getAttribute('aria-checked'), 'true');
    await press('End');
    // Another chat on the same model starts at Off; this chat keeps 3x.
    await goto(d, '#/chat/fl2');
    await d.waitFor(() => group(d) && segs(d).length === 3, { what: 'the second chat\'s switch' });
    assert.deepEqual(segs(d).map((s) => s.getAttribute('aria-checked')), ['true', 'false', 'false'], 'the other chat is at Off');
    await goto(d, '#/chat/fl');
    await d.waitFor(() => group(d), { what: 'the first chat\'s switch again' });
    assert.deepEqual(segs(d).map((s) => s.getAttribute('aria-checked')), ['false', 'false', 'true'], 'this chat still says 3x');
  });
});

test('the loop helpers: request field spelled once, depth clamped to the adapter, no depth for a chat without the switch', async () => {
  const la = await server.ssrLoadModule('/src/shared/loop-adapter.ts');
  assert.deepEqual(la.loopDepthRequest(1), { loop_depth: 1 });
  assert.deepEqual(la.loopDepthRequest(3), { loop_depth: 3 });
  assert.deepEqual(la.loopDepthRequest(undefined), {});
  assert.deepEqual(la.loopDepthRequest(0), {});
  assert.deepEqual(la.loopDepthRequest(2.5), {});
  const am = await server.ssrLoadModule('/src/v2/lib/active-model.ts');
  const manual = { routing: 'manual', model: 'M' };
  assert.equal(am.activeModelName(manual, null), 'M');
  assert.equal(am.activeModelName({ routing: 'auto' }, { routing: 'manual', model: 'P' }), null, 'a chat on Automatic is not one named model');
  assert.equal(am.activeModelName(null, { routing: 'manual', model: 'P' }), 'P');
  assert.equal(am.activeModelName(null, { routing: 'auto', model: null }), null);
  assert.equal(am.activeModelName(null, null), null);
  const ld = await server.ssrLoadModule('/src/v2/data/loop-depth.ts');
  ld.resetLoopDepths();
  ld.chooseLoopDepth('x', 3);
  assert.equal(ld.loopDepthForTurn('x'), undefined, 'a chat whose composer shows no switch sends nothing, whatever was chosen before');
});

test('the new words name no provider and no internal codename (strings, labels, tooltips and the new code)', () => {
  const BANNED = /\b(OpenAI|Anthropic|Google|Gemini|Meta|Alibaba|Microsoft|Mistral|Neon|Hydrogen|Carbon|Fable|Hermes|Claude|ChatGPT|NVIDIA|Strata)\b/i;
  const root = path.join(__dirname, '..', '..');
  for (const f of ['src/v2/components/LoopDepthSwitch.tsx', 'src/v2/data/loop-depth.ts', 'src/v2/lib/active-model.ts', 'src/shared/loop-adapter.ts']) {
    const hit = BANNED.exec(fs.readFileSync(path.join(root, f), 'utf8'));
    assert.equal(hit, null, `${f} mentions ${hit && hit[0]}`);
  }
  for (const file of fs.readdirSync(path.join(root, 'src/v2/i18n/chat'))) {
    if (!file.endsWith('.ts') || file === 'index.ts') continue;
    const text = fs.readFileSync(path.join(root, 'src/v2/i18n/chat', file), 'utf8');
    for (const m of text.matchAll(/"chat\.loop\.[^"]*": "([^"]*)"/g)) assert.equal(BANNED.test(m[1]), false, `${file}: "${m[1]}"`);
  }
});
