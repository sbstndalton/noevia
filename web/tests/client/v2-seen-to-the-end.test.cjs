'use strict';
// "Its end was in view" (Security's rule: what allows works only after that), and four ways in which it was not so: something drawn over the last line, a phone's
// keyboard over the page, a page that is just being rearranged, and a folded part that he opened. jsdom has no layout: the places are said here. The same with the
// browser's own view, the app's own times and a real layout: qa/v2-real-gate.cjs.
const test = require('node:test');
const assert = require('node:assert/strict');
const { startServer, withDom } = require('./v2-dom-harness.cjs');

let server;
test.before(async () => { server = await startServer(); });
test.after(async () => { await server.close(); });

/** A text with its end, a row after it, and what the test says about where they stand and what lies on top. */
async function mount(d, hold = 0) {
  const { useSeen, HOLD, endIsFree } = await d.ssr('/src/v2/components/use-seen.ts');
  HOLD.ms = hold;
  const w = { end: 400, on: null, tell: () => undefined, endIsFree };
  const saved = [globalThis.IntersectionObserver, d.w.document.elementFromPoint, d.w.visualViewport];
  globalThis.IntersectionObserver = class { constructor(cb) { w.tell = (yes) => d.act(async () => cb([{ isIntersecting: yes }])); } observe() {} disconnect() {} };
  d.w.HTMLElement.prototype.getBoundingClientRect = function () { return this.dataset?.end === undefined ? { left: 0, top: 0, width: 0, height: 0, right: 0, bottom: 0 } : { left: 0, right: 300, width: 300, top: w.end, bottom: w.end + 1, height: 1 }; };
  d.w.document.elementFromPoint = (x, y) => (w.on ? w.on(x, y) : null) ?? d.q('[data-text]');
  w.keyboard = (height) => Object.defineProperty(d.w, 'visualViewport', { configurable: true, value: height ? { offsetTop: 0, height, scale: 1, addEventListener() {}, removeEventListener() {} } : undefined });
  const E = d.React.createElement;
  const Page = ({ id }) => { const end = d.React.useRef(null); const seen = useSeen(id, end); return E('div', null, E('p', { 'data-text': '' }, 'text'), E('span', { ref: end, 'data-end': '' }), E('div', { 'data-row': '' }, E('button', null, 'Allow')), E('output', null, seen)); };
  w.draw = (id) => d.mount(E(Page, { id }));
  w.says = () => d.q('output').textContent;
  w.restore = () => { HOLD.ms = 0; globalThis.IntersectionObserver = saved[0]; };
  await w.draw('q1');
  return w;
}
const page = (hold, fn) => withDom(server, {}, async (d) => { const w = await mount(d, hold); try { await fn(d, w); } finally { w.restore(); } });

test('plain: unknown, below, seen; seen stays, and the next question starts anew', async () => {
  await page(0, async (d, w) => {
    assert.equal(w.says(), 'unknown');
    await d.settle(250);
    assert.equal(w.says(), 'unknown', 'nothing is said before the browser has looked');
    await w.tell(false); assert.equal(w.says(), 'below');
    await w.tell(true); assert.equal(w.says(), 'seen');
    await w.tell(false); assert.equal(w.says(), 'seen');
    await w.draw('q2'); await w.tell(false); assert.equal(w.says(), 'below');
  });
});

test('something drawn over the last line: a row that stays at the bottom, or a button over a part of it; when it is gone the end counts, without a new word from the browser', async () => {
  for (const over of [() => true, (x) => x > 140 && x < 160, (x, y) => y < 385]) {
    await page(0, async (d, w) => {
      w.on = (x, y) => (over(x, y) ? d.q('[data-row] button') : null);
      await w.tell(true);
      assert.equal(w.says(), 'below', String(over));
      w.on = null; // turned, or scrolled a little further: the browser says nothing, for the end was in view all the time
      await d.settle(250);
      assert.equal(w.says(), 'seen', String(over));
    });
  }
});

