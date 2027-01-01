'use strict';
// The new front: the locked page (src/v2/next/chat/Locked.tsx) and "What opens her" (src/v2/next/menu/opens/OpensHer.tsx). Made-up door; what a press does is today's code, so here it is
// only whether it is reached, what is covered, and that nothing is claimed that nobody knows.
const test = require('node:test');
const assert = require('node:assert/strict');
const { startServer, withDom: plainDom } = require('./v2-dom-harness.cjs');

const withDom = (served, opts, body) => plainDom(served, opts, (d) => body({ ...d, click: async (el) => { if (el?.hasAttribute('data-armed')) await d.settle(10); await d.click(el); } }));
let server;
test.before(async () => { server = await startServer(); });
test.after(async () => { await server.close(); });

const soon = (ms = 4 * 3600000) => new Date(Date.now() + ms).toISOString();
const session = (id, more = {}) => ({ session: id, with: 'password', here: false, opened: soon(-60000), last: soon(0), until: soon(), name: 'Firefox, Windows', from: 'internet DE', new: false, ...more });
const MINE = session('s_me', { with: 'passkey', here: true, name: null, from: null });
const refuse = (code, status = 409) => new Response(JSON.stringify({ event: 'error', code, retry_after: null }), { status });

function madeUp(more = {}) {
  const she = { unlocked: false, can: true, set: true, keys: { most: 8, asking: null, list: [{ ask: null, name: null, at: null, noted: true }, { ask: 'k_2', name: 'iPhone', at: '2026-12-28T10:00:00Z', noted: true }] }, list: [MINE, session('s_pc'), session('s_tab')], ...more };
  const asked = [], touches = [];
  const deps = {
    fetch: async (url, init = {}) => {
      const p = url.replace('/api/novie-tab', ''), body = init.body ? JSON.parse(init.body) : undefined, step = `${p}${body?.step ? ` ${body.step}` : ''}`;
      asked.push({ step, body });
      const ok = (v) => (v instanceof Response ? v : new Response(JSON.stringify(v), { status: 200 }));
      if (she.down) throw new TypeError('Failed to fetch');
      if (p === '/status') return ok(she.unlocked ? { unlocked: true, until: soon(), novie: 'awake', wakes: null, runs: [], waiting: [], approval: null, ...(she.keys ? { keys: she.keys } : {}), ...(she.can ? { password: { set: she.set }, with: 'passkey', session: 's_me', signins: 0 } : {}) } : { unlocked: false });
      if (p.startsWith('/history')) return ok({ messages: [], older: null });
      if (step === '/unlock begin') return ok({ challenge_id: 'c_0', options: {} });
      if (step === '/unlock answer') { she.unlocked = true; return ok({ until: soon() }); }
      if (step === '/key can') return ok({ can: true });
      if (step === '/password can') return she.can ? ok({ can: true }) : refuse('bad_request', 400);
      if (step === '/password open') { she.unlocked = true; return ok({ until: soon(), with: 'password' }); }
      if (step === '/sessions list') return ok({ list: she.list });
      if (step === '/sessions close') { she.list = she.list.filter((s) => s.session !== body.session); return ok({ list: she.list }); }
      if (step === '/sessions not_me') { she.list = she.list.filter((s) => s.session !== body.session); she.set = false; return ok({ list: she.list }); }
      return refuse('not_found');
    },
    touch: async (options, phone) => { touches.push(phone === true); if (she.noTouch) throw Object.assign(new Error('no'), { name: she.noTouch }); return { id: 'k' }; },
    make: async () => { throw new Error('no'); },
    uuid: () => 'id', tab: () => 't1', now: () => Date.now(), visible: () => true, later: () => () => {}, opening: { take: () => false, still: () => false },
  };
  return { she, deps, asked, touches, steps: (name) => asked.filter((a) => a.step.startsWith(name)).map((a) => a.body) };
}
async function mount(d, m, what, { passkeys = true } = {}) {
  if (passkeys) d.w.PublicKeyCredential = function PublicKeyCredential() {}; else delete d.w.PublicKeyCredential;
  const { NovieTab } = await d.ssr('/src/v2/data/novie-tab.ts'), tab = new NovieTab('u1', m.deps);
  await d.mount(await what(tab));
  await d.waitFor(() => !d.q('[data-nx-checking]'), { what: 'an answer' });
  await d.settle(20);
  return tab;
}
const covered = (d) => async (tab) => { const { WhileLocked } = await d.ssr('/src/v2/next/chat/Locked.tsx'); return d.React.createElement(WhileLocked, { tab }, d.React.createElement('p', { 'data-hers': '' }, 'made-up words of hers')); };
const opens = (d) => async (tab) => { const { OpensHer } = await d.ssr('/src/v2/next/menu/opens/OpensHer.tsx'); return d.React.createElement(OpensHer, { tab }); };

