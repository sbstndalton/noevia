'use strict';
// "Novie may ask bigger models" (Settings > Accounts & AI): the row and the page, against a made-up server with exactly the agreed shapes (qa/novie-asks-stub.cjs).
const test = require('node:test');
const assert = require('node:assert/strict');
const path = require('node:path');
const { withDom } = require('./v2-dom-harness.cjs');
const { asksServer, asked, provider, MODELS } = require('../../qa/novie-asks-stub.cjs');

let server;
test.before(async () => {
  const { createServer } = require('./vite-ssr-server.cjs');
  const fake = path.join(__dirname, 'fakes', 'xterm.js');
  server = await createServer({
    configFile: false, root: path.join(__dirname, '..', '..'), server: { middlewareMode: true }, appType: 'custom', plugins: [(await import('@vitejs/plugin-react')).default()],
    resolve: { alias: [{ find: /^@xterm\/xterm\/css\/xterm\.css$/, replacement: path.join(__dirname, 'fakes', 'empty.css') }, { find: /^@xterm\/xterm$/, replacement: fake }, { find: /^@xterm\/addon-fit$/, replacement: fake }] },
  });
});
test.after(async () => { await server.close(); });

const reply = (r) => new Response(r.body === null ? null : JSON.stringify(r.body), { status: r.status, headers: { 'content-type': 'application/json' } });
const handlerOf = (s) => (rel, method, body) => {
  const r = s.routes(rel, method, body);
  if (r) return reply(r);
  if (rel === '/api/features') return { flags: { aiPane: true, aiProviders: true, cliSignIn: true } };
  if (rel === '/api/cli-providers' || rel === '/api/providers') return { providers: [] };
  return undefined;
};
const PAGE = '#/settings/providers#novie-asks';
/** The whole Settings page at an address, so that the row, the address and the way back are the real ones. */
async function settings(s, { hash = PAGE, role = 'admin', language, until = '[data-novie-asks]' } = {}, fn) {
  await withDom(server, { role, hash, language, handler: handlerOf(s) }, async (d) => {
    (await d.ssr('/src/shared/request-cache.ts')).clearRequestCache();
    const { SettingsPage } = await d.ssr('/src/v2/shell/SettingsPage.tsx');
    const { useTheme } = await d.ssr('/src/v2/shell/theme.ts');
    const { useLayout } = await d.ssr('/src/v2/shell/layout.ts');
    const { WorkspaceProvider } = await d.ssr('/src/v2/data/workspace.tsx');
    const Host = () => d.React.createElement(SettingsPage, { themeState: useTheme(), layoutState: useLayout(), onResetUi() {} });
    await d.mount(d.React.createElement(WorkspaceProvider, null, d.React.createElement(Host)));
    if (until) await d.waitFor(() => d.q(until), { what: until });
    await d.settle(80);
    await fn(d);
  });
}
const row = (d, id) => d.q(`[data-ask-provider="${id}"]`);
const sw = (d, id) => row(d, id).querySelector('[role="switch"]');
const words = (el) => (el?.textContent ?? '').replace(/\s+/g, ' ').trim();
const sent = (s, method, end) => s.calls.filter((c) => c.method === method && c.rel.endsWith(end)).map((c) => c.body);
const type = async (d, id, value) => {
  const box = d.q(`[data-ask-limit="${id}"] input`);
  await d.setValue(box, value);
  await d.act(async () => { box.dispatchEvent(new d.w.KeyboardEvent('keydown', { key: 'Enter', bubbles: true, cancelable: true })); });
  await d.settle(80);
};
const press = async (d, el) => { assert.ok(el, 'the button is there'); await d.click(el); await d.settle(80); };

test('without the server nothing of it shows: no row, no page, only the accounts', async () => {
  for (const hash of ['#/settings/providers', PAGE]) {
    await settings(asksServer({ off: true }), { hash, until: '[data-providers-models]' }, async (d) => {
      await d.settle(150);
      assert.equal(d.q('[data-novie-asks-row]'), null); assert.equal(d.q('[data-novie-asks]'), null);
      assert.doesNotMatch(d.text(), /bigger models/);
    });
  }
});