test('with letters twice as large the last line is twice as high: what covers its upper half counts, and its feet alone are not the line', async () => {
  await page(0, async (d, w) => {
    const root = d.w.document.documentElement;
    w.on = (x, y) => (y > 370 && y < 377 ? d.q('[data-row] button') : null); // beside every place that is touched at the normal size
    await w.tell(true); assert.equal(w.says(), 'seen');
    root.style.fontSize = '32px';
    try {
      await w.draw('large'); await w.tell(true); assert.equal(w.says(), 'below', 'SEEN, THOUGH THE UPPER HALF OF THE LAST LINE IS COVERED');
      w.on = null; await d.settle(250); assert.equal(w.says(), 'seen');
      root.style.fontSize = '8px'; w.on = (x, y) => (y < 380 ? d.q('[data-row] button') : null); await w.draw('small'); await w.tell(true); assert.equal(w.says(), 'below', 'smaller letters ask for no less');
    } finally { root.style.fontSize = ''; }
  });
});

test('what comes before the end, or holds it, covers nothing', async () => {
  await page(0, async (d, w) => {
    w.on = (x) => (x < 100 ? d.q('[data-text]') : d.w.document.body);
    await w.tell(true);
    assert.equal(w.says(), 'seen');
  });
});

test('under the keyboard is not in view, also when the browser says so', async () => {
  await page(0, async (d, w) => {
    w.keyboard(369);
    await w.tell(true);
    assert.equal(w.says(), 'below');
    w.end = 300; // the page has its new height
    await d.settle(250);
    assert.equal(w.says(), 'seen');
  });
});

test('a moment is not enough: the end must stay in view', async () => {
  await page(400, async (d, w) => {
    await w.tell(true);
    await d.settle(150);
    assert.equal(w.says(), 'unknown');
    await w.tell(false); await w.tell(true); // the page is still moving
    await d.settle(300);
    assert.equal(w.says(), 'below', 'the time starts again');
    await d.settle(400);
    assert.equal(w.says(), 'seen');
  });
  const { HOLD } = await server.ssrLoadModule('/src/v2/components/use-seen.ts');
  assert.equal(HOLD.ms, 0, 'the harness');
  assert.match(require('node:fs').readFileSync(require('node:path').join(__dirname, '../../src/v2/components/use-seen.ts'), 'utf8'), /HOLD = \{ ms: 150 \}/);
});

test('a page that nobody sees shows nothing: hidden, no time counts, and back again it starts anew; what was seen before stays seen', async () => {
  const is = (d, as) => d.act(async () => { Object.defineProperty(d.w.document, 'visibilityState', { configurable: true, value: as }); d.w.document.dispatchEvent(new d.w.Event('visibilitychange')); });
  await page(0, async (d, w) => {
    await is(d, 'hidden');
    await w.tell(true); await d.settle(250);
    assert.notEqual(w.says(), 'seen', 'hidden');
    await is(d, 'visible'); await d.settle(150);
    assert.equal(w.says(), 'seen');
    await is(d, 'hidden'); await d.settle(150);
    assert.equal(w.says(), 'seen');
    await is(d, 'visible');
  });
  await page(400, async (d, w) => {
    await w.tell(true); await d.settle(250);
    await is(d, 'hidden'); await is(d, 'visible'); // gone and back between two looks
    await d.settle(250); assert.notEqual(w.says(), 'seen', 'the time before does not count');
    await d.settle(500); assert.equal(w.says(), 'seen');
  });
});

