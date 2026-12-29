'use strict';
// Asking again, other words for his last message, and a shorter talk (src/v2/data/novie-tab.ts "His last message once more", novie-shorten.ts, surfaces/NovieRedo.tsx): only what her door offers,
// only his last message, and not a word of his lost whatever comes back. A made-up server; no network.
const test = require('node:test');
const assert = require('node:assert/strict');
const { startServer, withDom } = require('./v2-dom-harness.cjs');

/** Each takes a moment only. One that hangs fails under its own name, and the others still run. */
const SOON = { timeout: 25_000 };
let server;
test.before(async () => { server = await startServer(); });
test.after(async () => { await server.close(); });

// Noon of today: the browser's own notes (shared/novie-hints.ts) go by the real clock and drop what is a day old.
const T0 = Date.parse(`${new Date().toISOString().slice(0, 10)}T12:00:00Z`);
const iso = (ms) => `${new Date(ms).toISOString().slice(0, 19)}Z`;
const refuse = (code, status = 409) => new Response(JSON.stringify({ event: 'error', code, retry_after: null }), { status });
const tick = async (n = 10) => { for (let i = 0; i < n; i += 1) await new Promise((r) => { setImmediate(r); }); };
const line = (id, who, text, more = {}) => ({ message: id, at: iso(T0 - 6e5), who, text, cut: false, pictures: 0, ...more });

/** Her door: `lines` get what a test says; everything asked is in `asked`. */
function made({ history = [line('m_1', 'him', 'Hello'), line('m_2', 'novie', 'Hi.'), line('m_3', 'him', 'The blue one'), line('m_4', 'novie', 'Blue it is.')], offers = { again: true, change: true, shorten: true }, unsent } = {}) {
  const she = { history, offers, runs: [], approval: null, answer: {}, lines: [], asked: [], unlocked: true, more: {} }, waits = [];
  const ok = (v) => new Response(JSON.stringify(v), { status: 200, headers: { date: new Date(T0).toUTCString() } });
  let n = 0;
  const deps = {
    fetch: async (url, init = {}) => {
      const p = url.replace('/api/novie-tab', ''), body = init.body ? JSON.parse(init.body) : undefined;
      she.asked.push({ p, body });
      if (she.answer[p]) return she.answer[p](body);
      if (p === '/status') return ok(she.unlocked ? { unlocked: true, until: iso(T0 + 3e7), novie: she.runs.length ? 'answering' : 'awake', wakes: null, runs: she.runs, waiting: [], approval: she.approval, files: true, chat: 't_1', ...(she.runs.length ? {} : she.offers), ...she.more } : { unlocked: false });
      if (p.startsWith('/history')) return ok({ messages: she.history, older: null });
      if (p === '/chats') return ok({ now: 't_1', list: [{ chat: 't_1', began: null, last: iso(T0) }], more: false });
      if (['/send', '/again', '/change', '/shorten'].includes(p)) { let c; const s = new ReadableStream({ start(x) { c = x; } }); she.lines.push({ p, body, say: (...es) => { for (const e of es) c.enqueue(new TextEncoder().encode(`data: ${JSON.stringify(e)}\n\n`)); }, end: () => c.close(), cut: () => c.error(new Error('gone')) }); return new Response(s, { status: 200 }); }
      return refuse('not_found');
    },
    touch: async () => ({}), uuid: () => `id-${n += 1}`, tab: () => 't1', now: () => T0, later: (fn, ms) => { const w = { fn, ms, off: false }; waits.push(w); return () => { w.off = true; }; }, visible: () => true, opening: { take: () => false, still: () => false },
  };
  return { she, deps, waits, make: (NovieTab) => { const tab = new NovieTab('u1', deps, unsent ?? null); tab.subscribe(() => {}); return tab; } };
}
const fresh = () => { for (const k of Object.keys(global.localStorage)) if (k.startsWith('noevia.v2.novieTab')) global.localStorage.removeItem(k); };
const inDom = (fn) => withDom(server, {}, async (d) => { fresh(); const m = await d.ssr('/src/v2/data/novie-tab.ts'); await fn(m.NovieTab, m); });
const said = (tab) => tab.snapshot().lines.filter((l) => l.kind === 'said').map((l) => l.text);
const reply = (run, text) => ({ event: 'reply', run, result: 'completed', text, cut: false, pictures: 0 });

