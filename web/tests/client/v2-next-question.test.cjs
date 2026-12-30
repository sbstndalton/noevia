'use strict';
// Her question in the new front end (src/v2/next/chat/place.ts): above the message box, one surface with it, and read in its own scrolling. Security's conditions A to F of 29 Dec 2026. On today's
// page, and with the place switched back, it stands in the talk as ever. A made-up server; no network.
const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const { startServer, withDom } = require('./v2-dom-harness.cjs');

let server;
test.before(async () => { server = await startServer(); });
test.after(async () => { await server.close(); });

const WORD = 'MARKERword';
const soon = () => new Date(Date.now() + 300000).toISOString();
const card = (more = {}) => ({ run: 'r_1', request: 'a_1', generation: 7, command: `rm -rf /tmp/${WORD}`, reason: 'deletes a folder', choices: ['once', 'deny'], expires: soon(), ...more });
const refuse = (code, status = 409, more = {}) => new Response(JSON.stringify({ event: 'error', code, retry_after: null, ...more }), { status });
const frames = (...events) => events.map((e) => `data: ${JSON.stringify(e)}\n\n`).join('');

/** The server as the page sees it. `she` is changed by a test; `asked` is everything that was asked. */
function madeUp(more = false) {
  if (!more) for (const k of Object.keys(global.localStorage ?? {})) if (k.startsWith('noevia.v2.novieTab.draft:')) global.localStorage.removeItem(k); // a new made-up server is a new start, unless it is another tab of his
  // Every message has a line of its own; `say` speaks on the newest one, `on(n)` on the nth.
  const lines = [];
  const she = { unlocked: true, novie: 'awake', wakes: null, runs: [], waiting: null, doing: undefined, steer: undefined, added: undefined, approval: null, messages: [], older: null, send: null, answer: {}, down: false };
  const asked = [], touches = [], waits = [];
  let line = null;
  const deps = {
    fetch: async (url, init = {}) => {
      const p = url.replace('/api/novie-tab', ''), body = init.body ? JSON.parse(init.body) : undefined;
      asked.push({ p, body });
      if (she.down) throw new TypeError('Failed to fetch');
      const special = she.answer[`${p}${body?.step ? ` ${body.step}` : ''}`];
      if (special) return special();
      const ok = (v) => new Response(JSON.stringify(v), { status: 200 });
      if (p === '/status') return ok(she.unlocked ? { unlocked: true, until: soon(), novie: she.novie, wakes: she.wakes, runs: she.runs, waiting: she.waiting, doing: she.doing, steer: she.steer, added: she.added, once_touch: she.once_touch, approval: she.approval, ...(she.began === undefined ? {} : { began: she.began, chat: she.chat }) } : { unlocked: false });
      if (p.startsWith('/history')) return she.unlocked ? ok({ messages: she.messages, older: she.older }) : refuse('locked', 423);
      if (p === '/unlock') { if (body.step === 'begin') return ok({ challenge_id: 'c_1', options: { for: 'unlock' } }); she.unlocked = true; return ok({ until: soon() }); }
      if (p === '/approval') return ok(body.step === 'begin' ? { challenge_id: 'c_2', options: { for: 'once' } } : { choice: body.choice });
      if (p === '/stop') return ok({ stopping: true });
      if (p === '/seen') { if (she.began && she.began.mark <= body.mark) she.began = { ...she.began, seen: true }; return ok({ mark: body.mark }); }
      if (p === '/send') {
        if (she.send) return she.send(body);
        const stream = new ReadableStream({ start(c) { line = c; } }), mine = line;
        lines.push(mine);
        init.signal?.addEventListener('abort', () => { try { mine.error(new Error('gone')); } catch { /* closed */ } });
        return new Response(stream, { status: 200 });
      }
      return refuse('not_found');
    },
    touch: async (options) => { touches.push(options); return { id: 'k' }; },
    uuid: (() => { let n = 0; return () => `id-${n += 1}`; })(),
    tab: () => 't1',
    now: () => Date.now(),
    later: (fn, ms) => { const w = { fn, ms, off: false }; waits.push(w); return () => { w.off = true; }; },
    visible: () => true,
    opening: { take: () => false, still: () => false },
  };
  const speak = (l, events) => l.enqueue(new TextEncoder().encode(frames(...events)));
  const say = (...events) => speak(line, events);
  const on = (n) => ({ say: (...events) => speak(lines[n - 1], events), cut: () => lines[n - 1].close() });
  const waiting = () => waits.filter((w) => !w.off).map((w) => w.ms);
  return { she, asked, touches, deps, waits, waiting, say, on, cut: () => line.close(), next: async (ms) => { const w = waits.filter((x) => !x.off && x.ms === ms).pop(); assert.ok(w, `nothing waits ${ms} ms`); w.off = true; await w.fn(); await tick(); } };
}
const tick = async (n = 8) => { for (let i = 0; i < n; i += 1) await new Promise((r) => { setImmediate(r); }); };
const line = (id, who, text) => ({ message: id, at: soon(), who, text, cut: false, pictures: 0 });
/** An answer that comes only when the test says so. */
const held = (make) => { let go; const until = new Promise((r) => { go = r; }); return { go, answer: async () => { await until; return make(); } }; };
const status = (more = {}) => new Response(JSON.stringify({ unlocked: true, until: soon(), novie: 'awake', wakes: null, runs: [], approval: null, ...more }), { status: 200 });
const load = async (d) => (await d.ssr('/src/v2/data/novie-tab.ts')).NovieTab;
const him = (tab) => tab.snapshot().lines.filter((l) => l.kind === 'said' && l.who === 'him').map((l) => l.text);
const sent = (m) => m.asked.filter((a) => a.p === '/send').map((a) => a.body);

