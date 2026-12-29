'use strict';
// His talks with Novie (src/v2/data/novie-talks.ts, novie-tab.ts "His talks", surfaces/NovieTalks.tsx): a new one, the way back, and nothing of his lost or in the wrong one on the
// way. A made-up server with several talks; no network.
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
const line = (id, who, text, at) => ({ message: id, at: iso(at), who, text, cut: false, pictures: 0 });

const levelOf = (door) => ({ now: door.level?.[door.now] ?? 'low', list: ['off', 'low', 'high'], holds: 'talk', rereads: false });
const gate = () => { let go; const until = new Promise((r) => { go = r; }); return { until, go }; };
const sent = (door) => door.lines.map((l) => [l.body.text, l.body.chat, l.chat]);
/** Her door as the page sees it, with three talks. Several pages can look at it. */
function herDoor() {
  const talks = {
    t_now: { began: iso(T0 - 9e6), lines: [line('m_1', 'him', 'The balcony list', T0 - 9e6), line('m_2', 'novie', 'Two ferns.', T0 - 8.9e6)] },
    t_old: { began: null, lines: [line('m_8', 'him', 'Old secretword', T0 - 9e8), line('m_9', 'novie', 'Long ago.', T0 - 8.9e8)] },
  };
  return { now: 't_now', talks, at: T0, choice: 0, runs: [], waiting: [], approval: null, began: undefined, answer: {}, asked: [], can: true, n: 0, unlocked: true, lines: [] };
}
function page(door, { tab = 't1', user = 'u1', unsent = null, uploads } = {}) {
  const waits = [];
  const ok = (v) => new Response(JSON.stringify(v), { status: 200, headers: { date: new Date(door.at).toUTCString() } });
  const deps = {
    fetch: async (url, init = {}) => {
      const p = url.replace('/api/novie-tab', ''), body = init.body ? JSON.parse(init.body) : undefined;
      door.asked.push(body ? { p, body } : { p });
      const other = body?.chat && ['/send', '/choose'].includes(p) && door.checks !== false && body.chat !== door.now;
      const special = door.answer[p.split('?')[0]];
      if (special && !other) return special(body, init);
      if (p === '/status') return ok(door.unlocked ? { unlocked: true, until: iso(door.at + 3e7), novie: door.runs.length ? 'answering' : 'awake', wakes: null, runs: door.runs, waiting: door.waiting, approval: door.approval, files: true, ...(door.levels ? { choice: door.choice } : {}), ...(door.can === 'one' ? {} : { chat: door.now }), ...(door.began === undefined ? {} : { began: door.began }) } : { unlocked: false });
      if (!door.unlocked) return refuse('locked', 423);
      if (p.startsWith('/history')) return ok({ messages: door.talks[door.now].lines, older: null });
      if (p === '/seen') return ok({ mark: body.mark });
      if (door.can !== true && /chat|opening/.test(p)) return refuse('bad_request', 400);
      if (p === '/chats') return ok({ now: door.now, more: false, list: Object.entries(door.talks).map(([chat, t]) => ({ chat, began: t.began, last: t.lines.at(-1)?.at ?? t.began })).sort((a, b) => (a.last < b.last ? 1 : -1)) });
      if (p.startsWith('/opening')) { const t = door.talks[p.split('=')[1]]; return t ? ok({ words: t.lines.find((l) => l.who === 'him')?.text ?? null }) : refuse('not_found'); }
      if (p === '/new-chat') { if (door.runs.length) return refuse('busy'); if (door.talks[door.now].lines.length) { door.n += 1; door.now = `t_new${door.n}`; door.talks[door.now] = { began: iso(door.at), lines: [] }; } return ok({ chat: door.now }); }
      if (p === '/open-chat') { if (door.runs.length) return refuse('busy'); if (!door.talks[body.chat]) return refuse('not_found'); door.now = body.chat; return ok({ chat: body.chat }); }
      if (p === '/stop') return ok({ stopping: true });
      if (other) return refuse('other_chat');
      if (p === '/choices') return ok({ thinking: levelOf(door) });
      if (p === '/choose') { (door.level ??= {})[door.now] = body.thinking; door.choice += 1; return ok({ thinking: levelOf(door) }); }
      if (p === '/send') { let stream; const res = new Response(new ReadableStream({ start(c) { stream = c; } }), { status: 200 }); door.lines.push({ body, chat: door.now, say: (...events) => { for (const e of events) stream.enqueue(new TextEncoder().encode(`data: ${JSON.stringify(e)}\n\n`)); }, cut: () => stream.close() }); return res; }
      return refuse('not_found');
    },
    touch: async () => ({ id: 'k' }), uuid: (() => { let n = 0; return () => `${tab}-id-${n += 1}`; })(), tab: () => tab, now: () => door.at,
    later: (fn, ms) => { const w = { fn, ms, off: false }; waits.push(w); return () => { w.off = true; }; }, visible: () => true, opening: { take: () => false, still: () => false },
    files: { upload: uploads ?? (async (_blob, said) => `f_${new URLSearchParams(said).get('name')}`), toJpeg: async (b) => b, preview: async () => null, sha256: async () => 'x', drop: async () => {}, uuid: (() => { let n = 0; return () => `k${n += 1}`; })(), rest: async () => {} },
  };
  return { deps, waits, make: (NovieTab) => { const it = new NovieTab(user, deps, unsent); it.subscribe(() => {}); return it; } };
}
/** She answers what he has sent last, in the talk it was sent in. */
async function answers(door, text) {
  const s = door.lines.at(-1), run = `r_${door.lines.length}`, t = door.talks[s.chat];
  door.at += 5000;
  t.lines = [...t.lines, line(`m_h${door.lines.length}`, 'him', s.body.text, door.at - 4000), line(`m_n${door.lines.length}`, 'novie', text, door.at)];
  s.say({ event: 'accepted', run }, { event: 'reply', run, result: 'completed', text, cut: false, pictures: 0 }, { event: 'end' }); s.cut();
  await tick();
}
const fresh = () => { for (const k of Object.keys(global.localStorage)) if (k.startsWith('noevia.v2.novieTab')) global.localStorage.removeItem(k); };
const load = async (d) => (await d.ssr('/src/v2/data/novie-tab.ts')).NovieTab;
const inDom = (fn) => withDom(server, {}, async (d) => { fresh(); await fn(await load(d), d); });
const rows = (tab) => tab.chats.snapshot().rows;
const row = (tab, chat) => rows(tab).find((r) => r.chat === chat);
const said = (tab) => tab.snapshot().lines.filter((l) => l.kind === 'said').map((l) => l.text);
const posts = (door) => door.asked.filter((a) => /-chat$/.test(a.p)).map((a) => a.p);

