'use strict';
// A password for Novie's page (src/v2/data/novie-password.ts, surfaces/NoviePassword.tsx): the second way in, first only where the browser has no passkeys; what is said of a
// wrong one and for how long; where the typed words are and when they are gone; that only a passkey sets it; and that what is open is what her door says. Made-up server and words.
const test = require('node:test');
const assert = require('node:assert/strict');
const { startServer, withDom: plainDom } = require('./v2-dom-harness.cjs');

/** jsdom tells the time of a press in whole milliseconds, so one made right after its button was drawn can seem older than the button, and then it doesn't count (lib/answer-guard.ts).
 *  Nobody presses that fast: so a button that has to stand still first gets a moment. */
const withDom = (served, opts, body) => plainDom(served, opts, (d) => body({ ...d, click: async (el) => { if (el?.hasAttribute('data-armed')) await d.settle(10); await d.click(el); } }));

let server;
test.before(async () => { server = await startServer(); });
test.after(async () => { await server.close(); });

const WORD = 'green kettles sing';
const soon = (ms = 4 * 3600000) => new Date(Date.now() + ms).toISOString();
const HAND = { ask: null, name: null, at: null, noted: true };
const session = (id, more = {}) => ({ session: id, with: 'password', here: false, opened: soon(-60000), last: soon(0), until: soon(), name: 'Firefox, Windows', from: 'internet DE', new: false, ...more });
const MINE = session('s_me', { with: 'passkey', here: true, name: null, from: null });
const refuse = (code, more = {}, status = 409) => new Response(JSON.stringify({ event: 'error', code, retry_after: null, ...more }), { status });
const tick = async (n = 10) => { for (let i = 0; i < n; i += 1) await new Promise((r) => { setImmediate(r); }); };

/** The server as the page sees it. `says['/password open']` answers that step instead of the good answer. */
function madeUp({ unlocked = true, how = 'passkey', set = false, list = [{ ...MINE, with: how }], ...more } = {}) {
  const she = { unlocked, how, set, list, session: 's_me', signins: 0, keys: { most: 8, asking: null, list: [HAND] }, runs: [], ...more }, says = {}, asked = [], touches = [];
  let clock = 0;
  const drop = (id) => { she.list = she.list.filter((s) => s.session !== id); };
  const answers = {
    '/password can': () => ({ can: she.set !== null }), '/password does': () => ({ does: she.does ?? null }),
    '/password open': () => { she.unlocked = true; she.how = 'password'; return { until: soon(), with: 'password' }; },
    '/password set': () => { she.set = true; she.list = she.list.filter((s) => s.with === 'passkey'); return { set: true }; },
    '/password remove': () => { she.set = false; return { set: false }; },
    '/sessions list': () => ({ list: she.list }), '/sessions seen': (b) => { she.list = she.list.map((s) => (b.sessions && !b.sessions.includes(s.session) ? s : { ...s, new: false })); return { list: she.list }; },
    '/sessions close': (b) => { drop(b.session); return { list: she.list }; }, '/sessions not_me': (b) => { drop(b.session); she.set = false; return { list: she.list }; },
    '/sessions close_all': () => { she.list = []; she.unlocked = false; return { list: [] }; },
  };
  const deps = {
    fetch: async (url, init = {}) => {
      const p = url.replace('/api/novie-tab', ''), body = init.body ? JSON.parse(init.body) : undefined, step = `${p}${body?.step ? ` ${body.step}` : ''}`;
      asked.push({ p, url, body, headers: init.headers });
      if (she.down) throw new TypeError('Failed to fetch');
      const ok = (v) => (v instanceof Response ? v : new Response(JSON.stringify(v), { status: 200 }));
      if (says[step]) return ok(await says[step](body));
      if (p === '/status') return ok(she.unlocked ? { unlocked: true, until: she.until ?? soon(), novie: 'awake', wakes: null, runs: she.runs, waiting: [], approval: she.approval ?? null, keys: she.keys, ...(she.set === null ? {} : { password: { set: she.set, ...(she.does ? { does: she.does } : {}), ...(she.names ? { seen_names: true } : {}), ...('ever' in she ? { opened: she.ever } : {}) }, with: she.how, session: she.session, signins: she.signins }), ...('tap' in she ? { once_touch: she.tap } : {}) } : { unlocked: false });
      if (p.startsWith('/history')) return ok({ messages: [], older: null });
      if (p === '/unlock') { if (body.step === 'begin') return ok({ challenge_id: 'c_0', options: {} }); she.unlocked = true; she.how = 'passkey'; return ok({ until: soon() }); }
      if (step === '/key can') return ok({ can: true });
      const got = answers[step] ? answers[step](body) : null;
      // A door that keeps the openings says them with every answer, as they are then.
      return !got ? refuse('not_found') : ok(p === '/sessions' && she.openings ? { ...got, openings: she.openings, openings_dropped: she.dropped ?? 0 } : got);
    },
    touch: async (options) => { touches.push(options); if (she.noTouch) throw Object.assign(new Error('no'), { name: she.noTouch }); return { id: 'k' }; },
    make: async () => { throw new Error('no'); },
    uuid: () => 'id', tab: () => 't1', now: () => Date.now() + clock, visible: () => true, later: () => () => {}, opening: { take: () => false, still: () => false },
  };
  const steps = (name) => asked.filter((a) => `${a.p} ${a.body?.step}`.startsWith(name)).map((a) => a.body);
  return { she, says, answers, asked, touches, deps, steps, later: (ms) => { clock += ms; } };
}
async function page(d, m, { passkeys = true } = {}) {
  if (passkeys) d.w.PublicKeyCredential = function PublicKeyCredential() {}; else delete d.w.PublicKeyCredential;
  const { NovieTab } = await d.ssr('/src/v2/data/novie-tab.ts'), { NovieChat } = await d.ssr('/src/v2/surfaces/NovieChat.tsx');
  const tab = new NovieTab('u1', m.deps);
  await d.mount(d.React.createElement(NovieChat, { tab }));
  await d.waitFor(() => d.q(`[data-novie-tab="${m.she.unlocked ? 'open' : 'locked'}"]`), { what: 'her page' });
  return tab;
}
const submit = (d, form) => d.act(async () => { d.q(form).dispatchEvent(new d.w.Event('submit', { bubbles: true, cancelable: true })); });
const box = (d, which = 'open') => d.q(`[data-novie-word="${which}"]`);
/** Whether the word stands anywhere on the page, in what is drawn from, or in the browser's stores. */
const anywhere = (d, tab, word) => [d.w.document.documentElement.outerHTML, JSON.stringify(tab.password.snapshot()), JSON.stringify(tab.snapshot()), JSON.stringify({ ...d.w.localStorage }), JSON.stringify({ ...d.w.sessionStorage }), d.w.location.href, ...d.qa('input').map((i) => i.value), ...['open', 'first', 'second'].map((b) => tab.password.typed(b))].some((x) => x.includes(word));
async function form(d, m, opts) {
  const tab = await page(d, m, opts);
  await d.click(await d.waitFor(() => d.q('[data-novie-password]'), { what: 'the second way' }));
  await d.waitFor(() => box(d), { what: 'the box' });
  return tab;
}
async function panel(d, m, opts) {
  const tab = await page(d, m, opts);
  await d.act(async () => { tab.keys.show(); });
  await d.waitFor(() => d.q('[data-novie-keys]'), { what: 'the list' });
  await d.settle(20);
  return tab;
}

test('the passkey stays first, the password is one press away, and it opens her', () => withDom(server, {}, async (d) => {
  const m = madeUp({ unlocked: false, set: true }), tab = await page(d, m);
  const second = await d.waitFor(() => d.q('[data-novie-password]'), { what: 'the second way' }), passkey = d.q('[data-novie-unlock]');
  assert.ok(passkey.compareDocumentPosition(second) & 4, 'the passkey stands first');
  assert.equal(!!box(d), false, 'no box before he asks for it');
  await d.click(second);
  assert.ok(d.q('[data-novie-unlock]'), 'the passkey stays');
  const el = box(d), its = d.q('[data-novie-password-form]');
  assert.equal(d.w.document.activeElement, el);
  assert.deepEqual([el.type, el.autocomplete, its.method, its.querySelector('[autocomplete="username"]').value], ['password', 'current-password', 'post', 'Novie']);
  assert.match(its.textContent, /not the one for Noevia/);
  assert.match(its.textContent, /4 hours, without the Diary/);
  await d.setValue(el, WORD);
  await d.click(d.q('[data-novie-word-show="open"]'));
  assert.deepEqual([box(d).type, box(d).value], ['text', WORD]);
  assert.equal(d.w.document.documentElement.outerHTML.includes(WORD), false, 'it stands in the box and in no attribute, drawn anew too');
  await submit(d, '[data-novie-password-form]');
  await d.waitFor(() => d.q('[data-novie-tab="open"]'), { what: 'her talk' });
  const [sent] = m.steps('/password open');
  assert.deepEqual(Object.keys(sent).sort(), ['device', 'name', 'password', 'step']);
  assert.equal(sent.password, WORD);
  assert.match(sent.device, /^d_[\w-]{22}$/);
  assert.ok(m.asked.every((a) => !a.url.includes('green') && !JSON.stringify(a.headers ?? {}).includes('green')), 'in the body only');
  assert.equal(anywhere(d, tab, WORD), false, 'used, and gone');
  assert.equal(m.touches.length, 0);
  // The same browser says the same id, so her door knows it again.
  const { deviceId } = await d.ssr('/src/v2/data/novie-password.ts');
  assert.equal(deviceId(), sent.device);
}));

test('a browser without passkeys: the password comes first, with how to set one, and why there is no passkey', () => withDom(server, {}, async (d) => {
  const m = madeUp({ unlocked: false });
  await page(d, m, { passkeys: false });
  await d.waitFor(() => box(d), { what: 'the box' });
  assert.equal(!!d.q('[data-novie-unlock]'), false, 'nothing to press that can’t work');
  assert.match(d.q('[data-novie-password-none]').textContent, /Set one on a device that already opens Novie.*“What opens her”/);
  assert.match(d.q('[data-novie-key]').textContent, /Passkeys don’t work in this browser/);
  assert.equal(!!d.q('[data-novie-phone]') || !!d.q('[data-novie-add]'), false);
  await d.setValue(box(d), WORD);
  await submit(d, '[data-novie-password-form]');
  await d.waitFor(() => d.q('[data-novie-tab="open"]'), { what: 'her talk' });
}));