const comesOn = async (d) => { await d.waitFor(() => !d.q('[data-novie-allow]').disabled, { what: '"Allow once"' }); };
async function page(d, m) {
  const seen = [], mark = d.w.document.createElement('meta'); mark.name = 'noevia-front'; mark.content = 'next'; if (!d.today) d.w.document.head.append(mark);
  d.w.IntersectionObserver = global.IntersectionObserver = class { constructor(fn, o) { this.fn = fn; this.options = o; } observe(el) { this.el = el; seen.push(this); if (el.hasAttribute('data-request-start')) this.fn([{ isIntersecting: true }]); } unobserve() {} disconnect() {} };
  const { NovieTab } = await d.ssr('/src/v2/data/novie-tab.ts');
  const { NovieChat } = await d.ssr('/src/v2/surfaces/NovieChat.tsx');
  const tab = new NovieTab('u1', m.deps);
  const { ActiveTasksProvider } = await d.ssr('/src/v2/data/active-tasks.tsx'); // the header of the new front end counts what waits
  await d.mount(d.React.createElement(ActiveTasksProvider, null, d.React.createElement(NovieChat, { tab })));
  await d.waitFor(() => d.q('[data-novie-tab]')?.dataset.novieTab !== 'checking', { what: 'an answer' });
  const ends = () => seen.filter((o) => o.el?.hasAttribute('data-novie-end'));
  return { tab, ends };
}
function layout(d, high = () => 100) {
  const el = d.q('.nt-scroll'), proto = d.w.HTMLElement.prototype, rect = proto.getBoundingClientRect;
  const lines = () => [...el.querySelectorAll('[data-line]')], from = () => Math.max(el.querySelector('.nt-older') ? 50 : 0, 600 - lines().reduce((n, l) => n + high(l), 0));
  const tall = () => lines().reduce((n, l) => n + high(l), from());
  let top = 0, view = 600, above = 0;
  Object.defineProperties(el, { scrollHeight: { get: () => Math.max(view, tall()) }, clientHeight: { get: () => view }, scrollTop: { get: () => Math.min(top, el.scrollHeight - view), set: (v) => { top = Math.max(0, Math.min(v, el.scrollHeight - view)); } } });
  proto.getBoundingClientRect = function box() {
    const line = this.closest?.('[data-line]'), all = lines();
    if (this === el || !line) return { top: this === el ? above : 0, bottom: this === el ? above + view : 0, left: 0, right: 0, width: 0, height: this === el ? view : 0 };
    const at = all.slice(0, all.indexOf(line)).reduce((n, l) => n + high(l), from()) - el.scrollTop + above;
    return { top: at, bottom: at + high(line), left: 0, right: 0, width: 300, height: high(line) };
  };
  return { el, room: (px) => { view = px; }, /** Something above the talk takes so much of the room; its lower edge stays. */ over: (px) => { view += above - px; above = px; }, /** He scrolls. */ scrollTo: (y) => d.act(async () => { el.dispatchEvent(new d.w.WheelEvent('wheel', { deltaY: y - el.scrollTop, bubbles: true })); el.scrollTop = y; el.dispatchEvent(new d.w.Event('scroll')); }), seen: (text) => lines().find((l) => l.textContent.trim() === text)?.getBoundingClientRect().top, undo: () => { proto.getBoundingClientRect = rect; } };
}
const many = (from, to, at = (i) => new Date(Date.UTC(2026, 11, 20, 12, 0, i)).toISOString()) => Array.from({ length: to - from }, (_, i) => ({ ...line(`m_${from + i}`, (from + i) % 2 ? 'novie' : 'him', `Line ${from + i}`), at: at(from + i) }));