test('an answer that is not the agreed shape offers nothing, and a member is never asked for', async () => {
  const odd = asksServer({ refuse: { state: { status: 200, body: { ok: true } } } });
  odd.routes = ((had) => (rel, ...r) => (rel === '/api/novie-door/ask' ? { status: 200, body: { ok: true } } : had(rel, ...r)))(odd.routes);
  await settings(odd, { hash: '#/settings/providers', until: '[data-providers-models]' }, async (d) => { await d.settle(150); assert.equal(d.q('[data-novie-asks-row]'), null); });
  const s = asksServer();
  await settings(s, { role: 'member', until: '[data-providers-models]' }, async (d) => {
    await d.settle(150);
    assert.equal(d.q('[data-novie-asks]'), null); assert.equal(d.q('[data-novie-asks-row]'), null); assert.deepEqual(s.calls, []);
  });
});

test('the row says Off, opens the page at its own address, and the way back leads to the accounts', async () => {
  await settings(asksServer(), { hash: '#/settings/providers', until: '[data-novie-asks-row]' }, async (d) => {
    assert.equal(words(d.q('[data-novie-asks-value]')), 'Off');
    await press(d, d.q('[data-novie-asks-row]'));
    await d.waitFor(() => d.q('[data-novie-asks]'), { what: 'the page' });
    assert.equal(d.w.location.hash, PAGE); assert.equal(words(d.q('h1')), 'Novie may ask bigger models'); assert.equal(d.q('[data-providers-models]'), null);
    await press(d, d.q('[data-novie-asks-back]'));
    await d.waitFor(() => d.q('[data-providers-models]'), { what: 'the accounts' });
    assert.equal(d.w.location.hash, '#/settings/providers');
  });
  const s = asksServer(); s.providers[0].on = true; s.providers[2].on = true;
  await settings(s, { hash: '#/settings/providers', until: '[data-novie-asks-row]' }, async (d) => assert.equal(words(d.q('[data-novie-asks-value]')), 'Synth One and Synth Three'));
});

test('three switches, off at first; before one goes on it says what goes out, to whom and what it costs, and nothing is sent until his yes', async () => {
  const s = asksServer();
  await settings(s, {}, async (d) => {
    assert.deepEqual(d.qa('[data-ask-provider] [role="switch"]').map((x) => x.getAttribute('aria-checked')), ['false', 'false', 'false']);
    assert.equal(words(row(d, 'claude').querySelector('[data-ask-line]')), 'Uses your subscription');
    await press(d, sw(d, 'claude'));
    assert.equal(words(d.q('[data-sure="on"] p')), 'Only the question she writes goes to Synth One, and never from a chat in which she has read your Diary. It uses your subscription.');
    assert.deepEqual(sent(s, 'POST', '/ask'), []); assert.equal(sw(d, 'claude').getAttribute('aria-checked'), 'false');
    await press(d, d.q('[data-sure-no]'));
    assert.equal(d.q('[data-sure]'), null); assert.deepEqual(sent(s, 'POST', '/ask'), []);
    await press(d, sw(d, 'claude')); await press(d, d.q('[data-sure-yes]'));
    assert.deepEqual(sent(s, 'POST', '/ask'), [{ provider: 'claude', on: true }]);
    assert.equal(sw(d, 'claude').getAttribute('aria-checked'), 'true'); assert.equal(d.q('[data-sure]'), null);
    // Off goes at once.
    await press(d, sw(d, 'claude'));
    assert.deepEqual(sent(s, 'POST', '/ask').at(-1), { provider: 'claude', on: false }); assert.equal(sw(d, 'claude').getAttribute('aria-checked'), 'false');
  });
});

test('a yes works only after the whole question was in view, everywhere on the page; Cancel always works', async () => {
  const s = asksServer({ asks: [asked()] });
  await settings(s, {}, async (d) => {
    const before = globalThis.IntersectionObserver;
    const watching = new Set();
    globalThis.IntersectionObserver = class { constructor(cb) { this.cb = cb; } observe(el) { this.el = el; watching.add(this); } unobserve() {} disconnect() { watching.delete(this); } };
    const look = (yes, only = '*') => d.act(async () => { for (const o of [...watching]) if (o.el.matches(only)) o.cb([{ isIntersecting: yes, target: o.el }]); });
    try {
      await d.waitFor(() => d.q('[data-asked]'), { what: 'the list' });
      await press(d, d.q('[data-asked] [aria-expanded]'));
      for (const open of [() => sw(d, 'claude'), () => d.q('[data-asked-delete]'), () => d.q('[data-asked-delete-all]')]) {
        await press(d, open());
        const yes = () => d.q('[data-sure-yes]');
        assert.equal(d.w.document.activeElement, d.q('[data-sure]'), 'the question has the focus'); assert.equal(yes().disabled, true, 'nobody has looked yet');
        await look(false); assert.equal(yes().disabled, true); assert.equal(yes().getAttribute('aria-describedby'), d.q('[data-question-more]').id);
        await look(true, '[data-request-end]'); assert.equal(yes().disabled, true, 'its end alone');
        assert.equal(d.q('[data-sure-no]').disabled, false);
        await look(true); assert.equal(yes().disabled, false); assert.equal(d.q('[data-question-more]'), null);
        await press(d, d.q('[data-sure-no]')); assert.equal(d.q('[data-sure]'), null);
      }
      assert.deepEqual(s.calls.filter((c) => c.method !== 'GET'), []);
    } finally { globalThis.IntersectionObserver = before; }
  });
});