const CODE = '4K7M-PQ2R-MADE-0000-AAAA-BBBB-CCCC';
test('a forgotten password: the recovery code opens her from the lock, also while the password is paused, and stays through every look', () => withDom(server, {}, async (d) => {
  const m = madeUp({ unlocked: false, set: true, does: [] }), tab = await form(d, m), open = () => d.q('[data-novie-fresh-open="code"]'), code = () => d.q('[data-novie-word="fresh"]');
  m.says['/password open'] = (b) => (b.recovery === CODE ? m.answers['/password open'](b) : refuse('wrong', b.password ? { retry_after: 30 } : {}, 403));
  await d.setValue(box(d), WORD); await submit(d, '[data-novie-password-form]'); await d.settle(20);
  assert.equal(d.q('[data-novie-password-open]').disabled, true, 'the password waits');
  await d.click(await d.waitFor(open, { what: 'the way with the code' }));
  assert.match(d.q('[data-novie-fresh="open"]').textContent, /opens Novie for 4 hours.*Then set a new password/);
  await d.setValue(code(), 'not the code');
  await d.act(() => tab.open()); // she says "locked" again
  assert.equal(code()?.value, 'not the code', 'the box stays');
  await submit(d, '[data-novie-fresh="open"]'); await d.settle(20);
  assert.match(d.q('[data-novie-fresh="open"] [role="alert"]').textContent, /isn’t the recovery code/);
  await d.setValue(code(), CODE); await submit(d, '[data-novie-fresh="open"]');
  await d.waitFor(() => d.q('[data-novie-tab="open"]'), { what: 'her talk' });
  const sent = m.steps('/password open').at(-1);
  assert.deepEqual([Object.keys(sent).sort(), sent.recovery], [['device', 'name', 'recovery', 'step'], CODE]);
  assert.equal(anywhere(d, tab, CODE), false);
  // An older door knows none of it.
  const n = madeUp({ unlocked: false, set: true }); await page(d, n); await d.settle(50);
  assert.equal(!!open(), false);
}));

test('a new password from a page without a passkey: with the one of now or the recovery code, typed for it, and that page closes', () => withDom(server, {}, async (d) => {
  const NEW = 'seven slow lemon boats', old = () => box(d, 'old');
  const begin = async (does) => { const m = madeUp({ how: 'password', set: true, does }), tab = await panel(d, m); m.answers['/password set'] = () => { m.she.unlocked = false; return { set: true }; }; await d.click(d.q('[data-novie-password-change]')); await d.setValue(box(d, 'first'), NEW); await d.setValue(box(d, 'second'), NEW); return { m, tab }; };
  const save = async () => { await submit(d, '[data-novie-password-new]'); await d.settle(20); }, why = () => d.q('[data-novie-password-new] [role="alert"]').textContent;
  const { m, tab } = await begin(['change']);
  await save();
  assert.deepEqual([m.steps('/password set').length, /shows that it’s you/.test(why())], [0, true], 'not without it');
  m.says['/password set'] = () => refuse('wrong', {}, 403);
  await d.setValue(old(), 'not that one'); await save();
  assert.deepEqual([why(), old().value], ['That isn’t her password. Nothing was done.', '']);
  // The code instead; what stood in the box goes.
  await d.setValue(old(), WORD); await d.click(d.q('[data-novie-password-prove="recovery"]'));
  assert.deepEqual([old().value, old().autocomplete], ['', 'off']);
  await d.click(d.q('[data-novie-password-prove="old"]'));
  delete m.says['/password set'];
  await d.setValue(old(), WORD); await save();
  assert.deepEqual(m.steps('/password set').at(-1), { step: 'set', password: NEW, old: WORD });
  assert.match((await d.waitFor(() => d.q('[data-novie-password-changed]'), { what: 'the word about it' })).textContent, /You set a new password\. Open Novie with it/);
  for (const word of [NEW, WORD]) assert.equal(anywhere(d, tab, word), false);
  // A door that takes only the code for it, and he has opened her with that.
  const n = await begin([]);
  assert.equal(!!d.q('[data-novie-password-prove]'), false, 'nothing to choose');
  await d.setValue(old(), CODE); await save();
  assert.deepEqual(n.m.steps('/password set').at(-1), { step: 'set', password: NEW, recovery: CODE });
  // An older door: as it was.
  await panel(d, madeUp({ how: 'password', set: true }));
  assert.equal(!!d.q('[data-novie-password-change]'), false);
}));

test('a page that isn’t https offers no box for a password and nothing else that can’t work, only where it does', () => withDom(server, {}, async (d) => {
  Object.defineProperty(d.w, 'isSecureContext', { value: false, configurable: true });
  const m = madeUp({ unlocked: false, set: true });
  await page(d, m, { passkeys: false });
  await d.waitFor(() => d.q('[data-novie-password-https]'), { what: 'the sentence' });
  assert.equal(d.q('.nt-middle').textContent.trim(), 'Open Noevia by its https address to use a password here.');
  assert.deepEqual([d.qa('.nt-middle button').length, d.qa('.nt-middle input').length, m.steps('/password open').length], [0, 0, 0]);
  // Nor the passkey's button, in a browser that says it knows them all the same.
  await page(d, madeUp({ unlocked: false, set: true })); await d.waitFor(() => d.q('[data-novie-password-https]'), { what: 'the sentence' });
  assert.equal(d.qa('.nt-middle button').length, 0);
  // An older door knows no password: as it was.
  const n = madeUp({ unlocked: false, set: null });
  await page(d, n, { passkeys: false }); await d.settle(50);
  assert.deepEqual([!!d.q('[data-novie-password-https]'), !!d.q('[data-novie-unlock]')], [false, true]);
  // This very computer counts as safe, and the browser says so.
  Object.defineProperty(d.w, 'isSecureContext', { value: true, configurable: true });
  await page(d, madeUp({ unlocked: false, set: true }), { passkeys: false });
  await d.waitFor(() => box(d), { what: 'the box' });
  // A page from before, that sends one all the same: the server's word is told in the same words.
  const o = madeUp({ unlocked: false }); await page(d, o, { passkeys: false }); await d.waitFor(() => box(d), { what: 'the box' });
  o.says['/password open'] = () => refuse('need_https', {}, 403);
  await d.setValue(box(d), WORD); await submit(d, '[data-novie-password-form]'); await d.settle(20);
  assert.match(d.q('[data-novie-password-form] [role="alert"]').textContent, /by its https address/);
}));

test('a passkey that fails, as without Bluetooth, leaves the password beside the other ways', () => withDom(server, {}, async (d) => {
  const m = madeUp({ unlocked: false, noTouch: 'NotAllowedError' });
  await page(d, m);
  await d.waitFor(() => d.q('[data-novie-password]'), { what: 'the second way' });
  await d.click(d.q('[data-novie-unlock]'));
  await d.waitFor(() => d.q('[data-novie-add]'), { what: 'the other ways' });
  for (const way of ['[data-novie-unlock]', '[data-novie-password]', '[data-novie-phone]', '[data-novie-add]']) assert.ok(d.q(way), way);
}));

test('an older door, or one that says nothing, offers no password anywhere', () => withDom(server, {}, async (d) => {
  const m = madeUp({ unlocked: false, set: null });
  const tab = await page(d, m, { passkeys: false });
  await d.settle(50);
  assert.equal(m.steps('/password can').length, 1);
  assert.equal(!!d.q('[data-novie-password]') || !!box(d), false);
  assert.ok(d.q('[data-novie-unlock]'), 'as it was');
  m.she.unlocked = true;
  await d.act(() => tab.open());
  await d.act(async () => { tab.keys.show(); });
  await d.waitFor(() => d.q('[data-novie-keys]'), { what: 'her keys' });
  assert.equal(!!d.q('[data-novie-password-set]') || !!d.q('[data-novie-sessions]'), false);
  assert.equal(m.steps('/sessions').length, 0);
  assert.equal(tab.password.mayDiary(), true, 'an older door knows only passkeys');
}));

test('a wrong one and none at all are the same words, and the pause is never shorter than her door says', () => withDom(server, {}, async (d) => {
  const m = madeUp({ unlocked: false }), tab = await form(d, m);
  const tries = async (answer) => { m.says['/password open'] = () => answer; await d.setValue(box(d), WORD); await submit(d, '[data-novie-password-form]'); await d.settle(20); };
  const why = () => d.q('[data-novie-password-form] [role="alert"]').textContent, timer = () => d.q('[data-novie-pause]')?.textContent, button = () => d.q('[data-novie-password-open]');
  const said = new Set();
  for (const set of [true, false]) { m.she.set = set; await tries(refuse('wrong', {}, 403)); said.add(d.q('[data-novie-password-form]').textContent); }
  assert.equal(said.size, 1);
  assert.equal(why(), 'That didn’t open Novie.');
  assert.deepEqual([box(d).value, !!timer(), button().disabled], [WORD, false, false], 'what he typed stays, to look at it');
  await tries(refuse('wrong', { retry_after: 30 }, 403));
  assert.match(timer(), /^You can try again in 0:30\.$/);
  assert.equal(button().disabled, true);
  assert.ok(tab.password.snapshot().ends - Date.now() > 29000);
  const before = m.steps('/password open').length;
  await submit(d, '[data-novie-password-form]');
  assert.equal(m.steps('/password open').length, before, 'nothing is sent meanwhile');
  assert.equal(d.qa('[data-novie-password-form] [role="status"]').at(-1).textContent, 'You can try again in 0:30.', 'said once, not with every second');
  // Its time is over: then the next try.
  await d.act(async () => { tab.password.failed({ code: 'too_many', retryAfter: 1 }); });
  assert.match(why(), /Too many tries\./);
  assert.match(timer(), /0:01/);
  await d.waitFor(() => /You can try again now/.test(timer()), { what: 'the end of the pause' });
  assert.equal(button().disabled, false);
  await tries(refuse('too_many', {}, 429));
  assert.match(why(), /didn’t look at it: too many tries\. Once a passkey has opened Novie/);
  assert.equal(!!timer(), false, 'no time is made up');
  await tries(refuse('code_needed', {}, 403));
  assert.match(why(), /second step/);
}));