test('the others are listed, called by his first words, and one press goes there and back', SOON, () => inDom(async (NovieTab) => {
  const door = herDoor(), tab = page(door).make(NovieTab);
  await tab.open(); await tick();
  assert.deepEqual([tab.chats.snapshot().can, tab.chats.snapshot().now, rows(tab).map((r) => r.chat)], [true, 't_now', ['t_old']]);
  assert.equal(row(tab, 't_old').words, undefined, 'nothing is looked up before the row is in sight');
  tab.chats.name(['t_old']); await tick();
  tab.chats.name(['t_old']); await tick();
  assert.equal(row(tab, 't_old').words, 'Old secretword');
  assert.equal(door.asked.filter((a) => a.p.startsWith('/opening')).length, 1, 'once');
  assert.equal(await tab.chats.go('t_old'), true);
  assert.deepEqual([tab.snapshot().talk, said(tab), tab.snapshot().opening, tab.snapshot().moved], ['t_old', ['Old secretword', 'Long ago.'], false, null]);
  assert.equal(await tab.chats.go(null), true);
  assert.deepEqual([tab.snapshot().talk, said(tab), rows(tab).map((r) => r.chat)], ['t_new1', [], ['t_now', 't_old']]);
  // An empty one is new already.
  assert.equal(await tab.chats.go(null), false);
  assert.deepEqual([tab.chats.snapshot().why, tab.snapshot().talk], ['same', 't_new1']);
  assert.equal(await tab.chats.go('t_gone'), false);
  assert.equal(tab.chats.snapshot().why, 'gone');
}));

test('a draft belongs to its talk, there and back, over a reload, and in a tab that takes over', SOON, () => inDom(async (NovieTab) => {
  const door = herDoor(), one = page(door), tab = one.make(NovieTab);
  await tab.open(); await tick();
  tab.type('for the balcony');
  await tab.chats.go('t_old');
  assert.equal(tab.snapshot().draft, '');
  assert.equal(row(tab, 't_now').draft, true);
  tab.type('for long ago');
  await tab.chats.go('t_now');
  assert.deepEqual([tab.snapshot().draft, row(tab, 't_old').draft], ['for the balcony', true]);
  // The same tab, loaded again; another device has opened the old one meanwhile.
  door.now = 't_old';
  const again = page(door).make(NovieTab);
  await again.open(); await tick();
  assert.deepEqual([again.snapshot().talk, again.snapshot().draft], ['t_old', 'for long ago']);
  await again.chats.go('t_now');
  assert.equal(again.snapshot().draft, 'for the balcony');
  // The browser threw the tab away: a new one takes over what it left, each to its talk.
  const next = page(door, { tab: 't2' }).make(NovieTab);
  await next.open(); await tick();
  await next.chats.go('t_old');
  assert.equal(next.snapshot().draft, 'for long ago');
  await next.chats.go('t_now');
  assert.equal(next.snapshot().draft, 'for the balcony');
  // Nothing in the boxes: nothing is written down.
  next.type(''); await next.chats.go('t_old'); next.type('');
  assert.equal(global.localStorage.getItem('noevia.v2.novieTab.draft:t2'), null);
}));

test('an older draft without a talk stays in the box of the open one; one a day old goes, the others stay', SOON, () => inDom(async (NovieTab) => {
  const door = herDoor(), put = (v) => global.localStorage.setItem('noevia.v2.novieTab.draft:t1', JSON.stringify({ user: 'u1', ...v }));
  put({ text: 'from before', at: door.at });
  let tab = page(door).make(NovieTab);
  await tab.open(); await tick();
  assert.equal(tab.snapshot().draft, 'from before');
  put({ text: 'too old', at: door.at - 9e7, talk: 't_now', others: [{ talk: 't_old', text: 'still good', at: door.at }, { talk: 5, text: 'bad', at: door.at }] });
  tab = page(door).make(NovieTab);
  await tab.open(); await tick();
  assert.equal(tab.snapshot().draft, '');
  await tab.chats.go('t_old');
  assert.equal(tab.snapshot().draft, 'still good');
}));

test('while she answers, a message waits or she asks something, nothing changes and nothing is lost', SOON, () => inDom(async (NovieTab) => {
  const door = herDoor(), tab = page(door).make(NovieTab);
  await tab.open(); await tick();
  tab.type('first'); const a = tab.send(); await tick();
  door.lines[0].say({ event: 'accepted', run: 'r_1' }); door.runs = ['r_1']; await tick();
  tab.type('second'); const b = tab.send(); await tick();
  door.lines[1].say({ event: 'accepted', run: 'r_2' }); door.runs = ['r_1', 'r_2']; await tick();
  tab.type('a third, not sent');
  for (const to of [null, 't_old']) {
    assert.equal(await tab.chats.go(to), false);
    assert.equal(tab.chats.snapshot().why, 'answers');
  }
  door.lines[0].say({ event: 'approval', run: 'r_1', request: 'a_1', generation: 1, command: 'ls', reason: '', choices: ['once', 'deny'], expires: iso(door.at + 3e5) }); await tick();
  assert.equal(await tab.chats.go(null), false);
  assert.equal(tab.chats.snapshot().why, 'asks');
  assert.deepEqual(posts(door), [], 'her door is not even asked, and nothing is stopped');
  assert.ok(!door.asked.some((x) => x.p === '/stop'));
  const s = tab.snapshot();
  assert.deepEqual([s.talk, s.live.run, s.waiting.map((w) => w.text), s.draft, s.card.request], ['t_now', 'r_1', ['second'], 'a third, not sent', 'a_1']);
  // Speaking: what he says is meant for this talk.
  door.lines[0].cut(); door.lines[1].cut(); void a; void b; tab.close();
  const door2 = herDoor(), other = page(door2).make(NovieTab);
  await other.open(); await tick();
  other.speaks(true);
  assert.equal(await other.chats.go(null), false);
  assert.equal(other.chats.snapshot().why, 'speaks');
  other.speaks(false);
  assert.equal(await other.chats.go(null), true);
}));

