'use strict';
// How much Novie thinks, set at her message box (src/v2/data/novie-level.ts, surfaces/NovieLevel.tsx). The page shows what her door says is set, never what was pressed.
// A made-up server; no network.
const test = require('node:test');
const assert = require('node:assert/strict');
const { startServer, withDom } = require('./v2-dom-harness.cjs');

let server;
test.before(async () => { server = await startServer(); });
test.after(async () => { await server.close(); });

const thinking = (now, more = {}) => ({ now, list: ['off', 'low', 'high'], holds: 'talk', rereads: true, ...more });
const refuse = (code, status = 409) => new Response(JSON.stringify({ event: 'error', code, retry_after: null }), { status });

async function page({ set = thinking('low'), choice = 0, runs = [], user } = {}, fn) {
  const w = { set, choice, runs, asked: 0, chosen: [], sent: [], answer: null, look: null };
  const handler = (p, method, body) => {
    const said = typeof body === 'string' ? JSON.parse(body) : body;
    if (p === '/api/novie-tab/status') return { unlocked: true, until: new Date(Date.now() + 3e6).toISOString(), novie: w.runs.length ? 'answering' : 'awake', wakes: null, runs: w.runs, approval: w.card ?? null, waiting: [], doing: null, chat: 't_1', ...(w.choice === null ? {} : { choice: w.choice }) };
    if (p.startsWith('/api/novie-tab/history')) return { messages: [], older: null };
    if (p === '/api/novie-tab/choices') { w.asked += 1; return w.look ? w.look() : { thinking: w.set }; }
    if (p === '/api/novie-tab/choose') {
      w.chosen.push(said);
      if (w.answer) return w.answer(said);
      w.set = { ...w.set, now: said.thinking };
      w.choice += 1;
      return { thinking: w.set };
    }
    if (p === '/api/novie-tab/send') { w.sent.push({ ...said, level: w.set.now }); return refuse('away', 503); }
    return undefined;
  };
  await withDom(server, { role: 'admin', hash: '#/agents', handler, ...user }, async (d) => {
    d.w.matchMedia = (q) => ({ matches: q === '(prefers-reduced-motion: reduce)', addEventListener() {}, removeEventListener() {} });
    const { clearChatStreams } = await d.ssr('/src/v2/data/streaming-state.ts');
    clearChatStreams();
    const { NovieChat } = await d.ssr('/src/v2/surfaces/NovieChat.tsx');
    const tab = (await d.ssr('/src/v2/data/novie-tab.ts')).novieTabOf('u1');
    try {
      await d.mount(d.React.createElement(NovieChat, { tab }));
      await d.waitFor(() => d.q('[data-novie-box]'), { what: 'her box' });
      await d.settle(50);
      await fn(d, w, tab);
      await d.settle(50); // what is still being drawn, before the page goes
    } finally { clearChatStreams(); }
  });
}
const word = (d) => d.q('.nt-box [data-novie-level] button');
const openIt = async (d) => { await d.waitFor(() => word(d), { what: 'the word' }); await d.click(word(d)); await d.waitFor(() => slider(d), { what: 'the slider' }); await d.settle(20); };
const slider = (d) => d.q('[data-step-slider]');
const why = (d) => d.q('[data-novie-level-why]')?.getAttribute('data-novie-level-why') ?? null;
const press = (d, key) => d.act(async () => { slider(d).dispatchEvent(new d.w.KeyboardEvent('keydown', { key, bubbles: true, cancelable: true })); });

test('what is set stands at the box, the usual slider opens, and quick steps are one choice', async () => {
  await page({}, async (d, w) => {
    await openIt(d);
    assert.equal(word(d).textContent, 'Low');
    assert.equal(word(d).getAttribute('aria-label'), 'Thinking: Low');
    assert.ok(slider(d).closest('[data-model-picker="desktop"].is-short'), 'in the menu of the model picker');
    assert.equal(slider(d).getAttribute('aria-valuetext'), 'Low');
    assert.match(d.q('[data-novie-levels]').textContent, /From your next message\. Novie reads this talk again once/, 'said before he chooses');
    await press(d, 'Home'); await press(d, 'End');
    await d.waitFor(() => word(d).textContent === 'High', { what: 'High' });
    await d.settle(600);
    assert.deepEqual(w.chosen, [{ thinking: 'high', chat: 't_1' }]);
    assert.equal(why(d), null);
  });
});

test('never his press: while it is on its way nothing is said to be set, and then what the door answered is', async () => {
  await page({}, async (d, w) => {
    await openIt(d);
    let go; w.answer = () => new Promise((r) => { go = () => r({ thinking: thinking('off') }); });
    await press(d, 'End');
    await d.waitFor(() => w.chosen.length === 1, { what: 'the choice' });
    assert.equal(word(d).textContent, 'Low', 'on its way');
    assert.equal(d.q('[data-novie-levels-now]').textContent, 'One moment…');
    await d.act(async () => { go(); });
    await d.waitFor(() => word(d).textContent === 'Off', { what: 'what the door says' });
    assert.equal(slider(d).getAttribute('aria-valuetext'), 'Off');
    assert.equal(why(d), 'refused');
  });
});