test('asked again: his message and her old answer go only when her door says so, and the new answer stands there', SOON, () => inDom(async (NovieTab) => {
  const m = made(), tab = m.make(NovieTab);
  await tab.open(); await tick();
  tab.type('my draft');
  const done = tab.askAgain(); await tick();
  const l = m.she.lines[0];
  assert.deepEqual([l.p, l.body], ['/again', { message_id: 'id-1', of: 'm_3', chat: 't_1' }]);
  assert.deepEqual([said(tab), tab.snapshot().redoing], [['Hello', 'Hi.', 'The blue one', 'Blue it is.'], 'again'], 'nothing changes before');
  l.say({ event: 'redone', of: 'm_3', back: [] }, { event: 'accepted', run: 'r_1' }, { event: 'text', add: 'Bl' }); await tick();
  assert.deepEqual([said(tab), tab.snapshot().live.text, tab.snapshot().live.run], [['Hello', 'Hi.', 'The blue one'], 'Bl', 'r_1']);
  m.she.history = [line('m_1', 'him', 'Hello'), line('m_2', 'novie', 'Hi.'), line('m_5', 'him', 'The blue one'), line('m_6', 'novie', 'Blue, again.')];
  l.say(reply('r_1', 'Blue, again.'), { event: 'end' }); l.end(); await done; await tick();
  assert.deepEqual([said(tab), tab.snapshot().draft, tab.snapshot().note, tab.snapshot().redoing], [['Hello', 'Hi.', 'The blue one', 'Blue, again.'], 'my draft', null, null]);
}));

test('the message he has just sent: her door is asked for its number first', SOON, () => inDom(async (NovieTab) => {
  const m = made(), tab = m.make(NovieTab);
  await tab.open(); await tick();
  tab.type('And green?'); const sent = tab.send(); await tick();
  m.she.lines[0].say({ event: 'accepted', run: 'r_1' }, reply('r_1', 'Green too.'), { event: 'end' }); m.she.lines[0].end(); await sent; await tick();
  m.she.history = [...m.she.history, line('m_5', 'him', 'And green?'), line('m_6', 'novie', 'Green too.')];
  void tab.askAgain(); await tick();
  assert.equal(m.she.lines[1].body.of, 'm_5');
  m.she.lines[1].say({ event: 'redone', of: 'm_5', back: [] }); await tick();
  assert.deepEqual(said(tab), ['Hello', 'Hi.', 'The blue one', 'Blue it is.', 'And green?']);
  // Somebody else wrote meanwhile: nothing is asked for another message than he meant.
  const o = made(), other = o.make(NovieTab);
  await other.open(); await tick();
  other.type('And green?'); const s2 = other.send(); await tick();
  o.she.lines[0].say({ event: 'accepted', run: 'r_1' }, reply('r_1', 'Yes.'), { event: 'end' }); o.she.lines[0].end(); await s2; await tick();
  o.she.history = [...o.she.history, line('m_5', 'him', 'And green?'), line('m_6', 'novie', 'Yes.'), line('m_7', 'him', 'from the phone')];
  await other.askAgain(); await tick();
  assert.equal(o.she.lines.length, 1);
  assert.equal(other.snapshot().note.code, 'moved_on');
}));

test('other words: written in their place, and the box stays his', SOON, () => inDom(async (NovieTab) => {
  const m = made(), tab = m.make(NovieTab);
  await tab.open(); await tick();
  tab.type('my draft');
  tab.startEdit();
  assert.deepEqual(tab.snapshot().edit, { of: 'm_3', text: 'The blue one', was: 'The blue one', files: false });
  tab.typeEdit('The green one');
  // A reload in the middle of it: his words are in the box.
  const kept = JSON.parse(global.localStorage.getItem('noevia.v2.novieTab.draft:t1'));
  assert.equal(kept.text, 'my draft\n\nThe green one');
  const done = tab.sendEdit(); await tick();
  assert.deepEqual([m.she.lines[0].p, m.she.lines[0].body], ['/change', { message_id: 'id-1', of: 'm_3', text: 'The green one', chat: 't_1' }]);
  assert.equal(tab.snapshot().edit.text, 'The green one', 'still there until her door has it');
  m.she.lines[0].say({ event: 'redone', of: 'm_3', back: [{ text: 'and the lime' }] }, { event: 'accepted', run: 'r_1' }); await tick();
  assert.deepEqual([said(tab).at(-1), tab.snapshot().edit, tab.snapshot().draft], ['The green one', null, 'and the lime\n\nmy draft'], 'what he had added is in the box');
  m.she.history = [line('m_1', 'him', 'Hello'), line('m_2', 'novie', 'Hi.'), line('m_5', 'him', 'The green one'), line('m_6', 'novie', 'Green.')];
  m.she.lines[0].say(reply('r_1', 'Green.'), { event: 'end' }); m.she.lines[0].end(); await done; await tick();
  assert.equal(tab.snapshot().note.code, 'added_back');
  assert.equal(JSON.parse(global.localStorage.getItem('noevia.v2.novieTab.draft:t1')).text, 'and the lime\n\nmy draft');
}));

