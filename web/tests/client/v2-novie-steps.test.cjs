'use strict';
// What she did in an answer that is over (surfaces/NovieSteps.tsx, `stepsOf` in data/novie-tab.ts): nothing is asked before he taps, an older door offers nothing, private time
// has no steps, what a tool said is only ever text, and nothing of it is there after the lock. A made-up server; no network.
const test = require('node:test');
const assert = require('node:assert/strict');
const { startServer, withDom } = require('./v2-dom-harness.cjs');

let server;
test.before(async () => { server = await startServer(); });
test.after(async () => { await server.close(); });

const soon = () => new Date(Date.now() + 300000).toISOString();
const refuse = (code, status = 409) => new Response(JSON.stringify({ event: 'error', code, retry_after: null }), { status });
const tick = async (n = 10) => { for (let i = 0; i < n; i += 1) await new Promise((r) => { setImmediate(r); }); };
const says = (message, who, text, more = {}) => ({ message, at: '2026-12-28T14:00:00Z', who, text, cut: false, pictures: 0, ...more });
const step = (kind, more = {}) => ({ kind, title: 'English title', detail: null, output: null, more: false, failed: false, ...more });
const HOSTILE = '<img src=x onerror="window.__bad=1"><script>window.__bad=1</script>\n[a](https://elsewhere.invalid) **bold** https://elsewhere.invalid\n\u202egnp.exe';

/** The server as the page sees it. `steps[id]` is what she did there: an answer, a Response, or a function that gives one. */
function madeUp(more = {}) {
  const she = { steps: true, messages: [says('m_1', 'him', 'Hello'), says('m_2', 'novie', 'Hi.', { steps: 5 })], did: {}, unlocked: true, ...more }, asked = [];
  let line = null;
  const deps = {
    fetch: async (url) => {
      const p = url.replace('/api/novie-tab', '');
      asked.push(p);
      const ok = (v) => new Response(JSON.stringify(v), { status: 200 });
      if (p === '/status') return ok(she.unlocked ? { unlocked: true, until: soon(), novie: 'awake', wakes: null, runs: [], waiting: [], approval: null, ...(she.steps ? { steps: true } : {}) } : { unlocked: false });
      if (p.startsWith('/history')) return ok({ messages: she.messages, older: null });
      if (p.startsWith('/steps')) {
        const said = she.did[new URLSearchParams(p.split('?')[1]).get('message')] ?? { private: false, list: [] };
        const got = typeof said === 'function' ? await said() : said;
        return got instanceof Response ? got : ok(got);
      }
      if (p === '/send') return new Response(new ReadableStream({ start(c) { line = c; } }), { status: 200 });
      return refuse('not_found');
    },
    touch: async () => ({ id: 'k' }), uuid: (() => { let n = 0; return () => `id-${n += 1}`; })(), tab: () => 't1', now: () => Date.now(), visible: () => true,
    later: () => () => {}, opening: { take: () => false, still: () => false },
  };
  const say = (...events) => { for (const e of events) line.enqueue(new TextEncoder().encode(`data: ${JSON.stringify(e)}\n\n`)); };
  return { she, asked, deps, say, over: () => line.close(), steps: () => asked.filter((p) => p.startsWith('/steps')) };
}
async function page(d, m) {
  const { NovieTab } = await d.ssr('/src/v2/data/novie-tab.ts'), { NovieChat } = await d.ssr('/src/v2/surfaces/NovieChat.tsx');
  const tab = new NovieTab('u1', m.deps);
  await d.mount(d.React.createElement(NovieChat, { tab }));
  await d.waitFor(() => d.q('[data-novie-tab="open"]'), { what: 'her page' });
  await d.act(async () => { await tick(); });
  return tab;
}
const press = (d, el) => d.act(async () => { el.click(); await tick(); });
const lines = (d) => d.qa('.nt-steps-line');