test('what he typed outlives the turning of the phone, and is gone when he leaves the page or she locks', () => withDom(server, {}, async (d) => {
  const m = madeUp({ unlocked: false, set: true }), tab = await form(d, m);
  await d.setValue(box(d), WORD);
  // Turned: another width, and the page built anew in the same moment.
  await d.act(async () => { d.w.innerWidth = 800; d.w.dispatchEvent(new d.w.Event('resize')); tab.password.left(); tab.password.here(); });
  await d.settle(20);
  assert.equal(box(d).value, WORD);
  await d.act(() => tab.open()); // another look says "locked" again
  assert.equal(box(d).value, WORD, 'still locked is no news');
  await d.act(async () => { d.w.dispatchEvent(new d.w.Event('pagehide')); });
  assert.equal(anywhere(d, tab, WORD), false, 'the browser puts the page away');
  await d.click(d.q('[data-novie-password]'));
  await d.setValue(box(d), WORD);
  await d.mount(d.React.createElement('p', null, 'another page'));
  await d.settle(20);
  assert.equal(anywhere(d, tab, WORD), false, 'another page of the app');

  // Open, and in the middle of a new one when she locks.
  const n = madeUp(), his = await panel(d, n);
  await d.click(d.q('[data-novie-password-change]'));
  await d.setValue(box(d, 'first'), WORD); await d.setValue(box(d, 'second'), WORD);
  assert.equal(his.password.typed('second'), WORD);
  n.she.unlocked = false;
  await d.act(() => his.open());
  await d.waitFor(() => d.q('[data-novie-tab="locked"]'), { what: 'the lock' });
  assert.equal(anywhere(d, his, WORD), false);
  assert.deepEqual([his.password.snapshot().set, his.password.snapshot().with, his.password.snapshot().list], [null, null, null]);
}));

test('a sign-out leaves nothing of it', () => withDom(server, {}, async (d) => {
  const m = madeUp({ unlocked: false, set: true }), tab = await form(d, m);
  await d.setValue(box(d), WORD);
  await d.act(async () => { tab.close(); });
  assert.equal(anywhere(d, tab, WORD), false);
  const asked = m.asked.length;
  tab.password.type('open', WORD); await tab.password.enter(); await tick();
  assert.equal(m.asked.length, asked);
}));

test('setting it: twice the same, long enough, and what is weak in plain words', () => withDom(server, {}, async (d) => {
  const m = madeUp(), tab = await panel(d, m);
  assert.match(d.q('[data-novie-password-set="false"]').textContent, /No password is set/);
  await d.click(d.q('[data-novie-password-change]'));
  const its = d.q('[data-novie-password-new]'), why = () => d.q('[data-novie-password-new] [role="alert"]').textContent, how = () => d.q('[data-novie-password-signs]').textContent;
  assert.match(its.textContent, /Not your Noevia password/);
  assert.deepEqual([box(d, 'first').autocomplete, box(d, 'second').autocomplete, its.method, its.querySelector('[autocomplete="username"]').value], ['new-password', 'new-password', 'post', 'Novie']);
  const type = async (a, b = a) => { await d.setValue(box(d, 'first'), a); await d.setValue(box(d, 'second'), b); await submit(d, '[data-novie-password-new]'); await d.settle(10); };
  await d.setValue(box(d, 'first'), 'green');
  assert.equal(how(), '5 of at least 12 characters');
  await d.setValue(box(d, 'first'), 'abcabcabcabc'); assert.match(how(), /over and over/);
  await d.setValue(box(d, 'first'), '1234567890123'); assert.match(how(), /in a row/);
  await d.setValue(box(d, 'first'), WORD); assert.equal(how(), 'Long enough.');
  await type('green'); assert.match(why(), /Too short.*12/);
  await type('x'.repeat(201)); assert.match(why(), /Too long.*200/);
  await type(WORD, `${WORD}s`); assert.equal(why(), 'The two are not the same.');
  assert.equal(m.steps('/password set').length, 0, 'nobody was asked yet');
  for (const [weak, says] of [['common', /easy to guess/], ['noevia', /your Noevia password/], ['something new', /doesn’t take/]]) {
    m.says['/password set'] = () => refuse('weak', { why: weak }, 422);
    await type(WORD); assert.match(why(), says);
    assert.equal(m.she.set || tab.password.snapshot().set, false);
  }
  m.says['/password set'] = () => refuse('too_many', { retry_after: 840 }, 429);
  await type(WORD); assert.match(d.q('[data-novie-pause]').textContent, /14:00/);
  m.later(841000);
  delete m.says['/password set'];
  await type(WORD);
  await d.waitFor(() => d.q('[data-novie-password-said="set"]'), { what: 'the confirmation' });
  assert.equal(d.q('[data-novie-password-said]').textContent, 'The password is set.');
  assert.ok(d.q('[data-novie-password-set="true"]'));
  assert.equal(anywhere(d, tab, WORD), false);
  // Removing asks once more, and says what goes with it.
  await d.click(d.q('[data-novie-password-remove]'));
  assert.match(d.q('[data-novie-password-set]').textContent, /Everything it has opened closes too/);
  assert.equal(m.steps('/password remove').length, 0);
  await d.click(d.q('[data-novie-password-remove-yes]'));
  await d.waitFor(() => d.q('[data-novie-password-said="removed"]'), { what: 'gone' });
  // What her door hasn't confirmed isn't said.
  m.says['/password set'] = () => ({ set: false });
  await d.click(d.q('[data-novie-password-change]'));
  await type(WORD);
  assert.match(why(), /Something went wrong/);
  assert.equal(!!d.q('[data-novie-password-said="set"]'), false);
}));

test('opened with the password he sets nothing, allows nothing, adds nothing, and the Diary isn’t offered', () => withDom(server, {}, async (d) => {
  const m = madeUp({ how: 'password', set: true, list: [{ ...MINE, with: 'password' }, session('s_key', { with: 'passkey', name: null, from: null }), session('s_other')] });
  m.she.keys = { most: 8, asking: { ask: 'k_1', name: 'PC', since: soon(0), until: soon(300000) }, list: [HAND] };
  const tab = await panel(d, m), { NeedsPasskey } = await d.ssr('/src/v2/surfaces/NoviePassword.tsx');
  assert.equal(!!d.q('[data-novie-password-change]') || !!d.q('[data-novie-password-remove]'), false);
  assert.match(d.q('[data-novie-needs="all"]').textContent, /The Diary, new keys and changing the password need a passkey/);
  await d.act(async () => { tab.password.change(); await tab.password.save(); await tab.password.remove(); });
  assert.equal(!!d.q('[data-novie-password-new]') || m.steps('/password').length > 0, false);
  assert.equal(tab.password.mayDiary(), false);
  assert.equal(!!d.q('[data-novie-new-device]'), false, 'a card he can’t answer here');
  assert.ok(d.q('[data-novie-needs="device"]'));
  // Of what is open he can close only what the password has opened.
  const may = d.qa('[data-novie-session]').map((li) => [li.dataset.novieSession, !!li.querySelector('[data-novie-session-close]')]);
  assert.deepEqual(may, [['s_me', true], ['s_key', false], ['s_other', true]]);
  assert.equal(!!d.q('[data-novie-close-all]'), false);
  await d.click(d.q('[data-novie-close-others]'));
  await d.settle(20);
  assert.deepEqual(m.steps('/sessions close'), [{ step: 'close', session: 's_other' }]);
  // Her question: he can say no, and is told why there is no yes.
  await d.act(async () => { tab.keys.show(false); });
  m.she.runs = ['r_1'];
  m.she.approval = { run: 'r_1', request: 'a_1', generation: 1, command: 'ls', reason: 'looks', choices: ['once', 'deny'], expires: soon(300000) };
  await d.act(() => tab.open());
  await d.waitFor(() => d.q('[data-novie-ask]'), { what: 'her question' });
  const answers = () => [!!d.q('[data-novie-allow]'), !!d.q('[data-novie-deny]'), !!d.q('[data-novie-ask-less]')];
  assert.deepEqual(answers(), [false, true, true]);
  assert.equal(!!d.q('[data-novie-ask] [data-can-allow]'), false, 'and nobody hears that he can allow');
  // Her door says that a tap is enough, and only `false` says so: then it is enough here as well. The Diary stays shut.
  for (const [said, want] of [[true, [false, true, true]], [null, [false, true, true]], [false, [true, true, false]]]) {
    m.she.tap = said;
    await d.act(() => tab.password.deps.look());
    assert.deepEqual(answers(), want, String(said));
    assert.equal(tab.password.mayDiary(), false);
  }
  await d.mount(d.React.createElement(NeedsPasskey, { tab, what: 'diary' }));
  assert.match(d.q('[data-novie-needs="diary"]').textContent, /has a lock of its own and opens only with a passkey/);
  // One touch, and the session before that is closed, because nobody has it any more.
  m.she.session = 's_new'; m.she.list = [{ ...MINE, session: 's_new' }, ...m.she.list]; m.she.approval = null; m.she.runs = [];
  await d.click(d.q('[data-novie-with-passkey]'));
  await d.settle(50);
  assert.equal(tab.password.mayDiary(), true);
  assert.deepEqual(m.steps('/sessions close').at(-1), { step: 'close', session: 's_me' });
}));

