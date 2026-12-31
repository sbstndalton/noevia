'use strict';
// What he can do with the words of the talk with Novie (src/v2/surfaces/NovieWords.tsx, NovieChat.tsx): the time of a message and "Copy", a quotation into the box, and the way to his
// messages before. Nothing leaves the page. A made-up server; no network. How it looks and what a finger does is in qa/v2-novie-words.cjs.
const test = require('node:test');
const assert = require('node:assert/strict');
const { startServer, withDom } = require('./v2-dom-harness.cjs');

let server;
test.before(async () => { server = await startServer(); });
test.after(async () => { await server.close(); });

const AT = '2026-12-28T18:05:00Z';
const HERS = '**Bertha** is fine.\n\n- one\n- two\n\n```js\nconst a = 1;\n\nlet  b;\n```\n\nBye.';
const line = (id, who, text, more = {}) => ({ message: id, at: AT, who, text, cut: false, pictures: 0, ...more });
const TALK = [line('m_1', 'him', 'How is **she**?'), line('m_2', 'novie', HERS), line('m_3', 'him', 'And you?'), line('m_4', 'novie', 'Me too.')];
const tick = async (n = 10) => { for (let i = 0; i < n; i += 1) await new Promise((r) => { setImmediate(r); }); };

async function talk(d, { messages = TALK, older = null, earlier = [], approval = null, copies = [], runs = [] } = {}) {
  d.w.IntersectionObserver = global.IntersectionObserver = class { observe() {} unobserve() {} disconnect() {} };
  const ok = (v) => new Response(JSON.stringify(v), { status: 200 }), asked = [], until = new Date(Date.now() + 300000).toISOString();
  const deps = {
    fetch: async (url) => {
      const p = url.replace('/api/novie-tab', ''); asked.push(p);
      if (p === '/status') return ok({ unlocked: true, until, novie: 'awake', wakes: null, runs: d.runs ?? runs, waiting: d.waits ?? [], approval });
      if (/^\/history.*before=/.test(p)) { if (d.gate) await d.gate; return ok({ messages: d.earlier ?? earlier, older: d.stillOlder ?? null }); }
      if (p.startsWith('/history')) return ok({ messages: [...messages, ...(d.more ?? [])], older });
      return new Response('{}', { status: 404 });
    },
    touch: async () => ({}), make: async () => ({}), uuid: () => 'u', tab: () => 't1', now: () => Date.now(), later: () => () => {}, visible: () => true, opening: { take: () => false, still: () => false },
  };
  Object.defineProperty(d.w.navigator, 'clipboard', { configurable: true, value: copies && { writeText: async (x) => { if (copies === 'refused') throw new Error('no'); copies.push(x); } } });
  if (globalThis.navigator !== d.w.navigator) Object.defineProperty(globalThis.navigator, 'clipboard', { configurable: true, value: d.w.navigator.clipboard });
  const { NovieTab } = await d.ssr('/src/v2/data/novie-tab.ts'), { NovieChat } = await d.ssr('/src/v2/surfaces/NovieChat.tsx');
  const tab = new NovieTab('u1', deps);
  await d.mount(d.React.createElement(NovieChat, { tab }));
  await d.waitFor(() => d.q('[data-novie-tab]')?.dataset.novieTab === 'open', { what: 'the talk' });
  const box = d.q('[data-novie-box]'); box.getClientRects = () => [1];
  const of = (id) => d.q(`[data-novie-message=${id}]`);
  const event = (el, name, more = {}) => d.act(async () => { const e = new d.w.Event(name, { bubbles: true, cancelable: true }); Object.assign(e, more); el.dispatchEvent(e); await tick(2); });
  /** A press with a finger, as a browser tells it. */
  const tap = async (el, pointerType = 'touch') => { await event(el, 'pointerdown', { pointerType, button: 0 }); await event(el, 'pointerup', { pointerType, button: 0 }); await event(el, 'click'); };
  const select = async (from, a, to, b, ms = 250) => {
    const r = d.w.document.createRange(); r.setStart(from, a); r.setEnd(to, b);
    await d.act(async () => { const s = d.w.getSelection(); s.removeAllRanges(); s.addRange(r); await new Promise((f) => { setTimeout(f, ms); }); });
  };
  return { tab, asked, copies, box, of, tap, event, select, quote: () => d.q('[data-novie-quote]') };
}
/** The first text of this element that holds these words. */
const textIn = (d, el, words) => { const w = d.w.document.createTreeWalker(el, 4); for (let n = w.nextNode(); n; n = w.nextNode()) if (n.nodeValue.includes(words)) return n; throw new Error(`no ${words}`); };

