'use strict';
// Her recovery code on the page (src/v2/data/novie-recovery.ts, surfaces/RecoveryCode.tsx): one touch, shown once, kept nowhere, and what is said when he leaves it without a word. Made-up codes only.
const test = require('node:test');
const assert = require('node:assert/strict');
const { startServer, withDom } = require('./v2-dom-harness.cjs');

let server;
test.before(async () => { server = await startServer(); });
test.after(async () => { await server.close(); });

const FIRST = '4K7M-PQ2R-MADE-0000-AAAA-BBBB-CCCC', SECOND = '9Z8Y-7X6W-MADE-1111-DDDD-EEEE-FFFF';
const tick = async (n = 10) => { for (let i = 0; i < n; i += 1) await new Promise((r) => { setImmediate(r); }); };

async function made(d, { has = false, user = 'u1', ...more } = {}) {
  const { Recovery } = await d.ssr('/src/v2/data/novie-recovery.ts'), { RecoveryCode, RecoveryLeft } = await d.ssr('/src/v2/surfaces/RecoveryCode.tsx');
  const it = { codes: [FIRST, SECOND], asked: [], touches: 0, locked: 0, windows: 0, open: true, ...more };
  const recovery = new Recovery(user, {
    ask: async (path, body) => { it.asked.push(body); if (it.says?.[body.step]) return it.says[body.step](body); return body.step === 'code_begin' ? { challenge_id: 'c_1', options: {} } : { code: it.codes.shift() }; },
    touch: async (begin) => { const a = await begin(); it.touches += 1; if (it.noTouch) throw { code: it.noTouch }; return { challenge_id: a.challenge_id, credential: { id: 'k' } }; },
    locked: () => { it.locked += 1; },
  });
  let draw;
  const tab = { recovery, keys: { show: () => { it.windows += 1; } } }, el = d.React.createElement;
  function Page() { const [, again] = d.React.useState({}); draw = again; return el('div', null, el(RecoveryLeft, { tab }), it.open ? el(RecoveryCode, { tab }) : null); }
  await d.act(async () => { recovery.told({ with: 'passkey', password: { set: true, recovery: has } }); });
  await d.mount(el(Page));
  const press = async (sel) => { await d.settle(10); await d.click(d.q(sel)); await d.act(() => tick()); };
  return {
    it, recovery, press, make: () => press('[data-novie-recovery-make]'), shown: () => d.q('[data-novie-recovery-code]')?.textContent ?? null,
    window: (open) => d.act(async () => { it.open = open; draw({}); }),
    anywhere: (code) => [d.w.document.documentElement.outerHTML, JSON.stringify(recovery.snapshot()), recovery.code(), JSON.stringify({ ...d.w.localStorage }), JSON.stringify({ ...d.w.sessionStorage }), d.w.location.href, d.w.document.title].some((x) => x.includes(code) || x.includes(code.replace(/-/g, ''))),
    stores: (code) => [JSON.stringify(recovery.snapshot()), JSON.stringify({ ...d.w.localStorage }), JSON.stringify({ ...d.w.sessionStorage }), d.w.location.href].some((x) => x.includes(code)),
  };
}

test('the first one: one touch, shown whole, held in no store; "I have written it down" ends it', () => withDom(server, {}, async (d) => {
  const p = await made(d);
  assert.match(d.q('[data-novie-recovery="false"]').textContent, /There is no recovery code yet/);
  await p.make();
  assert.deepEqual([p.it.touches, p.it.asked.map((a) => a.step)], [1, ['code_begin', 'code']]);
  assert.deepEqual(p.it.asked[1], { step: 'code', challenge_id: 'c_1', credential: { id: 'k' } });
  assert.equal(p.shown(), FIRST);
  assert.match(d.q('[data-novie-recovery="shown"]').textContent, /on paper.*shown only now.*Whoever has it can open Novie/);
  assert.equal(p.stores(FIRST), false, 'in no store, no address, and not in what is drawn from');
  await p.press('[data-novie-recovery-written]');
  assert.deepEqual([p.shown(), p.anywhere(FIRST), !!d.q('[data-novie-recovery-left]')], [null, false, false]);
  assert.match(d.q('[data-novie-recovery="true"]').textContent, /There is a recovery code/);
}));