test('a page that moves itself (turned, following an answer, going back to its place): only standing still counts, and only what was drawn. The app\'s own time', async () => {
  await page(150, async (d, w) => {
    // In view all the time, but somewhere else every 60 ms, and the whole text with it.
    d.q('[data-end]').parentElement.getBoundingClientRect = () => ({ left: 0, right: 300, width: 300, top: w.end - 200, bottom: w.end + 60, height: 260 });
    await d.settle(120);
    await w.tell(true);
    for (let i = 0; i < 12; i += 1) { w.end = 300 + 20 * (i % 5); await d.settle(60); assert.notEqual(w.says(), 'seen', `after ${i} moves`); }
    await d.settle(400);
    assert.equal(w.says(), 'seen', 'it stands still');
  });
  await page(150, async (d, w) => {
    // There and back again between two looks: only the scroll says so.
    await w.tell(true);
    for (let i = 0; i < 12; i += 1) { await d.act(async () => d.q('[data-end]').parentElement.dispatchEvent(new d.w.Event('scroll'))); await d.settle(60); assert.notEqual(w.says(), 'seen', `after ${i} scrolls`); }
    await d.settle(400);
    assert.equal(w.says(), 'seen');
  });
  // Turned with a long talk above: the end is in view for the reckoning, no frame is drawn, and then the page goes back to its place.
  const frames = []; const real = globalThis.requestAnimationFrame;
  try {
    await page(150, async (d, w) => {
      globalThis.requestAnimationFrame = (f) => { frames.push(f); return frames.length; };
      await w.tell(true);
      await d.settle(500);
      assert.notEqual(w.says(), 'seen', 'half a second without a frame');
      w.end = 1400; await w.tell(false); await d.settle(250);
      assert.equal(w.says(), 'below', '1000 px further down');
      w.end = 400; await w.tell(true);
      for (let i = 0; i < 4; i += 1) { const now = frames.splice(0); await d.act(async () => { for (const f of now) f(0); }); await d.settle(120); }
      assert.equal(w.says(), 'seen', 'drawn, and standing still');
    });
  } finally { globalThis.requestAnimationFrame = real; }
});

test('other words under the same question, just as long: seen goes back to no, and only what stands there now counts. The app\'s own time', async () => {
  await page(150, async (d, w) => {
    const text = d.q('[data-text]');
    await w.tell(true); await d.settle(400);
    assert.equal(w.says(), 'seen');
    await w.tell(false); // he scrolled up: that alone takes nothing back
    await d.settle(200); assert.equal(w.says(), 'seen');
    await d.act(async () => { text.firstChild.data = 'next'; await new Promise((r) => setTimeout(r, 20)); });
    assert.notEqual(w.says(), 'seen', 'other words, nobody has read them');
    await d.settle(400); assert.equal(w.says(), 'below');
    await w.tell(true); await d.settle(400);
    assert.equal(w.says(), 'seen', 'read');
    await d.act(async () => { d.q('[data-row] button').textContent = 'Allow it'; await new Promise((r) => setTimeout(r, 20)); });
    assert.equal(w.says(), 'seen', 'what stands after the end is no part of the question');
  });
});

test('every new word is noticed, wherever it stands: deep inside, in a closed fold, and with the length unchanged', async () => {
  await page(0, async (d, w) => {
    const text = d.q('[data-text]');
    await d.act(async () => { text.innerHTML = '<span>one <b><i data-deep>two</i></b></span><details><summary>More</summary><p data-fold>three</p></details>'; await new Promise((r) => setTimeout(r, 20)); });
    const other = async (at, words) => {
      await w.tell(true); assert.equal(w.says(), 'seen'); await w.tell(false);
      await d.act(async () => { d.q(at).textContent = words; await new Promise((r) => setTimeout(r, 20)); });
      assert.notEqual(w.says(), 'seen', `${at}: ${words}`);
    };
    await other('[data-deep]', 'two and more');
    await other('[data-deep]', 'two and less');
    await other('[data-fold]', 'three, folded');
    await other('[data-fold]', 'seven, folded');
  });
});

test('never locked out: what fits is seen after the hold and never flashes "below"; his zoom hides nothing', async () => {
  await page(300, async (d, w) => {
    await w.tell(true);
    assert.equal(w.says(), 'unknown', 'not "below": no line that it goes on');
    await d.settle(450);
    assert.equal(w.says(), 'seen');
  });
  await page(0, async (d, w) => {
    Object.defineProperty(d.w, 'visualViewport', { configurable: true, value: { offsetTop: 500, height: 256, scale: 3, removeEventListener() {} } });
    await w.tell(true);
    assert.equal(w.says(), 'seen', 'zoomed in three times, with the end outside the enlarged part');
  });
  await page(0, async (d, w) => {
    Object.defineProperty(d.w, 'visualViewport', { configurable: true, value: { offsetTop: 0, height: 120, scale: 3, removeEventListener() {} } });
    await w.tell(true);
    assert.equal(w.says(), 'below', 'zoomed in with the keyboard open: 360 px are left, the end is at 400');
  });
});