test('refused, no answer, and a choice that got there although its answer did not', async () => {
  await page({}, async (d, w) => {
    await openIt(d);
    w.answer = () => { w.set = thinking('low', { list: ['off', 'low'] }); return refuse('not_offered'); };
    await press(d, 'End');
    await d.waitFor(() => slider(d).getAttribute('aria-valuemax') === '1', { what: 'the new list' });
    assert.deepEqual([word(d).textContent, why(d)], ['Low', 'refused']);
    await press(d, 'Escape'); await d.waitFor(() => !slider(d), { what: 'closed' });
    await openIt(d);
    assert.equal(why(d), null, 'opened again, that is over');
    w.answer = () => { w.set = thinking('off', { list: ['off', 'low'] }); return refuse('lost', 503); };
    await press(d, 'Home');
    await d.waitFor(() => word(d).textContent === 'Off', { what: 'Off' });
    assert.equal(why(d), null, 'it is what he wanted');
    w.look = w.answer = () => refuse('lost', 503);
    await press(d, 'End');
    await d.waitFor(() => why(d) === 'unknown', { what: 'no answer' });
    assert.equal(word(d).textContent, 'Off');
  });
});

test('another page chose, or another talk is open: the next look at her brings it, and nothing is asked twice', async () => {
  await page({}, async (d, w, tab) => {
    await d.waitFor(() => word(d), { what: 'the word' });
    const { asked } = w;
    await d.act(async () => { await tab.look(); });
    assert.equal(w.asked, asked, 'the number is the same');
    w.set = thinking('off'); w.choice = 5;
    await d.act(async () => { await tab.look(); });
    await d.waitFor(() => word(d).textContent === 'Off', { what: 'Off' });
    assert.equal(w.asked, asked + 1);
  });
});

test('while she answers it says which answer keeps its level', async () => {
  await page({ runs: ['r_1'] }, async (d) => {
    await openIt(d);
    assert.match(d.q('[data-novie-levels]').textContent, /The answer she is giving now keeps its level\. From your next message\./);
  });
  await page({ set: thinking('low', { holds: 'everywhere', rereads: false }) }, async (d) => {
    await openIt(d);
    assert.equal(d.q('.nt-levels-note').textContent, 'From your next message, for Novie everywhere.');
  });
});

test('she asks something while the slider lies over the page: it says so, and one press leads there', async () => {
  await page({}, async (d, w, tab) => {
    await openIt(d);
    assert.ok(!d.q('[data-novie-behind]'));
    w.card = { run: 'r_1', request: 'a_1', generation: 1, command: 'ls', reason: 'to look', choices: ['once', 'deny'], expires: new Date(Date.now() + 2e5).toISOString() }; w.runs = ['r_1'];
    await d.act(async () => { await tab.look(); });
    await d.waitFor(() => d.q('[data-novie-levels] [data-novie-behind="question"]'), { what: 'the line' });
    await d.click(d.q('[data-novie-behind]'));
    await d.waitFor(() => !slider(d) && d.w.document.activeElement?.matches('[data-novie-ask]'), { what: 'her question' });
  });
});

test('a message sent right after a choice waits for it', async () => {
  await page({}, async (d, w, tab) => {
    await d.waitFor(() => word(d), { what: 'the word' });
    let go; w.answer = (said) => new Promise((r) => { go = () => { w.set = thinking(said.thinking); r({ thinking: w.set }); }; });
    let sent;
    await d.act(async () => { void tab.level.choose('high'); tab.type('Hello'); sent = tab.send(); await new Promise((r) => { setTimeout(r, 30); }); });
    assert.equal(w.sent.length, 0, 'not before her door has answered');
    assert.equal(tab.snapshot().draft, 'Hello', 'his words stand in the box meanwhile');
    await d.act(async () => { go(); await sent; });
    assert.deepEqual(w.sent.map((s) => [s.text, s.level]), [['Hello', 'high']]);
  });
});

test('only what her door says: an older one is never asked, one level is a plain word, a name without a word here stays as it is', async () => {
  await page({ choice: null }, async (d, w) => {
    assert.ok(!d.q('[data-novie-level]'));
    assert.equal(w.asked, 0);
  });
  await page({ set: null }, async (d, w) => { assert.equal(w.asked, 1); assert.ok(!d.q('[data-novie-level]')); });
  await page({ set: thinking('low', { list: 'high' }) }, async (d) => { assert.ok(!d.q('[data-novie-level]')); });
  await page({ set: thinking('low', { list: [] }) }, async (d) => {
    await d.waitFor(() => d.q('[data-novie-level="low"]'), { what: 'the word' });
    assert.ok(!word(d), 'nothing to press');
  });
  await page({ set: thinking('toString', { list: ['off', 'toString'] }) }, async (d) => {
    await openIt(d);
    assert.equal(word(d).textContent, 'toString');
    assert.equal(slider(d).getAttribute('aria-valuetext'), 'toString');
  });
});

test('locked: nothing of it stays', async () => {
  await page({}, async (d, w, tab) => {
    await d.waitFor(() => word(d), { what: 'the word' });
    w.answer = () => refuse('locked', 423);
    await d.act(async () => { await tab.level.choose('high'); });
    assert.equal(tab.snapshot().at, 'locked');
    assert.deepEqual(tab.level.snapshot(), { set: null, busy: false, why: null });
  });
});