test('her door says no: she is at something this page did not know of', SOON, () => inDom(async (NovieTab) => {
  const door = herDoor(), tab = page(door).make(NovieTab);
  await tab.open(); await tick();
  tab.type('mine'); door.runs = ['r_9'];
  assert.equal(await tab.chats.go(null), false);
  assert.deepEqual([tab.chats.snapshot().why, tab.snapshot().talk, tab.snapshot().draft, tab.snapshot().live.run], ['answers', 't_now', 'mine', 'r_9'], 'and the page has looked: there is her answer');
}));

test('the line broke on the way: the page shows the talk that is really open', SOON, () => inDom(async (NovieTab) => {
  const door = herDoor(), tab = page(door).make(NovieTab);
  await tab.open(); await tick();
  tab.type('stays here');
  door.answer['/open-chat'] = (b) => { door.now = b.chat; throw new TypeError('Load failed'); };
  assert.equal(await tab.chats.go('t_old'), true, 'it had arrived');
  assert.deepEqual([tab.snapshot().talk, tab.snapshot().draft, tab.snapshot().moved], ['t_old', '', null]);
  door.answer['/open-chat'] = () => { throw new TypeError('Load failed'); };
  assert.equal(await tab.chats.go('t_now'), false);
  assert.deepEqual([tab.chats.snapshot().why, tab.snapshot().talk], ['failed', 't_old']);
}));

test('a message that may not have arrived keeps its number in its talk, and lends it to no other', SOON, () => inDom(async (NovieTab) => {
  const door = herDoor(), tab = page(door).make(NovieTab);
  await tab.open(); await tick();
  door.answer['/send'] = () => refuse('away', 503);
  tab.type('Hello'); await tab.send(); await tick();
  assert.equal(tab.snapshot().draft, 'Hello');
  await tab.chats.go(null);
  tab.type('Hello'); await tab.send(); await tick();
  await tab.chats.go('t_now');
  await tab.send(); await tick();
  assert.deepEqual(door.asked.filter((x) => x.p === '/send').map((x) => x.body.message_id), ['t1-id-1', 't1-id-2', 't1-id-1']);
}));

test('files not yet sent stay with their talk, also after a reload; one on its way goes on when he is back', SOON, () => inDom(async (NovieTab) => {
  const door = herDoor(); let hold = true; const begun = [];
  const uploads = (_b, s, _p, stop) => { const name = new URLSearchParams(s).get('name'); begun.push(name); return name === 'slow.txt' && hold ? new Promise((_, no) => { stop.addEventListener('abort', () => no(Object.assign(new Error('gone'), { code: 'lost' }))); }) : Promise.resolve(`f_${name}`); };
  const tab = page(door, { uploads }).make(NovieTab);
  await tab.open(); await tick();
  tab.files.add([new File(['a'], 'a.txt'), new File(['b'], 'slow.txt')]); await tick();
  const names = (t) => t.snapshot().files.map((f) => `${f.name} ${f.id ? 'there' : 'going'}`);
  assert.deepEqual(names(tab), ['a.txt there', 'slow.txt going']);
  await tab.chats.go('t_old');
  assert.deepEqual([names(tab), row(tab, 't_now').draft], [[], true]);
  tab.files.add([new File(['c'], 'c.txt')]); await tick();
  hold = false;
  await tab.chats.go('t_now'); await tick();
  assert.deepEqual(names(tab), ['a.txt there', 'slow.txt there']);
  assert.deepEqual(begun, ['a.txt', 'slow.txt', 'c.txt', 'slow.txt']);
  const again = page(door).make(NovieTab);
  await again.open(); await tick();
  assert.deepEqual(names(again), ['a.txt there', 'slow.txt there']);
  await again.chats.go('t_old');
  assert.deepEqual(names(again), ['c.txt there']);
}));

const PLAN = { made: 'a_0000000001', name: 'plan.md', type: 'text/markdown', size: 6 };
test('a file of an answer he stopped before a word stands in its own talk only, also when he said the same in both, and is there again when he is back', SOON, () => inDom(async (NovieTab) => {
  const door = herDoor(), tab = page(door).make(NovieTab);
  const cards = () => tab.snapshot().lines.filter((l) => l.made).map((l) => l.made[0].name);
  await tab.open(); await tick();
  tab.type('Make me a plan'); const gone = tab.send(); await tick();
  door.at += 5000;
  door.talks.t_now.lines.push(line('m_h', 'him', 'Make me a plan', door.at - 4000)); // the history has no message for the stopped answer
  door.talks.t_old.lines.push(line('m_same', 'him', 'Make me a plan', door.at - 3000));
  door.lines[0].say({ event: 'accepted', run: 'r_1' }, { event: 'reply', run: 'r_1', result: 'stopped', code: null, text: '', cut: false, pictures: 0, made: [PLAN] }, { event: 'end' }); door.lines[0].cut();
  await gone; await tick(); await tab.look(); await tick();
  assert.deepEqual(cards(), ['plan.md']);
  await tab.chats.go('t_old'); await tick();
  assert.ok(said(tab).includes('Make me a plan'));
  assert.deepEqual(cards(), [], 'it is not of this talk');
  await tab.chats.go('t_now'); await tick();
  assert.deepEqual(cards(), ['plan.md']);
}));

