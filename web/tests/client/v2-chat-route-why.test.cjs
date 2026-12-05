'use strict';
// C8 Why Auto picked this model (docs/qa/v2-parity-matrix-2026-11-29.md): a quiet "Why Smart?" under a routed reply. jsdom through Vite SSR with a fetch stub.
const test = require('node:test');
const assert = require('node:assert/strict');
const { startServer, withDom, json } = require('./v2-dom-harness.cjs');

let server;
test.before(async () => { server = await startServer(); });
test.after(async () => { await server.close(); });

const OFFERED = [{ id: 'fast', label: 'x' }, { id: 'smart', label: 'y' }, { id: 'code', label: 'z' }];
const ACCEPTED = { offered: OFFERED, scores: { fast: 0.12, smart: 0.7345, code: 0.0471 }, selectedRole: 'smart', effectiveRole: 'smart', backend: 'decision-service', model: null, calibrated: false, latencyMs: 41.6, status: 'accepted', fallbackReason: null };
const FALLBACK = { ...ACCEPTED, status: 'fallback', selectedRole: 'code', effectiveRole: 'fast', fallbackReason: 'deadline', fallbackCause: 'http-503', scores: {} };

test('the facts are said in plain words: an accepted decision, a fallback with its reason and cause, a leaning that was not followed, scores rounded', async () => {
  const m = await server.ssrLoadModule('/src/v2/lib/route-why.ts');
  const a = m.routeFacts(ACCEPTED);
  assert.equal(a.label, 'Why this model?');
  assert.match(a.summary, /judged it a Smart question, so Smart handled it/);
  assert.equal(a.lean, null);
  assert.deepEqual(a.options.map((o) => [o.name, o.score, o.chosen]), [['Fast', '0.12', false], ['Smart', '0.73', true], ['Code', '0.05', false]]);
  assert.equal(a.took, '42 ms');
  assert.match(a.note, /not a promise/);
  const f = m.routeFacts(FALLBACK);
  assert.equal(f.label, 'Why this model?');
  assert.match(f.summary, /could not decide, because the check took too long \(the service was busy or restarting\), so it used Fast/);
  assert.match(f.lean, /leaned towards Code but used Fast/);
  assert.deepEqual(f.options.map((o) => o.score), ['—', '—', '—'], 'no score is invented');
  for (const jargon of [a, f].map((x) => JSON.stringify(x))) assert.doesNotMatch(jargon, /logit|backend|decision service|uncalibrated|calibrated|laya/i);
  assert.match(m.routeFacts({ ...FALLBACK, fallbackReason: 'something-new', fallbackCause: null }).summary, /because it could not decide/);
  assert.equal(m.routeFacts({ ...ACCEPTED, latencyMs: null }).took, null);
});

test('a record that does not look like a decision shows nothing and never throws', async () => {
  const m = await server.ssrLoadModule('/src/v2/lib/route-why.ts');
  for (const bad of [undefined, null, 'x', 4, {}, { status: 'accepted' }, { ...ACCEPTED, status: 'weird' }, { ...ACCEPTED, effectiveRole: 'gpt' }, { ...ACCEPTED, offered: 'no' }]) assert.equal(m.routeFacts(bad), null, JSON.stringify(bad));
  assert.doesNotThrow(() => m.routeFacts({ ...ACCEPTED, scores: null, offered: [null, { id: 'fast' }, { id: 'weird', label: 'x' }] }));
});

const PROJECT_CHAT = { id: 'c1', title: 'Dinners', updatedAt: 1, createdAt: 1 };
async function screen(d, history) {
  (await d.ssr('/src/v2/data/chat-draft.ts')).resetDraftClaim();
  (await d.ssr('/src/shared/request-cache.ts')).clearRequestCache();
  const { ChatSurface } = await d.ssr('/src/v2/surfaces/Chat.tsx');
  const { WorkspaceProvider } = await d.ssr('/src/v2/data/workspace.tsx');
  await d.mount(d.React.createElement(WorkspaceProvider, null, d.React.createElement(ChatSurface)));
  await d.settle(300);
}
const handler = (history) => (rel, method) => {
  if (rel === '/api/workspace') return { projects: [], freeChats: [PROJECT_CHAT] };
  if (rel === '/api/chats/c1/history' && method === 'GET') return { history, revision: 'r1' };
  if (rel.startsWith('/api/tool-approvals')) return { pending: [] };
  if (rel.includes('/context-window')) return json({ error: 'none' }, 404);
  if (rel.includes('/context')) return { project: null };
  return undefined;
};

test('a routed reply carries a "Why Smart?" line that opens to the explanation and the scores; a reply with no decision has none', async () => {
  const history = [{ role: 'user', content: 'Compare two plans' }, { role: 'assistant', content: 'Here is the comparison.', model: 'big', routingDecision: ACCEPTED }, { role: 'user', content: 'hi' }, { role: 'assistant', content: 'Hello!', model: 'small' }];
  await withDom(server, { hash: '#/chat/c1', handler: handler(history) }, async (d) => {
    await screen(d);
    const triggers = d.qa('button').filter((b) => /^Why /.test(b.textContent.trim()));
    assert.equal(triggers.length, 1, 'only the routed reply has one');
    assert.equal(triggers[0].textContent.trim(), 'Why this model?');
    assert.equal(triggers[0].getAttribute('aria-expanded'), 'false');
    assert.doesNotMatch(d.text(), /judged it a Smart question/, 'folded until asked');
    await d.click(triggers[0]);
    assert.match(d.text(), /judged it a Smart question, so Smart handled it\. Deciding took 42 ms\./);
    const list = d.q('ul[aria-label="How each kind of answer scored"]');
    assert.match(list.textContent, /Smart \(used\)/);
    assert.match(list.textContent, /0\.73/);
    assert.equal(d.requests.filter((r) => r.method !== 'GET').length, 0, 'reading it sends nothing');
  });
});

test('a damaged saved decision shows no line and the chat still opens', async () => {
  const history = [{ role: 'user', content: 'q' }, { role: 'assistant', content: 'The answer.', model: 'm', routingDecision: { status: 'accepted', offered: 'broken' } }];
  await withDom(server, { hash: '#/chat/c1', handler: handler(history) }, async (d) => {
    await screen(d);
    assert.match(d.text(), /The answer\./);
    assert.equal(d.qa('button').some((b) => /^Why /.test(b.textContent.trim())), false);
  });
});