test('every message says when it was and can be copied as it was written: his plain words, her Markdown; a code block by itself', async () => {
  await withDom(server, {}, async (d) => {
    const p = await talk(d);
    assert.deepEqual(d.qa('[data-novie-message] time').map((t) => t.getAttribute('datetime')), [AT, AT, AT, AT]);
    assert.match(p.of('m_1').querySelector('time').textContent, /\d:05|\d\d:05/);
    assert.equal(p.of('m_1').querySelector('[data-novie-copy]').getAttribute('aria-label'), 'Copy this message');
    await d.click(p.of('m_1').querySelector('[data-novie-copy]')); await d.click(p.of('m_2').querySelector('[data-novie-copy]'));
    assert.deepEqual(p.copies, ['How is **she**?', HERS]);
    assert.equal(p.of('m_2').querySelector('[data-novie-row] [role=status]').textContent, 'Copied');
    await d.click(p.of('m_2').querySelector('.md-code-bar button'));
    assert.equal(p.copies.at(-1), 'const a = 1;\n\nlet  b;');
    assert.equal(d.q('[data-novie-him]').textContent, 'How is **she**?', 'his bubble holds his words only');
    await d.settle(1300);
  });
});

test('what could not be copied is said, with or without a clipboard', async () => {
  for (const copies of ['refused', null]) {
    await withDom(server, {}, async (d) => {
      const p = await talk(d, { copies });
      await d.click(p.of('m_2').querySelector('[data-novie-copy]')); await d.act(() => tick());
      const said = p.of('m_2').querySelector('[data-novie-row] [role=status]');
      assert.deepEqual([said.textContent, said.className], ['This couldn’t be copied.', '']);
    });
  }
});

test('a tap with a finger shows the row and another one hides it; not a mouse, not a tap on a button, not one that lets go of a selection', async () => {
  await withDom(server, {}, async (d) => {
    const p = await talk(d), open = (id) => p.of(id).hasAttribute('data-open'), words = p.of('m_4').querySelector('[data-novie-words]');
    await p.tap(words, 'mouse'); assert.equal(open('m_4'), false);
    await p.tap(words); assert.deepEqual([open('m_4'), open('m_2')], [true, false]);
    await p.tap(words); assert.equal(open('m_4'), false);
    await p.tap(p.of('m_1').querySelector('.msg-u')); assert.equal(open('m_1'), true);
    await p.tap(p.of('m_2').querySelector('.md-code-bar button')); assert.equal(open('m_2'), false);
    const text = textIn(d, words, 'Me too'); await p.select(text, 0, text, 2);
    await p.event(words, 'pointerdown', { pointerType: 'touch', button: 0 }); await d.act(async () => { d.w.getSelection().removeAllRanges(); await tick(); }); await p.event(words, 'click');
    assert.equal(open('m_4'), false);
  });
});

test('"Quote" puts the chosen words behind what he had typed, the cursor after them; the code bar is not among them', async () => {
  await withDom(server, {}, async (d) => {
    const p = await talk(d), el = p.of('m_2').querySelector('[data-novie-words]');
    assert.equal(!!p.quote(), false, 'nothing until he selects something');
    await d.act(async () => { p.tab.type('My half'); await tick(); });
    await p.select(textIn(d, el, 'is fine'), 1, textIn(d, el, 'Bye'), 3);
    assert.equal(p.quote().textContent.trim(), 'Quote');
    await d.click(p.quote()); await d.act(() => new Promise((f) => { setTimeout(f, 40); }));
    const text = 'My half\n\n> is fine.\n> one\n> two\n> const a = 1;\n>\n> let  b;\n> Bye\n\n';
    assert.deepEqual([p.tab.snapshot().draft, p.box.value, p.box.selectionStart, p.box.selectionEnd], [text, text, text.length, text.length]);
    assert.equal(d.w.document.activeElement === p.box, true);
    assert.deepEqual([!!p.quote(), d.w.getSelection().isCollapsed || !d.w.getSelection().rangeCount], [false, true]);
  });
});

