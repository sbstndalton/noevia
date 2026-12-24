'use strict';
// How much Novie thinks, set in her message box. The page shows what her door says is set, never what was pressed. A made-up server; no network.
const test = require('node:test');
const assert = require('node:assert/strict');
const { startServer, withDom } = require('./v2-dom-harness.cjs');

let server;
test.before(async () => { server = await startServer(); });
test.after(async () => { await server.close(); });

const MODEL = { now: 'm', name: 'Made-up 35B' };
const thinking = (now, more = {}) => ({ now, list: ['off', 'low', 'high'], holds: 'talk', rereads: true, ...more });
const refuse = (code, status) => new Response(JSON.stringify({ event: 'error', code, retry_after: null }), { status });

async function page({ set = { model: MODEL, thinking: thinking('low') }, choice = 0 } = {}, fn) {
  const w = { set, choice, asked: 0, chosen: [], answer: null };
  const handler = (p, method, body) => {
    if (p === '/api/novie-tab/status') return { unlocked: true, until: new Date(Date.now() + 3e6).toISOString(), novie: 'awake', wakes: null, runs: [], approval: null, waiting: [], doing: null, choice: w.choice };
    if (p.startsWith('/api/novie-tab/history')) return { messages: [], older: null };
    if (p === '/api/novie-tab/choices') { w.asked += 1; return w.set; }
    if (p === '/api/novie-tab/choose') {
      const said = typeof body === 'string' ? JSON.parse(body) : body;
      w.chosen.push(said);
      if (w.answer) return w.answer();
      w.set = { ...w.set, thinking: { ...w.set.thinking, now: said.thinking } };
      w.choice += 1;
      return w.set;
    }
    return undefined;
  };
  await withDom(server, { role: 'admin', hash: '#/agents', handler }, async (d) => {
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
    } finally { clearChatStreams(); }
  });
}
const word = (d) => d.q('.nt-box [data-control="model"] button') ?? d.q('[data-novie-model]');
const words = (d) => [...word(d).querySelectorAll('span')].map((e) => e.textContent).join(' · ') || word(d).textContent;
const openMenu = async (d) => { await d.click(word(d)); await d.waitFor(() => slider(d), { what: 'the menu' }); };
const slider = (d) => d.q('[data-step-slider]');
const press = (d, key) => d.act(async () => { slider(d).dispatchEvent(new d.w.KeyboardEvent('keydown', { key, bubbles: true, cancelable: true })); });

test('what is set stands in the box, and quick steps are one choice', async () => {
  await page({}, async (d, w) => {
    await d.waitFor(() => word(d), { what: 'the word' });
    assert.equal(words(d), 'Made-up 35B · Low');
    await openMenu(d);
    assert.ok(slider(d).closest('[data-model-picker="desktop"]'), 'in the usual model menu, not in the box');
    assert.equal(d.q('[data-model-picker] :is([data-provider-rail], input)'), null, 'nothing to look for with one model');
    assert.equal(slider(d).getAttribute('aria-valuetext'), 'Low');
    assert.match(d.q('.nt-think-note').textContent, /From your next message\. Novie reads this talk again once/, 'said before he chooses');
    await press(d, 'Home'); await press(d, 'End');
    await d.waitFor(() => words(d) === 'Made-up 35B · High', { what: 'High' });
    await d.settle(600);
    assert.deepEqual(w.chosen, [{ thinking: 'high' }]);
  });
});

test('the door has the last word: refused, or another level than he chose', async () => {
  await page({}, async (d, w) => {
    await d.waitFor(() => word(d), { what: 'the word' });
    await openMenu(d);
    w.answer = () => { w.set = { model: MODEL, thinking: thinking('low', { list: ['off', 'low'] }) }; return refuse('not_offered', 409); };
    await press(d, 'End');
    await d.waitFor(() => d.q('.nt-think-note[data-refused]'), { what: 'the refusal' });
    await d.waitFor(() => slider(d).getAttribute('aria-valuemax') === '1', { what: 'the new list' });
    assert.equal(words(d), 'Made-up 35B · Low');
    assert.equal(slider(d).getAttribute('aria-valuetext'), 'Low');
    w.answer = () => ({ model: MODEL, thinking: thinking('low') });
    await press(d, 'Home');
    await d.waitFor(() => w.chosen.length === 2, { what: 'the second choice' });
    await d.settle(100);
    assert.equal(words(d), 'Made-up 35B · Low', 'what is set, not what he pressed');
  });
});

test('a choice from another page arrives with the next look, and nothing is asked twice', async () => {
  await page({}, async (d, w, tab) => {
    await d.waitFor(() => word(d), { what: 'the word' });
    const asked = w.asked;
    await d.act(async () => { await tab.look(); });
    assert.equal(w.asked, asked, 'the number is the same');
    w.set = { model: MODEL, thinking: thinking('off') }; w.choice = 5;
    await d.act(async () => { await tab.look(); });
    await d.waitFor(() => words(d) === 'Made-up 35B · Off', { what: 'Off' });
    assert.equal(w.asked, asked + 1);
  });
});

test('a part her door leaves out is not shown, and an older door is never asked', async () => {
  await page({ set: { model: MODEL, thinking: null } }, async (d) => {
    await d.waitFor(() => word(d), { what: 'the model' });
    assert.equal(words(d), 'Made-up 35B');
    assert.equal(word(d).tagName, 'SPAN', 'a plain word, nothing to press');
    assert.equal(slider(d), null);
  });
  await page({ set: { model: null, thinking: thinking('low') } }, async (d) => {
    await d.waitFor(() => word(d), { what: 'the level' });
    assert.equal(words(d), 'Low');
  });
  await page({ choice: undefined }, async (d, w) => {
    assert.equal(word(d), null);
    assert.equal(w.asked, 0);
    assert.ok(!d.q('.composer').hasAttribute('data-rows'), 'the box is as it was');
  });
});