test('nothing that is sent from the box answers her question, whichever way it is sent; the two share no form', async () => {
  const ways = {
    Enter: (d, box) => { box.dispatchEvent(new d.w.KeyboardEvent('keydown', { key: 'Enter', bubbles: true, cancelable: true })); },
    'the send button': (d) => { d.q('.nt-box [data-novie-send]').click(); },
    'the form, as a phone\'s Send does it': (d, box) => { box.form.dispatchEvent(new d.w.Event('submit', { bubbles: true, cancelable: true })); },
    'an accepted word and then Enter': (d, box) => { box.dispatchEvent(new d.w.Event('compositionend', { bubbles: true })); box.dispatchEvent(new d.w.KeyboardEvent('keydown', { key: 'Enter', bubbles: true, cancelable: true })); },
    'a paste and then Enter': (d, box) => { box.dispatchEvent(new d.w.Event('paste', { bubbles: true, cancelable: true })); box.dispatchEvent(new d.w.KeyboardEvent('keydown', { key: 'Enter', bubbles: true, cancelable: true })); },
  };
  for (const [how, press] of Object.entries(ways)) for (const words of ['Allow once', 'yes']) for (const now of [false, true]) await withDom(server, {}, async (d) => {
    const m = madeUp(); Object.assign(m.she, { runs: ['r_1'], steer: true, approval: card() }); const { tab } = await page(d, m); await d.waitFor(() => d.q('[data-novie-ask]'), { what: 'her question' });
    const ask = d.q('[data-novie-ask]'), box = d.q('[data-novie-box]');
    assert.ok(ask.closest('form') === null); assert.equal(ask.contains(box), false); assert.ok(box.form.querySelector('[data-novie-allow], [data-novie-deny]') === null); assert.ok(ask.compareDocumentPosition(box) & 4, 'above the box');
    const answers = []; for (const name of ['allow', 'deny']) tab[name] = async () => { answers.push(name); };
    if (now) { await d.click(d.q('[data-novie-when="now"]')); assert.equal(d.q('[data-novie-when="now"]').getAttribute('aria-pressed'), 'true'); }
    await d.act(async () => { tab.type(words); await tick(); }); await d.act(async () => { press(d, box); await tick(20); });
    assert.deepEqual(answers, [], `${how}, ${now ? 'told now' : 'after this'}: neither allowed nor denied`); if (now) assert.deepEqual(sent(m).map((b) => [b.text, b.while]), [[words, 'steer']], `${how}: her door gets words, as a hint`);
    assert.deepEqual(m.asked.filter((a) => a.p === '/approval'), [], how); assert.ok(d.q('[data-novie-ask]'), `${how}: she still asks`);
    assert.ok(sent(m).some((b) => b.text === words) || tab.snapshot().waiting.some((w) => w.text === words) || him(tab).includes(words) || now, `${how}: it is a message`);
  });
});