test('taken away while the page is open: the page goes, and the accounts are back', async () => {
  const s = asksServer();
  await settings(s, {}, async (d) => {
    s.off = true;
    const { loadAsk } = await d.ssr('/src/v2/data/novie-asks.ts');
    await d.act(async () => { await loadAsk(); });
    await d.waitFor(() => d.q('[data-providers-models]'), { what: 'the accounts' }); assert.equal(d.q('[data-novie-asks]'), null); assert.equal(d.q('[data-novie-asks-row]'), null);
  });
  // A server that only fails for a moment takes nothing away, and it is said.
  const t = asksServer();
  await settings(t, {}, async (d) => {
    t.refuse.state = { status: 503, body: { error: 'unavailable' } };
    const { loadAsk } = await d.ssr('/src/v2/data/novie-asks.ts');
    await d.act(async () => { await loadAsk(); }); await d.settle(50);
    assert.ok(d.q('[data-asks-stale]')); assert.equal(d.qa('[data-ask-provider]').length, 3);
  });
});

test('a change that is not saved leaves the old state and says so', async () => {
  const s = asksServer({ refuse: { change: { status: 503, body: { error: 'unavailable' } } } });
  await settings(s, {}, async (d) => {
    await press(d, sw(d, 'claude')); await press(d, d.q('[data-sure-yes]'));
    assert.equal(sw(d, 'claude').getAttribute('aria-checked'), 'false'); assert.match(words(row(d, 'claude')), /That wasn’t saved\. Everything is as it was\./);
    s.refuse.change = { status: 409, body: { error: 'no_limit' } };
    await press(d, d.q('[data-sure-yes]'));
    assert.match(words(row(d, 'claude').querySelector('[role="alert"]')), /Needs a limit for the month first/);
  });
});

test('every state in its own words; what stands in the way keeps the switch off, an unknown one is never shown raw', async () => {
  const at = Math.floor(Date.now() / 1000) - 60;
  const CASES = [
    [{ state: 'not_signed_in' }, /You aren’t signed in to Synth One\./, false], [{ state: 'wrong_version' }, /isn’t the version that was checked/, false], [{ state: 'unavailable' }, /Can’t be used right now\./, false],
    [{ state: 'made_of_cheese' }, /Can’t be used right now\./, false], [{ state: 'no_key', way: 'key' }, /Needs a key first\./, false], [{ state: 'no_limit', way: 'key' }, /Needs a limit for the month first\./, false],
    [{ state: 'ready', way: 'key', hasKey: true, model: 'synth-large', models: MODELS }, /Needs a limit for the month first\./, false],
    [{ state: 'paused', until: at + 7200 }, /Taking a break until .+: the limit at Synth One is close or reached\./, true],
    [{ state: 'switched_off', why: 'refused', at }, /Synth One refused a question, so this was switched off\. \(.+\)/, true], [{ state: 'switched_off', why: 'signed_out', at }, /You were signed out of Synth One/, true],
    [{ state: 'switched_off', why: 'failures', at }, /Several questions to Synth One failed in a row/, true], [{ state: 'switched_off', why: 'cheese', at }, /The server switched this off\./, true],
  ];
  for (const [over, says, may] of CASES) {
    await settings(asksServer({ providers: [provider(over)] }), {}, async (d) => {
      assert.match(words(row(d, 'claude').querySelector('[data-ask-stands]')), says);
      assert.equal(sw(d, 'claude').disabled, !may, `${over.state}: ${may ? 'may be switched on' : 'stays off'}`);
      assert.doesNotMatch(d.text(), /cheese|_/);
    });
  }
  // One that is on can always be switched off.
  await settings(asksServer({ providers: [provider({ on: true, state: 'unavailable' })] }), {}, async (d) => assert.equal(sw(d, 'claude').disabled, false));
});

