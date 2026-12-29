'use strict';
// A press counts only on an answer that has stood still for half a second (Security): on every card that asks and in Code's question. jsdom has no layout: the places
// are said here. The times are the app's own. The same in the built app, with a real layout: qa/v2-real-gate.cjs.
const test = require('node:test');
const assert = require('node:assert/strict');
const { startServer, withDom } = require('./v2-dom-harness.cjs');

let server;
test.before(async () => { server = await startServer(); });
test.after(async () => { await server.close(); });

const at = (y) => ({ x: 0, y, w: 100, h: 44 });

test('the guard: appearing, moving and coming to life start the clock again; the lasting answer waits twice as long; Decline waits only when it appears', async () => {
  const { AnswerGuard, ARM } = await server.ssrLoadModule('/src/v2/lib/answer-guard.ts');
  const was = ARM.ms; ARM.ms = 500;
  try {
    let now = 0;
    const all = ['decline', 'once', 'always'].map((k) => [k, new AnswerGuard(k, () => now)]);
    const see = (y, on = true) => { for (const [k, g] of all) g.see(at(y), k === 'decline' || on); };
    const counts = () => all.filter(([, g]) => g.counts()).map(([k]) => k);
    assert.deepEqual(counts(), [], 'nothing is there yet');
    see(100); now = 499; see(100); assert.deepEqual(counts(), []);
    now = 500; see(100); assert.deepEqual(counts(), ['decline', 'once']);
    now = 1000; see(100); assert.deepEqual(counts(), ['decline', 'once', 'always']);
    see(140); assert.deepEqual(counts(), ['decline'], 'on a page that keeps moving Decline still works');
    now = 1500; see(140); assert.deepEqual(counts(), ['decline', 'once']);
    see(141); now = 2000; see(141); assert.deepEqual(counts(), ['decline', 'once', 'always'], 'a rounded pixel');
    for (let i = 1; i <= 4; i++) { now += 50; see(141 + i); }
    assert.deepEqual(counts(), ['decline'], 'a slow slide, one pixel at a time');
    now = 5000; see(145, false); see(145); assert.deepEqual(counts(), ['decline'], 'just came to life');
    now = 9000; see(145); for (const [, g] of all) g.reset(); see(145);
    assert.deepEqual(counts(), [], 'another question: also Decline is a new button');
  } finally { ARM.ms = was; }
});