test('a question that ends without him stays where it is, with both answers dead, until he does something; and that answers nothing', async () => {
  for (const what of ['deny', 'allow', 'elsewhere']) await withDom(server, {}, async (d) => {
    const m = madeUp(), { tab } = await page(d, m);
    await d.act(async () => { tab.type('Hello'); void tab.send(); await tick(); m.say({ event: 'accepted', run: 'r_1' }, { event: 'approval', ...card() }); await tick(); }); await d.waitFor(() => d.q('[data-novie-allow]'), { what: 'her question' });
    await d.act(async () => { m.say({ event: 'approval_over', request: 'a_1', result: 'expired' }); await tick(); });
    assert.ok(d.q('[data-novie-ask]'), 'it stays'); assert.equal(d.q('[data-novie-allow]').disabled, true); assert.equal(d.q('[data-novie-deny]').disabled, true); assert.match(d.q('.nt-left').textContent, /This question is over\./);
    await d.act(async () => { const e = what === 'deny' ? d.q('[data-novie-deny]') : what === 'allow' ? d.q('[data-allow-around]') : d.q('.nt-scroll'); e.dispatchEvent(new d.w.MouseEvent('click', { bubbles: true, detail: 1 })); await new Promise((r) => { setTimeout(r, 20); }); });
    assert.equal(!!d.q('[data-novie-ask]'), false, 'and goes with what he does next'); assert.deepEqual(m.asked.filter((a) => a.p === '/approval'), [], what);
  });
  await withDom(server, {}, async (d) => { // his own answer leaves nothing behind
    const m = madeUp(); Object.assign(m.she, { runs: ['r_1'], approval: card() }); const { tab } = await page(d, m); await d.waitFor(() => d.q('[data-novie-ask]')); await d.act(async () => { await tab.deny(); await tick(); }); assert.equal(!!d.q('[data-novie-ask]'), false);
  });
});

test('zoomed in nothing can be allowed, and it says why; zoomed out he reads it again and can', async () => {
  // Also where the page is drawn and measured: jsdom draws nothing, so its question has a place of its own here.
  for (const drawn of [false, true]) await withDom(server, {}, async (d) => {
    if (drawn) { d.w.HTMLElement.prototype.getClientRects = function () { return [this.getBoundingClientRect()]; }; }
    const view = Object.assign(new d.w.EventTarget(), { scale: 1, height: 700, width: 390, offsetTop: 0, offsetLeft: 0 }); Object.defineProperty(d.w, 'visualViewport', { configurable: true, value: view });
    const m = madeUp(); Object.assign(m.she, { runs: ['r_1'], approval: card() }); const { ends } = await page(d, m), allow = () => d.q('[data-novie-allow]'), says = () => d.q('[data-novie-ask-shut]')?.textContent, reads = () => d.act(async () => ends().at(-1).fn([{ isIntersecting: true }])); await reads();
    await d.waitFor(() => allow() && !allow().disabled, { what: 'Allow' });
    const zoom = (n) => d.act(async () => { view.scale = n; view.dispatchEvent(new d.w.Event('resize')); await new Promise((r) => { setTimeout(r, 250); }); });
    await zoom(2); assert.equal(allow().disabled, true); assert.equal(says(), 'Zoom out to allow this'); assert.equal(d.q('[data-novie-deny]').disabled, false, 'Deny always works');
    await reads(); await zoom(2.2); assert.equal(allow().disabled, true, 'also when its end is in view'); await zoom(1); assert.equal(!!d.q('[data-novie-ask-shut]'), false); assert.equal(allow().disabled, true, 'what he had zoomed in on is read anew');
    await reads(); await d.waitFor(() => !allow().disabled, { what: 'Allow again' });
  });
});