test('an open file closes with its talk, whoever opens the other one, and nothing of it stays; one he is saving still arrives', SOON, () => inDom(async (NovieTab) => {
  const door = herDoor(), tab = page(door).make(NovieTab), saved = [], asked = [];
  tab.made.deps.save = (bytes, name) => saved.push([name, Buffer.from(bytes).toString()]);
  let hold = null;
  door.answer['/made'] = async (_b, init) => { asked.push(init.signal); await hold?.until; return new Response('# Plan', { status: 200, headers: { 'content-type': 'text/plain; charset=utf-8' } }); };
  await tab.open(); await tick();
  await tab.made.look(PLAN);
  assert.equal(tab.made.snapshot().open.how, 'here');
  await tab.chats.go('t_old');
  assert.equal(tab.made.snapshot().open, null, 'he went on');
  await tab.made.look(PLAN);
  assert.equal(tab.made.snapshot().open.how, 'here');
  door.now = 't_now'; await tab.look(); await tick();
  assert.deepEqual([tab.snapshot().talk, tab.made.snapshot().open], ['t_now', null], 'another device did');
  // Still on its way: the open one is dropped, the one he saves is not.
  hold = gate();
  const looks = tab.made.look(PLAN), saves = tab.made.save({ ...PLAN, made: 'a_0000000002', name: 'seeds.md' }); await tick();
  await tab.chats.go('t_old');
  hold.go(); await looks; await saves; await tick();
  assert.deepEqual([asked.slice(-2).map((s) => s.aborted), tab.made.snapshot().open, saved], [[true, false], null, [['seeds.md', '# Plan']]]);
}));

test('something that comes into another talk is new there, until he has seen it', SOON, () => inDom(async (NovieTab) => {
  const door = herDoor(), tab = page(door).make(NovieTab);
  await tab.open(); await tick();
  tab.type('And the basil?'); const sent = tab.send(); await tick(); await answers(door, 'Sunny side.'); await sent; await tick();
  await tab.chats.go('t_old');
  assert.deepEqual(rows(tab).map((r) => [r.chat, r.news]), [['t_now', false]], 'he had seen all of it');
  door.at += 1000; // a moment after he left
  door.talks.t_now.lines.push(line('m_late', 'novie', 'I had it after all.', door.at));
  await tab.chats.look();
  assert.equal(row(tab, 't_now').news, true);
  // Also after a reload, and gone once he was there.
  const again = page(door).make(NovieTab);
  await again.open(); await tick();
  assert.equal(row(again, 't_now').news, true);
  await again.chats.go('t_now');
  assert.ok(said(again).includes('I had it after all.'));
  await again.chats.go('t_old');
  assert.equal(row(again, 't_now').news, false);
  // One this browser has never had open says nothing of itself: nobody knows here whether he has seen it.
  door.talks.t_else = { began: iso(door.at), lines: [line('m_e', 'novie', 'x', door.at)] };
  await again.chats.look();
  assert.equal(row(again, 't_else').news, false);
}));

test('what she wrote first and he has not seen stays new in the talk he leaves', SOON, () => inDom(async (NovieTab) => {
  const door = herDoor(), tab = page(door).make(NovieTab);
  door.talks.t_now.lines.push({ ...line('m_b', 'novie', 'By the way', door.at - 5000), began: true });
  door.began = { message: 'm_b', at: iso(door.at - 5000), mark: String(door.at - 5000), seen: false };
  await tab.open(); await tick();
  assert.deepEqual(tab.snapshot().unread, ['m_b']);
  door.answer['/open-chat'] = (b) => { door.now = b.chat; door.began = null; return new Response(JSON.stringify({ chat: b.chat })); };
  await tab.chats.go('t_old');
  assert.equal(row(tab, 't_now').news, true);
  assert.deepEqual(tab.snapshot().unread, []);
}));

test('another device opens another talk: the page goes along, says so, and his words stay where he wrote them', SOON, () => inDom(async (NovieTab) => {
  const door = herDoor(), tab = page(door).make(NovieTab);
  await tab.open(); await tick();
  tab.type('half a sentence');
  door.now = 't_old';
  tab.speaks(true); await tab.look();
  assert.equal(tab.snapshot().talk, 't_now', 'not while he speaks');
  tab.speaks(false); await tab.open(); await tick();
  assert.deepEqual([tab.snapshot().talk, tab.snapshot().draft, tab.snapshot().moved, said(tab)[0]], ['t_old', '', { from: 't_now', unsent: true }, 'Old secretword']);
  assert.equal(row(tab, 't_now').draft, true);
  tab.type('x');
  assert.equal(tab.snapshot().moved, null);
}));