/** Her question on his page, from a door that takes the password for it. */
async function question(d, more = {}, read = true) {
  const ends = [];
  d.w.IntersectionObserver = global.IntersectionObserver = class { constructor(fn) { this.fn = fn; } observe(el) { if (el.hasAttribute('data-novie-end')) ends.push(this); this.fn([{ target: el, isIntersecting: read || el.hasAttribute('data-request-start') }]); } unobserve() {} disconnect() {} };
  const m = madeUp({ set: true, does: ['sessions'], runs: ['r_1'], approval: { run: 'r_1', request: 'a_1', generation: 1, command: 'ls', reason: 'looks', choices: ['once', 'deny'], expires: soon(300000) }, ...more });
  m.answers['/approval answer'] = (b) => { m.she.approval = null; m.she.runs = []; return { choice: b.choice }; };
  const tab = await page(d, m);
  await d.waitFor(() => d.q('[data-novie-ask]'), { what: 'her question' });
  await d.settle(20);
  return { m, tab, toItsEnd: () => d.act(async () => { ends.at(-1).fn([{ isIntersecting: true }]); }), opener: () => d.q('[data-novie-ask] [data-novie-fresh-open="password"]'), why: () => d.q('[data-novie-fresh-why]')?.dataset.novieFreshWhy ?? null };
}

test('her question on a page the password has opened: typed again it allows this one, with his yes in the same request', () => withDom(server, {}, async (d) => {
  const { m, tab, opener, why, toItsEnd } = await question(d, { how: 'password' }, false);
  assert.deepEqual([!!d.q('[data-novie-allow]'), !!d.q('[data-novie-deny]'), !!d.q('[data-novie-ask-less]'), opener()?.textContent], [false, true, false, 'Allow once']);
  assert.equal(opener().disabled, true, 'not before he has read it to its end');
  await toItsEnd(); await d.waitFor(() => !opener().disabled, { what: 'the button' });
  await d.click(opener());
  assert.ok(d.w.document.activeElement === box(d, 'fresh'));
  assert.equal(m.steps('/approval').length, 0, 'the press alone allows nothing');
  // A wrong one: nothing was done, the question stands, and he types it anew.
  m.says['/approval answer'] = () => refuse('wrong', {}, 403);
  await d.setValue(box(d, 'fresh'), 'not this one'); await submit(d, 'form[data-novie-fresh="once"]'); await d.settle(20);
  assert.deepEqual([why(), box(d, 'fresh').value, !!d.q('[data-novie-ask]'), d.q('[data-novie-deny]').disabled], ['wrong', '', true, false]);
  // No answer from her door is no yes.
  m.says['/approval answer'] = () => ({ choice: 'deny' });
  await d.setValue(box(d, 'fresh'), WORD); await submit(d, 'form[data-novie-fresh="once"]'); await d.settle(20);
  assert.deepEqual([why(), !!d.q('[data-novie-ask]'), !!d.q('[data-novie-answered]')], ['lost', true, false]);
  delete m.says['/approval answer'];
  await d.setValue(box(d, 'fresh'), WORD); await submit(d, 'form[data-novie-fresh="once"]'); await d.settle(20);
  assert.deepEqual(m.steps('/approval').at(-1), { step: 'answer', run: 'r_1', request: 'a_1', generation: 1, choice: 'once', password: WORD });
  assert.deepEqual([!!d.q('[data-novie-ask]'), d.q('[data-novie-answered]')?.dataset.novieAnswered, !!box(d, 'fresh'), m.touches.length], [false, 'once', false, 0]);
  assert.equal(anywhere(d, tab, WORD), false);
}));

test('her question on a page a passkey has opened: the passkey first, the password beside it, and nothing of it where a tap is enough or her door doesn’t take one', () => withDom(server, {}, async (d) => {
  const { m, tab, opener } = await question(d), look = () => d.act(() => tab.password.deps.look());
  const allow = () => d.q('[data-novie-allow]');
  assert.equal(opener().textContent, 'Use a password instead');
  assert.ok(allow().compareDocumentPosition(opener()) & 4, 'the passkey stands first');
  // Other words under the same number: the box goes, with what stood in it.
  await d.click(opener()); await d.setValue(box(d, 'fresh'), WORD);
  m.she.approval = { ...m.she.approval, command: 'rm made-up' }; await d.act(() => tab.open()); await d.settle(20);
  assert.deepEqual([!!box(d, 'fresh'), m.steps('/approval').length], [false, 0]);
  m.she.tap = false; await look();
  assert.deepEqual([!!allow(), !!opener()], [true, false], 'a tap is enough');
  m.she.tap = true; await look();
  assert.ok(opener());
  m.she.set = false; await look();
  assert.deepEqual([!!opener(), !!d.q('[data-novie-fresh-none]')], [false, false], 'his passkey is enough, and nobody asked');
  m.she.set = true; m.she.does = null; await look();
  assert.deepEqual([!!allow(), !!opener()], [true, false], 'an older door');
}));

test('what the lock says is true whether a password is set or not, while she pauses, and after her door has stopped looking', () => withDom(server, {}, async (d) => {
  const says = { wrong: refuse.bind(null, 'wrong', {}, 403), paused: refuse.bind(null, 'too_many', { retry_after: 240 }, 429), shut: refuse.bind(null, 'too_many', {}, 429) };
  for (const [what, answer] of Object.entries(says)) {
    const m = madeUp({ unlocked: false }); await page(d, m, { passkeys: false }); await d.waitFor(() => box(d), { what: 'the box' });
    m.says['/password open'] = answer;
    await d.setValue(box(d), WORD); await submit(d, '[data-novie-password-form]'); await d.settle(20);
    assert.ok(d.q('[data-novie-password-why]'), what);
    assert.equal(d.q('.nt-middle > .nt-one').textContent, 'Novie is locked.', what);
    assert.doesNotMatch(d.q('.nt-middle').textContent, /password opens|It opens her|doesn’t open her/, what);
    if (what === 'shut') assert.match(d.q('[data-novie-password-why]').textContent, /didn’t look at it: too many tries. Once a passkey has opened Novie/);
  }
  // That a tap is enough she has said while she was open. Locked, nobody knows.
  const m = madeUp({ how: 'password', set: true, tap: false, runs: ['r_1'], approval: { run: 'r_1', request: 'a_1', generation: 1, command: 'ls', reason: 'looks', choices: ['once', 'deny'], expires: soon(300000) } });
  const tab = await page(d, m, { passkeys: false });
  await d.waitFor(() => d.q('[data-novie-allow]'), { what: 'her question' });
  assert.equal(tab.snapshot().byTap, true);
  m.she.unlocked = false; await d.act(() => tab.open());
  await d.waitFor(() => d.q('[data-novie-tab="locked"]'), { what: 'the lock' });
  assert.equal(tab.snapshot().byTap, false);
}));

test('after four hours the lock says why; closed before its time it claims nothing', () => withDom(server, {}, async (d) => {
  const m = madeUp({ how: 'password', set: true, until: soon(50) }), tab = await page(d, m);
  m.she.unlocked = false; m.later(60000);
  await d.settle(60);
  await d.act(() => tab.open());
  assert.match((await d.waitFor(() => d.q('[data-novie-password-ended]'), { what: 'why' })).textContent, /That lasts 4 hours, then she locks again/);
  // Also after a reload.
  const n = madeUp({ unlocked: false, set: true }); n.later(60000);
  await page(d, n);
  assert.ok(await d.waitFor(() => d.q('[data-novie-password-ended]'), { what: 'why, after a reload' }));
  d.w.localStorage.clear();
  const o = madeUp({ how: 'password', set: true }), his = await page(d, o);
  o.she.unlocked = false;
  await d.act(() => his.open());
  await d.waitFor(() => d.q('[data-novie-password]'), { what: 'the lock' });
  assert.equal(!!d.q('[data-novie-password-ended]'), false);
}));

test('what is open is what her door says, never an older list', () => withDom(server, {}, async (d) => {
  const m = madeUp({ set: true, list: [MINE, session('s_1'), session('s_2', { name: 'PC\u202e <b>x</b>', from: '<i>y</i>', opened: '2026-12-01T10:00:00Z' })] }), tab = await panel(d, m);
  const rows = () => d.qa('[data-novie-session]').map((li) => li.dataset.novieSession), row = (id) => d.q(`[data-novie-session="${id}"]`);
  assert.deepEqual(rows(), ['s_me', 's_1', 's_2']);
  assert.match(row('s_me').textContent, /^This device.*Opened with a passkey, since .*last used/);
  assert.match(row('s_1').textContent, /Firefox, Windows.*Opened with the password.*over the internet, roughly from Germany/);
  assert.match(row('s_2').textContent, /PC<U\+202E> <b>x<\/b>.*<i>y<\/i>/);
  assert.equal(!!row('s_2').querySelector('p b, i'), false, 'foreign words are plain text');
  assert.match(row('s_1').querySelector('button').getAttribute('aria-label'), /^Close: Firefox, Windows, since /);
  // Her door says that it is still there: then it is.
  m.says['/sessions close'] = () => ({ list: m.she.list });
  await d.click(row('s_1').querySelector('button'));
  await d.settle(20);
  assert.ok(row('s_1'));
  assert.match(d.q('[data-novie-sessions]').textContent, /It is still open/);
  await d.act(() => tab.password.list());
  assert.match(d.q('[data-novie-sessions]').textContent, /It is still open/, 'a newer list doesn’t take away what became of his press');
  // The line broke, and it was closed all the same.
  m.says['/sessions close'] = () => { m.she.list = m.she.list.filter((s) => s.session !== 's_1'); throw new TypeError('Failed to fetch'); };
  await d.click(row('s_1').querySelector('button'));
  await d.waitFor(() => !row('s_1'), { what: 'her list' });
  // Nobody can say: no list at all.
  m.says['/sessions close'] = m.says['/sessions list'] = () => refuse('away', {}, 503);
  await d.click(row('s_2').querySelector('button'));
  await d.waitFor(() => !d.q('[data-novie-session]'), { what: 'no list' });
  assert.match(d.q('[data-novie-sessions]').textContent, /can’t be shown right now/);
  // One in it that can't be read could be the one that matters.
  delete m.says['/sessions close']; m.says['/sessions list'] = () => ({ list: [MINE, { session: 's_9' }] });
  await d.act(() => tab.password.list());
  assert.equal(tab.password.snapshot().list, null);
  delete m.says['/sessions list'];
  await d.act(() => tab.password.list());
  assert.deepEqual(rows(), ['s_me', 's_2']);
  await d.click(d.q('[data-novie-close-all]'));
  await d.waitFor(() => d.q('[data-novie-tab="locked"]'), { what: 'this one too' });
}));