test('only words of one answer of hers: not his, not of two; a triple click that ends in front of the next one is fine', async () => {
  await withDom(server, {}, async (d) => {
    const p = await talk(d), his = textIn(d, p.of('m_3'), 'And you'), hers = textIn(d, p.of('m_4'), 'Me too'), bye = textIn(d, p.of('m_2'), 'Bye');
    await p.select(his, 0, his, 3); assert.equal(!!p.quote(), false, 'his own');
    await p.select(bye, 0, hers, 4); assert.equal(!!p.quote(), false, 'across his message');
    await p.select(bye, 0, his, 0); assert.equal(!!p.quote(), true, 'to the beginning of the next one');
    await d.click(p.quote()); assert.equal(p.tab.snapshot().draft, '> Bye.\n\n');
  });
});

test('the keyboard: Tab goes from the words to "Quote", Escape lets go; without a box there is nothing to quote into', async () => {
  await withDom(server, {}, async (d) => {
    const p = await talk(d), hers = textIn(d, p.of('m_4'), 'Me too'), key = (k) => d.act(async () => { d.w.document.dispatchEvent(new d.w.KeyboardEvent('keydown', { key: k, bubbles: true, cancelable: true })); await tick(); });
    p.box.blur();
    await p.select(hers, 0, hers, 2); await key('Tab');
    assert.equal(d.w.document.activeElement === p.quote(), true);
    await key('Escape'); assert.deepEqual([!!p.quote(), p.tab.snapshot().draft], [false, '']);
    p.box.getClientRects = () => [];
    await p.select(hers, 0, hers, 3); assert.equal(!!p.quote(), false);
  });
});

test('a mouse that still draws the selection sees no button; a finger pressing it keeps its words when the phone lets go of the selection', async () => {
  await withDom(server, {}, async (d) => {
    const p = await talk(d), words = p.of('m_4').querySelector('[data-novie-words]'), hers = textIn(d, words, 'Me too');
    await p.event(words, 'pointerdown', { pointerType: 'mouse', button: 0 }); await p.select(hers, 0, hers, 2);
    assert.equal(!!p.quote(), false);
    await p.event(words, 'pointerup', { pointerType: 'mouse', button: 0 }); await d.act(() => new Promise((f) => { setTimeout(f, 20); }));
    assert.equal(!!p.quote(), true);
    await p.event(words, 'pointerdown', { pointerType: 'touch', button: 0 }); await p.select(hers, 0, hers, 6, 320);
    await p.event(p.quote(), 'pointerdown', { pointerType: 'touch', button: 0 });
    await d.act(async () => { d.w.getSelection().removeAllRanges(); await new Promise((f) => { setTimeout(f, 320); }); });
    await p.event(p.quote(), 'click'); assert.equal(p.tab.snapshot().draft, '> Me too\n\n');
  });
});

/** A page with heights: every message 400 high, a view of 600. */
function heights(d) {
  const el = d.q('.nt-scroll'); let top = 0;
  const all = () => d.qa('[data-novie-message]'), whole = () => all().length * 400;
  Object.defineProperties(el, { clientHeight: { get: () => 600 }, scrollHeight: { get: whole }, scrollTop: { get: () => top, set: (v) => { top = Math.max(0, Math.min(v, whole() - 600)); } } });
  Object.defineProperty(d.w.HTMLElement.prototype, 'offsetTop', { configurable: true, get() { const i = all().indexOf(this.closest('[data-novie-message]')); return i < 0 ? 0 : i * 400; } });
  const own = d.w.HTMLElement.prototype.getBoundingClientRect, box = (y, h) => ({ top: y, bottom: y + h, height: h, left: 0, right: 400, width: 400 });
  d.w.HTMLElement.prototype.getBoundingClientRect = function rect() { const i = all().indexOf(this.closest?.('[data-novie-message]')); return this === el ? box(0, 600) : i < 0 ? own.call(this) : box(i * 400 - top, 400); };
  return { el, at: () => top, to: (v) => d.act(async () => { el.scrollTop = v; el.dispatchEvent(new d.w.Event('scroll')); await tick(); }) };
}

