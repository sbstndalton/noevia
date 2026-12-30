'use strict';
// "Type it fresh" (src/v2/data/novie-fresh.ts, surfaces/FreshPassword.tsx): her password or the recovery code for exactly one thing, in the place of the passkey's touch. The names begin
// with the row of the list the condition belongs to (3 Allow once, 4 Diary, 7 a new device, 8 "That was me", 9 many tries; "all" for every place). Made-up words only.
const test = require('node:test');
const assert = require('node:assert/strict');
const { startServer, withDom } = require('./v2-dom-harness.cjs');

let server;
test.before(async () => { server = await startServer(); });
test.after(async () => { await server.close(); });

const WORD = 'green kettles sing', CODE = 'made-up code 4711';
const tick = async (n = 10) => { for (let i = 0; i < n; i += 1) await new Promise((r) => { setImmediate(r); }); };

/** A place for one thing on a page of its own, and what a door would do with it. */
async function place(d, { what = 'once', of = 'q_1', ...props } = {}) {
  const { Fresh } = await d.ssr('/src/v2/data/novie-fresh.ts'), { FreshPassword } = await d.ssr('/src/v2/surfaces/FreshPassword.tsx'), { useState } = d.React;
  const it = { ends: 0, clock: 0, looks: 0, locked: 0, sent: [], timers: [], answer: async () => {} };
  let draw;
  const fresh = new Fresh({
    ends: () => it.ends, pause: (s) => { it.ends = s ? Date.now() + it.clock + s * 1000 : 0; draw?.({}); }, now: () => Date.now() + it.clock,
    later: (fn, ms) => { const t = { fn, ms, on: true }; it.timers.push(t); return () => { t.on = false; }; }, look: async () => { it.looks += 1; }, locked: () => { it.locked += 1; },
  });
  const send = (word, kind) => { it.sent.push({ word, kind, what: it.props.what, of: it.props.of }); return it.answer(word, kind); };
  it.props = { what, of, door: 'takes', ...props };
  function Page() { const [, again] = useState({}); draw = again; return it.gone ? d.React.createElement('p', null, 'another page') : d.React.createElement(FreshPassword, { fresh, ends: it.ends, send, ...it.props }); }
  await d.mount(d.React.createElement('div', { onKeyDown: (e) => { if (e.key === 'Escape') it.window = 'closed'; } }, d.React.createElement(Page)));
  const box = () => d.q('[data-novie-word="fresh"]');
  return {
    it, fresh, box,
    again: (next = {}) => d.act(async () => { Object.assign(it.props, next); draw({}); }),
    leave: () => d.act(async () => { it.gone = true; draw({}); }),
    open: (kind = 'password') => d.click(d.q(`[data-novie-fresh-open="${kind}"]`)),
    type: (word = WORD) => d.setValue(box(), word),
    enter: () => d.act(async () => { d.q('form[data-novie-fresh]').dispatchEvent(new d.w.Event('submit', { bubbles: true, cancelable: true })); await tick(); }),
    why: () => d.q('[data-novie-fresh-why]')?.dataset.novieFreshWhy ?? null,
    anywhere: (word = WORD) => [d.w.document.documentElement.outerHTML, JSON.stringify(fresh.snapshot()), JSON.stringify({ ...d.w.localStorage }), JSON.stringify({ ...d.w.sessionStorage }), d.w.location.href, fresh.typed(), ...d.qa('input').map((i) => i.value)].some((x) => x.includes(word)),
  };
}
const refuse = (code, retryAfter = null) => async () => { throw { code, retryAfter }; };

test('all: one press opens the box in the same place, with the focus in it and the action in its words; Escape closes only the box', () => withDom(server, {}, async (d) => {
  const p = await place(d);
  assert.equal(d.q('[data-novie-fresh-open]').textContent, 'Use a password instead');
  await p.open();
  assert.ok(d.w.document.activeElement === p.box());
  assert.equal(d.w.document.querySelector(`label[for="${p.box().id}"]`).textContent, 'Password for Novie, to allow this once');
  assert.equal(d.q('[data-novie-fresh-send]').textContent, 'Allow once');
  assert.match(d.w.document.getElementById(p.box().getAttribute('aria-describedby')).textContent, /Only for this, once/);
  assert.deepEqual([p.box().type, p.box().autocomplete, d.q('[autocomplete="username"]').value, d.q('form').method], ['password', 'current-password', 'Novie', 'post']);
  await d.act(async () => { p.box().dispatchEvent(new d.w.KeyboardEvent('keydown', { key: 'Escape', bubbles: true, cancelable: true })); });
  assert.deepEqual([!!p.box(), p.it.window], [false, undefined], 'the window around it stays');
  assert.ok(d.w.document.activeElement === d.q('[data-novie-fresh-open]'), 'back where he came from');
}));