test('locked, nothing of the page behind is there; the passkey is first, then the phone and the password, and a press opens her', () => withDom(server, {}, async (d) => {
  const m = madeUp(); await mount(d, m, covered(d));
  assert.equal(!!d.q('[data-hers]'), false);
  assert.equal(d.q('[data-nx-locked] h2').textContent, 'Novie is locked');
  const [passkey, phone, password] = ['[data-novie-unlock]', '[data-novie-phone]', '[data-novie-password]'].map((s) => d.q(s));
  assert.ok(passkey && phone && password);
  assert.ok(passkey.compareDocumentPosition(phone) & 4 && phone.compareDocumentPosition(password) & 4, 'in this order');
  assert.equal(d.qa('[data-nx-locked] input').length, 0, 'no box before he asks for it');
  assert.equal(d.q('[data-agent-stop]'), null, 'Stop earlier tasks is not on the locked page');
  const deny = d.q('[data-novie-first]');
  assert.ok(deny && /press Deny\./.test(deny.textContent));
  assert.ok(password.compareDocumentPosition(deny) & 4, 'Deny line stands below the buttons');
  await d.click(passkey);
  await d.waitFor(() => d.q('[data-hers]'), { what: 'the page behind' });
  assert.equal(!!d.q('[data-nx-locked]'), false);
  // She locks again, on another device for example: it is gone at once with the next look.
  m.she.unlocked = false; await d.act(() => d.w.dispatchEvent(new d.w.Event('online')));
  await d.waitFor(() => d.q('[data-nx-locked]'), { what: 'the lock' });
  assert.equal(!!d.q('[data-hers]'), false);
}));

test('the phone is asked for as the phone, and a passkey that comes to nothing says so and leaves every way open', () => withDom(server, {}, async (d) => {
  const m = madeUp({ noTouch: 'NotAllowedError' }); await mount(d, m, covered(d));
  await d.click(d.q('[data-novie-phone]')); await d.settle(20);
  assert.equal(m.touches.length, 1);
  assert.ok(d.q('.nx-lock-why').textContent.length > 0);
  assert.ok(d.q('[data-novie-unlock]') && d.q('[data-novie-phone]') && d.q('[data-novie-password]') && d.q('[data-novie-key]'));
  assert.equal(!!d.q('[data-hers]'), false);
}));

test('without passkeys the password stands there at once and no button that can’t work; an older door offers none', () => withDom(server, {}, async (d) => {
  const m = madeUp(); await mount(d, m, covered(d), { passkeys: false });
  assert.deepEqual([!!d.q('[data-novie-unlock]'), !!d.q('[data-novie-phone]'), !!d.q('[data-novie-word="open"]')], [false, false, true]);
  assert.doesNotMatch(d.q('[data-nx-locked]').textContent, /Your passkey opens/);
  await d.setValue(d.q('[data-novie-word="open"]'), 'green kettles sing');
  await d.act(async () => { d.q('[data-novie-password-form]').dispatchEvent(new d.w.Event('submit', { bubbles: true, cancelable: true })); });
  await d.waitFor(() => d.q('[data-hers]'), { what: 'the page behind' });
  assert.equal(m.steps('/password open').length, 1);
  await mount(d, madeUp({ can: false }), covered(d));
  assert.deepEqual([!!d.q('[data-novie-unlock]'), !!d.q('[data-novie-password]')], [true, false]);
}));

