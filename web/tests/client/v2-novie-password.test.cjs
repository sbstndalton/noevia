'use strict';
// A password for Novie's page (src/v2/data/novie-password.ts, surfaces/NoviePassword.tsx): the second way in, first only where the browser has no passkeys; what is said of a
// wrong one and for how long; where the typed words are and when they are gone; that only a passkey sets it; and that what is open is what her door says. Made-up server and words.
const test = require('node:test');
const assert = require('node:assert/strict');
const { startServer, withDom } = require('./v2-dom-harness.cjs');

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
    '/password can': () => ({ can: she.set !== null }),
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
      if (p === '/status') return ok(she.unlocked ? { unlocked: true, until: she.until ?? soon(), novie: 'awake', wakes: null, runs: she.runs, waiting: [], approval: she.approval ?? null, keys: she.keys, ...(she.set === null ? {} : { password: { set: she.set, ...(she.names ? { seen_names: true } : {}) }, with: she.how, session: she.session, signins: she.signins }), ...('tap' in she ? { once_touch: she.tap } : {}) } : { unlocked: false });
      if (p.startsWith('/history')) return ok({ messages: [], older: null });
      if (p === '/unlock') { if (body.step === 'begin') return ok({ challenge_id: 'c_0', options: {} }); she.unlocked = true; she.how = 'passkey'; return ok({ until: soon() }); }
      if (step === '/key can') return ok({ can: true });
      return answers[step] ? ok(answers[step](body)) : refuse('not_found');
    },
    touch: async (options) => { touches.push(options); if (she.noTouch) throw Object.assign(new Error('no'), { name: she.noTouch }); return { id: 'k' }; },
    make: async () => { throw new Error('no'); },
    uuid: () => 'id', tab: () => 't1', now: () => Date.now() + clock, visible: () => true, later: () => () => {}, opening: { take: () => false, still: () => false },
  };
  const steps = (name) => asked.filter((a) => `${a.p} ${a.body?.step}`.startsWith(name)).map((a) => a.body);
  return { she, says, asked, touches, deps, steps, later: (ms) => { clock += ms; } };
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
  assert.match(why(), /Open Novie with a passkey once/);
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
  assert.match(row('s_1').textContent, /Firefox, Windows.*Opened with the password.*from outside your home network, roughly from Germany/);
  assert.match(row('s_2').textContent, /PC<U\+202E> <b>x<\/b>.*<i>y<\/i>/);
  assert.equal(!!row('s_2').querySelector('p b, i'), false, 'foreign words are plain text');
  assert.match(row('s_1').querySelector('button').getAttribute('aria-label'), /^Close: Firefox, Windows, since /);
  // Her door says that it is still there: then it is.
  m.says['/sessions close'] = () => ({ list: m.she.list });
  await d.click(row('s_1').querySelector('button'));
  await d.settle(20);
  assert.ok(row('s_1'));
  assert.match(d.q('[data-novie-sessions]').textContent, /It is still open/);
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
  delete m.says['/sessions list'];
  await d.act(() => tab.password.list());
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