test('a send that waits takes the words of the press, in the talk of the press, or none', SOON, () => inDom(async (NovieTab) => {
  // The level is on its way, and he goes to a talk where a draft stands.
  const door = herDoor(); door.levels = true;
  const tab = page(door).make(NovieTab);
  await tab.open(); await tick();
  await tab.chats.go('t_old'); tab.type('half a thought'); await tab.chats.go('t_now'); await tick();
  let g = gate(); door.answer['/choose'] = async () => { await g.until; door.choice += 1; return new Response(JSON.stringify({ thinking: levelOf(door) })); };
  let choosing = tab.level.choose('high'); tab.type('meant for the balcony'); let pressed = tab.send(); await tick();
  await tab.chats.go('t_old'); await tick(); g.go(); await choosing; await pressed; await tick();
  assert.deepEqual([sent(door), tab.snapshot().draft], [[], 'half a thought']);
  await tab.chats.go('t_now');
  assert.equal(tab.snapshot().draft, 'meant for the balcony');
  // The same, and the other draft begins with the same words: it stays as it is, and nothing is asked.
  await tab.chats.go('t_old'); tab.type('meant for the balcony, or not'); await tab.chats.go('t_now'); await tick();
  g = gate(); choosing = tab.level.choose('low'); pressed = tab.send(); await tick();
  await tab.chats.go('t_old'); await tick(); g.go(); await choosing; await pressed; await tick();
  assert.deepEqual([door.asked.some((a) => a.p === '/send'), tab.snapshot().draft, tab.snapshot().note], [false, 'meant for the balcony, or not', null]);
  await tab.chats.go('t_now');
  // He writes on meanwhile: what he pressed goes, the rest stays.
  g = gate(); choosing = tab.level.choose('off'); tab.type('Water the ferns'); pressed = tab.send(); await tick();
  tab.type('Water the ferns and do not'); g.go(); await choosing; await tick();
  assert.deepEqual([sent(door), tab.snapshot().draft], [[['Water the ferns', 't_now', 't_now']], ' and do not']);
  await answers(door, 'Done.'); await pressed; await tick();
  // Other words by then: none go.
  g = gate(); choosing = tab.level.choose('high'); tab.type('Water the ferns'); pressed = tab.send(); await tick();
  tab.type('Leave them'); g.go(); await choosing; await pressed; await tick();
  assert.deepEqual([sent(door).length, tab.snapshot().draft, tab.snapshot().note.code], [1, 'Leave them', 'typed_on']);
}));

test('Send pressed twice while it waits is one message, and nothing untrue is said about it', SOON, () => inDom(async (NovieTab) => {
  const door = herDoor(); door.levels = true;
  const tab = page(door).make(NovieTab);
  await tab.open(); await tick();
  const g = gate(); door.answer['/choose'] = async () => { await g.until; door.choice += 1; return new Response(JSON.stringify({ thinking: levelOf(door) })); };
  const choosing = tab.level.choose('high'); tab.type('Water the ferns');
  const one = tab.send(), two = tab.send(); await tick();
  assert.equal(tab.snapshot().holding, true, 'the page says that his press is taken');
  g.go(); await choosing; await two; await tick();
  assert.deepEqual([sent(door).map((s) => s[0]), tab.snapshot().draft, tab.snapshot().note, tab.snapshot().holding], [['Water the ferns'], '', null, false]);
  // Once it is out, the next press is another message, also while she answers.
  door.lines[0].say({ event: 'accepted', run: 'r_1' }); await tick();
  tab.type('And the lime'); const three = tab.send(); await tick();
  assert.deepEqual(sent(door).map((s) => s[0]), ['Water the ferns', 'And the lime']);
  // After a broken answer, too.
  const other = herDoor(), it = page(other).make(NovieTab);
  await it.open(); await tick();
  it.type('one'); const s = it.send(); await tick();
  other.lines[0].say({ event: 'accepted', run: 'r_1' }); other.runs = ['r_1']; await tick();
  other.answer['/status'] = () => { throw new TypeError('Load failed'); }; other.lines[0].cut(); await s; await tick();
  delete other.answer['/status']; other.runs = [];
  it.type('two'); void it.send(); void it.send(); await tick();
  assert.deepEqual([sent(other).map((x) => x[0]), it.snapshot().note], [['one', 'two'], null]);
  void one; void three;
}));

test('a broken answer, and another device opens another talk while the page finds out: nothing of that one goes out', SOON, () => inDom(async (NovieTab) => {
  const door = herDoor(), tab = page(door).make(NovieTab);
  await tab.open(); await tick();
  await tab.chats.go('t_old'); tab.type('half a thought'); await tab.chats.go('t_now'); await tick();
  tab.type('one'); const s = tab.send(); await tick();
  door.lines[0].say({ event: 'accepted', run: 'r_1' }); door.runs = ['r_1']; await tick();
  door.answer['/status'] = () => { throw new TypeError('Load failed'); }; door.lines[0].cut(); await s; await tick();
  assert.equal(tab.snapshot().live.lost, true);
  tab.type('two'); delete door.answer['/status']; door.runs = []; door.now = 't_old';
  await tab.send(); await tick();
  assert.deepEqual([sent(door).length, tab.snapshot().talk, tab.snapshot().draft], [1, 't_old', 'half a thought']);
  assert.equal(row(tab, 't_now').draft, true);
}));

test('two devices: what he sends goes into the talk he sees or nowhere, and he is told where it stands', SOON, () => inDom(async (NovieTab) => {
  const door = herDoor(), here = page(door).make(NovieTab), phone = page(door, { tab: 't2' }).make(NovieTab);
  await here.open(); await phone.open(); await tick();
  await phone.chats.go('t_old');
  here.type('For the balcony: water the ferns'); await here.send(); await tick();
  assert.deepEqual([sent(door), here.snapshot().talk, here.snapshot().draft, here.snapshot().moved], [[], 't_old', '', { from: 't_now', unsent: true }]);
  assert.equal(here.chats.wordsOf('t_old'), 'Old secretword', 'the page can say which one is open');
  // Back there, his words are in the box, and go out under their number.
  await here.chats.go('t_now');
  assert.deepEqual([here.snapshot().draft, here.snapshot().moved], ['For the balcony: water the ferns', null]);
  void here.send(); await tick();
  assert.deepEqual(sent(door), [['For the balcony: water the ferns', 't_now', 't_now']]);
  assert.equal(new Set(door.asked.filter((a) => a.p === '/send').map((a) => a.body.message_id)).size, 1);
}));