test('nothing is asked before he taps; then every step with its word, its line and how it ended, and a piece only behind a tap of its own', () => withDom(server, {}, async (d) => {
  const m = madeUp({ did: { m_2: { private: false, list: [
    step('terminal', { detail: 'ls made-up', output: 'lemon.txt\nbasil.txt', more: true }), step('memory'), step('browsing', { detail: 'elsewhere.invalid', output: '404', failed: true }), step('tool', { title: 'Juggling' }), step('diary'), step('tool', { title: 'Using a tool', detail: 'juggle' }),
  ] } } });
  await page(d, m);
  assert.deepEqual([lines(d).map((b) => b.textContent.trim()), m.steps()], [['5 steps'], []]);
  const [line] = lines(d);
  assert.equal(line.getAttribute('aria-expanded'), 'false');
  await press(d, line);
  assert.deepEqual([m.steps(), line.textContent.trim(), line.getAttribute('aria-expanded')], [['/steps?message=m_2'], '6 steps', 'true']);
  assert.deepEqual(d.qa('.nt-step-line').map((x) => x.textContent), ['running a command · ls made-up', 'looking into her memory', 'reading a web page · elsewhere.invalid · didn’t work', 'Juggling', 'reading the Diary', 'using a tool · juggle']);
  assert.deepEqual(d.qa('.nt-step').map((x) => !!x.querySelector('button')), [true, false, true, false, false, false], 'where nothing is shown there is nothing to open');
  const out = d.q('.nt-step-out');
  assert.equal(out.hidden, true, 'the piece waits for his tap');
  await press(d, d.q('.nt-step button'));
  assert.deepEqual([out.hidden, out.querySelector('pre').textContent, out.querySelector('p').textContent], [false, 'lemon.txt\nbasil.txt', 'There was more. This is the beginning.']);
  assert.equal(d.qa('.nt-step-out')[1].querySelector('p'), null, 'nothing was cut there');
  // Folded and opened again: it is not asked for twice.
  await press(d, line); assert.equal(d.q('.nt-steps-in').hidden, true); await press(d, line);
  assert.equal(m.steps().length, 1);
}));

test('an older door offers nothing, and nor does an answer of which her door says no number', () => withDom(server, {}, async (d) => {
  const messages = [says('m_1', 'him', 'Hello'), says('m_2', 'novie', 'Let me look.'), says('m_3', 'novie', 'Hi.', { steps: 3 }), says('m_4', 'him', 'And?'), says('m_5', 'novie', 'Nothing.', { steps: 0 }), says('m_6', 'novie', 'Odd.', { steps: 'many' })];
  const old = madeUp({ steps: false, messages });
  await page(d, old);
  assert.deepEqual([lines(d).length, old.steps().length], [0, 0]);
  await d.unmount?.();
  const m = madeUp({ messages });
  await page(d, m);
  const shown = lines(d).filter((b) => b.isConnected);
  assert.deepEqual([shown.map((b) => b.textContent.trim()), shown.map((b) => b.closest('[data-line]').dataset.line), m.steps()], [['3 steps'], ['m_3'], []]);
}));

test('what a tool said is only ever text', () => withDom(server, {}, async (d) => {
  const m = madeUp({ did: { m_2: { private: false, list: [step('juggling', { title: HOSTILE, detail: HOSTILE, output: HOSTILE })] } } });
  await page(d, m);
  await press(d, lines(d)[0]);
  await press(d, d.q('.nt-step button'));
  const all = d.q('.nt-steps');
  assert.equal(all.querySelectorAll('a, img, script, strong, b').length, 0);
  assert.equal(d.w.__bad, undefined);
  assert.ok(all.querySelector('pre').textContent.startsWith('<img src=x onerror="window.__bad=1"><script>'));
  assert.ok(!all.textContent.includes('\u202e'), 'a sign that turns the line is shown as what it is');
}));