test('a paid key: chosen by hand, the key goes out once and is never shown, a limit first, then the amount', async () => {
  const s = asksServer({ providers: [provider({ way: 'key', models: MODELS, state: 'no_key' })], used: { hour: 1, day: 4, monthCents: 37, reservedCents: 24, resets: { hour: null, day: null, month: Date.UTC(2027, 0, 1, 17) / 1000 } } });
  await settings(s, {}, async (d) => {
    const more = row(d, 'claude').querySelector('[data-ask-more]');
    assert.equal(more.getAttribute('aria-expanded'), 'false'); await press(d, more); assert.equal(more.getAttribute('aria-expanded'), 'true');
    const box = row(d, 'claude').querySelector('[data-ask-key="none"] input');
    await d.setValue(box, ' made-up-key-1 ');
    await d.act(async () => { box.closest('form').dispatchEvent(new d.w.Event('submit', { bubbles: true, cancelable: true })); }); await d.settle(80);
    assert.deepEqual(sent(s, 'PUT', '/ask/key'), [{ provider: 'claude', key: 'made-up-key-1' }]);
    assert.ok(row(d, 'claude').querySelector('[data-ask-key="kept"]')); assert.doesNotMatch(d.w.document.body.innerHTML, /made-up-key-1/);
    assert.match(words(d.q('[data-ask-limit="month"]')), /No limit set, so no paid key is used\./); assert.equal(sw(d, 'claude').disabled, true);
    await type(d, 'month', '5,00');
    assert.deepEqual(sent(s, 'POST', '/ask').at(-1), { limits: { hour: 6, day: 20, monthCents: 500 } });
    assert.equal(words(row(d, 'claude').querySelector('[data-ask-line]')), 'Costs money: $0.37 of $5.00 this month');
    assert.match(words(d.q('[data-ask-limit="month"]')), /\$0\.37 spent\. Up to \$0\.24 more for the question that is running\. Starts over on 1 Jan\./);
    // Without a model nothing can be asked.
    assert.match(words(row(d, 'claude')), /Choose a model first\./); assert.equal(sw(d, 'claude').disabled, true);
  });
  const t = asksServer({ limits: { hour: 6, day: 20, monthCents: 500 }, providers: [provider({ way: 'key', models: MODELS, model: 'synth-large', hasKey: true }), provider({ id: 'gemini', name: 'Synth Three', way: 'key', on: true, models: MODELS, model: 'synth-small', hasKey: true })] });
  await settings(t, {}, async (d) => {
    await press(d, row(d, 'claude').querySelector('[data-ask-more]'));
    assert.match(words(row(d, 'claude').querySelector('[data-ask-price]')), /^\$4\.00 per million tokens .+, \$20\.00 per million that come back\. Price from 24 Dec 2026\.$/);
    assert.match(words(row(d, 'claude').querySelector('[data-ask-line]')), /all paid keys together$/);
    await press(d, sw(d, 'claude'));
    assert.match(words(d.q('[data-sure="on"] p')), /It costs money: Noevia stops at \$5\.00 a month for all paid keys together\.$/);
    await press(d, d.q('[data-sure-no]'));
    // Taking the limit away switches the paid keys off: he is told which, first.
    await type(d, 'month', '');
    assert.match(words(d.q('[data-sure="limit"] p')), /This switches off Synth Three\./); assert.deepEqual(sent(t, 'POST', '/ask'), []);
    await press(d, d.q('[data-sure-yes]'));
    assert.deepEqual(sent(t, 'POST', '/ask'), [{ limits: { hour: 6, day: 20, monthCents: null } }]); assert.equal(sw(d, 'gemini').getAttribute('aria-checked'), 'false');
    await press(d, row(d, 'claude').querySelector('[data-ask-key-remove]')); await press(d, d.q('[data-sure="key"] [data-sure-yes]'));
    assert.equal(t.calls.at(-2).rel, '/api/novie-door/ask/key?provider=claude'); assert.equal(t.calls.at(-2).method, 'DELETE'); assert.ok(row(d, 'claude').querySelector('[data-ask-key="none"]'));
  });
});