test('a new device is told on the others; “That wasn’t me” closes it and leads to a new password', () => withDom(server, {}, async (d) => {
  const m = madeUp({ set: true }), tab = await page(d, m), notice = () => d.q('[data-novie-new-sign-in]');
  assert.equal(m.steps('/sessions').length, 0, 'nobody new: nothing to fetch');
  m.she.signins = 1; m.she.list = [session('s_x', { new: true }), MINE];
  await d.act(() => tab.open());
  await d.waitFor(notice, { what: 'the notice' });
  assert.match(notice().textContent, /A new device opened Novie.*Firefox, Windows.*roughly from Germany/);
  assert.match(notice().textContent, /closes it and removes the password/);
  m.says['/sessions not_me'] = () => ({ list: m.she.list });
  await d.click(d.q('[data-novie-not-me]'));
  await d.settle(20);
  assert.ok(notice(), 'still open, so still said');
  assert.equal(!!d.q('[data-novie-password-said="closed"]'), false);
  delete m.says['/sessions not_me'];
  await d.settle(600);
  await d.click(d.q('[data-novie-not-me]'));
  await d.waitFor(() => !notice(), { what: 'gone' });
  await d.waitFor(() => d.q('[data-novie-password-said="closed"]') && d.q('[data-novie-password-new]'), { what: 'the way to a new one' });
  assert.deepEqual(m.steps('/sessions not_me').at(-1), { step: 'not_me', session: 's_x' });

  // "That was me": read on all his devices.
  m.she.signins = 2; m.she.set = true; m.she.list = [session('s_y', { new: true }), MINE];
  await d.act(async () => { tab.keys.show(false); });
  await d.act(() => tab.open());
  await d.waitFor(notice, { what: 'the next one' });
  await d.settle(600);
  await d.click(d.q('[data-novie-was-me]'));
  await d.waitFor(() => !notice(), { what: 'read' });
  assert.equal(m.steps('/sessions seen').length, 1);
}));

test('“That was me” is said for nobody he hasn’t had before him', () => withDom(server, {}, async (d) => {
  const X = session('s_x', { new: true }), Y = session('s_y', { new: true, name: 'Edge, Windows' }), Z = session('s_z', { new: true, name: 'Stranger, Linux' });
  const m = madeUp({ set: true, signins: 1, list: [X, MINE] }), tab = await page(d, m), names = () => d.qa('[data-novie-new-sign-in] bdi').map((n) => n.textContent);
  await d.waitFor(() => names().length === 1, { what: 'the first notice' });
  // One more came in since the page looked last: it is shown, and nothing is said.
  m.she.list = [Z, X, MINE];
  await d.click(d.q('[data-novie-was-me]'));
  await d.waitFor(() => names().length === 2, { what: 'both of them' });
  assert.deepEqual([m.steps('/sessions seen').length, names()], [0, ['Stranger, Linux', 'Firefox, Windows']]);
  assert.match(d.q('[data-novie-new-why="more"]').textContent, /Another device has opened Novie in the meantime/);
  // Several: one answer for all of them, below the last, because her door knows no other. "That wasn't me" stays with each.
  assert.deepEqual([d.qa('[data-novie-was-me]').length, d.qa('[data-novie-were-me]').length, d.qa('[data-novie-not-me]').length], [0, 1, 2]);
  assert.equal(d.q('[data-novie-were-me]').textContent, 'These were all me');
  assert.ok(d.qa('[data-novie-new-sign-in]').at(-1).compareDocumentPosition(d.q('[data-novie-were-me]')) & 4);
  m.she.list = [Y, Z, X, MINE];
  await d.click(d.q('[data-novie-were-me]'));
  await d.waitFor(() => names().length === 3, { what: 'the third' });
  assert.equal(m.steps('/sessions seen').length, 0, 'nor for all');
  // Nobody can say who is there: then nothing is said for him.
  m.says['/sessions list'] = () => refuse('away', {}, 503);
  await d.click(d.q('[data-novie-were-me]'));
  await d.settle(20);
  assert.equal(m.steps('/sessions seen').length, 0);
  assert.deepEqual([names().length, /didn’t get through/.test(d.q('[data-novie-new-why]').textContent)], [3, true], 'and he sees that');
  delete m.says['/sessions list'];
  await d.click(d.q('[data-novie-new-again]'));
  await d.waitFor(() => !d.q('[data-novie-new-why]'), { what: 'the list again' });
  await d.click(d.q('[data-novie-were-me]'));
  await d.waitFor(() => !names().length, { what: 'all of them known' });
  assert.deepEqual(m.steps('/sessions seen'), [{ step: 'seen' }]);
  // A door that takes names: an answer for each, and only for that one.
  m.she.names = true; m.she.signins = 2; m.she.list = [Y, X, MINE];
  await d.act(() => tab.open());
  await d.waitFor(() => names().length === 2, { what: 'two again' });
  assert.deepEqual([d.qa('[data-novie-was-me]').length, d.qa('[data-novie-were-me]').length], [2, 0]);
  m.she.list = [Z, Y, X, MINE];
  await d.click(d.qa('[data-novie-was-me]')[1]);
  await d.waitFor(() => m.steps('/sessions seen').length === 2 && names().length === 2, { what: 'the other two' });
  assert.deepEqual([m.steps('/sessions seen').at(-1), names()], [{ step: 'seen', sessions: ['s_x'] }, ['Stranger, Linux', 'Edge, Windows']]);
}));

// Every button that ends something or answers for something, on a line that breaks, with an answer that comes late, and with a refusal: it looks done only when her door has said so.
const X = () => session('s_x', { new: true }), Y = () => session('s_y', { new: true, name: 'Edge, Windows' }), O = () => session('s_o');
const NOTICE = '[data-novie-new-sign-in]', PANEL = '[data-novie-sessions]', row = (id) => `[data-novie-session="${id}"]`;
const BUTTONS = [
  { name: '“That was me”', press: '[data-novie-was-me]', step: '/sessions seen', list: () => [X(), MINE], there: NOTICE, says: '[data-novie-new-why]' },
  { name: '“These were all me”', press: '[data-novie-were-me]', step: '/sessions seen', list: () => [Y(), X(), MINE], there: NOTICE, says: '[data-novie-new-why]' },
  { name: '“That was me”, by name', press: '[data-novie-was-me]', step: '/sessions seen', names: true, list: () => [X(), MINE], there: NOTICE, says: '[data-novie-new-why]' },
  { name: '“That wasn’t me”', press: '[data-novie-not-me]', step: '/sessions not_me', list: () => [X(), MINE], there: NOTICE, says: '[data-novie-new-why]', done: '[data-novie-password-said="closed"]' },
  { name: '“Close” on a page with the password', press: '[data-novie-not-me]', step: '/sessions close', how: 'password', list: () => [X(), { ...MINE, with: 'password' }], there: NOTICE, says: '[data-novie-new-why]' },
  { name: '“Remove the password” at one that is gone', press: '[data-novie-gone-remove]', step: '/password remove', signins: 1, list: () => [MINE], there: '[data-novie-gone]', says: '[data-novie-password-set="true"]', done: '[data-novie-password-said="removed"]' },
  { name: '“Close” in the list', press: `${row('s_o')} [data-novie-session-close]`, step: '/sessions close', panel: true, list: () => [O(), MINE], there: row('s_o'), says: PANEL },
  { name: '“Close all others” in the list', press: '[data-novie-close-others]', step: '/sessions close', panel: true, list: () => [O(), MINE], there: row('s_o'), says: PANEL },
  { name: '“Close all, this one too”', press: '[data-novie-close-all]', step: '/sessions close_all', panel: true, list: () => [O(), MINE], there: row('s_o'), says: PANEL, done: '[data-novie-tab="locked"]' },
];
for (const b of BUTTONS) {
  const start = async (d) => {
    const m = madeUp({ set: true, how: b.how ?? 'passkey', signins: b.signins ?? b.list().filter((s) => s.new).length, list: b.list(), ...(b.names ? { names: true } : {}) }), tab = await (b.panel ? panel : page)(d, m);
    await d.waitFor(() => d.q(b.there) && d.q(b.press), { what: 'the button' });
    return { m, tab };
  };
  const looksDone = (d) => !d.q(b.there) || (!!b.done && !!d.q(b.done));
  const isDone = (d) => (b.done ? !!d.q(b.done) : !d.q(b.there));
  /** What became of a press on the page can open the list, and a button behind a window can't be pressed: he closes it first. */
  const pressAgain = async (d, tab) => {
    if (!b.panel) { await d.act(async () => { tab.keys.show(false); }); await d.waitFor(() => !d.q('[data-novie-keys]') && !d.q(b.press).closest('[aria-hidden="true"]'), { what: 'the page without a window' }); await d.settle(150); } // its time begins when the window is gone, and it looks every 100 ms
    await d.click(d.q(b.press));
  };

  test(`${b.name}: a line that breaks`, () => withDom(server, {}, async (d) => {
    const { m, tab } = await start(d);
    m.she.down = true;
    await d.click(d.q(b.press));
    await d.settle(30);
    const said = d.q(b.says)?.textContent ?? '';
    assert.match(said, /didn’t get through|broke off/, 'he sees that it didn’t arrive');
    if (!b.panel) assert.equal(looksDone(d), false, 'and it doesn’t look done'); // in the list nobody can say what is open, so there is none, and it says so
    else assert.match(said, /can’t be shown right now/);
    // The line is back: the next look at her brings the truth by itself, and the same button works.
    m.she.down = false;
    await d.act(() => tab.open());
    await d.waitFor(() => d.q(b.there) && d.q(b.press) && !d.q(b.press).disabled, { what: 'the button again' });
    if (b.done !== '[data-novie-tab="locked"]') assert.equal(isDone(d), false);
    await pressAgain(d, tab);
    await d.waitFor(() => isDone(d), { what: 'done' });
  }));

  test(`${b.name}: it arrived, and only the answer got lost`, () => withDom(server, {}, async (d) => {
    const { m } = await start(d);
    m.says[b.step] = (body) => { m.answers[b.step](body); throw new TypeError('Failed to fetch'); };
    await d.click(d.q(b.press));
    await d.waitFor(() => isDone(d), { what: 'what her door says' });
  }));

  test(`${b.name}: an answer that comes late, and a refusal`, () => withDom(server, {}, async (d) => {
    const { m, tab } = await start(d);
    m.says[b.step] = () => refuse('door_failed', {}, 503);
    await d.click(d.q(b.press));
    await d.settle(30);
    assert.equal(looksDone(d), false, 'refused');
    assert.match(d.q(b.says)?.textContent ?? '', /didn’t get through|went wrong/);
    let go;
    m.says[b.step] = (body) => new Promise((r) => { go = () => r(m.answers[b.step](body)); });
    await pressAgain(d, tab);
    await d.waitFor(() => go, { what: 'the request' });
    await d.settle(30);
    assert.equal(looksDone(d), false, 'nobody has answered yet');
    assert.equal(d.q(b.press).disabled, true);
    await d.act(async () => { go(); await tick(); });
    await d.waitFor(() => isDone(d), { what: 'done' });
  }));
}