test('an older door, and his message went into the talk another device had just opened: said only when that talk shows it', SOON, () => inDom(async (NovieTab) => {
  const go = async (late) => {
    const door = herDoor(); door.checks = false;
    const tab = page(door).make(NovieTab);
    await tab.open(); await tick();
    if (!late) door.now = 't_old'; // in the very moment between the look and the message
    tab.type('Water the ferns'); const s = tab.send(); await tick();
    await answers(door, 'Done, both of them.'); await s; await tick();
    if (late) { door.at += 60_000; door.now = 't_old'; await late(door); }
    await tab.open(); await tick();
    const { talk, moved } = tab.snapshot();
    tab.close(); fresh();
    return [talk, moved?.went === true];
  };
  assert.deepEqual(await go(), ['t_old', true]);
  // It went into the talk he saw, and another device opened this one afterwards.
  assert.deepEqual(await go(() => {}), ['t_old', false]);
  // The same words were said there too, later, or with another answer: that is no proof.
  assert.deepEqual(await go((door) => { door.talks.t_old.lines.push(line('m_x', 'him', 'Water the ferns', door.at), line('m_y', 'novie', 'Done, both of them.', door.at)); }), ['t_old', false]);
  assert.deepEqual(await go((door) => { door.talks.t_old.lines.push(line('m_x', 'him', 'Water the ferns', door.at - 62_000), line('m_y', 'novie', 'Which ones?', door.at - 61_000)); }), ['t_old', false]);
}));

test('a request that never answers: Send is his again after a few seconds, his words are in the box, and the page goes on', SOON, () => inDom(async (NovieTab) => {
  const door = herDoor(), pg = page(door), tab = pg.make(NovieTab), never = () => new Promise(() => {});
  /** The time is up for whatever waits so long. */
  const pass = async (ms) => { const due = pg.waits.filter((w) => !w.off && w.ms === ms); assert.ok(due.length, `nothing waits ${ms} ms`); for (const w of due) { w.off = true; void w.fn(); } await tick(); };
  await tab.open(); await tick();
  tab.type('one'); const s = tab.send(); await tick();
  door.lines[0].say({ event: 'accepted', run: 'r_1' }); door.runs = ['r_1']; await tick();
  door.answer['/status'] = () => { throw new TypeError('Load failed'); }; door.lines[0].cut(); await s; await tick();
  assert.equal(tab.snapshot().live.lost, true);
  door.answer['/status'] = never;
  tab.type('two'); const two = tab.send(); await tick();
  assert.equal(tab.snapshot().holding, true);
  await pass(5000); await two;
  assert.deepEqual([tab.snapshot().holding, tab.snapshot().draft, tab.snapshot().note.code, sent(door).length], [false, 'two', 'finding', 1]);
  // Pressed again on a slow line, he waits for the same look; begun anew each time it would never end.
  const looks = () => door.asked.filter((a) => a.p === '/status').length, before = looks();
  const three = tab.send(); await tick();
  assert.equal(looks(), before, 'the look under way is joined');
  await pass(5000); await three;
  // The question itself ends as well, and the page asks again.
  await pass(45_000);
  delete door.answer['/status']; door.runs = [];
  void tab.send(); await tick();
  assert.deepEqual(sent(door).map((x) => x[0]), ['one', 'two']);
  // The message itself gets no answer: the page finds out what became of it, and what he writes next is not stuck behind it.
  await answers(door, 'Yes.'); await tick();
  door.answer['/send'] = never;
  tab.type('three'); void tab.send(); await tick();
  await pass(60_000);
  assert.deepEqual([tab.snapshot().draft, tab.snapshot().note.code, tab.snapshot().live], ['three', 'lost', null]);
  // It may have arrived all the same: the same words go out under the same number, other words under a new one.
  const numbers = () => door.asked.filter((a) => a.p === '/send').map((a) => a.body.message_id);
  door.answer['/send'] = () => refuse('away', 503);
  await tab.send(); await tick();
  assert.equal(numbers().at(-1), numbers().at(-2), 'the same');
  tab.type('three, changed'); await tab.send(); await tick();
  assert.notEqual(numbers().at(-1), numbers().at(-2), 'another message');
}));

test('a message is refused and the reason never comes: that is a broken line, and nothing stays stuck', SOON, () => inDom(async (NovieTab) => {
  const door = herDoor(), pg = page(door), tab = pg.make(NovieTab);
  await tab.open(); await tick();
  door.answer['/send'] = () => new Response(new ReadableStream({ start() {} }), { status: 503 });
  tab.type('one'); void tab.send(); await tick();
  const due = pg.waits.filter((w) => !w.off && w.ms === 45_000); assert.ok(due.length, 'it has a limit');
  for (const w of due) { w.off = true; void w.fn(); }
  await tick();
  assert.deepEqual([tab.snapshot().draft, tab.snapshot().note.code, tab.snapshot().live], ['one', 'lost', null]);
}));

test('she thinks for minutes before her first word: her door keeps saying that it is there, and that is no broken line', SOON, () => inDom(async (NovieTab) => {
  const door = herDoor(), pg = page(door), tab = pg.make(NovieTab), quiet = () => pg.waits.filter((w) => !w.off && w.ms === 60_000);
  await tab.open(); await tick();
  tab.type('a hard one'); const s = tab.send(); await tick();
  const [first, ...more] = quiet();
  assert.equal(more.length, 0, 'from here on only the silence counts, not the wait for a first word');
  door.lines[0].say({ event: 'accepted', run: 'r_1' }); await tick();
  assert.equal(first.off, true);
  for (let i = 0; i < 20; i += 1) { const [was] = quiet(); door.at += 15_000; door.lines[0].say({ event: 'alive' }); await tick(2); assert.equal(was.off, true, `after ${i} signs of life the count begins anew`); assert.equal(quiet().length, 1); }
  assert.deepEqual([tab.snapshot().live.run, tab.snapshot().live.lost, tab.snapshot().draft], ['r_1', false, '']);
  await answers(door, 'There it is.'); await s; await tick();
  assert.equal(said(tab).at(-1), 'There it is.');
}));