test('limits: only numbers that can be, sent with the two others, and a full one says when it goes on', async () => {
  const s = asksServer({ used: { hour: 6, day: 7, monthCents: 0, reservedCents: 0, resets: { hour: Math.floor(Date.now() / 1000) + 5, day: null, month: null } } });
  await settings(s, {}, async (d) => {
    assert.match(words(d.q('[data-ask-limit="hour"] [data-ask-used]')), /^6 of 6 asked, again at .+/); assert.equal(words(d.q('[data-ask-limit="day"] [data-ask-used]')), '7 of 20 asked');
    for (const [id, wrong] of [['hour', '21'], ['hour', '0'], ['day', '61'], ['day', 'many'], ['month', '0'], ['month', '5.001']]) { await type(d, id, wrong); assert.ok(d.q(`[data-ask-limit="${id}"] [role="alert"]`), `${id} ${wrong} is refused here`); }
    assert.deepEqual(sent(s, 'POST', '/ask'), []);
    await type(d, 'hour', '12');
    assert.deepEqual(sent(s, 'POST', '/ask'), [{ limits: { hour: 12, day: 20, monthCents: null } }]);
  });
  await settings(asksServer({ providers: [provider({ ways: ['signin'] })] }), {}, async (d) => assert.equal(d.q('[data-ask-limit="month"]'), null, 'no line for money where nothing can cost any'));
});

test('the list: each end in its own words, long ones whole when opened, a running one can be stopped', async () => {
  const long = `${'A long answer. '.repeat(200)}THE END`;
  const s = asksServer({ asks: [
    asked({ state: 'running', answer: null, seconds: null }), asked({ answer: long }), asked({ provider: 'gemini', model: 'synth-small', way: 'key', cents: 4 }), asked({ model: null }),
    ...['gave_way', 'paused', 'refused', 'failed', 'too_long', 'stopped', 'made_of_cheese'].map((state) => asked({ state, answer: null })),
  ] });
  await settings(s, {}, async (d) => {
    await d.waitFor(() => d.q('[data-asked]'), { what: 'the list' });
    const at = (i) => d.q(`[data-asked="${s.asks[i].id}"]`);
    assert.deepEqual(d.qa('[data-asked-ended]').map(words), ['Waiting for Synth One…', 'Stopped, because you needed the model yourself.', 'No answer: the limit at Synth One was reached.', 'Synth One refused.', 'No answer came.', 'Stopped, because it took too long.', 'Stopped before it was finished.', 'Ended without a full answer.']);
    assert.match(words(at(2).querySelector('[data-asked-facts]')), /^synth-small · .+ · 9 s · \$0\.04$/); assert.match(words(at(3).querySelector('[data-asked-facts]')), /^Synth One, its standard model · /);
    assert.doesNotMatch(d.text(), /cheese/); assert.equal(at(1).querySelector('[data-asked-answer]').closest('[hidden]') !== null, true, 'closed at first');
    await press(d, at(1).querySelector('[aria-expanded]')); await d.waitFor(() => /THE END/.test(at(1).textContent), { what: 'the whole answer' });
    assert.equal(d.qa('[data-asked-stop]').length, 1);
    await press(d, at(0).querySelector('[data-asked-stop]'));
    assert.equal(s.calls.some((c) => c.method === 'POST' && c.rel === `/api/novie-door/asks/${s.asks[0].id}/stop`), true);
    await d.waitFor(() => at(0).dataset.askedState === 'stopped', { what: 'stopped' }); assert.equal(d.q('[data-asked-stop]'), null);
  });
});

test('an answer is foreign text: shown letter by letter, nothing in it is drawn', async () => {
  const s = asksServer({ asks: [asked({ answer: '<img src=x onerror=alert(1)> [here](javascript:1) **bold**' })] });
  await settings(s, {}, async (d) => {
    await d.waitFor(() => d.q('[data-asked]'), { what: 'the list' }); await press(d, d.q('[data-asked] [aria-expanded]'));
    assert.equal(d.q('[data-asked-answer]').textContent, '<img src=x onerror=alert(1)> [here](javascript:1) **bold**'); assert.equal(d.q('[data-novie-asks] img, [data-novie-asks] a'), null);
  });
});