test('the card: the whole command as plain text, and "Allow once" only after its end was in view', async () => {
  await withDom(server, {}, async (d) => {
    const m = madeUp();
    const command = `echo ok${'\n'.repeat(120)}rm -rf /tmp/<b>x</b> \u202egnp.exe`;
    Object.assign(m.she, { runs: ['r_1'], approval: card({ command, reason: '**bold** <img src=x>' }) });
    const { ends } = await page(d, m);
    const ask = d.q('[data-novie-ask]');
    assert.equal(ask.querySelector('pre').textContent, command.replace('\u202e', '<U+202E>'), 'all of it, the empty lines too, hidden signs spelled out');
    assert.equal(ask.querySelectorAll('pre *, img, strong, b').length, 0, 'nothing in it is read as a page');
    const allow = d.q('[data-novie-allow]');
    assert.equal(allow.disabled, true);
    assert.equal(d.q('[data-novie-deny]').disabled, false, '"Deny" is there from the start');
    await d.act(async () => ends()[0].fn([{ isIntersecting: false }]));
    assert.match(d.q('[data-novie-more]').textContent, /It goes on below: 121 lines in all/);
    const went = [], into = d.w.HTMLElement.prototype.scrollIntoView;
    d.w.HTMLElement.prototype.scrollIntoView = function () { went.push(this.hasAttribute('data-novie-end')); };
    await d.click(d.q('[data-novie-more]'));
    d.w.HTMLElement.prototype.scrollIntoView = into;
    assert.deepEqual(went, [true], 'one press leads to its end');
    const why = () => ask.querySelector('.nt-why').textContent, asked = () => m.asked.some((x) => x.p === '/approval');
    assert.equal(why(), '');
    // A press on it while it is off says why, leads to the end, and can allow nothing; a browser gives that press to what lies around the button.
    d.w.HTMLElement.prototype.scrollIntoView = function () { went.push(this.hasAttribute('data-novie-end')); };
    for (const what of [allow, allow.closest('[data-allow-around]')]) {
      went.length = 0;
      await d.click(what);
      assert.deepEqual([why(), went, asked()], ['Read it to the end first', [true], false]);
    }
    d.w.HTMLElement.prototype.scrollIntoView = into;
    const [end] = ends();
    // The mark sits after the last word.
    assert.ok(ask.querySelector('pre').compareDocumentPosition(end.el) & 4);
    await d.act(async () => end.fn([{ isIntersecting: false }]));
    assert.equal(d.q('[data-novie-allow]').disabled, true);
    await d.act(async () => end.fn([{ isIntersecting: true }]));
    await comesOn(d);
    assert.equal(why(), '', 'read: said no longer');
    assert.ok(d.q('[data-novie-more]') === null);
    assert.match(d.q('[role=timer]').textContent, /Ends in [45]:\d\d\. Then nothing runs\./);
    // The next question starts unread.
    m.she.approval = card({ request: 'a_2', command: 'ls' });
    await d.click(d.q('[data-novie-deny]'));
    await d.act(async () => { await m.next(2000); });
    await d.waitFor(() => d.q('[data-novie-ask="a_2"]'), { what: 'the next question' });
    assert.equal(d.q('[data-novie-allow]').disabled, true);
    // Also when it takes the place of one that was read and then answered in another browser.
    await d.act(async () => ends().at(-1).fn([{ isIntersecting: true }]));
    await comesOn(d);
    m.she.approval = card({ request: 'a_3', command: 'rm -rf /' });
    await d.act(async () => { await m.next(2000); });
    assert.equal(!!d.q('[data-novie-ask]'), false, 'first a moment without any');
    await d.waitFor(() => d.q('[data-novie-ask="a_3"]'), { what: 'the one after it' });
    assert.equal(d.q('[data-novie-allow]').disabled, true, 'nobody has read this one');
  });
});