test('“That wasn’t me” says what it doesn’t know: closed, and the password perhaps not', () => withDom(server, {}, async (d) => {
  const m = madeUp({ set: true, signins: 1, list: [X(), MINE] }), tab = await page(d, m);
  await d.waitFor(() => d.q('[data-novie-not-me]'), { what: 'the notice' });
  // Closed, and then the line breaks before anybody has said that the password is gone.
  m.says['/status'] = () => { throw new TypeError('Failed to fetch'); };
  await d.click(d.q('[data-novie-not-me]'));
  const unsure = () => d.q('[data-novie-unsure]');
  await d.waitFor(unsure, { what: 'what isn’t known' });
  assert.match(unsure().textContent, /Whether the password is gone too can’t be seen right now/);
  assert.equal(!!d.q('[data-novie-password-said="closed"]'), false);
  // It was over already when he pressed: closed, but the password is still there.
  delete m.says['/status']; m.she.set = true;
  await d.click(d.q('[data-novie-unsure-again]'));
  await d.waitFor(() => d.q('[data-novie-unsure="works"]'), { what: 'that it still works' });
  assert.match(unsure().textContent, /the password still works/);
  assert.equal(!!d.q('[data-novie-gone]'), false, 'it is said once, not twice');
  // He reloads: nobody has said that the password is gone, so the count still tells of that device.
  await page(d, m);
  await d.waitFor(() => d.q('[data-novie-gone="1"]'), { what: 'the device, after a reload' });
  await d.mount(d.React.createElement((await d.ssr('/src/v2/surfaces/NovieChat.tsx')).NovieChat, { tab }));
  await d.waitFor(() => d.q('[data-novie-unsure-remove]'), { what: 'the page as it was' });
  await d.click(d.q('[data-novie-unsure-remove]'));
  await d.waitFor(() => d.q('[data-novie-password-said="removed"]'), { what: 'gone' });
  assert.deepEqual([!!unsure(), tab.password.snapshot().set, !!d.q('[data-novie-gone]')], [false, false, false]);
  await page(d, m); await d.settle(20);
  assert.equal(!!d.q('[data-novie-gone]'), false, 'and now it is answered for');
}));

test('an older list that comes late brings nobody back, and nothing comes after the lock', () => withDom(server, {}, async (d) => {
  const m = madeUp({ set: true, list: [O(), MINE] }), tab = await panel(d, m);
  let late;
  m.says['/sessions list'] = () => { const list = [...m.she.list]; return new Promise((r) => { late = () => r({ list }); }); };
  await d.act(async () => { void tab.password.list(); await tick(); });
  await d.click(d.q(`${row('s_o')} [data-novie-session-close]`));
  await d.waitFor(() => !d.q(row('s_o')), { what: 'closed' });
  await d.act(async () => { late(); await tick(); });
  assert.equal(!!d.q(row('s_o')), false, 'closed stays closed');
  await d.act(async () => { void tab.password.list(); await tick(); });
  m.she.unlocked = false;
  await d.act(() => tab.open());
  await d.act(async () => { late(); await tick(); });
  assert.deepEqual([tab.password.snapshot().list, tab.password.snapshot().set, tab.password.news()], [null, null, []]);
}));

test('a new device that came and closed again at once is told until he has read it, in each of his browsers', () => withDom(server, {}, async (d) => {
  const gone = () => d.q('[data-novie-gone]'), many = () => gone()?.dataset.novieGone;
  // In and out within a second, and only then his page opens.
  const m = madeUp({ set: true, signins: 1 }), tab = await page(d, m);
  await d.waitFor(gone, { what: 'the notice' });
  assert.match(gone().textContent, /A new device has opened Novie with the password.*It may be closed again, or open\. Look at what is open now\..*If that wasn’t you, remove the password/);
  assert.equal(!!d.q('[data-novie-new-sign-in]'), false);
  // Never by itself: not with another look, not when nobody can say, not after a reload.
  await d.act(() => tab.open());
  m.says['/sessions list'] = () => refuse('away', {}, 503);
  await d.act(() => tab.password.list());
  assert.equal(many(), '1');
  delete m.says['/sessions list'];
  const again = await page(d, m);
  await d.waitFor(gone, { what: 'the notice after a reload' });
  await d.click(d.q('[data-novie-gone-read]'));
  assert.equal(!!gone(), false);
  await d.act(() => again.open());
  await page(d, m); await d.settle(20);
  assert.equal(!!gone(), false, 'read, here');
  // One that he sees as open and that closes before he has answered: from the one notice into the other.
  m.she.signins = 2; m.she.list = [session('s_x', { new: true }), MINE];
  const his = await page(d, m);
  await d.waitFor(() => d.q('[data-novie-new-sign-in]'), { what: 'the new device' });
  assert.equal(!!gone(), false, 'it is open');
  m.she.list = [MINE];
  await d.act(() => his.password.list());
  assert.deepEqual([!!d.q('[data-novie-new-sign-in]'), many()], [false, '1']);
  // Two more. One he knows, the other is gone.
  m.she.signins = 4; m.she.list = [session('s_y', { new: true }), MINE];
  await d.act(() => his.open());
  await d.waitFor(() => many() === '2', { what: 'two that are gone' });
  assert.match(gone().textContent, /^2 new devices have opened/);
  await d.click(d.q('[data-novie-was-me]'));
  await d.waitFor(() => !d.q('[data-novie-new-sign-in]'), { what: 'known' });
  assert.equal(many(), '2', 'his answer for one says nothing of the others');
  // Another browser of his has answered for none of them.
  d.w.localStorage.clear();
  const other = await page(d, m);
  await d.waitFor(() => many() === '4', { what: 'all of them, there' });
  // The way out removes the password at her door, and the notice still waits for his answer.
  await d.click(d.q('[data-novie-gone-remove]'));
  await d.waitFor(() => d.q('[data-novie-password-said="removed"]'), { what: 'the password is gone' });
  assert.deepEqual([m.steps('/password remove').length, many(), !!d.q('[data-novie-gone-remove]')], [1, '4', false]);
  await d.act(async () => { other.password.read(); });
  assert.equal(!!gone(), false);
  // Her door begins to count anew: what it counts then is news again.
  m.she.signins = 1;
  await d.act(() => other.open());
  await d.waitFor(() => many() === '1', { what: 'the new count' });
}));

test('two tabs of one browser: “OK, I know” in both counts once, and the next one is told', () => withDom(server, {}, async (d) => {
  const m = madeUp({ set: true, signins: 1 }), { NovieTab } = await d.ssr('/src/v2/data/novie-tab.ts');
  const one = new NovieTab('u1', m.deps), two = new NovieTab('u1', m.deps), gone = (tab) => tab.password.snapshot().gone;
  await one.open(); await two.open(); await tick();
  assert.deepEqual([gone(one), gone(two)], [1, 1]);
  one.password.read(); two.password.read(); two.password.read();
  assert.deepEqual([gone(one), gone(two)], [0, 0]);
  m.she.signins = 2;
  await one.open(); await two.open(); await tick();
  assert.deepEqual([gone(one), gone(two)], [1, 1], 'the next one that came and went');
  one.close(); two.close();
}));

test('“Close all others” that stops halfway says so', () => withDom(server, {}, async (d) => {
  const m = madeUp({ set: true, list: [O(), session('s_p', { name: 'Edge, Windows' }), MINE] });
  const tab = await panel(d, m);
  for (const down of [false, true]) {
    m.she.list = [O(), session('s_p', { name: 'Edge, Windows' }), MINE];
    await d.act(() => tab.password.list());
    m.says['/sessions close'] = (body) => { if (body.session === 's_p') { m.she.down = down; return refuse('door_failed', {}, 503); } return m.answers['/sessions close'](body); };
    await d.click(d.q('[data-novie-close-others]'));
    await d.waitFor(() => /Not all of them were closed/.test(d.q(PANEL).textContent), { what: 'what became of it' });
    assert.doesNotMatch(d.q(PANEL).textContent, /nothing has changed/);
    if (!down) assert.deepEqual([!!d.q(row('s_o')), !!d.q(row('s_p'))], [false, true]);
  }
}));

test('his own new browser is no news to him, and with the password he is told what he can do', () => withDom(server, {}, async (d) => {
  const m = madeUp({ how: 'password', set: true, signins: 1, list: [session('s_me', { here: true, new: true }), session('s_o')] }), tab = await page(d, m), gone = () => d.q('[data-novie-gone]');
  await d.settle(30);
  assert.equal(!!gone(), false);
  m.she.list = [session('s_me', { here: true }), session('s_o')]; // answered for on another device
  await d.act(() => tab.password.list());
  assert.equal(!!gone(), false);
  m.she.signins = 2;
  await d.act(() => tab.open());
  await d.waitFor(gone, { what: 'the notice' });
  assert.match(gone().textContent, /open Novie with a passkey and remove the password/);
  assert.equal(!!d.q('[data-novie-gone-remove]'), false);
  await d.click(d.q('[data-novie-gone-look]'));
  await d.waitFor(() => d.q('[data-novie-sessions="2"]'), { what: 'what is open now' });
  assert.ok(d.q('[data-novie-close-others]') && gone(), 'closing is there, and the notice still waits');
}));