test('the way to his message before, one at a time, further back than what is loaded, and back to the end', async () => {
  await withDom(server, {}, async (d) => {
    const p = await talk(d, { older: 'm_1', earlier: [line('m_01', 'him', 'Long ago'), line('m_02', 'novie', 'Yes.')] }), page = heights(d);
    const his = () => d.q('[data-novie-jump=his]'), end = () => d.q('[data-novie-jump=end]'), shown = () => d.q('[data-novie-ways]').hasAttribute('data-up'), met = () => d.q('[data-novie-met]').textContent;
    await page.to(1000); assert.deepEqual([shown(), end().getAttribute('aria-disabled')], [false, 'true'], 'at the end nothing shows');
    await d.click(his()); assert.deepEqual([page.at(), met(), shown()], [776, 'And you?', true]);
    await d.click(his()); assert.deepEqual([page.at(), met()], [0, 'How is **she**?']);
    await d.click(his()); await d.act(() => tick(20)); assert.deepEqual([met(), p.asked.filter((a) => /before=/.test(a)).length, d.qa('[data-novie-message]').length], ['Long ago', 1, 6]);
    assert.equal(his().getAttribute('aria-disabled'), 'true', 'there is nothing before it');
    await d.click(end()); assert.deepEqual([page.at(), shown()], [1800, false]);
  });
});

test('a jump that waits for earlier messages is taken back by what he does meanwhile: "Back to the end", his own hand, a message he sends', async () => {
  const EARLIER = [line('m_01', 'him', 'Long ago'), line('m_02', 'novie', 'Yes.')];
  const slow = (f) => withDom(server, {}, async (d) => {
    let open; d.gate = new Promise((go) => { open = go; });
    const p = await talk(d, { older: 'm_1', earlier: EARLIER }), page = heights(d), his = () => d.click(d.q('[data-novie-jump=his]')), draws = (x) => d.act(async () => { p.tab.type(x); await tick(); });
    await page.to(1000); await his(); await his(); await his(); assert.equal(page.at(), 0, 'at the first one, and it loads');
    await f({ d, p, page, his, draws, comes: () => d.act(async () => { open(); await tick(20); }) });
  });
  await slow(async ({ d, page, draws, comes }) => {
    await d.click(d.q('[data-novie-jump=end]')); await draws('a'); assert.equal(page.at(), 1000, 'he is at the end');
    await comes(); assert.equal(page.at(), 1800);
  });
  await slow(async ({ d, page, draws, comes }) => {
    await d.act(async () => { page.el.dispatchEvent(new d.w.Event('wheel', { bubbles: true })); }); await page.to(300); await draws('a'); assert.equal(page.at(), 300, 'where he went himself');
    await comes(); assert.equal(page.at(), 1100, 'and what he reads stays');
  });
  // "New from Novie", while it loads.
  await slow(async ({ d, page, comes }) => {
    d.more = [line('m_5', 'novie', 'Something new.')]; await d.act(async () => { d.w.dispatchEvent(new d.w.Event('online')); await tick(20); });
    page.el.scrollTo = ({ top }) => { page.el.scrollTop = top; }; await d.click(d.q('[data-novie-below]')); const end = page.at(); assert.equal(end, 1400);
    await comes(); assert.equal(page.at(), 2200, 'at the end, where he went');
  });
  // The same, and the browser has not begun to move yet when the earlier ones come.
  await slow(async ({ d, page, comes }) => {
    d.more = [line('m_5', 'novie', 'Something new.')]; await d.act(async () => { d.w.dispatchEvent(new d.w.Event('online')); await tick(20); });
    page.el.scrollTo = () => {}; await d.click(d.q('[data-novie-below]')); await comes(); assert.equal(page.at(), 800, 'not to a message of his');
  });
  // The page moves without a key, a wheel or a finger on it (the bar at its side, a screen reader).
  await slow(async ({ page, comes }) => { await page.to(300); await comes(); assert.equal(page.at(), 1100); });
  // He sends something, now and while she answers.
  await slow(async ({ d, p, page, comes }) => {
    await d.act(async () => { p.tab.type('Hello'); void p.tab.send(); await tick(20); }); const at = page.at(); assert.equal(at, d.qa('[data-novie-message]').length * 400 - 600);
    await comes(); assert.equal(page.at(), at + 800, 'at what he has just sent');
  });
  // The same while she answers: it waits for her, and is his newest all the same.
  await slow(async ({ d, p, page, comes }) => {
    d.runs = ['r_1']; await d.act(async () => { d.w.dispatchEvent(new d.w.Event('online')); await tick(20); }); assert.equal(!!d.q('[data-novie-live]'), true);
    await d.act(async () => { p.tab.type('And this'); void p.tab.send(); await tick(20); }); assert.equal(page.at(), 0, 'it stands above the box: the talk stays');
    await comes(); assert.equal(page.at(), 800, 'and what he reads, too');
  });
  // Another one of his appears that waits: new. One that waited is taken up or read: not his doing now, and the jump goes on.
  const waits = (n) => ({ run: `r_${n}`, message_id: `w_${n}`, since: Date.now(), why: 'behind', text: `Waits ${n}`, cut: false, files: [] });
  for (const [then, ends] of [[{ runs: ['r_1', 'r_2', 'r_3'], waits: [waits(2), waits(3)] }, 800], [{ runs: ['r_2'], waits: [] }, 0], [{ runs: [], waits: [] }, 0]]) {
    await withDom(server, {}, async (d) => {
      let open; d.gate = new Promise((go) => { open = go; }); d.runs = ['r_1', 'r_2']; d.waits = [waits(2)];
      await talk(d, { older: 'm_1', earlier: EARLIER }); const page = heights(d); await page.to(1000); for (let i = 0; i < 3; i += 1) await d.click(d.q('[data-novie-jump=his]'));
      Object.assign(d, then); await d.act(async () => { d.w.dispatchEvent(new d.w.Event('online')); await tick(20); }); await d.act(async () => { open(); await tick(20); });
      assert.equal(page.at(), ends, JSON.stringify(then.runs));
    });
  }
  // He went to the end and presses again while it still loads: from there it is his last message; and pressed on, the one that is still to come.
  await slow(async ({ d, page, his, comes }) => {
    await d.click(d.q('[data-novie-jump=end]')); await his(); assert.equal(page.at(), 776); await his(); await his(); await d.act(() => new Promise((f) => { setTimeout(f, 400); }));
    await comes(); assert.deepEqual([page.at(), d.q('[data-novie-met]').textContent], [0, 'Long ago']);
  });
  // Only drawn again: it still goes there, and a second press doesn't end it.
  await slow(async ({ d, page, his, draws, comes }) => { await draws('a'); await his(); await d.act(() => new Promise((f) => { setTimeout(f, 400); })); await comes(); assert.deepEqual([page.at(), d.q('[data-novie-met]').textContent], [0, 'Long ago']); });
  // Nothing came: what he loads himself later is no answer to that press.
  await withDom(server, {}, async (d) => {
    const p = await talk(d, { older: 'm_1' }), page = heights(d); d.stillOlder = 'm_1'; void p; await page.to(1000);
    for (let i = 0; i < 3; i += 1) await d.click(d.q('[data-novie-jump=his]'));
    await d.act(() => new Promise((f) => { setTimeout(f, 350); })); d.earlier = EARLIER; await d.click(d.q('.nt-older')); await d.act(() => tick(20));
    assert.deepEqual([d.qa('[data-novie-message]').length, page.at()], [6, 800]);
  });
});

