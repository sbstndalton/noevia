'use strict';
// One order and one pair of words for every permission question (critique of Dec 24, 2026, finding 1; Security's conditions of the same evening):
// 1. a press counts only half a second after its button appeared or moved, 2. what allows waits for the end of the request, Decline never does,
// 3. the lasting answer is never pressed where another button stood a moment before. And the focus is never put on an answer, nor does a held key allow.
const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const { startServer, withDom } = require('./v2-dom-harness.cjs');

const V2 = path.join(__dirname, '../../src/v2');
let server;
test.before(async () => { server = await startServer(); });
test.after(async () => { await server.close(); });

const at = (x, y = 0) => ({ x, y, w: 100, h: 44 });

test('the guard: appearing, moving and coming to life start the clock again; the lasting answer waits twice as long; Decline waits only when it appears', async () => {
  const { AnswerGuard, ARM } = await server.ssrLoadModule('/src/v2/lib/answer-guard.ts');
  assert.deepEqual({ ...ARM }, { ms: 500, always: 1000 });
  let now = 0;
  const g = new AnswerGuard(() => now);
  const all = (y, on = true) => { g.see('decline', at(0, y)); g.see('once', at(200, y), on); g.see('always', at(0, y - 60), on); };
  const counts = () => ['decline', 'once', 'always'].filter((k) => g.counts(k));
  assert.deepEqual(counts(), [], 'nothing is there yet');
  all(100); now = 499; all(100);
  assert.deepEqual(counts(), []);
  now = 500; all(100);
  assert.deepEqual(counts(), ['decline', 'once']);
  now = 1000; all(100);
  assert.deepEqual(counts(), ['decline', 'once', 'always']);
  all(140); // the page grew above it
  assert.deepEqual(counts(), ['decline'], 'on a page that keeps moving Decline still works');
  now = 1499; all(140); assert.deepEqual(counts(), ['decline']);
  now = 1500; all(140); assert.deepEqual(counts(), ['decline', 'once']);
  all(141); now = 2000; all(141); // a rounded pixel
  assert.deepEqual(counts(), ['decline', 'once', 'always']);
  for (let i = 1; i <= 4; i++) { now += 50; all(141 + i); } // a slow slide, one pixel at a time
  assert.deepEqual(counts(), ['decline']);
  now = 5000; all(145, false); assert.deepEqual(counts(), ['decline'], 'off');
  all(145); assert.deepEqual(counts(), ['decline'], 'just came to life');
  now = 5500; all(145); assert.deepEqual(counts(), ['decline', 'once']);
  g.see('once', null); g.see('once', at(200, 145)); assert.deepEqual(counts(), ['decline'], 'gone and back again');
  now = 9000; all(145); g.reset(); all(145);
  assert.deepEqual(counts(), [], 'another question: also Decline is a new button');
});

/** The buttons with places of their own, which jsdom has not got. `where` says where each stands. */
async function mount(d, props, where = {}) {
  const { Answers } = await d.ssr('/src/v2/components/Answers.tsx');
  const place = { deny: [0, 100], approve: [200, 100], more: [0, 40], ...where };
  d.w.HTMLElement.prototype.getBoundingClientRect = function () { const [x, y] = place[this.dataset?.answer] ?? [0, 0]; return { x, y, width: 100, height: 44, left: x, top: y, right: x + 100, bottom: y + 44 }; };
  const got = [];
  const say = (v) => () => got.push(v);
  const all = (over = {}) => ({ id: 'q1', read: true, decline: { onAnswer: say('deny') }, once: { onAnswer: say('once') }, always: { onAnswer: say('always'), scope: 'in this chat' }, ...props, ...over });
  const draw = (over) => d.mount(d.React.createElement(Answers, all(over)));
  await draw();
  const b = (k) => d.q(`[data-answer="${k}"]`);
  const down = (k) => d.act(async () => { b(k).dispatchEvent(new d.w.MouseEvent('pointerdown', { bubbles: true })); });
  const up = (k) => d.act(async () => { b(k).dispatchEvent(new d.w.MouseEvent('click', { bubbles: true, cancelable: true, detail: 1 })); });
  return { got, place, draw, b, down, up, tap: async (k) => { await down(k); await up(k); } };
}