test('the new device doesn’t warn of itself, and one with the password can only close', () => withDom(server, {}, async (d) => {
  (await d.ssr('/src/v2/lib/answer-guard.ts')).ARM.ms = 500; // the app's own time; the harness sets it to nothing
  const m = madeUp({ how: 'password', set: true, signins: 2, list: [session('s_me', { here: true, new: true }), session('s_z', { new: true })] });
  await page(d, m);
  await d.waitFor(() => d.q('[data-novie-new-sign-in]'), { what: 'the notice' });
  assert.equal(d.qa('[data-novie-new-sign-in]').length, 1);
  assert.equal(!!d.q('[data-novie-was-me]'), false);
  await d.click(d.q('[data-novie-not-me]')); // the notice has only just come: this was meant for something else
  assert.equal(m.steps('/sessions close').length, 0);
  await d.settle(600);
  await d.click(d.q('[data-novie-not-me]'));
  await d.waitFor(() => !d.q('[data-novie-new-sign-in]'), { what: 'closed' });
  assert.deepEqual(m.steps('/sessions').filter((b) => b.step !== 'list'), [{ step: 'close', session: 's_z' }]);
}));

// A door that keeps every opening with the password, and his answer (`seen_names`).
const opening = (id, more = {}) => ({ session: id, opened: soon(-3600000), ended: null, how: null, said: null, name: 'Firefox, Windows', from: 'internet DE', new: false, ...more });
const over = (id, how, more = {}) => opening(id, { ended: soon(-1800000), how, ...more });
function keeps(openings, more = {}) {
  const m = madeUp({ set: true, names: true, openings, ...more }), say = (id, said) => { m.she.openings = m.she.openings.map((o) => (o.session === id ? { ...o, said: o.said ?? said } : o)); };
  const { '/sessions seen': seen, '/sessions not_me': not } = m.answers;
  m.answers['/sessions seen'] = (b) => { for (const id of b.sessions ?? []) say(id, 'me'); return seen(b); };
  m.answers['/sessions not_me'] = (b) => { say(b.session, 'not_me'); return not(b); };
  return m;
}
const told = (d) => d.qa('[data-novie-opening]').map((li) => li.dataset.novieOpening);

test('every opening that nobody has answered for is told, open or over, with how it ended', () => withDom(server, {}, async (d) => {
  const ways = [['locked', /Closed on that device itself/], ['closed', /Closed from a device with a passkey/], ['closed_by_password', /Closed from another device with the password/], ['time', /4 hours were over/], ['password', /set anew or removed/], ['moonstruck', /Over since/]];
  const m = keeps([opening('s_o', { new: true, name: 'PC\u202e <b>x</b>' }), ...ways.map(([how], i) => over(`s_${i}`, how)), over('s_said', 'locked', { said: 'me' })], { list: [session('s_o'), MINE] });
  await page(d, m);
  const notice = await d.waitFor(() => d.q('[data-novie-openings]'), { what: 'the notice' });
  assert.match(notice.textContent, /^Novie was opened with the password 7 times/);
  assert.deepEqual(told(d), ['s_o', 's_0', 's_1'], 'the newest three first');
  assert.match(d.q('[data-novie-opening="s_o"]').textContent, /PC<U\+202E> <b>x<\/b> · new device .*roughly from Germany.*Open right now/);
  assert.equal(!!d.q('[data-novie-opening] b'), false);
  // An answer is for what stands there and for nothing else.
  await d.click(d.q('[data-novie-were-me="3"]'));
  await d.waitFor(() => told(d)[0] === 's_2', { what: 'the next ones' });
  assert.deepEqual(m.steps('/sessions seen'), [{ step: 'seen', sessions: ['s_o', 's_0', 's_1'] }]);
  await d.click(d.q('[data-novie-openings-more]'));
  assert.deepEqual(told(d), ['s_2', 's_3', 's_4', 's_5']);
  for (const [i, [, says]] of ways.entries()) if (i >= 2) assert.match(d.q(`[data-novie-opening="s_${i}"]`).textContent, says);
  // "That wasn't me" for one that is over long ago. Only her door's record says that she has it.
  m.says['/sessions not_me'] = () => ({ list: m.she.list, openings: m.she.openings, openings_dropped: 0 });
  await d.click(d.q('[data-novie-opening="s_3"] [data-novie-not-me]')); await d.settle(20);
  assert.deepEqual([d.q('[data-novie-new-why]')?.dataset.novieNewWhy, !!d.q('[data-novie-password-said="closed"]'), told(d)], ['still', false, ['s_2', 's_3', 's_4', 's_5']]);
  delete m.says['/sessions not_me']; m.asked.length = 0;
  await d.click(d.q('[data-novie-opening="s_3"] [data-novie-not-me]'));
  await d.waitFor(() => d.q('[data-novie-password-said="closed"]'), { what: 'the password is gone' });
  assert.deepEqual([m.steps('/sessions not_me'), told(d)], [[{ step: 'not_me', session: 's_3' }], ['s_2', 's_4', 's_5']]);
  // Her door has his answers: another browser of his asks only for what is left.
  d.w.localStorage.clear();
  await page(d, m);
  await d.waitFor(() => told(d).length === 3, { what: 'what is left' });
  assert.deepEqual(told(d), ['s_2', 's_4', 's_5']);
}));

test('while something stands in the notice it is asked for once a minute too: that it has ended, or was answered elsewhere, her door’s number doesn’t say', () => withDom(server, {}, async (d) => {
  const m = keeps([opening('s_o')], { ever: 1, list: [session('s_o'), MINE] }), tab = await page(d, m), look = () => d.act(() => tab.open()), fetched = () => m.steps('/sessions list').length;
  const says = () => d.q('[data-novie-opening="s_o"]')?.textContent ?? '';
  await d.waitFor(() => /Open right now/.test(says()), { what: 'the open one' });
  m.she.openings = [over('s_o', 'time')]; m.she.list = [MINE];
  const first = fetched(); m.later(30000); await look();
  assert.equal(fetched(), first, 'not with every look');
  // Nobody can say it: then it isn't called open either.
  m.says['/sessions list'] = () => refuse('away', {}, 503); m.later(61000); await look(); await d.settle(20);
  assert.ok(says() && !/Open right now/.test(says()));
  delete m.says['/sessions list']; await look();
  await d.waitFor(() => /4 hours were over/.test(says()), { what: 'that it is over' });
  m.she.openings = [over('s_o', 'time', { said: 'me' })]; m.later(61000); await look();
  await d.waitFor(() => !d.q('[data-novie-openings]'), { what: 'answered on another device' });
  const last = fetched(); m.later(600000); await look(); await d.settle(20);
  assert.equal(fetched(), last, 'nothing stands there, and nobody was here');
}));

test('a list that can’t be read is not passed over: twice in a row, and her page says that nobody can say it', () => withDom(server, {}, async (d) => {
  // From the very first one on, and after a list that was empty.
  for (const start of [[{ session: 's_bad' }], []]) {
    const m = keeps(start, { ever: 1 }), tab = await page(d, m), look = async () => { await d.act(() => tab.open()); await d.settle(20); }, line = () => d.q('[data-novie-new-why]');
    await d.settle(20);
    if (!start.length) { m.she.ever = 2; m.she.openings = [{ session: 's_bad' }]; await look(); }
    assert.equal(!!line(), false, 'once can be the line');
    await look();
    assert.match(line().textContent, /What is open can’t be shown right now/);
    m.she.openings = [opening('s_x')];
    await d.click(d.q('[data-novie-new-again]'));
    await d.waitFor(() => told(d).join() === 's_x', { what: 'the one that was here' });
    assert.equal(!!line(), false);
  }
}));

test('more than fifty go to her door in parts, and what she had no room for is said', () => withDom(server, {}, async (d) => {
  const many = Array.from({ length: 100 }, (_, i) => over(`s_${i}`, 'time')), m = keeps(many, { dropped: 2 });
  await page(d, m);
  await d.waitFor(() => d.q('[data-novie-openings-dropped="2"]'), { what: 'the dropped ones' });
  await d.click(d.q('[data-novie-openings-more]'));
  await d.click(d.q('[data-novie-were-me="100"]'));
  await d.waitFor(() => !d.q('[data-novie-openings]'), { what: 'all answered' });
  assert.deepEqual(m.steps('/sessions seen').map((b) => b.sessions.length), [50, 50]);
  await page(d, m); await d.settle(20);
  assert.equal(!!d.q('[data-novie-openings]'), false, 'read, also after a reload');
  m.she.dropped = 3;
  await page(d, m);
  await d.waitFor(() => d.q('[data-novie-openings-dropped="1"]'), { what: 'one more' });
  await d.click(d.q('[data-novie-openings-read]'));
  assert.equal(!!d.q('[data-novie-openings]'), false);
  // The second part doesn't get through: those stay, and nothing is called unchanged.
  m.she.openings = many; let n = 0;
  m.says['/sessions seen'] = (b) => { n += 1; if (n === 2) throw new TypeError('Failed to fetch'); return new Response(JSON.stringify({ ...m.answers['/sessions seen'](b), openings: m.she.openings, openings_dropped: 3 })); };
  const tab = await page(d, m);
  await d.waitFor(() => d.q('[data-novie-openings-more]'), { what: 'all of them again' });
  await d.click(d.q('[data-novie-openings-more]'));
  await d.click(d.q('[data-novie-were-me="100"]'));
  await d.waitFor(() => d.q('[data-novie-openings="50"]') && d.q('[data-novie-new-why]'), { what: 'the other half' });
  assert.doesNotMatch(d.q('[data-novie-new-why]').textContent, /nothing has changed/);
  assert.equal(tab.password.waiting().length, 50);
}));