test('a jump is a way up: her next word doesn’t take him down again; a tap on a message moves nothing that is in view already', async () => {
  await withDom(server, {}, async (d) => {
    const p = await talk(d), page = heights(d); await page.to(1000); await d.click(d.q('[data-novie-jump=his]')); assert.equal(page.at(), 776);
    await d.act(async () => { d.w.dispatchEvent(new d.w.Event('online')); await tick(20); }); assert.equal(page.at(), 776);
    const rect = d.w.HTMLElement.prototype.getBoundingClientRect, at = (top, bottom) => ({ top, bottom, left: 0, right: 40, width: 40, height: bottom - top });
    let low = 500; d.w.HTMLElement.prototype.getBoundingClientRect = function box() { return this.matches('.nt-below') ? at(600, 600) : this.matches('[data-novie-row], [data-novie-row] *') ? at(low - 44, low) : rect.call(this); };
    const words = p.of('m_4').querySelector('[data-novie-words]');
    await p.tap(words); assert.equal(page.at(), 776, 'it is in view'); await p.tap(words);
    low = 630; await p.tap(words); assert.equal(page.at(), 806, 'just as far as it needs');
  });
});

test('a quotation keeps the numbers of a list, and holds nothing that can’t be seen; neither does a copy', async () => {
  const text = 'A \u202Eevil\u202C z\u200Bw \u{1f469}\u200D\u{1f4bb} \u2764\uFE0F.\n\n3. three\n4. four **more**\n\n- dot\n\n```\nlet a\u200Bb;\n\tc\n```';
  await withDom(server, {}, async (d) => {
    const p = await talk(d, { messages: [line('m_1', 'novie', text)] }), el = p.of('m_1').querySelector('[data-novie-words]');
    await p.select(textIn(d, el, 'A '), 0, textIn(d, el, 'dot'), 3); await d.click(p.quote());
    assert.equal(p.tab.snapshot().draft, '> A evil zw \u{1f469}\u200D\u{1f4bb} \u2764\uFE0F.\n> 3. three\n> 4. four more\n> dot\n\n');
    await d.act(async () => { p.tab.type(''); await tick(); });
    await p.select(textIn(d, el, 'three'), 2, textIn(d, el, 'more'), 4); await d.click(p.quote());
    assert.equal(p.tab.snapshot().draft, '> ree\n> 4. four more\n\n', 'a piece of a line has no number');
    await d.click(p.of('m_1').querySelector('.md-code-bar button')); assert.equal(p.copies.at(-1), 'let a\u200Bb;\n\tc', 'code is copied as it is');
    await d.click(p.of('m_1').querySelector('[data-novie-copy]')); assert.equal(p.copies.at(-1), 'A evil zw \u{1f469}\u200D\u{1f4bb} \u2764\uFE0F.\n\n3. three\n4. four **more**\n\n- dot\n\n```\nlet ab;\n\tc\n```');
    await d.settle(1300); // the code block says "Copied" that long
  });
});