test('left without a word: it is gone, and the page says so there and above the talk, also after a reload, until he answers', () => withDom(server, {}, async (d) => {
  for (const leave of [(p) => p.window(false), (p) => d.act(async () => { d.w.dispatchEvent(new d.w.Event('pagehide')); }), (p) => d.act(async () => { p.recovery.locked(); p.recovery.told({ with: 'passkey', password: { recovery: true } }); })]) {
    d.w.localStorage.clear();
    const p = await made(d);
    await p.make(); await leave(p);
    assert.equal(p.anywhere(FIRST), false);
    assert.match(d.q('[data-novie-recovery-left]').textContent, /isn’t shown again.*make a new one/);
    await p.window(true);
    assert.equal(p.shown(), null, 'coming back doesn’t show it');
  }
  const q = await made(d, { has: true });
  assert.ok(d.q('[data-novie-recovery-left]'), 'after a reload too');
  // He has said already that it is gone, so nobody asks him again whether the old one may end.
  await q.make();
  assert.equal(q.shown(), FIRST);
  await q.press('[data-novie-recovery-written]');
  const r = await made(d, { has: true });
  assert.equal(!!d.q('[data-novie-recovery-left]'), false);
  assert.equal(r.shown(), null);
  // Another account in this browser hears nothing of it.
  const s = await made(d); await s.make(); await s.window(false);
  await made(d, { has: true, user: 'u2' });
  assert.equal(!!d.q('[data-novie-recovery-left]'), false);
}));

test('a new one ends the old: that is said before he presses, and cancelling makes none', () => withDom(server, {}, async (d) => {
  const p = await made(d, { has: true });
  await p.make();
  assert.match(d.q('[data-novie-recovery-asks]').textContent, /stops working at once/);
  assert.equal(p.it.asked.length, 0);
  await d.click(d.qa('[data-novie-recovery] button').at(-1));
  assert.deepEqual([!!d.q('[data-novie-recovery-asks]'), p.it.asked.length], [false, 0]);
  await p.make(); await p.make();
  assert.equal(p.shown(), FIRST);
}));

test('without an answer nobody claims that the old one still works; before the touch nothing has changed', () => withDom(server, {}, async (d) => {
  const p = await made(d, { has: true, says: { code: async () => { throw { code: 'lost' }; } } });
  await p.make(); await p.make();
  assert.match(d.q('[data-novie-recovery="true"]').textContent, /the old one no longer works\. Make a new one/);
  p.it.says = { code: async () => ({ code: '' }) };
  await p.make();
  assert.match(d.q('[data-novie-recovery="true"]').textContent, /No answer came back/, 'nor for one that says nothing');
  p.it.says = null;
  await p.make();
  assert.equal(p.shown(), FIRST);
  const q = await made(d, { noTouch: 'cancelled' });
  await q.make();
  assert.deepEqual([q.shown(), q.it.asked.map((a) => a.step), d.q('[data-novie-recovery-why]').dataset.novieRecoveryWhy], [null, ['code_begin'], 'cancelled']);
  assert.doesNotMatch(d.q('[data-novie-recovery]').textContent, /No answer came back/);
}));

test('while the app is put aside the code isn’t drawn, and it stands there again when he is back', () => withDom(server, {}, async (d) => {
  const p = await made(d); await p.make();
  const turn = (to) => d.act(async () => { Object.defineProperty(d.w.document, 'visibilityState', { value: to, configurable: true }); d.w.document.dispatchEvent(new d.w.Event('visibilitychange')); });
  await turn('hidden');
  assert.equal(d.w.document.documentElement.outerHTML.includes('4K7M'), false);
  await turn('visible');
  assert.equal(p.shown(), FIRST);
}));

test('an answer that comes after the lock is shown to nobody; with the password, or at an older door, there is nothing of it', () => withDom(server, {}, async (d) => {
  let late;
  const p = await made(d, { says: { code: () => new Promise((r) => { late = () => r({ code: FIRST }); }) } });
  await p.make();
  await d.act(async () => { p.recovery.locked(); late(); await tick(); });
  await d.act(async () => { p.recovery.told({ with: 'passkey', password: { recovery: true } }); });
  assert.deepEqual([p.shown(), p.anywhere(FIRST), !!d.q('[data-novie-recovery-left]')], [null, false, true], 'but he hears that one was made');
  for (const said of [{ with: 'password', password: { recovery: true } }, { with: 'passkey', password: { set: true } }, { with: 'passkey' }]) {
    await d.act(async () => { p.recovery.told(said); });
    assert.equal(!!d.q('[data-novie-recovery]') || !!d.q('[data-novie-recovery-left]'), false, JSON.stringify(said));
  }
}));