test('openings that weren’t kept are said beside the others, also when there is none to show, and always where what is open stands', () => withDom(server, {}, async (d) => {
  for (const how of ['passkey', 'password']) {
    d.w.localStorage.clear();
    const m = keeps([], { dropped: 12, how, list: [{ ...MINE, with: how }] }), tab = await page(d, m);
    const notice = await d.waitFor(() => d.q('[data-novie-openings="0"]'), { what: 'the notice without an opening' });
    assert.match(notice.textContent, /12 older openings weren’t kept\./);
    await d.click(d.q('[data-novie-openings-read]'));
    assert.equal(!!d.q('[data-novie-openings]'), false);
    await d.act(async () => { tab.keys.show(); });
    await d.waitFor(() => d.q('[data-novie-dropped-in-all="12"]'), { what: 'the same where what is open stands' });
    assert.match(d.q('[data-novie-sessions]').textContent, /12 older openings weren’t kept\./);
    m.she.dropped = 1; m.she.openings = [opening('s_o', { new: true })]; d.w.localStorage.clear();
    await d.act(() => tab.password.list());
    assert.match(d.q('[data-novie-openings="1"]').textContent, /A new device opened Novie.*1 older opening wasn’t kept\./);
    m.she.dropped = 0;
    await d.act(() => tab.password.list());
    assert.doesNotMatch(d.w.document.body.textContent, /weren’t kept|wasn’t kept/);
    await d.act(async () => { tab.keys.show(false); });
  }
}));

test('with the password he sees them and can’t answer; “OK, I know” is for that browser, and a passkey still asks', () => withDom(server, {}, async (d) => {
  const mine = opening('s_me'), m = keeps([opening('s_o', { new: true }), over('s_old', 'time'), mine], { how: 'password', list: [session('s_o'), { ...MINE, with: 'password' }] }), tab = await page(d, m);
  await d.waitFor(() => told(d).length === 2, { what: 'the two others' });
  assert.deepEqual(told(d), ['s_o', 's_old'], 'its own opening is no news here');
  assert.match(d.q('[data-novie-openings]').textContent, /Only a device with a passkey can answer/);
  assert.deepEqual([!!d.q('[data-novie-were-me]'), d.qa('[data-novie-not-me]').length], [false, 1], 'the open one can be closed');
  await d.click(d.q('[data-novie-openings-read]'));
  assert.equal(!!d.q('[data-novie-openings]'), false);
  assert.equal(m.steps('/sessions seen').length, 0, 'no answer to her door');
  m.she.how = 'passkey'; m.she.session = 's_key'; m.she.list = [session('s_o'), { ...MINE, session: 's_key' }];
  await d.act(() => tab.open());
  await d.waitFor(() => told(d).length === 2, { what: 'the question, now that he can answer' });
  assert.ok(d.q('[data-novie-were-me="2"]'));
}));

test('a page that the password has opened may remove it, where her door says so, and the lock says what happened', () => withDom(server, {}, async (d) => {
  const m = keeps([], { how: 'password', list: [{ ...MINE, with: 'password' }] });
  m.says['/password remove'] = () => { m.she.set = false; m.she.unlocked = false; return { set: false }; };
  await panel(d, m);
  assert.equal(!!d.q('[data-novie-password-change]'), false, 'never a new one');
  await d.click(d.q('[data-novie-password-remove]'));
  assert.match(d.q('[data-novie-password-set]').textContent, /this page too/);
  await d.click(d.q('[data-novie-password-remove-yes]'));
  await d.waitFor(() => d.q('[data-novie-password-taken]'), { what: 'the lock' });
  assert.match(d.q('[data-novie-password-taken]').textContent, /opens nothing any more/);
  assert.ok(d.q('[data-novie-tab="locked"]'));
  // Nothing there says that a password opens her, also where it is the only way he has: the box is back when he says that there is a new one.
  const q = keeps([], { how: 'password', list: [{ ...MINE, with: 'password' }] });
  q.says['/password remove'] = () => { q.she.set = false; q.she.unlocked = false; return { set: false }; };
  await panel(d, q, { passkeys: false });
  await d.click(d.q('[data-novie-password-remove]')); await d.click(d.q('[data-novie-password-remove-yes]'));
  await d.waitFor(() => d.q('[data-novie-password-taken]'), { what: 'the lock, without passkeys' });
  assert.equal(d.q('.nt-middle > .nt-one').textContent, 'Novie is locked.');
  assert.deepEqual([!!box(d), d.q('[data-novie-password]')?.textContent], [false, 'I have set a new one']);
  assert.doesNotMatch(d.q('.nt-middle').textContent, /opens your talk|opens her|4 hours/);
  await d.click(d.q('[data-novie-password]'));
  assert.ok(box(d) && d.q('[data-novie-password-taken]'));
  // The answer got lost: locked, and nothing is claimed.
  const n = keeps([], { how: 'password', list: [{ ...MINE, with: 'password' }] });
  n.says['/password remove'] = () => { n.she.unlocked = false; throw new TypeError('Failed to fetch'); };
  await panel(d, n);
  await d.click(d.q('[data-novie-password-remove]')); await d.click(d.q('[data-novie-password-remove-yes]'));
  await d.waitFor(() => d.q('[data-novie-tab="locked"]'), { what: 'the lock' });
  assert.equal(!!d.q('[data-novie-password-taken]'), false);
  // Today's door: not offered.
  const o = madeUp({ how: 'password', set: true });
  const tab = await panel(d, o);
  assert.equal(!!d.q('[data-novie-password-remove]'), false);
  await d.act(async () => { await tab.password.remove(); });
  assert.equal(o.steps('/password remove').length, 0);
}));

test('a device her door knows already says nothing in `status`: the openings are fetched once a minute', () => withDom(server, {}, async (d) => {
  const m = keeps([]), tab = await page(d, m);
  await d.settle(20);
  const fetched = () => m.steps('/sessions list').length, first = fetched();
  assert.equal(first, 1);
  m.she.openings = [opening('s_back')];
  await d.act(() => tab.open());
  assert.equal(fetched(), first, 'not with every look');
  m.later(61000);
  await d.act(() => tab.open());
  await d.waitFor(() => told(d).length === 1, { what: 'the one that came back' });
  // A door that counts them in `status`: fetched when the number has risen, at the next look, and not by the clock.
  const n = keeps([], { ever: 4 }), his = await page(d, n), got = () => n.steps('/sessions list').length;
  await d.settle(20);
  assert.equal(got(), 1);
  n.later(600000);
  await d.act(() => his.open());
  assert.equal(got(), 1, 'nobody was here');
  n.she.ever = 5; n.she.openings = [opening('s_five')];
  await d.act(() => his.open());
  await d.waitFor(() => told(d).join() === 's_five', { what: 'the fifth' });
  assert.equal(got(), 2);
  n.she.ever = 6; n.says['/sessions list'] = () => refuse('away', {}, 503);
  await d.act(() => his.open());
  delete n.says['/sessions list']; n.she.openings = [opening('s_six'), ...n.she.openings];
  await d.act(() => his.open());
  await d.waitFor(() => told(d).length === 2, { what: 'the sixth, after a list that did not come' });
  // The number is gone (her door can't read its file): that is no "nobody was here", the clock asks again.
  delete n.she.ever; n.she.openings = [opening('s_seven'), ...n.she.openings];
  n.later(61000);
  await d.act(() => his.open());
  await d.waitFor(() => told(d).length === 3, { what: 'the seventh, by the clock' });
  // It has fallen (her door counts from the start again): something has changed, too.
  n.she.ever = 0; n.she.openings = [opening('s_anew')];
  await d.act(() => his.open());
  await d.waitFor(() => told(d).join() === 's_anew', { what: 'after a number that fell' });
  await d.mount(d.React.createElement((await d.ssr('/src/v2/surfaces/NovieChat.tsx')).NovieChat, { tab }));
  await d.waitFor(() => told(d).join() === 's_back', { what: 'the first page again' });
  // An opening that can't be read could be the one he has to see: then nothing is called complete.
  m.she.openings = [{ session: 's_bad' }];
  await d.act(() => tab.password.list());
  assert.deepEqual([tab.password.snapshot().list, tab.password.snapshot().listWhy, told(d)], [null, 'door_failed', ['s_back']]);
}));

test('her door begins to keep the openings: whoever came before that is still told by the count, and never twice', () => withDom(server, {}, async (d) => {
  const m = keeps([over('s_n', 'time', { new: true })], { signins: 2 }), tab = await page(d, m);
  await d.waitFor(() => d.q('[data-novie-gone="1"]') && told(d).length === 1, { what: 'the one before, and the one she kept' });
  await d.click(d.q('[data-novie-gone-read]'));
  await d.click(d.q('[data-novie-were-me]'));
  await d.waitFor(() => !d.q('[data-novie-openings]'), { what: 'answered' });
  m.she.signins = 3; m.she.openings = [opening('s_m', { new: true })]; // the answered one had to make room
  await d.act(() => tab.open());
  await d.waitFor(() => told(d).length === 1, { what: 'the new one' });
  assert.equal(!!d.q('[data-novie-gone]'), false);
}));

test('two tabs of one browser: what one has counted or answered, the other fetches', () => withDom(server, {}, async (d) => {
  const m = madeUp({ set: true, signins: 1 }), { NovieTab } = await d.ssr('/src/v2/data/novie-tab.ts');
  const one = new NovieTab('u1', m.deps), two = new NovieTab('u1', m.deps), hears = (key) => d.w.dispatchEvent(Object.assign(new d.w.Event('storage'), { key }));
  await one.open(); await two.open(); await tick();
  one.password.read();
  assert.deepEqual([one.password.snapshot().gone, two.password.snapshot().gone], [0, 1]);
  const before = m.steps('/sessions list').length;
  hears('noevia.v2.novieTab.signins.somebody-else'); await tick();
  assert.equal(m.steps('/sessions list').length, before);
  hears('noevia.v2.novieTab.signins.u1'); await tick();
  assert.equal(two.password.snapshot().gone, 0);
  one.close(); two.close();
  const after = m.steps('/sessions list').length;
  hears('noevia.v2.novieTab.signins.u1'); await tick();
  assert.equal(m.steps('/sessions list').length, after, 'nobody listens after a sign-out');
}));