test('a slow line: a file on its way has no limit of ours, and an answer that has begun may take its time', SOON, () => inDom(async (NovieTab) => {
  const door = herDoor(), pg = page(door, { uploads: () => new Promise(() => {}) }), tab = pg.make(NovieTab);
  await tab.open(); await tick();
  const before = pg.waits.filter((w) => !w.off).length;
  tab.addFiles([new File(['a'], 'big.mov')]); await tick();
  assert.equal(tab.snapshot().files[0].why, null);
  assert.equal(pg.waits.filter((w) => !w.off).length, before, 'nothing counts against it');
  // The history begins to come, and takes a minute.
  const g = gate();
  door.answer['/history'] = () => { const all = JSON.stringify({ messages: door.talks.t_now.lines, older: null }); return new Response(new ReadableStream({ async start(c) { c.enqueue(new TextEncoder().encode(all.slice(0, 20))); await g.until; c.enqueue(new TextEncoder().encode(all.slice(20))); c.close(); } }), { status: 200 }); };
  const open = tab.open(); await tick();
  assert.deepEqual(pg.waits.filter((w) => !w.off && w.ms <= 60_000).map((w) => w.ms), [], 'the short limits are over');
  g.go(); await open; await tick();
  assert.deepEqual(said(tab), ['The balcony list', 'Two ferns.']);
}));

test('"Your last message went into this talk" is about his last one, and his words do not stay in memory after a lock', SOON, () => inDom(async (NovieTab) => {
  const start = async () => {
    const door = herDoor(); door.checks = false;
    const tab = page(door).make(NovieTab);
    await tab.open(); await tick();
    door.now = 't_old'; tab.type('Water the MARKERferns'); const s = tab.send(); await tick();
    await answers(door, 'Done, both of them.'); await s; await tick();
    return { door, tab };
  };
  // A later one was refused: that one went nowhere.
  const { door, tab } = await start();
  door.answer['/send'] = () => refuse('too_many', 429);
  tab.type('And the lime'); await tab.send(); await tick();
  await tab.open(); await tick();
  assert.deepEqual([tab.snapshot().talk, tab.snapshot().moved?.went], ['t_old', undefined]);
  tab.close(); fresh();
  const { inspect } = require('node:util');
  for (const how of ['lock', 'close']) {
    const it = await start();
    if (how === 'lock') { it.door.unlocked = false; await it.tab.open(); await tick(); assert.equal(it.tab.snapshot().at, 'locked'); } else it.tab.close();
    assert.doesNotMatch(inspect(it.tab, { depth: 6 }), /MARKERferns/, how);
    it.tab.close(); fresh();
  }
}));

test('while a talk is on its way nothing is typed, sent or said into the one he leaves', SOON, () => inDom(async (NovieTab) => {
  const door = herDoor(), tab = page(door).make(NovieTab);
  await tab.open(); await tick();
  tab.type('mine');
  let g = gate();
  door.answer['/new-chat'] = async () => { await g.until; door.now = 't_new'; door.talks.t_new = { began: iso(door.at), lines: [] }; return new Response(JSON.stringify({ chat: 't_new' })); };
  const going = tab.chats.go(null); await tick();
  assert.equal(tab.snapshot().moving, true, 'the page says so');
  tab.type('first words of the new one'); await tab.send(); await tab.tellNow();
  assert.deepEqual([tab.snapshot().draft, door.lines.length], ['mine', 0]);
  tab.addFiles([new File(['a'], 'dropped.txt')]); await tick();
  assert.deepEqual([tab.snapshot().files, tab.snapshot().leftOut], [[], true], 'nor a file dropped there, and it is said');
  g.go(); await going; await tick();
  assert.deepEqual([tab.snapshot().moving, tab.snapshot().draft], [false, '']);
  assert.equal(tab.snapshot().leftOut, true, 'he can still read it');
  tab.addFiles([new File(['a'], 'later.txt')]); await tick();
  assert.equal(tab.snapshot().leftOut, false);
  assert.deepEqual(tab.snapshot().files.map((f) => f.name), ['later.txt'], 'afterwards it goes into the new one');
  tab.files.remove(tab.snapshot().files[0].key);
  tab.type('first words of the new one');
  await tab.chats.go('t_now');
  assert.equal(tab.snapshot().draft, 'mine');
  // The microphone was quicker than the door.
  g = gate(); door.answer['/chats'] = async () => { await g.until; return refuse('lost', 503); };
  const again = tab.chats.go('t_old'); await tick(); tab.speaks(true); g.go();
  assert.equal(await again, false);
  assert.deepEqual([tab.chats.snapshot().why, tab.snapshot().talk, tab.snapshot().moving], ['speaks', 't_now', false]);
}));

test('a level belongs to its talk, also while it is on its way, and with two devices', SOON, () => inDom(async (NovieTab) => {
  const door = herDoor(); door.levels = true;
  const tab = page(door).make(NovieTab);
  await tab.open(); await tick();
  let g = gate();
  const slow = () => async (b) => { (door.level ??= {})[door.now] = b.thinking; door.choice += 1; const said = JSON.stringify({ thinking: levelOf(door) }); await g.until; return new Response(said); };
  door.answer['/choose'] = slow();
  let choosing = tab.level.choose('high'); await tick();
  await tab.chats.go('t_old'); await tick(); g.go(); await choosing; await tick();
  assert.equal(tab.level.snapshot().set.now, 'low', 'what her door says of this talk');
  // Another device chooses in the same moment.
  g = gate(); door.answer['/choose'] = slow();
  choosing = tab.level.choose('high'); await tick();
  door.level.t_old = 'off'; door.choice += 1; await tab.open(); await tick(); g.go(); await choosing; await tick();
  assert.equal(tab.level.snapshot().set.now, 'off');
  // Another device has opened another talk: nothing is chosen there.
  delete door.answer['/choose']; door.now = 't_now'; door.level.t_now = 'low';
  await tab.level.choose('high'); await tick();
  assert.deepEqual([door.level.t_now, tab.snapshot().talk, tab.level.snapshot().set.now], ['low', 't_now', 'low']);
}));