test('scrolled up: a line says that there is something new; a question of hers stands above the message box and moves nothing in the talk', async () => {
  await withDom(server, {}, async (d) => {
    const m = madeUp();
    m.she.messages = Array.from({ length: 30 }, (_, i) => line(`m_${i}`, i % 2 ? 'novie' : 'him', `Line ${i}`));
    const { tab } = await page(d, m);
    // jsdom has no layout: a page of 3000 in a window of 600, her question at 2600.
    const el = d.q('.nt-scroll');
    let top = 2400, tall = 3000;
    const went = [];
    Object.defineProperties(el, { scrollHeight: { get: () => tall }, clientHeight: { get: () => 600 }, scrollTop: { get: () => top, set: (v) => { top = Math.max(0, Math.min(v, tall - 600)); went.push(top); } } });
    el.scrollTo = ({ top: to }) => { el.scrollTop = to; };
    const rect = d.w.HTMLElement.prototype.getBoundingClientRect;
    d.w.HTMLElement.prototype.getBoundingClientRect = function box() { const at = this === el ? [0, 600] : this.hasAttribute('data-novie-ask') ? [2600 - top, 2950 - top] : [0, 0]; return { top: at[0], bottom: at[1], left: 0, right: 0, width: 0, height: at[1] - at[0] }; };
    Object.defineProperty(d.w.HTMLElement.prototype, 'offsetTop', { configurable: true, get() { return this.hasAttribute('data-novie-ask') ? 2600 : 0; } });
    const scrollTo = (y) => d.act(async () => { el.scrollTop = y; el.dispatchEvent(new d.w.Event('scroll')); });
    const pill = () => d.q('[data-novie-below]');
    try {
      await scrollTo(2400);
      assert.ok(pill() === null, 'at the end there is nothing to say');
      await scrollTo(500);
      await d.act(async () => { tab.type('Hello'); void tab.send(); await tick(); m.say({ event: 'accepted', run: 'r_1' }); await tick(); });
      assert.equal(top, 2400, 'what he sends takes him to the end');
      top = 100; // and he goes up again; the browser says so a moment later
      await d.act(async () => { m.say({ event: 'tool', name: 'memory', state: 'started' }); await tick(); });
      assert.equal(top, 100, 'nothing she does before her first word takes him back');
      await scrollTo(100);
      assert.ok(pill() === null, 'nothing new yet');
      await d.act(async () => { m.say({ event: 'text', add: 'One ' }); await tick(); });
      assert.deepEqual([pill().dataset.novieBelow, pill().textContent.trim(), top], ['new', 'New from Novie', 100], 'and he is not pulled down');
      went.length = 0;
      await d.act(async () => { m.say({ event: 'approval', ...card() }); await tick(); });
      const ask = d.q('[data-novie-ask]');
      assert.equal(!!ask && !el.contains(ask), true, 'wherever he reads, it is in view');
      assert.equal(ask.nextElementSibling === d.q('.nt-box'), true, 'right above the message box');
      assert.deepEqual([went, pill().dataset.novieBelow], [[], 'new'], 'and he stays where he reads');
      await d.click(pill());
      await d.act(async () => { el.dispatchEvent(new d.w.Event('scroll')); });
      assert.deepEqual([pill(), top], [null, 2400], 'the way to the end, as ever');
      await scrollTo(1000); went.length = 0;
      await d.act(async () => { m.say({ event: 'aside', text: 'Hm.' }); await tick(); });
      assert.deepEqual(went, []);
    } finally { d.w.HTMLElement.prototype.getBoundingClientRect = rect; delete d.w.HTMLElement.prototype.offsetTop; }
  });
});

test('the keyboard of a phone takes room, and no resize of the window says so: the end of the talk stays in view, and further up he stays where he reads', async () => {
  const kept = global.ResizeObserver, watching = [];
  for (const asks of [false, true]) await withDom(server, {}, async (d) => {
    watching.length = 0;
    global.ResizeObserver = class { constructor(fn) { this.fn = fn; } observe() { if (!watching.includes(this)) watching.push(this); } disconnect() {} };
    const m = madeUp();
    Object.assign(m.she, { messages: many(100, 150), ...(asks ? { runs: ['r_1'], novie: 'answering', approval: card() } : {}) });
    const { tab } = await page(d, m), box = layout(d);
    const room = (px) => d.act(async () => { box.room(px); for (const w of [...watching]) w.fn([]); });
    const below = () => box.el.scrollHeight - box.el.scrollTop - box.el.clientHeight;
    try {
      await room(600);
      await box.scrollTo(99999);
      for (const px of [280, 240, 600]) { await room(px); assert.equal(below(), 0, `${asks ? 'with her question, ' : ''}room for ${px}`); }
      await box.scrollTo(1000);
      const was = box.seen('Line 110');
      for (const px of [280, 600]) { await room(px); assert.equal(box.seen('Line 110'), was, `further up, room for ${px}`); }
      // Her question stands above the box, so with it the talk is what it always is.
      await room(400); await box.scrollTo(99999); await box.scrollTo(box.el.scrollTop - 90); await room(450);
      const reads = box.seen('Line 147');
      await room(470);
      assert.equal(box.seen('Line 147') === reads, false, 'at the end of the talk he stays at the end');
      await d.act(async () => { tab.close(); });
    } finally { box.undo(); global.ResizeObserver = kept; }
  });
});

test('her question comes while he is at the end of the talk: he stays there, and no answer to it stands in what scrolls', async () => {
  await withDom(server, {}, async (d) => {
    const m = madeUp(); Object.assign(m.she, { messages: many(100, 130) });
    const { tab } = await page(d, m), box = layout(d);
    try {
      await box.scrollTo(99999);
      await d.act(async () => { tab.type('Hello'); void tab.send(); await tick(); });
      await d.act(async () => { m.say({ event: 'accepted', run: 'r_1' }, { event: 'approval', ...card() }); await tick(); });
      assert.equal(box.el.scrollHeight - box.el.scrollTop - box.el.clientHeight, 0);
      assert.equal(!!d.q('[data-novie-deny]') && !box.el.querySelector('[data-novie-deny], [data-novie-allow], [data-novie-ask]'), true);
      const reads = d.q('[data-approval-reads]'); // nothing that answers or is said later lies in what he reads
      assert.deepEqual([!!reads.querySelector('.nt-command'), !!reads.querySelector('[data-request-start]'), !!reads.querySelector('[data-novie-end]'), !!reads.querySelector('button, [role=status], [role=alert]')], [true, true, true, false]);
      await d.act(async () => { tab.close(); });
    } finally { box.undo(); }
  });
});