test('"It goes on below" brings the end free of what lies over it for good, with room of its own where the page can’t scroll that far; the room goes with the question', async () => {
  await page(0, async (d, w) => {
    const { showEnd } = await d.ssr('/src/v2/components/use-seen.ts');
    const box = d.w.document.createElement('div'); box.style.overflowY = 'auto';
    const root = d.q('[data-end]').parentElement; root.parentElement.insertBefore(box, root); box.append(root);
    // 600 px of page, the text ends at 580 of it: without room it can't be scrolled at all. A notice lies over everything below 300.
    let top = 0; const room = () => (box.dataset.questionRoom === undefined ? 0 : parseInt(box.style.getPropertyValue('--question-room'), 10) || 0);
    Object.defineProperty(box, 'clientHeight', { value: 600 });
    Object.defineProperty(box, 'scrollTop', { get: () => top, set: (v) => { top = Math.max(0, Math.min(v, room())); w.end = 580 - top; } });
    box.getBoundingClientRect = () => ({ top: 0, bottom: 600, height: 600, left: 0, right: 300, width: 300 });
    d.w.HTMLElement.prototype.scrollIntoView = () => {};
    w.end = 580;
    w.on = (x, y) => (y > 300 ? d.q('[data-row] button') : null);
    await w.tell(true);
    assert.equal(w.says(), 'below');
    await d.act(async () => showEnd(d.q('[data-end]')));
    assert.ok(room() > 0 && w.end <= 300, `the end stands at ${w.end}, free`);
    await d.settle(250);
    assert.equal(w.says(), 'seen');
    await w.draw('q2');
    assert.equal(room(), 0, 'the next question finds the page as it was');
  });
});

test('the answers may lie over the end themselves, in a row that stays at the bottom (Novie\'s page with the keyboard open): the end comes right above them, and they are never moved away', async () => {
  for (const [high, row, fits] of [[169, 152, true], [160, 152, false], [113, 152, false]]) {
    await page(0, async (d, w) => {
      const { showEnd } = await d.ssr('/src/v2/components/use-seen.ts');
      const box = d.w.document.createElement('div'); box.style.overflowY = 'auto';
      const root = d.q('[data-end]').parentElement; root.parentElement.insertBefore(box, root); box.append(root);
      let top = 0, padded = false; const given = [];
      Object.defineProperty(box, 'clientHeight', { value: high });
      Object.defineProperty(box, 'scrollTop', { get: () => top, set: (v) => { top = Math.max(0, v); w.end = 3000 - top; if (box.dataset.questionRoom !== undefined) given.push(top); if (/padding/.test(box.getAttribute('style'))) padded = true; } });
      box.getBoundingClientRect = () => ({ top: 0, bottom: high, height: high, left: 0, right: 300, width: 300 });
      d.q('[data-row]').getBoundingClientRect = () => ({ top: high - row, bottom: high, height: row, left: 0, right: 300, width: 300 });
      d.w.HTMLElement.prototype.scrollIntoView = () => { box.scrollTop = 3000 - high / 2; };
      w.end = 3000;
      w.on = (x, y) => (y > high - row ? d.q('[data-row] button') : null);
      await w.tell(true);
      await d.act(async () => showEnd(d.q('[data-end]')));
      await d.settle(250);
      assert.equal(w.says(), fits ? 'seen' : 'below', `${high} px`);
      assert.equal(padded, false, 'padding would lift the row out of sight');
      assert.equal(box.dataset.questionRoom, undefined, 'no room is left behind that helps nothing');
      if (fits) { assert.equal(w.end, high - row - 1, 'right above the row'); assert.equal(given.length, 0, 'and none was needed'); }
    });
  }
});