test('deleting: one, then all, each after his yes, which says that they still count; the way further back', async () => {
  const s = asksServer({ asks: Array.from({ length: 60 }, (_, i) => asked({ question: `Question number ${i}` })) });
  await settings(s, {}, async (d) => {
    await d.waitFor(() => d.qa('[data-asked]').length === 50, { what: 'the first fifty' });
    await press(d, d.q('[data-asked-older]')); assert.equal(d.qa('[data-asked]').length, 60); assert.equal(d.q('[data-asked-older]'), null);
    const first = s.asks[0].id;
    await press(d, d.q('[data-asked] [aria-expanded]')); await press(d, d.q('[data-asked-delete]'));
    assert.match(words(d.q('[data-sure="one"] p')), /still counts towards the limits and the costs/); assert.equal(s.asks.length, 60);
    await press(d, d.q('[data-sure-yes]')); await d.settle(100);
    assert.equal(d.q(`[data-asked="${first}"]`), null); assert.equal(d.qa('[data-asked]').length, 59, 'what was loaded further back stays');
    await press(d, d.q('[data-asked-delete-all]')); assert.equal(s.asks.length, 59); assert.match(words(d.q('[data-sure="all"] p')), /still count towards/);
    s.refuse.all = { status: 503, body: { error: 'unavailable' } };
    await press(d, d.q('[data-sure-yes]')); assert.equal(d.qa('[data-asked]').length, 59); assert.match(d.text(), /That didn’t work\. Try again\./);
    await press(d, d.q('[data-asked-delete-all]')); await press(d, d.q('[data-sure-yes]'));
    assert.equal(words(d.q('[data-asked-none]')), 'Nothing yet.'); assert.equal(d.q('[data-asked-delete-all]'), null);
  });
});

test('questions that were never sent are said beside an empty list, with the last reason; an unknown reason is left out', async () => {
  const at = Math.floor(Date.now() / 1000);
  await settings(asksServer({ refusedToday: { count: 3, last: 'ask_diary', at } }), {}, async (d) => { await d.waitFor(() => d.q('[data-asked-none]'), { what: 'the empty list' }); assert.match(words(d.q('[data-asked-refused]')), /^3 questions weren’t sent today\. The last one \(.+\): She may have read your Diary in that chat\.$/); });
  await settings(asksServer({ refusedToday: { count: 1, last: 'ask_cheese', at } }), {}, async (d) => { await d.waitFor(() => d.q('[data-asked-refused]'), { what: 'the sentence' }); assert.equal(words(d.q('[data-asked-refused]')), '1 question wasn’t sent today.'); });
  await settings(asksServer(), {}, async (d) => { await d.waitFor(() => d.q('[data-asked-none]'), { what: 'the empty list' }); assert.equal(d.q('[data-asked-refused]'), null); });
});

test('a list that does not come is said, with a way to ask again', async () => {
  const s = asksServer({ asks: [asked()], refuse: { list: { status: 503, body: { error: 'unavailable' } } } });
  await settings(s, {}, async (d) => {
    await d.waitFor(() => /The list can’t be loaded right now\./.test(d.text()), { what: 'the sentence' }); assert.equal(d.q('[data-asked-none]'), null);
    await press(d, d.byText('button', 'Try again')); assert.equal(d.qa('[data-asked]').length, 1);
  });
});

test('the addresses: a phone keeps it under the accounts, a computer under Providers', async () => {
  const { resolveSettingsPage, resolveSettingsRoute } = await server.ssrLoadModule('/src/v2/lib/settings-search.ts');
  assert.deepEqual(resolveSettingsPage('providers', true, 'novie-asks'), { page: 'Providers', sectionId: null, canonical: null });
  assert.equal(resolveSettingsPage('accounts-ai', true, 'novie-asks').canonical, '#/settings/providers#novie-asks');
  assert.deepEqual(resolveSettingsRoute('accounts-ai', true, 'novie-asks'), { groupId: 'accounts-ai', sectionId: 'novie-asks', redirected: false });
  assert.deepEqual(resolveSettingsRoute('providers', true, 'novie-asks'), { groupId: 'accounts-ai', sectionId: 'novie-asks', redirected: true });
});

test('dollars as he writes them', async () => {
  const { centsFrom } = await server.ssrLoadModule('/src/v2/surfaces/NovieAsks.tsx');
  assert.deepEqual(['', '5', '5.5', '5,05', '0.01', '0', '-1', '5.005', '1.000,00', 'five'].map(centsFrom), [null, 500, 550, 505, 1, undefined, undefined, undefined, undefined, undefined]);
});