test('3: one entry is one action: the word goes with it, is gone at once, and a second press has nothing to send', () => withDom(server, {}, async (d) => {
  const p = await place(d);
  let done;
  p.it.answer = () => new Promise((r) => { done = r; });
  await p.open(); await p.type(); await p.enter();
  assert.deepEqual(p.it.sent, [{ word: WORD, kind: 'password', what: 'once', of: 'q_1' }]);
  assert.equal(p.anywhere(), false, 'gone while nobody has answered yet');
  assert.ok(p.box(), 'and nothing looks done');
  assert.equal(d.q('[data-novie-fresh-send]').disabled, true);
  await d.act(async () => { p.fresh.type('fresh', WORD); }); await p.enter();
  assert.deepEqual([p.it.sent.length, p.fresh.typed()], [1, ''], 'no second one meanwhile, and nothing is taken in');
  await d.act(async () => { done(); await tick(); });
  assert.equal(!!p.box(), false);
  await p.open(); await p.enter();
  assert.equal(p.it.sent.length, 1, 'the next thing needs it typed again');
}));

test('3: another question while he types empties and closes the box, and nothing of it goes to the new one', () => withDom(server, {}, async (d) => {
  const p = await place(d);
  await p.open(); await p.type();
  await p.again({ of: 'q_2' });
  assert.deepEqual([!!p.box(), p.anywhere()], [false, false]);
  // Back to the first one: it doesn't stand there again.
  await p.again({ of: 'q_1' });
  assert.equal(!!p.box(), false);
  // The answer for a question that is over says nothing at the next one.
  let late;
  p.it.answer = () => new Promise((_, no) => { late = () => no({ code: 'wrong', retryAfter: 30 }); });
  await p.open(); await p.type(); await p.enter();
  await p.again({ of: 'q_2' }); await p.open();
  await d.act(async () => { late(); await tick(); });
  assert.equal(p.why(), null);
  assert.ok(d.q('[data-novie-pause]'), 'but the pause counts everywhere');
  // Nor does a yes for it take away what he types for the new one.
  p.it.ends = 0; await p.again();
  let yes;
  p.it.answer = () => new Promise((r) => { yes = r; });
  await p.type(); await p.enter();
  await p.again({ of: 'q_3' }); await p.open(); await p.type();
  await d.act(async () => { yes(); await tick(); });
  assert.deepEqual([!!p.box(), p.box()?.value], [true, WORD]);
}));

test('3: before he has read it to its end, or after its time, Enter sends nothing either', () => withDom(server, {}, async (d) => {
  const p = await place(d, { held: true });
  await p.open(); await p.type(); await p.enter();
  assert.deepEqual([p.it.sent.length, d.q('[data-novie-fresh-send]').disabled], [0, true]);
  await p.again({ held: false }); await p.enter();
  assert.equal(p.it.sent.length, 1);
}));

test('4: for the Diary the box says that it opens only that', () => withDom(server, {}, async (d) => {
  const p = await place(d, { what: 'diary', of: 'diary' });
  await p.open();
  assert.match(d.q('form').textContent, /to open the Diary with her.*opens only the Diary with her, and that locks again by itself/);
  assert.equal(d.q('[data-novie-fresh-send]').textContent, 'Open the Diary');
}));

test('7: a lasting key is let in by the recovery code, and never by the password', () => withDom(server, {}, async (d) => {
  const p = await place(d, { what: 'key', of: 'k_1', code: true });
  assert.deepEqual(d.qa('[data-novie-fresh-open]').map((b) => b.dataset.novieFreshOpen), ['code']);
  await d.act(async () => { p.fresh.open('key', 'k_1'); });
  assert.equal(!!p.box(), false, 'not by any other way');
  await p.open('code');
  assert.deepEqual([p.box().autocomplete, !!d.q('[autocomplete="username"]')], ['off', false], 'no manager keeps it');
  await p.type(CODE); await p.enter();
  assert.deepEqual(p.it.sent, [{ word: CODE, kind: 'code', what: 'key', of: 'k_1' }]);
  await p.again({ door: 'none', code: false });
  assert.equal(!!d.q('[data-novie-fresh-none]'), false, 'nothing here about setting a password');
}));

