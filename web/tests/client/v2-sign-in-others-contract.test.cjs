'use strict';
// What the page really saves of a chat with answers of another model, written down once for both sides: the front's reader (sign_in_history.rs) has to find in
// exactly these messages what may go along to one of the person's sign-ins. The page itself sends, regenerates, steps back and edits here; nothing is made by hand.
// Marks and times are numbered, all else is as it was saved. SIGN_IN_OTHERS_WRITE=1 writes the file anew.
const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const { startServer, withDom } = require('./v2-dom-harness.cjs');
const FILE = path.join(__dirname, '../../../core/contracts/sign-in-others.v1.json');

let server;
test.before(async () => { server = await startServer(); });
test.after(async () => { await server.close(); });

const answer = (text, { mark = true, routing, before = [] } = {}) => [{ type: 'meta', model: 'Synth-8B', chatId: 'c1', ...(mark ? { chatOnly: true } : {}), ...(routing ? { routing } : {}) }, ...before,
  { type: 'reasoning', text: 'Thinking.' }, { type: 'delta', text }, { type: 'usage', promptTokens: 9, completionTokens: 3, totalTokens: 12, tokensPerSecond: 20 }, { type: 'done', model: 'Synth-8B' }];
const HELD = { mark: false, routing: { route: 'local', reason: 'sensitive-rule' } };
const TOOL = { before: [{ type: 'tool', index: 0, name: 'web_search', args: '{"query":"x"}' }, { type: 'tool_result', index: 0, name: 'web_search', text: 'found' }] };
const FILE_TOOL = { before: [{ type: 'tool', index: 0, name: 'storage_read_file', args: '{"path":"a.md"}' }, { type: 'tool_result', index: 0, name: 'storage_read_file', text: 'read' }] };

/** Each step is a press; each turn takes the next answer. */
const CASES = [
  ['a plain answer', 1, [answer('One.')], ['send']],
  ['an answer without the server\'s mark', 0, [answer('One.', { mark: false })], ['send']],
  ['an answer whose mark was taken back', 0, [answer('One.', { before: [{ type: 'chatOnly' }] })], ['send']],
  ['an answer made with a tool', 0, [answer('One.', TOOL)], ['send']],
  ['kept here as sensitive, then regenerated', 1, [answer('Held.', HELD), answer('Free.')], ['send', 'regenerate']],
  ['kept here as sensitive, regenerated and stepped back to', 0, [answer('Held.', HELD), answer('Free.')], ['send', 'regenerate', 'previous']],
  ['a plain answer stepped back to', 1, [answer('One.'), answer('Two.')], ['send', 'regenerate', 'previous']],
  ['an edited message', 1, [answer('One.'), answer('Two.')], ['send', 'edit']],
  ['two questions, the second with a tool', 1, [answer('One.'), answer('Two.', TOOL)], ['send', 'send']],
  ['a file tool, then a plain answer', 0, [answer('One.', FILE_TOOL), answer('Two.')], ['send', 'send']],
];

function numbered(history) {
  const marks = new Map(); let times = 0;
  const walk = (v, key) => {
    if (key === 'mid') { if (!marks.has(v)) marks.set(v, `mark-${marks.size + 1}`); return marks.get(v); }
    if (key === 'at') return 1798286400000 + ++times * 1000;
    if (key === 'reasoningMs' || key === 'elapsedMs') return 1;
    if (Array.isArray(v)) return v.map((x) => walk(x));
    if (v && typeof v === 'object') return Object.fromEntries(Object.entries(v).map(([k, x]) => [k, walk(x, k)]));
    return v;
  };
  return walk(JSON.parse(JSON.stringify(history)));
}

async function saved(turns, steps) {
  const left = [...turns]; let last = null; let saves = 0; let revision = 0;
  const handler = (rel, method, body) => {
    const p = rel.split('?')[0];
    if (p === '/api/features') return { flags: { aiPane: true, perChatModel: true } };
    if (p === '/api/workspace') return { projects: [], freeChats: [{ id: 'c1', title: 'Dinners', updatedAt: 1, createdAt: 1 }] };
    if (p === '/api/chats/c1/history') {
      if (method === 'GET') return { history: last ?? [], revision: `r${revision}` };
      last = body.history; saves++; revision++; return { ok: true, revision: `r${revision}` };
    }
    if (p === '/api/chat') return new Response(left.shift().map((e) => `data: ${JSON.stringify(e)}\n\n`).join(''), { status: 200, headers: { 'content-type': 'text/event-stream' } });
    if (p.startsWith('/api/tool-approvals')) return { pending: [] };
    if (p.includes('/context-window')) return { meter: null };
    if (p.includes('/context')) return { project: null };
    return method === 'GET' ? undefined : { ok: true };
  };
  await withDom(server, { hash: '#/chat/c1', handler }, async (d) => {
    (await d.ssr('/src/v2/data/chat-draft.ts')).resetDraftClaim();
    (await d.ssr('/src/v2/data/chat-streams.ts')).resetChatStreams();
    (await d.ssr('/src/shared/request-cache.ts')).clearRequestCache();
    const { ChatSurface } = await d.ssr('/src/v2/surfaces/Chat.tsx');
    const { WorkspaceProvider } = await d.ssr('/src/v2/data/workspace.tsx');
    await d.mount(d.React.createElement(WorkspaceProvider, null, d.React.createElement(ChatSurface)));
    await d.waitFor(() => d.qa('textarea[aria-label="Message"]').length, { what: 'the box' });
    let asked = 0;
    for (const step of steps) {
      const before = saves, turnsLeft = left.length;
      const press = (label) => { const b = d.qa(`button[aria-label="${label}"]`).at(-1); assert.ok(b, `${label} is there`); return d.click(b); };
      if (step === 'send') { await d.setValue(d.qa('textarea[aria-label="Message"]')[0], `Question ${++asked}?`); await press('Send'); }
      if (step === 'regenerate') await press('Regenerate');
      if (step === 'previous') await press('Previous answer');
      if (step === 'edit') { await press('Edit and re-run'); const box = d.q('textarea[aria-label="Edit message"]'); await d.setValue(box, 'Question, edited?'); await d.click([...box.parentElement.querySelectorAll('button')].at(-1)); }
      const turn = step !== 'previous';
      await d.waitFor(() => saves > before && (!turn || (left.length < turnsLeft && last?.at(-1)?.role === 'assistant')), { what: `${step} is saved` });
      await d.settle(400);
    }
  });
  return numbered(last);
}

test('the front reads the messages this page saves', async () => {
  const cases = [];
  for (const [name, goes, turns, steps] of CASES) cases.push({ name, goes, history: await saved(turns, steps) });
  if (process.env.SIGN_IN_OTHERS_WRITE === '1') fs.writeFileSync(FILE, `${JSON.stringify({ note: 'Written by web/tests/client/v2-sign-in-others-contract.test.cjs from what the page saved; read by sign_in_history.rs. goes: answers of other models that may go along.', cases }, null, 1)}\n`);
  const kept = JSON.parse(fs.readFileSync(FILE, 'utf8')).cases;
  assert.deepEqual(cases, kept, 'the page saves something else now: write the file anew, then sign_in_history.rs has to know every field');
  // Every real question has its mark and time, every answer that may go the server's word.
  for (const c of kept) { assert.ok(c.history.filter((m) => m.role === 'user').every((m) => m.mid && m.at), c.name); if (c.goes) assert.ok(c.history.some((m) => m.chatOnly === true), c.name); }
});