test('new words under the same number: the page shows them, nobody has read them, and his answer is for them alone', async () => {
  await withDom(server, {}, async (d) => {
    const m = madeUp();
    Object.assign(m.she, { runs: ['r_1'], approval: card({ command: 'ls photos' }) });
    const { tab, ends } = await page(d, m), words = () => d.q('[data-novie-ask] pre').textContent;
    const looks = () => d.act(async () => ends().at(-1).fn([{ isIntersecting: true }])), look = () => d.act(async () => { await tab.open(); await tick(); }), stands = (w) => d.waitFor(() => d.q('[data-novie-ask] pre')?.textContent === w, { what: w });
    await looks(); await comesOn(d);
    m.she.approval = card({ command: 'rm -rf /', generation: 8 });
    await look(); assert.equal(!!d.q('[data-novie-ask]'), false, 'first a moment without any'); await stands('rm -rf /');
    assert.deepEqual([words(), d.q('[data-novie-allow]').disabled], ['rm -rf /', true]);
    await looks(); await comesOn(d);
    // She changes them once more while he holds his finger on the passkey: his yes was for the words he had read, and goes nowhere.
    let finger;
    m.deps.touch = () => new Promise((good) => { finger = () => good({ id: 'k' }); });
    await d.act(async () => { d.q('[data-novie-allow]').click(); await tick(); });
    m.she.approval = card({ command: 'rm -rf / --no-preserve-root', generation: 9 });
    await look();
    await d.act(async () => { finger(); await tick(); }); await stands('rm -rf / --no-preserve-root');
    const sent = () => m.asked.filter((a) => a.p === '/approval').map((a) => `${a.body.step} ${a.body.generation} ${a.body.choice}`);
    assert.deepEqual(sent(), ['begin 8 once']);
    assert.deepEqual([words(), d.q('[data-novie-allow]').disabled, tab.snapshot().cardBusy, tab.snapshot().cardWhy], ['rm -rf / --no-preserve-root', true, false, 'changed'], 'and it says that nothing was allowed');
    // He says no to these. Asked again under the same number it is a question of its own, and never hidden.
    await d.click(d.q('[data-novie-deny]')); await d.act(async () => { await tick(); });
    assert.deepEqual([sent().at(-1), d.q('[data-novie-ask]')], ['answer 9 deny', null]);
    await look();
    assert.ok(d.q('[data-novie-ask]') === null, 'the one he has answered does not come back');
    m.she.approval = card({ command: 'ls', generation: 10 });
    await look(); await stands('ls');
    assert.deepEqual([words(), d.q('[data-novie-allow]').disabled], ['ls', true]);
  });
});

test('without the mark of the new front end, and with the one constant set back, her question stands in the talk as on today’s page', async () => {
  const { PLACE } = await server.ssrLoadModule('/src/v2/next/chat/place.ts'), was = PLACE.above;
  try {
    for (const [today, above] of [[true, true], [false, false]]) await withDom(server, {}, async (d) => {
      PLACE.above = above; d.today = today; const m = madeUp(); Object.assign(m.she, { runs: ['r_1'], approval: card() }); const { ends } = await page(d, m), ask = d.q('[data-novie-ask]');
      assert.deepEqual([d.q('.nt-scroll').contains(ask), ask.className.includes('nt-docked'), d.qa('[data-novie-ask]').length, !!ask.querySelector('[data-approval-reads]')], [true, false, 1, false]);
      await d.act(async () => ends()[0].fn([{ isIntersecting: true }])); await comesOn(d); await d.click(d.q('[data-novie-deny]')); await d.act(async () => { await tick(); });
      assert.deepEqual(m.asked.filter((a) => a.p === '/approval').map((a) => a.body.choice), ['deny']);
    });
  } finally { PLACE.above = was; }
});