test('without https one sentence says where it works, and nothing stands beside it that can’t work here or says something else', () => withDom(server, {}, async (d) => {
  const says = () => d.q('.nx-lock-middle').textContent.trim();
  Object.defineProperty(d.w, 'isSecureContext', { value: false, configurable: true });
  for (const passkeys of [false, true]) {
    await mount(d, madeUp(), covered(d), { passkeys });
    await d.waitFor(() => d.q('[data-novie-password-https]'), { what: 'the sentence' });
    assert.equal(says(), 'Novie is lockedOpen Noevia by its https address to use a password here.', `passkeys: ${passkeys}`);
    assert.equal(d.qa('.nx-lock-middle :is(button, input)').length, 0);
  }
  // An older door knows no password: as it was.
  await mount(d, madeUp({ can: false }), covered(d));
  assert.deepEqual([!!d.q('[data-novie-password-https]'), !!d.q('[data-novie-unlock]')], [false, true]);
  // This very computer counts as safe, and the browser says so.
  Object.defineProperty(d.w, 'isSecureContext', { value: true, configurable: true });
  await mount(d, madeUp(), covered(d));
  assert.ok(d.q('[data-novie-unlock]') && !d.q('[data-novie-password-https]'));
}));

test('that she can’t be reached is no lock: the page behind says that itself', () => withDom(server, {}, async (d) => {
  await mount(d, madeUp({ down: true }), covered(d));
  assert.deepEqual([!!d.q('[data-hers]'), !!d.q('[data-nx-locked]')], [true, false]);
}));

test('what opens her: three rows in one card; each opens its own page; "Close all others" closes the others; older door hides rows 2 and 3', () => withDom(server, {}, async (d) => {
  const m = madeUp({ unlocked: true }), tab = await mount(d, m, opens(d));
  assert.equal(d.q('[data-nx-opens] h1').textContent, 'What opens her');
  assert.deepEqual(d.qa('[data-nx-opens-rows] .nx-row-title').map((e) => e.textContent), ['Add a device, or your phone', 'A password where no passkey works', 'What is open now, and close all others']);
  await d.click(d.q('[data-nx-opens-row="devices"]'));
  await d.waitFor(() => d.q('[data-novie-keys]'), { what: 'devices view' });
  assert.equal(d.w.document.activeElement, d.q('[data-nx-opens-back]'), 'focus moves to Back');
  assert.deepEqual(d.qa('[data-novie-keys] .nx-row-title').map((e) => e.textContent), ['Set up on Novie’s machine', 'iPhone']);
  assert.deepEqual(d.qa('[data-novie-keys] .nx-row-meta').map((e) => e.textContent), ['No day was noted', 'Added on 28 Dec 2026']);
  assert.match(d.q('[data-nx-opens-add]').textContent, /it offers “Add this device”/);
  await d.click(d.q('[data-nx-opens-back]'));
  assert.equal(d.w.document.activeElement, d.q('[data-nx-opens-row="devices"]'), 'focus returns to row');
  await d.click(d.q('[data-nx-opens-row="password"]'));
  await d.waitFor(() => d.q('[data-novie-password-change]'), { what: 'password view' });
  await d.click(d.q('[data-nx-opens-back]'));
  await d.click(d.q('[data-nx-opens-row="open"]'));
  await d.waitFor(() => d.q('[data-novie-sessions="3"]'), { what: 'what is open' });
  await d.click(d.q('[data-novie-close-others]')); await d.settle(30);
  assert.deepEqual(m.steps('/sessions close').map((b) => b.session), ['s_pc', 's_tab']);
  assert.ok(d.q('[data-novie-sessions="1"]'));
  // Today's notices ask for the list with `show`: that opens "What is open" without a window over it.
  await d.act(async () => { tab.keys.show(); }); await d.settle(20);
  assert.deepEqual([tab.keys.snapshot().listed, !!d.q('[role="dialog"]'), !!d.q('[data-novie-sessions]')], [false, false, true]);
  // Older door without passwords: only row 1 is shown; `show()` goes to devices.
  const oldTab = await mount(d, madeUp({ unlocked: true, can: false }), opens(d));
  assert.deepEqual(d.qa('[data-nx-opens-rows] .nx-row-title').map((e) => e.textContent), ['Add a device, or your phone']);
  await d.act(async () => { oldTab.keys.show(); }); await d.settle(20);
  assert.ok(d.q('[data-novie-keys]'));
}));