test('9: a wrong one says that nothing was done, and its pause holds in every place', () => withDom(server, {}, async (d) => {
  const p = await place(d);
  p.it.answer = refuse('wrong', 30);
  await p.open(); await p.type(); await p.enter();
  assert.equal(d.q('[role="alert"]').textContent, 'That isn’t her password. Nothing was done.');
  assert.equal(p.box().value, '', 'typed anew');
  assert.match(d.q('[data-novie-pause]').textContent, /0:30/);
  await p.type(); await p.enter();
  assert.equal(p.it.sent.length, 1, 'nothing is sent meanwhile');
  // Not by another way than the button either.
  assert.equal(await p.fresh.enter(async () => { p.it.sent.push('past it'); }), false);
  assert.equal(p.it.sent.length, 1);
  // Another place on the same page.
  await p.again({ what: 'known', of: 's_1' });
  assert.equal(!!p.box(), false);
  await p.open(); await p.type(); await p.enter();
  assert.deepEqual([p.it.sent.length, d.q('[data-novie-fresh-send]').disabled], [1, true]);
  p.it.answer = async () => {}; p.it.ends = 0;
  await p.again(); await p.type(); await p.enter();
  assert.equal(p.it.sent.length, 2);
}));

test('9: the recovery code is never paused, a wrong one leaves the pause as it is, and the right one ends it', () => withDom(server, {}, async (d) => {
  const p = await place(d, { code: true });
  p.it.answer = refuse('wrong', 30);
  await p.open(); await p.type(); await p.enter();
  const until = p.it.ends;
  assert.ok(until > Date.now());
  await d.click(d.q('[data-novie-fresh-cancel]'));
  await p.open('code');
  assert.equal(!!d.q('[data-novie-pause]'), false, 'no pause for this one');
  p.it.answer = refuse('wrong');
  await p.type(CODE); await p.enter();
  assert.deepEqual([p.it.sent.length, p.it.sent[1].kind, p.it.ends], [2, 'code', until], 'sent, and the password still waits');
  assert.equal(d.q('[role="alert"]').textContent, 'That isn’t the recovery code. Nothing was done.');
  p.it.answer = async () => {};
  await p.type(CODE); await p.enter();
  assert.deepEqual([p.it.sent.length, p.it.ends, !!p.box()], [3, 0, false]);
}));

test('all: when nobody can say whether it was done, the page looks, says so, and sends nothing again', () => withDom(server, {}, async (d) => {
  const p = await place(d);
  for (const [i, code] of ['lost', 'away', 'door_failed', 'update', undefined].entries()) {
    p.it.answer = async () => { throw code ? { code } : new TypeError('Failed to fetch'); };
    if (!p.box()) await p.open();
    await p.type(); await p.enter();
    assert.deepEqual([p.why(), p.it.looks, p.it.sent.length, p.anywhere()], ['lost', i + 1, i + 1, false], String(code));
    assert.doesNotMatch(d.q('[role="alert"]').textContent, /Nothing was done/);
  }
  p.it.answer = refuse('approval_over');
  await p.type(); await p.enter();
  assert.match(d.q('[role="alert"]').textContent, /Nothing was done/);
  assert.equal(p.it.looks, 5);
  p.it.answer = refuse('locked');
  await p.type(); await p.enter();
  assert.deepEqual([!!p.box(), p.it.locked], [false, 1]);
}));

test('all: what he types is nowhere but in the box, and gone when he cancels, leaves, puts the page away or does nothing for two minutes', () => withDom(server, {}, async (d) => {
  const p = await place(d), typed = async () => { if (!p.box()) await p.open(); await p.type(); };
  await typed();
  assert.equal(d.w.document.documentElement.outerHTML.includes(WORD), false, 'in no attribute');
  assert.equal(JSON.stringify([p.fresh.snapshot(), { ...d.w.localStorage }, { ...d.w.sessionStorage }]).includes(WORD), false);
  await d.click(d.q('[data-novie-fresh-cancel]')); assert.equal(p.anywhere(), false, 'cancelled');
  await typed(); await d.act(async () => { d.w.dispatchEvent(new d.w.Event('pagehide')); }); assert.deepEqual([!!p.box(), p.anywhere()], [false, false], 'put away');
  await typed();
  const waiting = p.it.timers.filter((t) => t.on);
  assert.deepEqual(waiting.map((t) => t.ms), [120000], 'one clock, from the last letter');
  await d.act(async () => { waiting[0].fn(); }); assert.deepEqual([!!p.box(), p.anywhere()], [false, false], 'two minutes');
  await typed(); await p.leave(); assert.equal(p.anywhere(), false, 'another page');
}));

test('all: no password set says where to set one; an older door shows nothing that can’t work', () => withDom(server, {}, async (d) => {
  const p = await place(d, { door: 'none' });
  assert.equal(!!d.q('button'), false);
  assert.match(d.q('[data-novie-fresh-none]').textContent, /under “What opens her”/);
  await p.again({ door: 'older', code: true });
  assert.deepEqual([!!d.q('button'), d.q('[data-novie-fresh]').textContent], [false, '']);
}));