test('the words and the order: Decline first, Allow once last in the row where Send is, the lasting one in a row of its own, saying how far it goes', async () => {
  await withDom(server, {}, async (d) => {
    const w = await mount(d, {});
    assert.deepEqual([...d.q('.answers-main').children].map((x) => x.textContent), ['Decline', 'Allow once']);
    assert.deepEqual([...d.q('.answers-apart').children].map((x) => x.textContent), ['Always allow in this chat']);
    assert.equal(d.w.document.activeElement, d.w.document.body, 'the focus is put on no answer');
    assert.deepEqual(d.qa('button').map((x) => x.dataset.answer), ['deny', 'approve', 'more'], 'by Tab: Decline first, the lasting one last');
    await w.draw({ always: undefined });
    assert.equal(d.q('.answers-apart'), null);
    await w.draw({ always: undefined, once: { onAnswer() {}, label: 'Approve the plan' } });
    assert.equal(w.b('approve').textContent, 'Approve the plan');
  });
  const LANGUAGES = ['en-GB', 'de-DE', 'es-ES', 'fr-FR', 'it-IT', 'nb-NO', 'nl-NL', 'pt-BR', 'sv-SE'];
  for (const l of LANGUAGES) {
    const s = fs.readFileSync(path.join(V2, `i18n/common/${l}.ts`), 'utf8');
    const words = ['decline', 'once', 'always', 'inChat', 'inTask'].map((k) => new RegExp(`"common\\.answer\\.${k}": "([^"]+)"`).exec(s)?.[1]);
    assert.ok(words.every(Boolean), l);
    assert.equal(new Set(words).size, 5, `${l}: no two alike`);
  }
});

test('1: a tap in flight while a button appears or slides under it answers nothing', async () => {
  await withDom(server, {}, async (d) => {
    const w = await mount(d, {});
    for (const k of ['deny', 'approve', 'more']) await w.tap(k);
    assert.deepEqual(w.got, [], 'it has only just appeared');
    await d.settle(560);
    await w.tap('approve');
    assert.deepEqual(w.got, ['once']);
    w.place.approve = [200, 160]; // moved, and pressed before anybody looked
    await w.tap('approve');
    assert.deepEqual(w.got, ['once'], 'the press itself sees the move');
    await w.tap('deny');
    assert.deepEqual(w.got, ['once', 'deny'], 'Decline works on a page that moves');
    await d.settle(300);
    await w.down('approve');
    await d.settle(400);
    await w.up('approve');
    assert.deepEqual(w.got, ['once', 'deny'], 'a finger that came down too early doesn’t count, however late it is lifted');
    await w.tap('approve');
    assert.deepEqual(w.got, ['once', 'deny', 'once']);
    await w.draw({ id: 'q2' });
    for (const k of ['deny', 'approve', 'more']) await w.tap(k);
    assert.equal(w.got.length, 3, 'the next question starts anew');
  });
});

test('2: what allows is off until the end of the request was in view; Decline is not', async () => {
  await withDom(server, {}, async (d) => {
    const w = await mount(d, { read: false, why: 'line' });
    assert.deepEqual(['deny', 'approve', 'more'].map((k) => [w.b(k).disabled, w.b(k).getAttribute('aria-describedby')]), [[false, null], [true, 'line'], [true, 'line']]);
    await d.settle(560);
    await w.tap('deny');
    assert.deepEqual(w.got, ['deny']);
    await w.draw({ read: true });
    await w.tap('approve');
    assert.deepEqual(w.got, ['deny'], 'just came to life');
    await d.settle(560);
    await w.tap('approve');
    assert.deepEqual(w.got, ['deny', 'once']);
    await w.draw({ read: undefined });
    assert.equal(w.b('approve').disabled, true, 'nobody says whether it was read: no');
    await w.draw({ busy: true });
    assert.ok(['deny', 'approve', 'more'].every((k) => w.b(k).disabled));
  });
});