/** A text of some height and width in a talk that scrolls; its end stands where the numbers say. `both`: its beginning counts too. */
async function laid(hold, fn, both = false) {
  await page(hold, async (d, w) => {
    const l = { scrolled: 0, long: 200, wide: 300, high: 500 };
    const text = d.q('[data-end]').parentElement;
    text.style.overflowY = 'auto';
    Object.defineProperty(text, 'clientHeight', { configurable: true, get: () => l.high });
    text.getBoundingClientRect = () => ({ top: 100 - l.scrolled, bottom: 100 - l.scrolled + l.long, left: 0, right: l.wide, width: l.wide, height: l.long });
    l.place = async (more = {}) => { Object.assign(l, more); w.end = 100 - l.scrolled + l.long; await d.settle(250); };
    l.window = async (size) => { Object.assign(d.w, size); await d.act(async () => d.w.dispatchEvent(new d.w.Event('resize'))); await d.settle(250); };
    await l.place(); await fn(d, w, l);
  });
}
/** The keyboard comes and goes, his box grows and shrinks, a line outside of the request takes room and goes: he sees more or less of the same text. */
const HEIGHTS = {
  'the keyboard comes': (d, w) => w.keyboard(420), 'the keyboard goes': (d, w) => w.keyboard(0), 'a smaller keyboard': (d, w) => w.keyboard(560),
  'the window is lower': (d, w, l) => l.window({ innerHeight: 500 }), 'and higher again': (d, w, l) => l.window({ innerHeight: 900 }),
  'his box grows by a line': (d, w, l) => l.place({ high: 476 }), 'and by three more': (d, w, l) => l.place({ high: 404 }), 'his box is empty again': (d, w, l) => l.place({ high: 500 }),
};
test('once all of it was seen, a page that is only lower or higher takes nothing back: the keyboard, a box that grows, a line that takes room', async () => {
  await laid(0, async (d, w, l) => {
    await w.tell(true);
    assert.equal(w.says(), 'seen');
    await l.place({ scrolled: -900 }); await w.tell(false); await d.settle(250);
    assert.equal(w.says(), 'seen', 'he scrolled up again');
    for (const [what, change] of Object.entries(HEIGHTS)) { await change(d, w, l); await d.settle(250); assert.equal(w.says(), 'seen', what); }
    await w.draw('q2'); await w.tell(false);
    assert.equal(w.says(), 'below', 'another question starts anew, on the same page');
  });
});
test('"seen" never sticks when the text is another one or runs another way: longer, shorter, one word, wider, narrower, turned, bigger letters, also together with a keyboard', async () => {
  const ANEW = {
    'more text came': (d, w, l) => l.place({ long: 260 }), 'less text': (d, w, l) => l.place({ long: 190 }),
    'one word is another': (d) => d.act(async () => { d.q('[data-text]').textContent = 'texts'; }), 'one of the same length': (d) => d.act(async () => { d.q('[data-text]').textContent = 'taxts'; }),
    'the text is wider': (d, w, l) => l.place({ wide: 340 }), 'and narrower': (d, w, l) => l.place({ wide: 300 }),
    'the phone is turned': (d, w, l) => l.window({ innerWidth: 844, innerHeight: 390 }), 'and turned back': (d, w, l) => l.window({ innerWidth: 390, innerHeight: 844 }),
    'bigger letters': (d, w, l) => l.place({ long: 236 }),
    'a keyboard, and a longer text in the same moment': (d, w, l) => { w.keyboard(420); return l.place({ long: 300 }); }, 'a keyboard, and another word': (d, w) => { w.keyboard(0); return d.act(async () => { d.q('[data-text]').textContent = 'taxta'; }); },
  };
  await laid(0, async (d, w, l) => {
    await w.tell(true);
    for (const [why, change] of Object.entries(ANEW)) {
      assert.equal(w.says(), 'seen', `before: ${why}`);
      await w.tell(false); await change(d, w, l); await d.settle(250);
      assert.notEqual(w.says(), 'seen', why);
      await w.tell(true); await d.settle(20);
    }
    // Many small ones are one big one, also when a keyboard comes and goes with each.
    assert.equal(w.says(), 'seen'); await w.tell(false);
    for (let n = 1; n <= 6; n += 1) { w.keyboard(n % 2 ? 420 : 0); await l.place({ wide: 300 + n }); }
    assert.notEqual(w.says(), 'seen', '6 px wider, one at a time');
  });
});
test('before all of it was seen, a page that is lower or higher asks for all of it: nothing half measured is used', async () => {
  // In the middle of the moment in which it has to stand still.
  await laid(400, async (d, w, l) => {
    await w.tell(true); await d.settle(250);
    assert.equal(w.says(), 'unknown');
    await l.place({ high: 470 });
    assert.equal(w.says(), 'unknown', '500 ms in view, but not at this height');
    await d.settle(600);
    assert.equal(w.says(), 'seen');
  });
  // Only one end was seen.
  await withDom(server, {}, async (d) => {
    const w = await mount(d), { useSeen } = await d.ssr('/src/v2/components/use-seen.ts'), E = d.React.createElement, tell = {};
    globalThis.IntersectionObserver = class { constructor(cb) { this.cb = cb; } observe(el) { tell[el.dataset.end === undefined ? 'start' : 'end'] = (yes) => d.act(async () => this.cb([{ isIntersecting: yes }])); } disconnect() {} };
    const Page = () => { const end = d.React.useRef(null), start = d.React.useRef(null), seen = useSeen('both', end, false, start); return E('div', null, E('span', { ref: start, 'data-start': '' }), E('p', { 'data-text': '' }, 'text'), E('span', { ref: end, 'data-end': '' }), E('output', null, seen)); };
    try {
      await d.mount(E(Page, { key: 'both' })); await d.settle(20);
      await tell.end(true); await tell.start(false); await d.settle(250);
      assert.equal(w.says(), 'above', 'its end alone');
      await tell.end(false); w.keyboard(500); await d.settle(250); await tell.start(true); await d.settle(250);
      assert.notEqual(w.says(), 'seen', 'the end was seen at another height, the beginning at this one');
      await tell.end(true); await d.settle(250);
      assert.equal(w.says(), 'seen', 'both at this height');
      await tell.end(false); await tell.start(false); w.keyboard(0); await d.settle(250);
      assert.equal(w.says(), 'seen', 'and from then on the height takes nothing back');
    } finally { w.restore(); }
  });
});

