'use strict';
// What the page really sends and saves of a chat with answers of another model, written down once for both sides: the front (rs/bins/noevia-server/tests/
// chat_prepare_native.rs) runs exactly these turns and has to find what may go along to one of the person's sign-ins. The page itself sends, regenerates, steps back
// and forward and edits here; nothing is made by hand. Marks and times are numbered, all else is as it was. SIGN_IN_OTHERS_WRITE=1 writes the file anew.
const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const { startServer, withDom } = require('./v2-dom-harness.cjs');
const FILE = path.join(__dirname, '../../../core/contracts/sign-in-others.v1.json');

let server;
test.before(async () => { server = await startServer(); });
test.after(async () => { await server.close(); });

const answer = (says, { routing, tool } = {}) => ({ says, ...(tool ? { tool } : {}), ...(routing ? { held: true } : {}), events: [{ type: 'meta', model: 'Synth-8B', chatId: 'c1', chatOnly: true, ...(routing ? { routing } : {}) },
  ...(tool ? [{ type: 'tool', index: 0, name: tool, args: '{"path":"a.md"}' }, { type: 'tool_result', index: 0, name: tool, text: 'read' }] : []),
  { type: 'reasoning', text: 'Thinking.' }, { type: 'delta', text: says }, { type: 'usage', promptTokens: 9, completionTokens: 3, totalTokens: 12, tokensPerSecond: 20 }, { type: 'done', model: 'Synth-8B' }] });
const HELD = { routing: { route: 'local', reason: 'sensitive-rule' } };
const READS = { tool: 'storage_read_file' };
const SECRET = 'My password: hunter2xyz9';

/** Each step is a press (or a message to send); each turn takes the next answer. */
const CASES = [
  ['a plain answer', ['One.'], [answer('One.')], ['send']],
  ['two plain answers', ['One.', 'Two.'], [answer('One.'), answer('Two.')], ['send', 'send']],
  ['an answer made with a tool', [], [answer('One.', READS)], ['send']],
  ['two questions, the second with a tool', ['One.'], [answer('One.'), answer('Two.', READS)], ['send', 'send']],
  ['a file tool, then a plain answer', [], [answer('One.', READS), answer('Two.')], ['send', 'send']],
  ['a file tool, another answer beside it, the first again and a question on it, then the other shown', ['Other.'], [answer('One.', READS), answer('Other.'), answer('Two.')], ['send', 'regenerate', 'previous', 'send', 'next']],
  ['kept here as sensitive, then a plain answer', [], [answer('Held.', HELD), answer('Two.')], [{ send: SECRET }, 'send']],
  ['kept here as sensitive, regenerated and stepped back to', [], [answer('Held.', HELD), answer('Free.', HELD)], [{ send: SECRET }, 'regenerate', 'previous']],
  ['a plain answer stepped back to', ['One.'], [answer('One.'), answer('Two.')], ['send', 'regenerate', 'previous']],
  ['a plain answer, another beside it, and a question on that', ['Other.', 'Two.'], [answer('One.'), answer('Other.'), answer('Two.')], ['send', 'regenerate', 'send']],
  ['an edited message', ['Two.'], [answer('One.'), answer('Two.')], ['send', 'edit']],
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
  const left = [...turns]; const sent = []; let last = null; let saves = 0; let revision = 0;
  const handler = (rel, method, body) => {
    const p = rel.split('?')[0];
    if (p === '/api/features') return { flags: { aiPane: true, perChatModel: true } };
    if (p === '/api/workspace') return { projects: [], freeChats: [{ id: 'c1', title: 'Dinners', updatedAt: 1, createdAt: 1 }] };
    if (p === '/api/chats/c1/history') {
      if (method === 'GET') return { history: last ?? [], revision: `r${revision}` };
      last = body.history; saves++; revision++; return { ok: true, revision: `r${revision}` };
    }
    if (p === '/api/chat') { const { events, ...told } = left.shift(); sent.push({ message: body.message, given: body.history, ...told }); return new Response(events.map((e) => `data: ${JSON.stringify(e)}\n\n`).join(''), { status: 200, headers: { 'content-type': 'text/event-stream' } }); }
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
      if (step === 'send' || step.send) { await d.setValue(d.qa('textarea[aria-label="Message"]')[0], step.send ?? `Question ${++asked}?`); await press('Send'); }
      if (step === 'regenerate') await press('Regenerate');
      if (step === 'previous') await press('Previous answer');
      if (step === 'next') await press('Next answer');
      if (step === 'edit') { await press('Edit and re-run'); const box = d.q('textarea[aria-label="Edit message"]'); await d.setValue(box, 'Question, edited?'); await d.click([...box.parentElement.querySelectorAll('button')].at(-1)); }
      const turn = step !== 'previous' && step !== 'next';
      await d.waitFor(() => saves > before && (!turn || (left.length < turnsLeft && last?.at(-1)?.role === 'assistant')), { what: `${step.send ?? step} is saved` });
      await d.settle(400);
      if (turn) sent.at(-1).saved = JSON.parse(JSON.stringify(last));
    }
  });
  return numbered({ turns: sent, history: last });
}

test('the front reads the messages this page saves', async () => {
  const cases = [];
  for (const [name, goes, turns, steps] of CASES) cases.push({ name, goes, ...await saved(turns, steps) });
  if (process.env.SIGN_IN_OTHERS_WRITE === '1') fs.writeFileSync(FILE, `${JSON.stringify({ note: 'Written by web/tests/client/v2-sign-in-others-contract.test.cjs from what the page sent and saved; run by rs/bins/noevia-server/tests/chat_prepare_native.rs. given: the history a turn was sent with, saved: the chat after it. goes: the answers of other models that may go along.', cases }, null, 1)}\n`);
  const kept = JSON.parse(fs.readFileSync(FILE, 'utf8')).cases;
  assert.deepEqual(cases, kept, 'the page saves something else now: write the file anew, then sign_in_history.rs (`plain`) has to know every field');
  // Every real question has its mark and time; what the server says about an answer is never written into it.
  for (const c of kept) assert.ok(c.history.every((m) => (m.role !== 'user' || (m.mid && m.at)) && !('chatOnly' in m)), c.name);
});