test('refused before: the talk stands, and his new words stay where he wrote them', SOON, () => inDom(async (NovieTab) => {
  for (const code of ['busy', 'away', 'cant_redo', 'not_offered', 'too_large']) {
    const m = made(), tab = m.make(NovieTab);
    await tab.open(); await tick();
    tab.startEdit(); tab.typeEdit('The green one');
    m.she.answer['/change'] = () => refuse(code);
    await tab.sendEdit(); await tick();
    assert.deepEqual([tab.snapshot().edit.text, tab.snapshot().note.code, said(tab).length, tab.snapshot().redoing], ['The green one', code, 4, null], code);
    tab.close(); fresh();
  }
}));

test('the talk had gone back and nothing went to her: his words are in the box, in their order, under a new number', SOON, () => inDom(async (NovieTab) => {
  const m = made(), tab = m.make(NovieTab);
  await tab.open(); await tick();
  tab.type('my draft');
  const done = tab.askAgain(); await tick();
  m.she.history = m.she.history.slice(0, 2);
  m.she.lines[0].say({ event: 'redone', of: 'm_3', back: [{ text: 'and the lime' }] }, { event: 'error', code: 'away', retry_after: null, redone: true, back: [{ text: 'The blue one' }, { text: 'and the lime' }] }); m.she.lines[0].end(); await done; await tick();
  assert.deepEqual([tab.snapshot().draft, said(tab), tab.snapshot().note.code, tab.snapshot().note.cameBack], ['The blue one\n\nand the lime\n\nmy draft', ['Hello', 'Hi.'], 'away', true]);
  void tab.send(); await tick();
  assert.equal(m.she.lines[1].body.message_id, 'id-2');
}));

test('nobody knows whether it worked: the history says it, and his words are somewhere he sees them', SOON, () => inDom(async (NovieTab) => {
  // It had gone through.
  let m = made(), tab = m.make(NovieTab);
  await tab.open(); await tick();
  tab.startEdit(); tab.typeEdit('The green one');
  m.she.answer['/change'] = () => { m.she.history = [...m.she.history.slice(0, 2), line('m_5', 'him', 'The green one'), line('m_6', 'novie', 'Green.')]; throw new TypeError('Load failed'); };
  await tab.sendEdit(); await tick();
  assert.deepEqual([tab.snapshot().edit, tab.snapshot().draft, said(tab).at(-1)], [null, '', 'Green.']);
  tab.close(); fresh();
  // It had not.
  m = made(); tab = m.make(NovieTab);
  await tab.open(); await tick();
  tab.startEdit(); tab.typeEdit('The green one');
  m.she.answer['/change'] = () => refuse('unknown_outcome');
  await tab.sendEdit(); await tick();
  assert.deepEqual([tab.snapshot().edit.text, tab.snapshot().note.code], ['The green one', 'unknown_outcome']);
  tab.close(); fresh();
  // The talk had gone back, and no more: also for a message that was only asked again.
  for (const how of ['change', 'again']) {
    m = made(); tab = m.make(NovieTab);
    await tab.open(); await tick();
    m.she.answer[`/${how}`] = () => { m.she.history = m.she.history.slice(0, 2); return refuse('unknown_outcome'); };
    if (how === 'change') { tab.startEdit(); tab.typeEdit('The green one'); await tab.sendEdit(); } else await tab.askAgain();
    await tick();
    assert.deepEqual([tab.snapshot().draft, tab.snapshot().edit, said(tab)], [how === 'change' ? 'The green one' : 'The blue one', null, ['Hello', 'Hi.']], how);
    tab.close(); fresh();
  }
}));

test('no answer ever comes: after a minute it is a broken line, his words are where he wrote them, and he can go on', SOON, () => inDom(async (NovieTab) => {
  const m = made(), tab = m.make(NovieTab);
  await tab.open(); await tick();
  tab.startEdit(); tab.typeEdit('The green one');
  m.she.answer['/change'] = () => new Promise(() => {});
  const done = tab.sendEdit(); void tab.sendEdit(); await tick();
  assert.equal(m.she.asked.filter((a) => a.p === '/change').length, 1, 'pressed twice is once');
  for (const w of m.waits.filter((x) => !x.off && x.ms === 60_000)) { w.off = true; w.fn(); }
  await done; await tick();
  assert.deepEqual([tab.snapshot().redoing, tab.snapshot().edit.text, tab.snapshot().note.code], [null, 'The green one', 'lost']);
}));