test('what he sees stays in a copy, whatever the language: only signs of direction and truly invisible ones go', async () => {
  const { dropHidden } = await server.ssrLoadModule('/src/shared/visible-controls.ts');
  const england = '\u{1F3F4}\u{E0067}\u{E0062}\u{E0065}\u{E006E}\u{E0067}\u{E007F}';
  for (const [what, text] of Object.entries({
    england, braille: 'a\u2800b', family: '\u{1F468}\u200D\u{1F469}\u{1F3FD}\u200D\u{1F467}', heart: '\u2764\uFE0F\u200D\u{1F525}', keycap: '1\uFE0F\u20E3', rainbow: '\u{1F3F3}\uFE0F\u200D\u{1F308}',
    hindi: '\u0915\u094D\u200D\u0937 \u0915\u094D\u200C\u0937 \u0930\u094D\u200D ', persian: '\u0645\u06CC\u200C\u062E\u0648\u0627\u0647\u0645', sinhala: '\u0DC1\u0DCA\u200D\u0DBB\u0DD3', han: '\u845B\u{E0100} \uFA0E\uFE00', korean: '\u1112\u119E\u115F\u1160\u3164', mongolian: '\u1820\u180B', lines: 'a\n\tb\r\nc', accents: 'e\u0301 \u00A0 \u3000',
  })) assert.equal(dropHidden(text), text, what);
  for (const [text, left] of [['a\u202Eb\u202C\u2066c\u2069\u200E\u200F\u061C', 'abc'], ['pay\u200Bpal\u2060\uFEFF\u00AD', 'paypal'], ['a\u200Db\u200Cc', 'abc'], ['x\uFE0F y\u{E0101}', 'x y'], [`hi\u{E0068}\u{E0069}${england}\u{E0068}`, `hi${england}`], ['a\u0000\u001B\u0085b', 'ab']]) assert.equal(dropHidden(text), left);
});

test('behind a window the keys belong to the window, not to "Quote"', async () => {
  await withDom(server, {}, async (d) => {
    const p = await talk(d), hers = textIn(d, p.of('m_4'), 'Me too'); p.box.blur(); await p.select(hers, 0, hers, 2);
    const key = (k) => { const e = new d.w.KeyboardEvent('keydown', { key: k, bubbles: true, cancelable: true }); d.w.document.dispatchEvent(e); return e.defaultPrevented; };
    p.quote().setAttribute('aria-hidden', 'true'); assert.deepEqual([key('Escape'), key('Tab'), !!p.quote()], [false, false, true]);
    p.quote().removeAttribute('aria-hidden'); let took; await d.act(async () => { took = key('Escape'); await tick(); }); assert.deepEqual([took, !!p.quote()], [true, false]);
  });
});

test('while she asks something there is neither: her question comes first', async () => {
  await withDom(server, {}, async (d) => {
    const p = await talk(d, { older: 'm_1', runs: ['r_1'], approval: { run: 'r_1', request: 'a_1', generation: 1, command: 'ls', reason: '', choices: ['once', 'deny'], expires: new Date(Date.now() + 300000).toISOString() } });
    const hers = textIn(d, p.of('m_4'), 'Me too'); await p.select(hers, 0, hers, 2);
    assert.deepEqual([!!d.q('[data-novie-ask]'), !!d.q('[data-novie-ways]'), !!p.quote()], [true, false, false]);
  });
});