test('a name that did not come is asked for again with the next list', SOON, () => inDom(async (NovieTab) => {
  const door = herDoor(), tab = page(door).make(NovieTab);
  await tab.open(); await tick();
  door.answer['/opening'] = () => { throw new TypeError('Load failed'); };
  tab.chats.name(['t_old']); await tick();
  assert.equal(row(tab, 't_old').words, undefined);
  delete door.answer['/opening']; await tab.chats.look(); await tick();
  assert.equal(row(tab, 't_old').words, 'Old secretword');
}));

test('drafts that have no room together: the short ones are still written down', SOON, () => inDom(async (NovieTab) => {
  const door = herDoor(), tab = page(door).make(NovieTab);
  await tab.open(); await tick();
  tab.type('short one'); await tab.chats.go('t_old'); door.at += 1000;
  tab.type('x'.repeat(400_001));
  const kept = JSON.parse(global.localStorage.getItem('noevia.v2.novieTab.draft:t1'));
  assert.deepEqual([kept.text, kept.others.map((o) => o.text)], ['', ['short one']]);
}));

test('locked: no name, no line and no list stays; his words do. In the browser are ids and times only', SOON, () => inDom(async (NovieTab) => {
  const door = herDoor(), tab = page(door).make(NovieTab);
  await tab.open(); await tick();
  tab.chats.name(['t_old']); await tick();
  await tab.chats.go('t_old'); tab.type('mine'); await tab.chats.go('t_now');
  const kept = Object.keys(global.localStorage).map((k) => `${k} ${global.localStorage.getItem(k)}`).join('\n');
  assert.doesNotMatch(kept, /secretword|Long ago|ferns/);
  assert.match(kept, /novieTab\.seen/);
  door.unlocked = false; await tab.open();
  assert.equal(tab.snapshot().at, 'locked');
  assert.deepEqual([tab.chats.snapshot().can, rows(tab)], [false, []]);
  const { inspect } = require('node:util');
  assert.doesNotMatch(inspect(tab, { depth: 8 }), /secretword|Long ago|ferns/);
  door.unlocked = true; await tab.open(); await tick();
  await tab.chats.go('t_old');
  assert.equal(tab.snapshot().draft, 'mine');
  // A sign-out takes all of it.
  tab.close();
  const { clearNovieHints } = await server.ssrLoadModule('/src/shared/novie-hints.ts');
  clearNovieHints();
  assert.deepEqual(Object.keys(global.localStorage).filter((k) => k.startsWith('noevia.v2.novieTab')), []);
}));

test('an older door: no list, and it is not asked about one when it names no talk', SOON, () => inDom(async (NovieTab) => {
  const door = herDoor(); door.can = false;
  const tab = page(door).make(NovieTab);
  await tab.open(); await tick();
  assert.equal(tab.chats.snapshot().can, false);
  door.can = 'one'; door.asked = [];
  const older = page(door, { tab: 't3' }).make(NovieTab);
  await older.open(); await tick();
  assert.equal(older.chats.snapshot().can, false);
  assert.ok(!door.asked.some((a) => a.p === '/chats'));
  older.type('Hello'); void older.send(); await tick();
  assert.equal(door.lines.length, 1, 'and the talk goes on');
}));

test('the session ran out: what stands in the boxes is there again after signing in', SOON, () => inDom(async (NovieTab) => {
  const door = herDoor(), tab = page(door).make(NovieTab);
  await tab.open(); await tick();
  tab.type('one'); await tab.chats.go('t_old'); tab.type('two');
  const unsent = tab.unsent(); tab.close(); fresh();
  const next = page(door, { unsent }).make(NovieTab);
  await next.open(); await tick();
  assert.equal(next.snapshot().draft, 'two');
  await next.chats.go('t_now');
  assert.equal(next.snapshot().draft, 'one');
}));

test('on the page: the side list on a computer, the words of a new talk, and why a press came to nothing', SOON, async () => {
  const door = herDoor();
  await withDom(server, { role: 'admin', hash: '#/agents' }, async (d) => {
    fresh();
    d.w.matchMedia = (q) => ({ matches: q === '(prefers-reduced-motion: reduce)', addEventListener() {}, removeEventListener() {} });
    const { NovieChat } = await d.ssr('/src/v2/surfaces/NovieChat.tsx'), { TalksRail } = await d.ssr('/src/v2/surfaces/NovieTalks.tsx'), { setActiveTalks } = await d.ssr('/src/v2/data/novie-talks.ts');
    const tab = page(door).make(await load(d)), h = d.React.createElement; let went = 0;
    setActiveTalks(tab.chats);
    try {
      await d.mount(h('div', null, h('nav', null, h(TalksRail, { onNavigate: () => { went += 1; } })), h(NovieChat, { tab })));
      await d.waitFor(() => d.q('[data-novie-talk="t_old"]')?.textContent.includes('Old secretword'), { what: 'his first words' });
      const begin = d.q('[data-novie-talk-begin]');
      assert.match(d.w.document.getElementById(begin.getAttribute('aria-describedby')).textContent, /keeps her memory\. Only the talk starts fresh, and this one stays in the list/);
      assert.ok(!d.q('[data-novie-fresh]'));
      door.runs = ['r_9'];
      await d.click(begin);
      await d.waitFor(() => d.q('[data-novie-talks-why="answers"]'), { what: 'why not' });
      assert.match(d.q('[data-novie-talks-why]').textContent, /When she is done, or after Stop/);
      door.runs = []; await d.act(async () => { await tab.open(); });
      await d.click(begin);
      await d.waitFor(() => d.q('[data-novie-fresh]'), { what: 'the new one' });
      assert.match(d.q('.nt').textContent, /This talk starts fresh\. Novie keeps her memory/);
      assert.equal(went, 2, 'a press in the side list brings him to her page');
      assert.deepEqual([...d.w.document.querySelectorAll('[data-novie-talk]')].map((e) => e.dataset.novieTalk), ['t_now', 't_old']);
    } finally { setActiveTalks(null); tab.close(); }
  });
});