test('it is no longer his last message while he writes: his words go into the box', SOON, () => inDom(async (NovieTab) => {
  const m = made(), tab = m.make(NovieTab);
  await tab.open(); await tick();
  tab.startEdit(); tab.typeEdit('The green one');
  tab.type('something else'); void tab.send(); await tick();
  assert.deepEqual([tab.snapshot().edit, tab.snapshot().draft], [null, 'The green one']);
  // And unchanged ones go nowhere.
  const o = made(), other = o.make(NovieTab);
  await other.open(); await tick();
  other.type(''); other.startEdit();
  o.she.history = [...o.she.history, line('m_5', 'him', 'from the phone'), line('m_6', 'novie', 'Seen.')];
  await other.open(); await tick();
  assert.deepEqual([other.snapshot().edit, other.snapshot().draft], [null, '']);
}));

test('offered only for his last message, and only while nothing is under way', SOON, () => inDom(async (NovieTab, { lastOfHis }) => {
  const m = made(), tab = m.make(NovieTab);
  await tab.open(); await tick();
  const s = tab.snapshot();
  assert.equal(lastOfHis(s).id, 'm_3');
  const hers = (more) => ({ ...s, lines: [...s.lines, { kind: 'said', id: 'x', who: 'novie', at: iso(T0), text: 'x', cut: false, pictures: 0, ...more }] });
  assert.equal(lastOfHis(hers({ began: true })), null, 'she has written something of her own since');
  assert.equal(lastOfHis(hers({ why: 'kept' })), null, 'she still has it');
  assert.equal(lastOfHis(hers({ why: 'model' })).id, 'm_3');
  for (const more of [{ live: {} }, { waiting: [{}] }, { more: 1 }, { card: {} }, { opening: true }, { moving: true }, { redoing: 'again' }, { told: [{ how: 'step' }] }]) assert.equal(lastOfHis({ ...s, ...more }), null, JSON.stringify(more));
  // A press that comes too late asks nothing.
  m.she.runs = ['r_9']; await tab.open(); await tick();
  await tab.askAgain(); tab.startEdit();
  assert.deepEqual([m.she.lines.length, tab.snapshot().edit], [0, null]);
}));

test('shortening: what he writes meanwhile waits in the box, nothing of the talk goes, and it is over when her door says so', SOON, () => inDom(async (NovieTab) => {
  const m = made(), tab = m.make(NovieTab);
  await tab.open(); await tick();
  const done = tab.short.go(); await tick();
  assert.deepEqual([m.she.lines[0].p, m.she.lines[0].body, tab.short.snapshot().running], ['/shorten', { chat: 't_1' }, true]);
  m.she.more = { shortening: true };
  tab.type('And the letters'); await tab.send(); await tab.askAgain();
  assert.deepEqual([m.she.lines.length, tab.snapshot().draft, tab.snapshot().note.code], [1, 'And the letters', 'shortening']);
  assert.equal(await tab.chats.go(null), false);
  assert.equal(tab.chats.snapshot().why, 'shortens');
  m.she.more = {};
  m.she.lines[0].say({ event: 'shortening' }, { event: 'alive' }, { event: 'shortened', result: 'done' }, { event: 'end' }); m.she.lines[0].end(); await done; await tick();
  assert.deepEqual([tab.short.snapshot().running, tab.short.snapshot().said, said(tab).length], [false, 'done', 4]);
  // The line breaks: she goes on, and `status` says when it is over.
  const again = tab.short.go(); await tick();
  const status = m.she.answer['/status']; m.she.answer['/status'] = () => { throw new TypeError('Load failed'); };
  m.she.lines[1].cut(); await again; await tick();
  assert.deepEqual([tab.short.snapshot().running, tab.short.snapshot().why], [true, null], 'nobody has said that it is over');
  m.she.answer['/status'] = status; m.she.more = { shortening: true }; await tab.open(); await tick();
  assert.equal(tab.short.snapshot().running, true);
  m.she.more = {}; await tab.open(); await tick();
  assert.deepEqual([tab.short.snapshot().running, tab.short.snapshot().said], [false, 'over']);
  for (const [code, why] of [['away', 'away'], ['nothing', 'nothing'], ['cant_redo', 'failed']]) {
    m.she.answer['/shorten'] = () => refuse(code);
    await tab.short.go(); await tick();
    assert.deepEqual([tab.short.snapshot().running, tab.short.snapshot().why], [false, why], code);
  }
}));