test('private time has no steps, also when a door says some; an answer without any says so; what can not be had says why', () => withDom(server, {}, async (d) => {
  let broken = true;
  const m = madeUp({ messages: ['a', 'b', 'c', 'd'].map((x) => says(`m_${x}`, 'novie', x, { steps: 2 })), did: {
    m_a: { private: true, list: [step('terminal', { output: 'SECRETLY' })] }, m_c: () => refuse('not_found'),
    m_d: () => { if (broken) throw new TypeError('Failed to fetch'); return { private: false, list: [step('reading')] }; },
  } });
  await page(d, m);
  for (const b of lines(d)) await press(d, b);
  const said = () => d.qa('.nt-steps-said').map((x) => x.textContent);
  assert.deepEqual(said(), ['Private time. There are no steps to show.', 'No steps: she just answered.', 'This answer isn’t there any more.', 'The steps couldn’t be fetched.']);
  assert.ok(!d.q('.nt').textContent.includes('SECRETLY'));
  broken = false;
  await press(d, d.q('[data-novie-steps-again]'));
  assert.deepEqual([said()[3], lines(d)[3].textContent.trim()], ['', '1 step']);
}));

test('an answer that has just come: the number she said, and the steps of that answer, not of one with the same words', () => withDom(server, {}, async (d) => {
  const m = madeUp({ messages: [], did: { m_2: { private: false, list: [step('reading', { detail: 'first' })] }, m_4: { private: false, list: [step('writing', { detail: 'second' }), step('memory')] } } });
  const tab = await page(d, m);
  for (const steps of [1, 2, 0]) {
    let sent;
    await d.act(async () => { tab.type('Go on'); sent = tab.send(); await tick(); });
    await d.act(async () => { m.say({ event: 'accepted', run: `r_${steps}` }, { event: 'reply', run: `r_${steps}`, result: 'completed', code: null, text: steps ? 'Done.' : 'No.', cut: false, pictures: 0, steps, seconds: 1 }, { event: 'end' }); m.over(); await sent; await tick(); });
  }
  assert.deepEqual(lines(d).map((b) => b.textContent.trim()), ['1 step', '2 steps'], 'none, no line');
  m.she.messages = [says('m_1', 'him', 'Go on'), says('m_2', 'novie', 'Done.', { steps: 1 }), says('m_3', 'him', 'Go on'), says('m_9', 'novie', 'Done.'), says('m_4', 'novie', 'Done.', { steps: 2 }), says('m_5', 'him', 'Go on'), says('m_6', 'novie', 'No.')];
  await press(d, lines(d)[0]);
  await press(d, lines(d)[1]);
  assert.deepEqual(m.steps(), ['/steps?message=m_2', '/steps?message=m_4']);
}));

test('after the lock nothing of it is on the page, and an answer that comes later brings nothing back', () => withDom(server, {}, async (d) => {
  let go;
  const m = madeUp({ messages: ['a', 'b', 'c'].map((x) => says(`m_${x}`, 'novie', x, { steps: 2 })), did: {
    m_a: { private: false, list: [step('terminal', { output: 'WORDS' })] }, m_b: () => new Promise((r) => { go = () => r({ private: false, list: [step('terminal', { output: 'WORDS' })] }); }), m_c: () => refuse('locked', 423),
  } });
  const tab = await page(d, m);
  await press(d, lines(d)[0]);
  assert.ok(d.q('.nt').textContent.includes('WORDS'));
  await press(d, lines(d)[1]);
  const late = tab.stepsOf('m_b'), first = go;
  await press(d, lines(d)[2]); // her door says that the unlock is over
  assert.equal(tab.snapshot().at, 'locked');
  assert.ok(!d.w.document.body.textContent.includes('WORDS'));
  await d.act(async () => { first?.(); go(); await tick(); });
  assert.equal(await late, 'lost');
  assert.ok(!d.w.document.body.textContent.includes('WORDS'));
}));