test('3: the lasting answer waits a whole second wherever it comes up, so it is never pressed for the button that stood there', async () => {
  await withDom(server, {}, async (d) => {
    const w = await mount(d, { always: undefined });
    await d.settle(1100);
    await w.draw({ always: { onAnswer: () => w.got.push('always'), scope: 'for this task' } });
    w.place.more = [0, 100]; w.place.deny = [0, 160]; // it takes the place Decline had
    await d.settle(600);
    await w.tap('more');
    assert.deepEqual(w.got, []);
    await d.settle(1050);
    await w.tap('more');
    assert.deepEqual(w.got, ['always']);
  });
  // Drawn: rows that never mix, with a gap between them.
  const css = fs.readFileSync(path.join(V2, 'components/answers.css'), 'utf8');
  assert.match(css, /\.answers \{[^}]*flex-direction: column-reverse; gap: var\(--sp-3\)/);
  assert.doesNotMatch(/\.answers-main \{[^}]*\}/.exec(css)[0], /wrap/, 'Decline and Allow once stay in one row');
});

test('the keyboard: Enter works on the answer he went to, a held key allows nothing', async () => {
  await withDom(server, {}, async (d) => {
    const w = await mount(d, {});
    await d.settle(560);
    const key = (k, repeat) => { const e = new d.w.KeyboardEvent('keydown', { key: 'Enter', repeat, bubbles: true, cancelable: true }); return d.act(async () => { w.b(k).dispatchEvent(e); }).then(() => e.defaultPrevented); };
    assert.deepEqual([await key('approve', true), await key('more', true), await key('deny', true), await key('approve', false)], [true, true, false, false]);
    await d.click(w.b('approve')); // what a browser sends for Enter: a click without a pointer
    assert.deepEqual(w.got, ['once']);
  });
});

test('in an approval card the card says whether the end was in view: not while a part is folded, and asked anew once it was opened', async () => {
  const before = globalThis.IntersectionObserver;
  const watching = new Set();
  globalThis.IntersectionObserver = class { constructor(cb) { this.cb = cb; } observe(el) { this.el = el; watching.add(this); } unobserve() {} disconnect() { watching.delete(this); } };
  try {
    await withDom(server, {}, async (d) => {
      const E = d.React.createElement;
      const { ApprovalCard, WholeText } = await d.ssr('/src/v2/components/ApprovalCard.tsx');
      const { Answers } = await d.ssr('/src/v2/components/Answers.tsx');
      const show = (asks, text) => d.mount(E(ApprovalCard, { asks, title: 'Write', actions: E(Answers, { id: 'q', decline: { onAnswer() {} }, once: { onAnswer() {} } }) }, E(WholeText, { text })));
      const off = () => d.q('[data-answer="approve"]').disabled;
      const look = (yes) => d.act(async () => { for (const o of [...watching]) o.cb([{ isIntersecting: yes, target: o.el }]); });
      await show('q', 'short');
      const end = d.q('[data-request-end]');
      assert.ok(end.compareDocumentPosition(d.q('[data-answers]')) & 4, 'the end stands before the answers');
      assert.equal(off(), true);
      await look(false); assert.equal(off(), true);
      await look(true); assert.equal(off(), false);
      await show('q', `start${'\n'.repeat(300)}last`);
      await look(true); assert.equal(off(), true, 'a part is folded');
      await d.click(d.q('[data-approval-show-all]'));
      assert.equal(off(), true, 'opened, and its end is far below');
      await look(true); assert.equal(off(), false);
      await show(undefined, 'short');
      await look(true); assert.equal(off(), true, 'a card that doesn’t say which question it is allows nothing');
    });
  } finally { globalThis.IntersectionObserver = before; }
});

test('only the app draws the answers', () => {
  const walk = (dir) => fs.readdirSync(dir, { withFileTypes: true }).flatMap((e) => (e.isDirectory() ? walk(path.join(dir, e.name)) : [path.join(dir, e.name)]));
  for (const f of walk(path.join(V2, 'genui'))) assert.doesNotMatch(fs.readFileSync(f, 'utf8'), /components\/Answers|answer-guard|common\.answer\./, path.basename(f));
});