test('a plan whose details are folded: opening them makes it longer, and it is allowed only after the new end was in view', async () => {
  await withDom(server, {}, async (d) => {
    const before = globalThis.IntersectionObserver;
    const watching = new Set();
    globalThis.IntersectionObserver = class { constructor(cb) { this.cb = cb; } observe() { watching.add(this); } disconnect() { watching.delete(this); } };
    const look = (yes) => d.act(async () => { for (const o of [...watching]) o.cb([{ isIntersecting: yes }]); });
    try {
      const { TaskApproval } = await d.ssr('/src/v2/components/TaskApproval.tsx');
      // Only a repeat of the plan is ever folded; this one is long, so it is open and cut.
      const GOAL = Array.from({ length: 7000 }, () => 'x').join('');
      const approval = { id: 'a1', action: 'approve_plan', title: 'Approve the plan', kind: 'plan', command: '', paths: [], reason: '', diff: null, plan: { goal: GOAL, steps: [{ n: 1, do: 'Look', done_when: 'Seen' }] }, arguments: { goal: GOAL } };
      const got = [];
      await d.mount(d.React.createElement(TaskApproval, { approval, busy: false, onDecide: (x) => got.push(x) }));
      const allow = () => d.byText('button', 'Approve the plan');
      await look(true);
      assert.equal(allow().disabled, true, 'a part is folded');
      await d.click(d.q('[data-approval-show-all]'));
      await look(false);
      assert.equal(allow().disabled, true, 'opened: its end is 200 lines further down');
      assert.equal(d.byText('button', 'Decline').disabled, false);
      // By keyboard and by ear: a button that stands before the answers, that the answer names, and that leaves the focus with the card.
      const more = d.q('[data-question-more]');
      assert.equal(more.tagName, 'BUTTON');
      assert.equal(allow().getAttribute('aria-describedby'), more.id);
      assert.ok(more.compareDocumentPosition(allow()) & 4, 'it comes before Allow');
      let led = 0; d.w.HTMLElement.prototype.scrollIntoView = function () { if (this.hasAttribute('data-action-end')) led += 1; };
      more.focus(); await d.click(more);
      assert.equal(led, 1);
      assert.equal(d.w.document.activeElement, d.q('[data-approval="open"]'));
      await look(true);
      assert.equal(allow().disabled, false);
      await d.click(allow());
      assert.deepEqual(got, ['approve']);
    } finally { globalThis.IntersectionObserver = before; }
  });
});