test('a new device notice stands above the rows and on a row’s page; "That wasn’t me" shows the sentence and form here and anew', () => withDom(server, {}, async (d) => {
  const m = madeUp({ unlocked: true, list: [MINE, session('s_new', { new: true, name: 'Phone, Safari' })] });
  await mount(d, m, opens(d));
  await d.waitFor(() => d.q('[data-novie-new-sign-in]'), { what: 'new device notice' });
  const notice = d.q('[data-novie-new-sign-in]'), rows = d.q('[data-nx-opens-rows]');
  assert.ok(notice.compareDocumentPosition(rows) & 4, 'notice stands before the rows');
  await d.click(d.q('[data-nx-opens-row="devices"]'));
  await d.waitFor(() => d.q('[data-novie-keys]'), { what: 'devices view' });
  const noticeOnRow = d.q('[data-novie-new-sign-in]'), keysSection = d.q('[data-novie-keys]');
  assert.ok(noticeOnRow && (noticeOnRow.compareDocumentPosition(keysSection) & 4), 'notice stays above the row page');
  await d.click(d.q('[data-novie-not-me]'));
  await d.waitFor(() => d.q('[data-novie-password-said="closed"]'), { what: 'closed sentence on this page' });
  assert.ok(d.q('[data-novie-password-new]'), 'form is open on this page');
  // Opened anew after the answer was given on another page (as when coming from Chat after `show()` was already cleared).
  const n = madeUp({ unlocked: true, list: [MINE, session('s_new', { new: true })] });
  const other = await mount(d, n, covered(d));
  await d.act(() => other.password.list());
  await d.act(() => other.password.notMe('s_new')); await d.settle(20);
  await d.act(async () => { other.keys.show(false); });
  await d.mount(await opens(d)(other));
  await d.waitFor(() => d.q('[data-novie-password-said="closed"]'), { what: 'the sentence on a page opened anew' });
  assert.ok(d.q('[data-novie-password-new]'), 'form is open on a page opened anew');
}));

test('Back wipes a typed new password and closes the form', () => withDom(server, {}, async (d) => {
  const m = madeUp({ unlocked: true });
  const tab = await mount(d, m, opens(d));
  await d.click(d.q('[data-nx-opens-row="password"]'));
  await d.waitFor(() => d.q('[data-novie-password-change]'), { what: 'password view' });
  await d.click(d.q('[data-novie-password-change]'));
  await d.waitFor(() => d.q('[data-novie-word="first"]'), { what: 'new password box' });
  await d.setValue(d.q('[data-novie-word="first"]'), 'unfinished secret');
  assert.equal(tab.password.typed('first'), 'unfinished secret');
  await d.click(d.q('[data-nx-opens-back]'));
  await d.waitFor(() => d.q('[data-nx-opens-rows]'), { what: 'rows again' });
  assert.equal(tab.password.typed('first'), '');
  await d.click(d.q('[data-nx-opens-row="password"]'));
  await d.waitFor(() => d.q('[data-novie-password-change]'), { what: 'form is closed' });
  assert.equal(d.q('[data-novie-password-new]'), null);
  await d.click(d.q('[data-novie-password-change]'));
  await d.waitFor(() => d.q('[data-novie-word="first"]'), { what: 'new password box again' });
  assert.equal(d.q('[data-novie-word="first"]').value, '');
}));

test('what opens her, while she is locked or nobody can say it', () => withDom(server, {}, async (d) => {
  await mount(d, madeUp(), opens(d));
  assert.deepEqual([!!d.q('[data-nx-locked]'), !!d.q('[data-nx-opens]')], [true, false]);
  for (const more of [{ unlocked: true, keys: null }, { down: true }]) {
    const m = madeUp(more); await mount(d, m, opens(d));
    assert.match(d.q('[data-nx-opens-unknown]').textContent, /Can’t tell right now what opens her/);
    assert.equal(d.qa('[data-nx-opens-rows] button').length, 0);
    Object.assign(m.she, { unlocked: true, down: false, keys: madeUp().she.keys });
    await d.click(d.q('[data-nx-opens-unknown] button'));
    await d.waitFor(() => d.qa('[data-nx-opens-rows] button').length === 3, { what: 'the three rows' });
  }
}));