/** One card or question, whose buttons stand where `y` says. */
async function stage(d, element) {
  const { ARM } = await d.ssr('/src/v2/lib/answer-guard.ts');
  ARM.ms = 500; // the app's own time; the harness sets it to nothing for the other tests
  const w = { y: 100, got: [] };
  d.w.HTMLElement.prototype.getBoundingClientRect = function () { const y = this.tagName === 'BUTTON' ? w.y : 0; return { x: 0, y, left: 0, top: y, width: 100, height: 44, right: 100, bottom: y + 44 }; };
  w.draw = async (id) => d.mount(await element(d, id, (x) => w.got.push(x)));
  const b = (re) => d.qa('button').find((x) => re.test(x.textContent));
  /** `ago`: made so long ago, and heard only now. */
  const send = (re, type, more = {}, ago = 0) => d.act(async () => { const e = new d.w.MouseEvent(type, { bubbles: true, cancelable: true, ...more }); if (ago) Object.defineProperty(e, 'timeStamp', { value: d.w.performance.now() - ago }); b(re).dispatchEvent(e); });
  w.down = (re, ago) => send(re, 'pointerdown', {}, ago);
  w.up = (re, ago) => send(re, 'click', { detail: 1 }, ago);
  w.tap = async (re, ago) => { await w.down(re, ago); await w.up(re, ago); };
  w.says = () => d.q('[data-approval="open"] [role="alert"], [data-question] [role="alert"]').textContent;
  w.key = async (re, repeat) => { const e = new d.w.KeyboardEvent('keydown', { key: 'Enter', repeat, bubbles: true, cancelable: true }); await d.act(async () => { b(re).dispatchEvent(e); }); return e.defaultPrevented; };
  await w.draw('q1');
  return w;
}
const E = (d, c, props) => d.React.createElement(c, props);
const PLACES = {
  'a card in Chat': [async (d, id, got) => { const { ToolCalls } = await d.ssr('/src/v2/surfaces/Chat.tsx'); return E(d, ToolCalls, { calls: [{ name: 'write_file', args: '{"path":"a.md"}', target: 'a.md', status: 'pending', approvalId: id }], onDecide: (q, x) => got([q, x]) }); }, /^Approve$/, /^Deny$/, /^Allow for this chat$/, ['approve', 'deny', 'approve_all']],
  'the question in Code': [async (d, id, got) => { const { Question } = await d.ssr('/src/v2/components/Question.tsx'); const a = (label, x) => ({ label, onAnswer: () => got([id, x]) }); return E(d, Question, { id, title: 'Run?', busy: false, approve: a('Allow once', 'approve'), decline: a('Decline', 'deny'), more: a('Allow for this task', 'approve_all') }); }, /^Allow once$/, /^Decline$/, /^Allow for this task$/, ['approve', 'deny', 'approve_all']],
};
for (const [name, [element, once, no, more, [yes, deny, always]]] of Object.entries(PLACES)) {
  test(`${name}: a tap in flight answers nothing, neither when the buttons appear, nor when they move, nor for the next question in the same place`, async () => {
    await withDom(server, { role: 'admin' }, async (d) => {
      const w = await stage(d, element);
      for (const b of [once, no, more]) await w.tap(b);
      assert.deepEqual(w.got, [], 'just appeared');
      await d.settle(560);
      await w.tap(more); assert.deepEqual(w.got, [], 'the lasting one waits twice as long');
      await w.tap(once); assert.deepEqual(w.got, [['q1', yes]]);
      w.y = 160; await w.tap(once);
      assert.equal(w.got.length, 1, 'moved, and pressed before anybody looked');
      await w.tap(no); assert.deepEqual(w.got.at(-1), ['q1', deny], 'Decline works on a page that moves');
      await d.settle(150); await w.down(once); await d.settle(420); await w.up(once);
      assert.equal(w.got.length, 2, 'a finger that came down too early doesn’t count, however late it is lifted');
      await d.settle(560);
      await w.tap(more); assert.deepEqual(w.got.at(-1), ['q1', always]);
      await w.draw('q2');
      for (const b of [once, no, more]) await w.tap(b);
      assert.equal(w.got.length, 3, 'the next question’s buttons are new ones');
      await d.settle(560);
      await w.tap(no); assert.deepEqual(w.got.at(-1), ['q2', deny]);
    });
  });
  test(`${name}: by keyboard Enter answers where he went, and a held key allows nothing`, async () => {
    await withDom(server, { role: 'admin' }, async (d) => {
      const w = await stage(d, element);
      assert.notEqual(d.w.document.activeElement?.tagName, 'BUTTON', 'the focus is put on no answer');
      await d.settle(560);
      assert.deepEqual([await w.key(once, true), await w.key(more, true), await w.key(no, true), await w.key(once, false)], [true, true, false, false]);
      await d.click(d.qa('button').find((x) => once.test(x.textContent))); // what a browser sends for Enter: a click without a pointer
      assert.deepEqual(w.got, [['q1', yes]]);
      w.y = 160; await d.click(d.qa('button').find((x) => once.test(x.textContent)));
      assert.equal(w.got.length, 1, 'the button moved in the very moment of the key: looked at once more at the press itself');
    });
  });
}
test('his own press moves no button that answers, nor does the finger on it move a sheet: each has the marks, and the styles let nothing with it shrink (in a real browser: qa/v2-allow-press.cjs)', async () => {
  const css = require('node:fs').readFileSync(require('node:path').join(__dirname, '../../src/v2/tokens.css'), 'utf8');
  assert.match(css, /\[data-armed\] \{ transform: none !important; scale: none !important; translate: none !important; rotate: none !important; \}/);
  for (const [name, [element, ...buttons]] of Object.entries(PLACES)) {
    await withDom(server, { role: 'admin' }, async (d) => {
      await stage(d, element);
      for (const re of buttons.slice(0, 3)) assert.ok(d.qa('button').find((b) => re.test(b.textContent)).matches('[data-armed][data-vaul-no-drag]'), `${name}: ${re}`);
    });
  }
});
const NOT_COUNTED = /^That press didn’t count: .*Nothing was allowed\. Press it once more\.$/;
for (const [name, [element, once, no, more]] of Object.entries(PLACES)) {
  test(`${name}: a press that comes too early says that it did not count; an answer that counts, "no" too, takes that back`, async () => {
    await withDom(server, { role: 'admin' }, async (d) => {
      const w = await stage(d, element);
      assert.equal(w.says(), '');
      for (const [again, answers] of [[once, 1], [no, 2], [more, 3]]) {
        if (answers === 1) await w.tap(once); else { w.y += 60; await w.tap(once); }
        assert.match(w.says(), NOT_COUNTED);
        await d.settle(1100); await w.tap(again);
        assert.deepEqual([w.got.length, w.says()], [answers, ''], String(again));
      }
      w.y += 60; await w.tap(once); await w.draw('q2');
      assert.equal(w.says(), '', 'another question');
    });
  });
  test(`${name}: a press counts from when it was made, not from when a page that hung hears of it`, async () => {
    await withDom(server, { role: 'admin' }, async (d) => {
      const w = await stage(d, element);
      await d.settle(700);
      await w.tap(once, 600);
      assert.deepEqual(w.got, [], 'made a tenth of a second after the button came');
      assert.match(w.says(), NOT_COUNTED);
      // A clock that is wrong for good: what allows stays off, "no" works.
      await w.tap(no, 600);
      assert.equal(w.got.length, 1);
      await w.tap(more, 600); await w.tap(once, 600);
      assert.equal(w.got.length, 1);
      await w.tap(once, 20);
      assert.equal(w.got.length, 2);
    });
  });
}
for (const [name, [element, ...buttons]] of Object.entries(PLACES)) {
  test(`${name}: a press leaves the focus where he is writing, and only there; the touch itself is never held back`, async () => {
    await withDom(server, { role: 'admin' }, async (d) => {
      await stage(d, element);
      const doc = d.w.document, field = (html) => { const h = doc.createElement('div'); h.innerHTML = html; doc.body.append(h); h.firstChild.focus(); return h; };
      const held = (at, type) => { const e = new d.w.MouseEvent(type, { bubbles: true, cancelable: true }); at.dispatchEvent(e); return e.defaultPrevented; };
      for (const re of buttons.slice(0, 3)) {
        const b = d.qa('button').find((x) => re.test(x.textContent));
        for (const [html, keeps] of [['<textarea></textarea>', true], ['<input inputmode="numeric">', true], ['<input type="checkbox">', false], ['<button>x</button>', false]]) {
          const h = field(html);
          assert.equal(doc.activeElement, h.firstChild, html);
          assert.equal(held(b, 'mousedown'), keeps, `${re} ${html}`);
          for (const type of ['pointerdown', 'touchstart', 'touchmove', 'touchend', 'mouseup']) assert.equal(held(b, type), false, `${re} ${type}`);
          h.remove();
        }
      }
    });
  });
}
test('every button of a card leaves the focus where he is writing, also one that is off and the line that leads on; the words of the card can still be marked', async () => {
  await withDom(server, { role: 'admin' }, async (d) => {
    const { ToolCalls } = await d.ssr('/src/v2/surfaces/Chat.tsx');
    const args = JSON.stringify({ path: 'a.md', content: Array.from({ length: 120 }, (_, i) => `Line ${i}`).join('\n') });
    const w = await stage(d, () => E(d, ToolCalls, { calls: [{ name: 'write_file', args, target: 'a.md', status: 'pending', approvalId: 'long' }], onDecide: () => undefined }));
    assert.deepEqual(w.got, []);
    const doc = d.w.document, card = d.q('[data-approval="open"]'), box = doc.createElement('textarea'); doc.body.append(box);
    const held = (at, where = {}) => { const e = new d.w.MouseEvent('mousedown', { bubbles: true, cancelable: true, ...where }); at.dispatchEvent(e); return e.defaultPrevented; };
    const each = (yes, when) => {
      for (const b of card.querySelectorAll('button')) assert.equal(held(b.disabled ? b.parentElement : b, { clientX: 50, clientY: 120 }), yes, `${when}: ${b.textContent}`);
      assert.equal(held(card.querySelector('pre, dd'), { clientX: 50, clientY: 5 }), false, `${when}: the words`);
    };
    const all = d.q('[data-approval-show-all]');
    assert.ok(all && [...card.querySelectorAll('button')].some((b) => b.disabled), 'folded: what allows is off');
    each(false, 'he is not writing');
    box.focus(); each(true, 'he is writing');
    await d.click(all); assert.equal(doc.activeElement, box, 'after "Show all"');
    each(true, 'opened');
  });
});
test('what leads on, or reads once more: a finger leaves him writing; a press without a pointer puts the focus on the card, so that a screen reader says where he is', async () => {
  await withDom(server, { role: 'admin' }, async (d) => {
    const { ToolCalls } = await d.ssr('/src/v2/surfaces/Chat.tsx'), { TaskApproval } = await d.ssr('/src/v2/components/TaskApproval.tsx'), { Question } = await d.ssr('/src/v2/components/Question.tsx'), none = () => undefined, a = (label) => ({ label, onAnswer: none });
    const task = { id: 'ap', kind: 'execute', action: 'execute_command', title: 'Tidy up', command: 'rm -rf /tmp/x', paths: [], reason: '', arguments: null, diff: null };
    const cards = {
      'a card in Chat': [E(d, ToolCalls, { calls: [{ name: 'write_file', args: '{"path":"a.md"}', target: 'a.md', status: 'pending', approvalId: 'x' }], onDecide: none }), '[data-question-more]', '[data-approval="open"]'],
      'the card of a task': [E(d, TaskApproval, { approval: task, busy: false, onDecide: none }), '[data-question-more]', '[data-approval="open"]'],
      'the question in Code': [E(d, Question, { id: 'q', title: 'Run?', busy: false, unread: { label: 'It goes on below', onRead: none }, approve: a('Allow once'), decline: a('Decline') }), '[data-question-more]', '[data-question]'],
      'the question in Code, read once more': [E(d, Question, { id: 'q', title: 'Run?', busy: false, again: a('Try again'), decline: a('Decline') }), '[data-question-again]', '[data-question]'],
    };
    const doc = d.w.document, box = doc.createElement('textarea'); doc.body.append(box);
    // Nothing tells what is in view: then every request goes on. The harness puts its own back.
    global.IntersectionObserver = undefined;
    for (const [name, [element, line, holds]] of Object.entries(cards)) {
      await d.mount(element); await d.settle(20);
      for (const [detail, at] of [[1, () => box], [0, () => d.q(holds)]]) {
        box.focus();
        assert.ok(d.q(line), `${name}: ${line}`);
        await d.act(async () => { d.q(line).dispatchEvent(new d.w.MouseEvent('click', { bubbles: true, cancelable: true, detail })); });
        assert.equal(doc.activeElement, at(), `${name}, detail ${detail}`);
      }
    }
    // A part that folds out keeps the keyboard, too.
    await d.mount(cards['the card of a task'][0]); box.focus();
    const fold = d.q('[data-approval="open"] summary'), e = new d.w.MouseEvent('mousedown', { bubbles: true, cancelable: true });
    fold.dispatchEvent(e); assert.equal(e.defaultPrevented, true, 'a summary');
  });
});
for (const [name, [element, once]] of Object.entries(PLACES)) {
  test(`${name}: a second press that doesn’t count is said again, in the same words; the empty line is out of sight and not gone`, async () => {
    await withDom(server, { role: 'admin' }, async (d) => {
      const w = await stage(d, element), line = d.q('[data-approval="open"] [role="alert"], [data-question] [role="alert"]');
      assert.doesNotMatch(line.className, /hidden/);
      await w.tap(once); const first = line.firstElementChild, words = w.says();
      assert.match(words, NOT_COUNTED);
      await w.tap(once);
      assert.equal(w.says(), words);
      assert.notEqual(line.firstElementChild, first, 'a new element: or a screen reader says nothing');
      assert.equal(line.isConnected, true, 'in the same line');
    });
  });
}
test('no style takes the empty line of a card away: a screen reader has to know it', () => {
  const read = (f) => require('node:fs').readFileSync(require('node:path').join(__dirname, '../../src/v2', f), 'utf8');
  assert.match(read('components/ApprovalCard.tsx'), /role="alert" data-approval-said=[^\n]*empty:sr-only/);
  assert.match(read('components/question.css'), /\.question-said:empty \{ position: absolute;/);
  assert.match(read('surfaces/novie-chat.css'), /\.nt-foot > \.nt-why:empty \{ display: block; position: absolute;/);
});
test('the time of a press: counted from the opening of the page, or from 1970; what makes no sense is taken as just now', async () => {
  const { pressedAgo } = await server.ssrLoadModule('/src/v2/lib/answer-guard.ts');
  const now = 5000, wall = 1798530000000;
  assert.deepEqual([4990, 4300, 5000, 5000.4].map((t) => Math.round(pressedAgo(t, now, wall))), [10, 700, 0, 0]);
  assert.deepEqual([wall - 10, wall - 700].map((t) => pressedAgo(t, now, wall)), [10, 700]);
  for (const t of [0, -3, NaN, undefined, 9000, wall + 90000, wall - 90000]) assert.equal(pressedAgo(t, now, wall), 0, String(t));
  assert.equal(pressedAgo(10, 100000, wall), 0, 'older than a minute is another clock');
});
test('the question in Code: a press on what is off, because it was not read, says so and leads there; read, it says so no longer', async () => {
  await withDom(server, { role: 'admin' }, async (d) => {
    const { Question } = await d.ssr('/src/v2/components/Question.tsx'), got = [], led = [];
    const a = (label, x) => ({ label, onAnswer: () => got.push(x) }), said = () => d.q('[data-question] [role="alert"]').textContent;
    const draw = (unread) => d.mount(E(d, Question, { id: 'q', title: 'Run?', busy: false, unread, approve: a('Allow once', 'yes'), decline: a('Decline', 'no'), more: a('Allow for this task', 'all') }));
    await draw({ label: 'It goes on below', onRead: () => led.push(said()) });
    for (const which of ['approve', 'more']) {
      led.length = 0;
      assert.equal(d.q(`[data-answer="${which}"]`).disabled, true);
      await d.click(d.q(`[data-answer-around="${which}"]`));
      assert.deepEqual([got, led, said()], [[], ['Read it to the end first.'], 'Read it to the end first.'], which);
    }
    await draw(undefined);
    assert.equal(said(), '');
  });
});
test('half a second in the app', () => {
  assert.match(require('node:fs').readFileSync(require('node:path').join(__dirname, '../../src/v2/lib/answer-guard.ts'), 'utf8'), /ARM = \{ ms: 500 \}/);
});