test('another device has opened another talk: nothing there is gone back or shortened, and his words stay with the one he wrote them in', SOON, () => inDom(async (NovieTab) => {
  const m = made(), tab = m.make(NovieTab);
  await tab.open(); await tick();
  tab.type('my draft'); tab.startEdit(); tab.typeEdit('The green one');
  m.she.answer['/change'] = () => refuse('other_chat'); m.she.more = { chat: 't_2' }; m.she.history = [line('m_9', 'him', 'Another talk'), line('m_10', 'novie', 'Yes.')];
  await tab.sendEdit(); await tick();
  assert.deepEqual([tab.snapshot().talk, tab.snapshot().draft, tab.snapshot().edit, tab.snapshot().moved], ['t_2', '', null, { from: 't_1', unsent: true }]);
  m.she.answer['/open-chat'] = () => { m.she.more = {}; return new Response(JSON.stringify({ chat: 't_1' })); };
  await tab.chats.go('t_1');
  assert.equal(tab.snapshot().draft, 'my draft\n\nThe green one');
}));

test('a door that offers nothing of it: no button, and nothing is asked. Locked, nothing of it stays', SOON, () => inDom(async (NovieTab) => {
  const m = made({ offers: {} }), tab = m.make(NovieTab);
  await tab.open(); await tick();
  assert.deepEqual([tab.snapshot().redo, tab.short.snapshot().can], [{ again: false, change: false }, false]);
  tab.startEdit(); await tab.short.go();
  assert.equal(tab.snapshot().edit, null);
  assert.equal(m.she.lines.length, 0);
  const o = made(), other = o.make(NovieTab);
  await other.open(); await tick();
  other.startEdit(); other.typeEdit('The green one');
  o.she.unlocked = false; await other.open(); await tick();
  assert.equal(other.short.snapshot().can, false);
  o.she.unlocked = true; await other.open(); await tick();
  assert.equal(other.snapshot().edit.text, 'The green one', 'his words are there again');
}));

test('on the page: two buttons at his last message, his words in its place, and shortening asked once', SOON, async () => {
  const m = made();
  await withDom(server, { role: 'admin', hash: '#/agents' }, async (d) => {
    fresh();
    d.w.matchMedia = (q) => ({ matches: q === '(prefers-reduced-motion: reduce)', addEventListener() {}, removeEventListener() {} });
    const { NovieChat } = await d.ssr('/src/v2/surfaces/NovieChat.tsx'), { TalksRail } = await d.ssr('/src/v2/surfaces/NovieTalks.tsx'), { setActiveTalks } = await d.ssr('/src/v2/data/novie-talks.ts');
    const tab = m.make((await d.ssr('/src/v2/data/novie-tab.ts')).NovieTab), h = d.React.createElement;
    setActiveTalks(tab.chats);
    try {
      await d.mount(h('div', null, h(TalksRail, { onNavigate: () => {} }), h(NovieChat, { tab })));
      await d.waitFor(() => d.q('[data-novie-again]'), { what: '"Ask again"' });
      const all = (s) => [...d.w.document.querySelectorAll(s)];
      assert.deepEqual([all('[data-novie-again]').length, all('[data-novie-change-last]').length], [1, 1]);
      assert.ok(d.q('[data-novie-message="m_3"] [data-novie-again]'));
      assert.match(d.q('[data-novie-again]').title, /Her answer now goes from the talk, and what she did for it stays done/);
      await d.click(d.q('[data-novie-change-last]'));
      await d.waitFor(() => d.q('[data-novie-edit-box]'), { what: 'the words in their place' });
      assert.equal(d.w.document.activeElement, d.q('[data-novie-edit-box]'));
      assert.ok(!d.q('[data-novie-him][data-line="m_3"]'));
      await d.click(d.q('[data-novie-edit-drop]'));
      assert.ok(d.q('[data-novie-him][data-line="m_3"]'));
      await d.click(d.q('[data-novie-shorten]'));
      assert.match(d.q('[data-novie-short="asks"]').textContent, /You still see all of it, and her memory stays\. It can take minutes and can’t be undone/);
      assert.equal(m.she.lines.length, 0, 'asked once');
      await d.click(d.q('[data-novie-short-no]'));
      assert.equal(d.w.document.activeElement, d.q('[data-novie-shorten]'));
      await d.click(d.q('[data-novie-shorten]')); await d.click(d.q('[data-novie-short-yes]'));
      await d.waitFor(() => d.q('[data-novie-short-line="going"]'), { what: 'that it goes on' });
      assert.equal(m.she.lines[0].p, '/shorten');
      await d.settle(50);
    } finally { setActiveTalks(null); tab.close(); }
  });
});