test('what opens her leaves room for the sky only when open, not when locked', () => withDom(server, {}, async (d) => {
  await mount(d, madeUp(), opens(d));
  assert.equal(d.q('[data-sky-scroll]'), null);
  assert.equal(d.q('[data-sky-stage]'), null);

  await mount(d, madeUp({ unlocked: true }), opens(d));
  const scroller = d.q('[data-sky-scroll]');
  const stage = d.q('[data-sky-stage]');
  const page = d.q('[data-nx-opens]');
  assert.ok(scroller && stage && page);
  assert.equal(scroller.firstElementChild, stage);
  assert.ok(scroller.contains(page));
  assert.ok(stage.compareDocumentPosition(page) & 4, 'stage precedes the page heading');
}));

test('passkey list renders novie.keys.since when at is present and novie.keys.noDay in .nx-row-meta when at is missing', () => withDom(server, {}, async (d) => {
  const dated = '2026-12-28T10:00:00Z';
  const m = madeUp({
    unlocked: true,
    keys: {
      most: 8,
      asking: null,
      list: [
        { ask: 'k_dated', name: 'MacBook', at: dated, noted: true },
        { ask: null, name: null, at: null, noted: true },
        { ask: 'k_undef', name: 'Old Key', at: undefined, noted: true },
        { ask: 'k_empty', name: 'Empty Day', at: '', noted: true },
        { ask: 'k_invalid', name: 'Invalid Day', at: 'invalid', noted: true },
        { ask: 'k_not_a_date', name: 'Not A Date', at: 'not-a-date', noted: true },
      ],
    },
  });
  await mount(d, m, opens(d));
  await d.click(d.q('[data-nx-opens-row="devices"]'));
  await d.waitFor(() => d.q('[data-novie-keys]'), { what: 'devices view' });
  const { formatDay } = await d.ssr('/src/v2/i18n/format.ts');
  const metas = d.qa('[data-novie-keys] li .nx-row-meta').map((el) => el.textContent);
  assert.deepEqual(metas, [
    `Added on ${formatDay(new Date(dated), 'en-GB')}`,
    'No day was noted',
    'No day was noted',
    'No day was noted',
    'No day was noted',
    'No day was noted',
  ]);
  for (const text of metas) {
    assert.ok(text.trim().length > 0, 'row meta is never blank');
    assert.ok(!/^Added on\s*$/.test(text), 'row meta never renders an incomplete "Added on " label');
  }

  await d.ssr('/src/v2/i18n/novie/index.ts');
  const { SUPPORTED, lookup } = await d.ssr('/src/v2/i18n/registry.ts');
  assert.equal(SUPPORTED.length, 10, 'expected 10 supported locales');
  const ownTableExports = {
    'en-GB': ['/src/v2/i18n/novie/en-GB.ts', 'EN_GB_NOVIE'],
    'de-DE': ['/src/v2/i18n/novie/de-DE.ts', 'DE_DE_NOVIE'],
    'es-ES': ['/src/v2/i18n/novie/es-ES.ts', 'ES_ES_NOVIE'],
    'fr-FR': ['/src/v2/i18n/novie/fr-FR.ts', 'FR_FR_NOVIE'],
    'it-IT': ['/src/v2/i18n/novie/it-IT.ts', 'IT_IT_NOVIE'],
    'nb-NO': ['/src/v2/i18n/novie/nb-NO.ts', 'NB_NO_NOVIE'],
    'nl-NL': ['/src/v2/i18n/novie/nl-NL.ts', 'NL_NL_NOVIE'],
    'pt-BR': ['/src/v2/i18n/novie/pt-BR.ts', 'PT_BR_NOVIE'],
    'sv-SE': ['/src/v2/i18n/novie/sv-SE.ts', 'SV_SE_NOVIE'],
  };
  for (const locale of SUPPORTED) {
    if (locale === 'en-US') {
      const usMod = await d.ssr('/src/v2/i18n/novie/en-US.ts');
      const val = usMod.EN_US_NOVIE['novie.keys.noDay'] ?? lookup(locale, 'novie.keys.noDay');
      assert.ok(typeof val === 'string' && val.trim().length > 0, `novie.keys.noDay missing for ${locale}`);
    } else {
      const [file, exportName] = ownTableExports[locale];
      const mod = await d.ssr(file);
      const val = mod[exportName]?.['novie.keys.noDay'];
      assert.ok(typeof val === 'string' && val.trim().length > 0, `novie.keys.noDay missing for ${locale}`);
    }
  }
}));
