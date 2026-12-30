'use strict';
// Her live log on Novie's page (src/v2/data/novie-log.ts, surfaces/NovieLog.tsx): only what her door says, what he reads stays, her question first, and
// nothing left after the lock. A made-up server; no network. How it looks and where it lies is in qa/v2-novie-log.cjs.
const test = require('node:test');
const assert = require('node:assert/strict');
const { startServer, withDom } = require('./v2-dom-harness.cjs');

let server;
test.before(async () => { server = await startServer(); });
test.after(async () => { await server.close(); });

const tick = async (n = 10) => { for (let i = 0; i < n; i += 1) await new Promise((r) => { setImmediate(r); }); };
const ago = (min) => new Date(Date.now() - min * 60000).toISOString().replace(/\.\d+/, '');
const id = (n) => `e_${String(n).padStart(10, '0')}`;
/** What she does by herself has words of hers, unless a test takes them away (`line: undefined`). */
const e = (n, kind, min, more = {}) => ({ entry: id(n), kind, at: ago(min), ...(kind === 'chat' ? {} : { line: 'words' }), ...more });
const over = (_, end = 'done', line) => ({ end, ...(line ? { line } : {}) });
/** No talk with him runs. */
const NONE = 0, ONCE = 'What she writes down appears here.';
const refuse = (code, status) => new Response(JSON.stringify({ event: 'error', code, retry_after: null }), { status });
const ok = (v) => new Response(JSON.stringify(v), { status: 200 });

/** Her side: `she.rows` newest first, one with `open` runs; `she.log` is the number (null: an older door). */
function madeUp(rows = [], log = 1) {
  const she = { rows, log, down: false, unlocked: true, approval: null, runs: [], messages: [], keys: undefined, with: null, list: [], novie: 'awake', special: null }, asked = [], waits = [];
  let clock = 0;
  const page = (before) => {
    const from = before ? she.rows.findIndex((r) => r.entry === before) + 1 || she.rows.length : 0, shown = she.rows.slice(from, from + 100), running = she.rows.filter((r) => r.open && r.kind === 'chat').length;
    return { running, entries: shown.map(({ open, ...r }) => r), older: from + 100 < she.rows.length ? shown.at(-1).entry : null };
  };
  const deps = {
    fetch: async (url, init = {}) => {
      const p = url.replace('/api/novie-tab', ''); asked.push(p);
      if (she.down) throw new TypeError('Failed to fetch');
      if (she.special) { const s = await she.special(p); if (s) return s; }
      if (p === '/status') return ok(she.unlocked ? { unlocked: true, until: ago(-300), novie: she.novie, wakes: null, runs: she.runs, waiting: [], approval: she.approval, ...(she.keys ? { keys: she.keys } : {}), ...(she.log === null ? {} : { log: she.log }), ...(she.with ? { password: { set: true }, with: she.with, session: 's_me', signins: she.list.filter((x) => x.new).length } : {}) } : { unlocked: false });
      if (p.startsWith('/history')) return ok({ messages: she.messages, older: null });
      if (p === '/log' || p.startsWith('/log?before=')) return she.log === null ? refuse('bad_request', 400) : ok(page(new URLSearchParams(p.split('?')[1]).get('before')));
      if (p === '/sessions') return ok({ list: she.list });
      if (p === '/send') return new Response(new ReadableStream({ start() {} }), { status: 200 });
      if (p === '/seen') return ok({ mark: JSON.parse(init.body).mark });
      return refuse('not_found', 409);
    },
    touch: async () => ({}), make: async () => ({}), uuid: () => `u-${asked.length}`, tab: () => 't1', now: () => Date.now() + clock, later: (fn, ms) => { const w = { fn, ms, off: false }; waits.push(w); return () => { w.off = true; }; }, visible: () => true, opening: { take: () => false, still: () => false },
  };
  /** The five seconds of an open log are over. */
  const five = async () => { const w = waits.filter((x) => !x.off && x.ms === 5000).pop(); assert.ok(w, 'it asks every five seconds'); w.off = true; clock += 5000; await w.fn(); await tick(30); };
  return { she, asked, deps, waits, five, logs: () => asked.filter((p) => p.startsWith('/log')), change: (rows2) => { she.rows = rows2; she.log += 1; } };
}
async function page(d, m, { wide = true } = {}) {
  d.w.IntersectionObserver = global.IntersectionObserver = class { constructor(f) { this.f = f; } observe(el) { (m.watched ??= []).push({ el, tell: (x) => this.f([{ isIntersecting: x }]) }); } unobserve() {} disconnect() {} };
  d.w.innerWidth = wide ? 1280 : 700; global.innerWidth = d.w.innerWidth;
  const { NovieTab } = await d.ssr('/src/v2/data/novie-tab.ts'), { NovieChat } = await d.ssr('/src/v2/surfaces/NovieChat.tsx');
  const tab = new NovieTab('u1', m.deps);
  await d.mount(d.React.createElement(NovieChat, { tab }));
  await d.waitFor(() => d.q('[data-novie-tab]')?.dataset.novieTab === 'open', { what: 'the talk' });
  await d.act(() => tick(20));
  const button = () => d.q('[data-novie-log-button]'), pane = () => d.q('[data-novie-log]');
  const look = () => d.act(async () => { await tab.open(); await tick(20); });
  return { tab, button, pane, look, open: async () => { await d.click(button()); await d.act(() => tick(20)); }, rows: () => d.qa('[data-novie-log-row]').map((r) => r.querySelector('p').textContent.replace(/\s+/g, ' ').trim()), five: () => d.act(() => m.five()) };
}

/** Her talk without the page drawn: the log as the page would hold it. */
async function bare(d, m) {
  const { NovieTab } = await d.ssr('/src/v2/data/novie-tab.ts'), tab = new NovieTab('u1', m.deps); await tab.open(); await tick(20); tab.log.show(); await tick(20);
  const log = () => tab.log.snapshot(); return { tab, log, ids: () => log().rows.map((x) => x.entry), five: () => m.five(), older: async () => { await tab.log.loadOlder(); await tick(10); } };
}

test('a talk with him that runs, and the log below it: her words as text, the kind alone without them, how it ended and never how long it took', () => withDom(server, {}, async (d) => {
  const m = madeUp([e(2, 'chat', 2, { open: true, line: 'planning **the** <b>beds</b> https://elsewhere.invalid' }), e(4, 'heartbeat', 60, over(40)), e(5, 'helper', 70, over(360, 'stopped', 'comparing')), e(6, 'job', 80, over(3900, 'failed', 'Weather')), { ...e(8, 'chat', 95, over(5)), seconds: 5 }]);
  const p = await page(d, m);
  assert.deepEqual([p.button().getAttribute('aria-label'), d.q('[data-novie-log-count]').textContent, !!p.pane()], ['What she’s doing, 1 running', '1', false]);
  await p.open();
  assert.equal(d.q('[data-novie-log-line]').textContent, ONCE);
  assert.equal(d.w.document.activeElement === p.pane().querySelector('h2'), true);
  assert.deepEqual(d.qa('[data-novie-log-now] li').map((r) => r.querySelector('p').textContent.replace(/\s+/g, ' ')), ['Chat: planning **the** <b>beds</b> https://elsewhere.invalidfor 2 min']);
  assert.deepEqual(p.rows().slice(1), ['Heartbeat: wordsdone', 'Helper: comparingstopped', 'Job: Weatherfailed', 'Chatdone']);
  assert.equal(p.pane().querySelectorAll('li b b, li a, li strong').length, 0, 'nothing in her words is read as a page');
  assert.equal(p.pane().querySelector('li bdi').textContent.includes('<b>beds</b>'), true);
}));

test('a line without an end that isn’t counted doesn’t run; a clock that is ahead says "just started"', () => withDom(server, {}, async (d) => {
  const m = madeUp([e(1, 'chat', -5, { open: true }), e(2, 'job', 60)]), p = await page(d, m); await p.open();
  assert.deepEqual([d.q('[data-novie-log-line]').textContent, p.rows()], [ONCE, ['Chatjust started', 'Job: words']]);
}));

test('an older door: no button, and nothing is asked', () => withDom(server, {}, async (d) => {
  const m = madeUp([], null), p = await page(d, m);
  assert.deepEqual([!!p.button(), m.logs()], [false, []]);
}));

test('it never says that she is quiet: awake, asleep, with an empty log and with one, the same words', () => withDom(server, {}, async (d) => {
  const m = madeUp([]), p = await page(d, m); await p.open();
  assert.deepEqual([!!d.q('[data-novie-log-count]'), d.q('[data-novie-log-line]').textContent, p.pane().querySelector('.nt-log-note').textContent], [false, ONCE, 'Nothing in the log yet.']);
  m.she.novie = 'asleep'; await p.look(); assert.equal(d.q('[data-novie-log-line]').textContent, ONCE);
}));

test('a line that her door takes back goes at once, wherever it stands: on an older page, as the last one, one that is over, and with the log closed', () => withDom(server, {}, async (d) => {
  const done = Array.from({ length: 150 }, (_, i) => e(i + 10, 'heartbeat', i + 1, over())), taken = [e(500, 'chat', 200, { open: true, line: 'DIARYword' }), e(501, 'helper', 201, over(5, 'done', 'DIARYhelp'))], last = e(600, 'job', 300, over());
  const m = madeUp([...done, ...taken, last]), p = await page(d, m); await p.open();
  await d.click(d.q('[data-novie-log-older]')); await d.act(() => tick(20)); const all = () => JSON.stringify(p.tab.log.snapshot()) + p.pane()?.textContent;
  assert.ok(/DIARYword/.test(all()) && /DIARYhelp/.test(all()));
  m.change([...done, last]); await p.five();
  assert.deepEqual([/DIARY/.test(all()), p.rows().length, d.q('[data-novie-log-line]').textContent], [false, 151, ONCE]);
  // The last one of a short log.
  m.change([e(1, 'job', 1, over()), e(2, 'chat', 2, { open: true, line: 'DIARYword' })]); await p.five(); assert.ok(/DIARYword/.test(all()));
  m.change([e(1, 'job', 1, over())]); await p.five(); assert.deepEqual([/DIARY/.test(all()), p.rows().length], [false, 1]);
  m.change([]); await p.five(); assert.equal(p.rows().length, 0);
  // Closed: what an older page held is not kept on trust.
  m.change([...done, ...taken, last]); await p.five(); await d.click(d.q('[data-novie-log-older]')); await d.act(() => tick(20)); await d.click(d.q('[data-novie-log-close]'));
  m.change([e(1, 'job', 0, over()), ...done, last]); await p.look(); assert.equal(/DIARY/.test(JSON.stringify(p.tab.log.snapshot())), false);
}));

test('what it holds is read again as far down as he has loaded, by the marks her door gave and no others; if that breaks off, it says so and asks again', () => withDom(server, {}, async (d) => {
  const rows = Array.from({ length: 260 }, (_, i) => e(i + 10, 'job', i + 1, over())), m = madeUp(rows), p = await bare(d, m); await p.older(); await p.older();
  assert.equal(p.ids().length, 260);
  const marks = new Set([id(109), id(209), id(108), id(208)]), from = m.logs().length;
  m.change([e(1, 'chat', 0, over()), ...rows.slice(0, 220), ...rows.slice(221)]); await p.five();
  assert.deepEqual([p.ids().length, new Set(p.ids()).size, p.ids().includes(id(230)), p.ids()[0]], [260, 260, false, id(1)]);
  assert.equal(m.logs().slice(from).every((x) => x === '/log' || marks.has(x.split('before=')[1])), true, m.logs().slice(from).join());
  // The second page doesn't answer.
  m.she.special = async (x) => (x.startsWith('/log?') ? refuse('away', 503) : null); m.change(rows.slice(1)); await p.five(); assert.equal(p.log().lost, true);
  m.she.special = null; await p.five(); assert.deepEqual([p.log().lost, p.ids().length], [false, 259]);
}));

test('new lines come one at a time while it is open: no old ones come with them, and "Show older" goes on where he stood', () => withDom(server, {}, async (d) => {
  let rows = Array.from({ length: 900 }, (_, i) => e(i + 1000, 'job', i + 10, over())); const m = madeUp(rows), p = await bare(d, m), hers = (n) => rows.slice(0, n).map((x) => x.entry);
  for (let n = 1; n <= 6; n += 1) {
    const from = m.logs().length; rows = [e(n, 'heartbeat', 9 - n, over()), ...rows]; m.change(rows); await p.five();
    assert.deepEqual([p.ids().length, m.logs().length - from, p.log().full, p.log().older !== null], [100 + n, 2, false, true], `new line ${n}`); assert.deepEqual(p.ids(), hers(100 + n));
  }
  await p.older(); assert.deepEqual(p.ids(), hers(p.ids().length)); assert.ok(p.ids().length > 150, String(p.ids().length));
  await p.older(); assert.deepEqual([p.ids(), new Set(p.ids()).size], [hers(p.ids().length), p.ids().length]);
}));

test('one change is read once more at most, however often she is asked meanwhile; the same page again and again is no log', async () => {
  const { NovieLog } = await server.ssrLoadModule('/src/v2/data/novie-log.ts'), all = Array.from({ length: 300 }, (_, i) => e(1000 - i, 'job', i, over())); let asked = 0, meanwhile = () => {}, same = false;
  const log = new NovieLog({ page: async (before) => { asked += 1; if (asked > 60) throw new Error('without end'); meanwhile(); await tick(1); const from = before && !same ? all.findIndex((r) => r.entry === before) + 1 : 0; return { running: NONE, entries: all.slice(from, from + 100), older: from + 100 < all.length ? all[from + 99].entry : null }; }, status: async () => ({ unlocked: true, log: 1 }), now: () => 0, later: () => () => {}, visible: () => true, locked: () => {}, isLocked: () => false });
  log.told(1); await tick(30); log.show(); await log.loadOlder(); await log.loadOlder(); assert.equal(log.snapshot().rows.length, 300);
  asked = 0; meanwhile = () => { log.told(3); }; log.told(2); await tick(120); assert.deepEqual([asked, log.snapshot().rows.length], [6, 300]);
  asked = 0; meanwhile = () => {}; same = true; log.told(4); await tick(120); assert.deepEqual([asked < 5, log.snapshot().lost], [true, true]);
  same = false; log.told(4); await tick(60); assert.deepEqual([log.snapshot().lost, log.snapshot().rows.length], [false, 300]);
});

test('the last line held is taken back and those before it began in the same second: none of them is lost', async () => {
  const { NovieLog } = await server.ssrLoadModule('/src/v2/data/novie-log.ts'), same = ago(500);
  let all = [...Array.from({ length: 196 }, (_, i) => e(i + 1, 'job', i + 1, over())), ...Array.from({ length: 60 }, (_, i) => ({ ...e(i + 300, 'job', 500, over()), at: same }))];
  const log = new NovieLog({ page: async (before) => { const from = before ? all.findIndex((r) => r.entry === before) + 1 : 0; return { running: NONE, entries: all.slice(from, from + 100), older: from + 100 < all.length ? all[from + 99].entry : null }; }, status: async () => ({ unlocked: true, log: 1 }), now: () => 0, later: () => () => {}, visible: () => true, locked: () => {}, isLocked: () => false });
  const ids = () => log.snapshot().rows.map((x) => x.entry), hers = () => all.slice(0, ids().length).map((x) => x.entry);
  log.told(1); await tick(); log.show(); await log.loadOlder(); assert.equal(ids().length, 200);
  all = [e(900, 'chat', 0, over()), ...all.filter((x) => x.entry !== ids().at(-1))]; log.told(2); await tick(40); assert.deepEqual(ids(), hers());
  await log.loadOlder(); await log.loadOlder(); assert.deepEqual(ids(), all.map((x) => x.entry));
});

test('an empty answer to a mark means that the line it names is gone, not that nothing is older: read again from the top', () => withDom(server, {}, async (d) => {
  const rows = Array.from({ length: 230 }, (_, i) => e(i + 10, 'chat', i + 1, over(5, 'done', i === 99 ? 'DIARYword' : `line ${i}`))), m = madeUp(rows), p = await bare(d, m);
  // Her door as it is: a mark it no longer keeps gives an empty page.
  const strict = (x) => { const mark = x.split('before=')[1]; return mark && !m.she.rows.some((r) => r.entry === mark) ? ok({ running: NONE, entries: [], older: null }) : null; }; m.she.special = async (x) => strict(x);
  // The last line of the first page is taken back, and he presses "Show older" before any look has said so.
  m.change([...rows.slice(0, 99), ...rows.slice(100)]); await p.older();
  assert.deepEqual([p.ids().length, /DIARY/.test(JSON.stringify(p.log())), p.log().older !== null], [200, false, true]);
  // The same between two pages while everything is read again.
  await p.older(); assert.equal(p.ids().length, 229);
  let once = true, gone = ''; m.she.special = async (x) => { if (once && x.includes('before=')) { once = false; gone = x.split('before=')[1]; m.she.rows = m.she.rows.filter((r) => r.entry !== gone); } return strict(x); };
  m.change([e(1, 'job', 0, over()), ...m.she.rows]); await p.five();
  assert.deepEqual([once, p.ids().length, p.ids().includes(gone), new Set(p.ids()).size, p.log().lost], [false, 229, false, 229, false]);
}));

test('an answer that comes after the lock or a sign-out is taken in by nobody: the first page, an older one, and a status', () => withDom(server, {}, async (d) => {
  for (const ends of ['locked', 'signed out']) for (const late of ['/log', '/log?before=', '/status']) {
    {
      const m = madeUp([e(1, 'chat', 1, { open: true, line: 'WASword' }), ...Array.from({ length: 120 }, (_, i) => e(i + 10, 'job', i + 2, over()))]), p = await bare(d, m);
      let go; const held = new Promise((r) => { go = r; }); let once = true;
      m.she.special = async (x) => { if (once && x.startsWith(late) && (late !== '/log' || x === '/log')) { once = false; const was = late === '/status' ? null : x; await held; if (was) return ok({ running: 1, entries: [e(700, 'chat', 0, { line: 'LATEword' })], older: null }); } return null; };
      const asks = late === '/log?before=' ? p.tab.log.loadOlder() : (m.change([e(2, 'chat', 0, { open: true, line: 'NEWword' }), ...m.she.rows]), m.five());
      await tick(20); assert.equal(once, false, `${late} is on its way`);
      if (ends === 'locked') { m.she.unlocked = false; await p.tab.open(); } else p.tab.close();
      await tick(20); go(); await Promise.race([asks, tick(60)]); await tick(40);
      const left = JSON.stringify(p.tab.log.snapshot()); assert.equal(/WASword|LATEword|NEWword/.test(left), false, `${ends}, ${late}: ${left}`);
      assert.deepEqual([p.tab.log.snapshot().rows.length, p.tab.log.snapshot().open, p.tab.log.snapshot().able], [0, false, false], `${ends}, ${late}`);
    }
  }
}));

test('locked and unlocked again with nothing changed: older lines asked for before the lock are not taken in', () => withDom(server, {}, async (d) => {
  const m = madeUp(Array.from({ length: 120 }, (_, i) => e(i + 10, 'job', i + 1, over()))), p = await bare(d, m); let go; const held = new Promise((r) => { go = r; }); let once = true;
  m.she.special = async (x) => { if (once && x.startsWith('/log?')) { once = false; await held; return ok({ running: NONE, entries: [e(700, 'chat', 900, { line: 'LATEword' })], older: null }); } return null; };
  const asks = p.tab.log.loadOlder(); await tick(20);
  m.she.unlocked = false; await p.tab.open(); await tick(20); m.she.unlocked = true; await p.tab.open(); p.tab.log.show(); await tick(20); assert.equal(p.ids().length, 100);
  go(); await Promise.race([asks, tick(60)]); await tick(30); assert.deepEqual([/LATEword/.test(JSON.stringify(p.log())), p.ids().length, p.log().loadingOlder], [false, 100, false]);
}));

test('never more than 500, also when that falls into the middle of a page', async () => {
  const { NovieLog } = await server.ssrLoadModule('/src/v2/data/novie-log.ts'), all = Array.from({ length: 700 }, (_, i) => e(1000 - i, 'job', i, over()));
  const log = new NovieLog({ page: async (before) => { const from = before ? all.findIndex((r) => r.entry === before) + 1 : 0; return { running: NONE, entries: all.slice(from, from + 90), older: from + 90 < all.length ? all[from + 89].entry : null }; }, status: async () => ({ unlocked: true, log: 1 }), now: () => 0, later: () => () => {}, visible: () => true, locked: () => {}, isLocked: () => false });
  log.told(1); await tick(); log.show(); for (let i = 0; i < 7; i += 1) await log.loadOlder();
  const now = () => { const x = log.snapshot(); return [x.rows.length, x.full, x.older, x.rows.at(-1).entry]; };
  assert.deepEqual(now(), [500, true, null, id(501)]); log.told(2); await tick(30); assert.deepEqual(now(), [500, true, null, id(501)]);
});

test('the page’s own look at her fails: the log says that nobody knows, before its own next look', () => withDom(server, {}, async (d) => {
  const m = madeUp([e(1, 'chat', 3, { open: true })]), p = await page(d, m); await p.open(); assert.equal(d.qa('[data-runs]').length, 1);
  m.she.down = true; await p.look(); assert.deepEqual([!!d.q('[data-novie-log-lost]'), d.qa('[data-runs]').length], [true, 0]);
}));

test('older lines that were on their way while something changed are asked for anew', async () => {
  const { NovieLog } = await server.ssrLoadModule('/src/v2/data/novie-log.ts');
  const rows = Array.from({ length: 100 }, (_, i) => e(i, 'job', i, over()));
  let go, turned = false; const asks = [];
  const log = new NovieLog({
    page: async (before) => { asks.push(before); if (!before) return { running: 1, entries: rows, older: id(99) }; const now = turned ? e(201, 'job', 301) : e(200, 'chat', 300, { line: 'SECRETword' }); if (!turned) await new Promise((r) => { go = r; }); return { running: NONE, entries: [now], older: null }; },
    status: async () => ({ unlocked: true, log: 1 }), now: () => 0, later: () => () => {}, visible: () => true, locked: () => {}, isLocked: () => false,
  });
  log.told(1); await tick(); log.show(); const loads = log.loadOlder(); await tick();
  turned = true; log.told(2); await tick(); go(); await loads; await tick();
  assert.equal(JSON.stringify(log.snapshot()).includes('SECRETword'), false);
  assert.equal(log.snapshot().rows.at(-1).entry, id(201));
});

test('a log that never stops changing: older lines wait for the next press rather than come with words from before', async () => {
  const { NovieLog } = await server.ssrLoadModule('/src/v2/data/novie-log.ts');
  const rows = Array.from({ length: 100 }, (_, i) => e(i, 'job', i, over())); let n = 1, asked = 0;
  const log = new NovieLog({
    page: async (before) => { if (!before) return { running: NONE, entries: rows, older: id(99) }; asked += 1; if (asked < 9) log.told(n += 1); return { running: NONE, entries: [e(200, 'chat', 300, { line: asked < 9 ? 'SECRETword' : 'fine' })], older: null }; },
    status: async () => ({ unlocked: true, log: n }), now: () => 0, later: () => () => {}, visible: () => true, locked: () => {}, isLocked: () => false,
  });
  log.told(1); await tick(); await log.loadOlder(); await tick(30);
  assert.deepEqual([asked, log.snapshot().rows.length, log.snapshot().loadingOlder, log.snapshot().older], [3, 100, false, id(99)]);
  asked = 9; await log.loadOlder(); assert.equal(log.snapshot().rows.at(-1).line, 'fine');
});

test('joined by id: what ended ends, older lines stay, what is gone goes, and at most 500 are held', async () => {
  const { NovieLog, readLog } = await server.ssrLoadModule('/src/v2/data/novie-log.ts');
  let all = Array.from({ length: 700 }, (_, i) => e(1000 - i, 'job', i, over()));
  const log = new NovieLog({ page: async (before) => { const from = before ? all.findIndex((r) => r.entry === before) + 1 : 0; return { running: NONE, entries: all.slice(from, from + 100), older: from + 100 < all.length ? all[from + 99].entry : null }; }, status: async () => ({ unlocked: true, log: 1 }), now: () => 0, later: () => () => {}, visible: () => true, locked: () => {}, isLocked: () => false });
  const held = () => log.snapshot().rows.map((r) => r.entry);
  log.told(1); await tick(); log.show(); await log.loadOlder(); assert.equal(held().length, 200);
  all = [e(1002, 'chat', 0), e(1001, 'chat', 0), ...all]; log.told(2); await tick();
  assert.deepEqual([held().length, held().slice(0, 3), new Set(held()).size], [202, [id(1002), id(1001), id(1000)], 202], 'as far down as before, and no further');
  await log.loadOlder(); assert.deepEqual(held(), all.slice(0, 300).map((x) => x.entry), 'the way back goes on where it was');
  for (let i = 0; i < 6; i += 1) await log.loadOlder();
  assert.deepEqual([held().length, log.snapshot().full, log.snapshot().older], [500, true, null]);
  all = Array.from({ length: 300 }, (_, i) => e(5000 - i, 'job', i, over())); log.told(3); await tick();
  assert.deepEqual([held().length, held()[0], log.snapshot().full], [300, id(5000), false], 'nothing of the old ones is left');
  log.told(1); await tick(); assert.equal(log.snapshot().lost, false, 'a lower number is another one, too');
  // What the page takes over of an answer.
  const good = { running: NONE, entries: [], older: null }, one = (more) => readLog({ ...good, entries: [{ ...e(1, 'chat', 1), ...more }] });
  assert.deepEqual(readLog(good), good);
  for (const bad of [null, {}, { ...good, running: { chat: 1 } }, { ...good, running: -1 }, { ...good, entries: Array.from({ length: 101 }, (_, i) => e(i, 'job', 1)) }, { ...good, entries: [e(1, 'job', 1), e(1, 'job', 1)] }, { ...good, older: 7 }]) assert.equal(readLog(bad), null);
  for (const bad of [{ kind: 'dream' }, { kind: 'private' }, { entry: 'x' }, { at: 'soon' }]) assert.equal(one(bad), null);
  assert.deepEqual(Object.keys(one({ line: '   ', end: 'kept', seconds: 4 }).entries[0]), ['entry', 'kind', 'at']);
});

test('no answer: the lines stay, nothing says that it runs any more, and when she was last seen; the lock leaves nothing', () => withDom(server, {}, async (d) => {
  const m = madeUp([e(1, 'chat', 3, { open: true, line: 'beds' }), e(2, 'job', 9, over())]), p = await page(d, m); await p.open();
  m.she.special = async (x) => (x === '/status' ? refuse('away', 503) : null); await p.five();
  assert.match(d.q('[data-novie-log-lost]').textContent, /^Can’t reach her log right now\. Last seen .+\.$/);
  assert.deepEqual([!d.q('[data-novie-log-line]'), p.rows()[0], d.qa('[data-runs]').length, p.pane().querySelectorAll('li i').length], [false, 'Chat: beds', 0, 0]);
  await d.click(d.q('[data-novie-log-close]')); assert.deepEqual([!!d.q('[data-novie-log-count]'), p.button().getAttribute('aria-label')], [false, 'What she’s doing'], 'no number that nobody knows'); await p.open();
  m.she.special = null; await p.five(); assert.deepEqual([!!d.q('[data-novie-log-lost]'), d.qa('[data-runs]').length], [false, 1]);
  m.she.unlocked = false; await p.look();
  assert.deepEqual([!!p.pane(), !!p.button(), JSON.stringify(p.tab.log.snapshot()).includes('beds'), d.text().includes('beds')], [false, false, false, false]);
}));

test('while she answers, the open log asks by itself; closed again it doesn’t', () => withDom(server, {}, async (d) => {
  const m = madeUp([e(2, 'job', 9, over())]), p = await page(d, m); await p.open();
  await d.act(async () => { p.tab.type('Hello'); void p.tab.send(); await tick(20); });
  const was = m.asked.filter((x) => x === '/status').length; m.change([e(3, 'chat', 0, { open: true }), ...m.she.rows]); await p.five();
  assert.ok(m.asked.filter((x) => x === '/status').length > was); assert.equal(d.qa('[data-runs]').length, 1);
  await d.click(d.q('[data-novie-log-close]'));
  assert.deepEqual([m.waits.filter((w) => !w.off && w.ms === 5000).length, d.w.document.activeElement === p.button()], [0, true]);
}));

const LIST = { thing: 'h_1', rev: 1, look: { title: 'Shed', parts: [{ kind: 'list', name: 'items' }] }, values: { items: [{ text: 'Glue', done: false }] }, by: 'her', at: ago(1), back: false, last: { added: [], removed: [], ticked: [], unticked: [] } };
test('one thing at a time beside the talk: a list closes the log and the log closes the list; Escape closes it', () => withDom(server, {}, async (d) => {
  const m = madeUp([e(1, 'job', 1, over())]); m.she.special = async (x) => (x === '/things' ? ok({ things: [LIST] }) : x.startsWith('/thing?') ? ok(LIST) : null);
  const p = await page(d, m), list = () => !!d.q('[data-novie-thing-pane]');
  await p.open(); await d.act(async () => { p.tab.things.openThing('h_1'); await tick(20); }); assert.deepEqual([!!p.pane(), list()], [false, true]);
  await p.open(); assert.deepEqual([!!p.pane(), list(), p.tab.panes.now()], [true, false, 'log']);
  await d.act(async () => { p.pane().dispatchEvent(new d.w.KeyboardEvent('keydown', { key: 'Escape', bubbles: true, cancelable: true })); await tick(); });
  assert.deepEqual([!!p.pane(), p.tab.panes.now()], [false, null]);
}));

test('one more kind of pane only has to be in the list', async () => {
  const { OnePane } = await server.ssrLoadModule('/src/v2/data/novie-panes.ts');
  const make = (name) => { const x = { name, is: false, fns: [], open: () => x.is, subscribe: (f) => { x.fns.push(f); return () => {}; }, set: (v) => { x.is = v; x.fns.forEach((f) => f()); }, shut: () => x.set(false) }; return x; };
  const [a, b, c] = ['a', 'b', 'c'].map(make), one = new OnePane([a, b, c]);
  a.set(true); c.set(true); assert.deepEqual([a.is, c.is, one.now()], [false, true, 'c']);
  b.set(true); assert.deepEqual([c.is, one.now()], [false, 'b']); one.shut(); assert.deepEqual([b.is, one.now()], [false, null]);
});

const CARD = () => ({ run: 'r_1', request: 'a_1', generation: 1, command: 'ls', reason: '', choices: ['once', 'deny'], expires: ago(-5) });
test('on a phone it stands in the talk’s place: the talk is kept and can’t be reached; her question closes it, and it doesn’t open by itself', () => withDom(server, {}, async (d) => {
  const m = madeUp([e(1, 'job', 1, over())]), p = await page(d, m, { wide: false }), talk = d.q('.nt-scroll'); await p.open();
  assert.deepEqual([p.pane().dataset.novieLog, talk.hasAttribute('inert'), d.q('.nt').hasAttribute('data-log-over'), p.button().getAttribute('aria-label'), !!d.q('[data-novie-box]')], ['over', true, true, 'Close', true]);
  m.she.runs = ['r_1']; m.she.approval = CARD(); await p.look();
  assert.deepEqual([!!p.pane(), talk.hasAttribute('inert'), d.q('.nt-scroll') === talk, p.button().getAttribute('aria-disabled'), p.button().getAttribute('aria-label')], [false, false, true, 'true', 'Answer her question first']);
  assert.equal(d.w.document.activeElement?.hasAttribute('data-novie-ask'), true);
  await d.click(p.button()); assert.equal(!!p.pane(), false, 'the button rests');
  m.she.runs = []; m.she.approval = null; await p.look(); assert.deepEqual([!!p.pane(), p.button().hasAttribute('aria-disabled')], [false, false]);
}));

test('one voice for a screen reader: under the log the talk says nothing of its own, and with it closed as before', () => withDom(server, {}, async (d) => {
  const m = madeUp([e(1, 'chat', 1, { open: true })]); m.she.runs = ['r_1']; m.she.novie = 'answering';
  const p = await page(d, m, { wide: false }), said = () => d.qa('[data-novie-now-said]').length; assert.equal(said(), 1);
  await p.open(); assert.deepEqual([!!p.pane(), said()], [true, 0]);
  await d.click(p.button()); assert.deepEqual([!!p.pane(), said()], [false, 1]);
}));

test('on a computer her question and the log stand beside each other; on a phone a device that asks comes first too', async () => {
  await withDom(server, {}, async (d) => {
    const m = madeUp([e(1, 'job', 1, over())]), p = await page(d, m); await p.open(); m.she.runs = ['r_1']; m.she.approval = CARD(); await p.look();
    assert.deepEqual([!!p.pane(), !!d.q('[data-novie-ask]'), d.q('.nt-scroll').hasAttribute('inert')], [true, true, false]);
  });
  await withDom(server, {}, async (d) => {
    const m = madeUp([e(1, 'job', 1, over())]), p = await page(d, m, { wide: false }); await p.open();
    m.she.keys = { most: 8, asking: { ask: 'k_1', name: 'Edge', since: ago(0), until: ago(-5) }, list: [{ ask: null, name: null, at: null, noted: true }] }; await p.look();
    assert.deepEqual([!!p.pane(), !!d.q('[data-novie-new-device]'), p.button().getAttribute('aria-disabled')], [false, true, 'true']);
  });
});

const SIGNED = (id, more = {}) => ({ session: id, with: 'password', here: false, opened: ago(2), last: ago(0), until: ago(-200), name: 'Firefox, Windows', from: 'internet', new: false, ...more });
const ASKS = () => ({ most: 8, asking: { ask: 'k_1', name: 'Edge', since: ago(0), until: ago(-5) }, list: [{ ask: null, name: null, at: null, noted: true }] });

test('an hour with rounds without words is the same page as a quiet one: no line, no "new", no day of its own, and no other number', () => withDom(server, {}, async (d) => {
  const quiet = [e(1, 'chat', 3, over()), e(2, 'heartbeat', 9, over()), e(3, 'helper', 60, over()), e(4, 'job', 3000, over())];
  const mute = [e(11, 'heartbeat', 1, { ...over(), line: undefined }), e(12, 'helper', 5, { ...over(), line: '' }), e(13, 'job', 1500, { ...over(), line: ' \u200d ' })], seen = [];
  const drawn = (p) => p.pane().outerHTML.replace(/(id|aria-labelledby)="[^"]*"/g, '') + (p.button()?.outerHTML ?? '');
  for (const rows of [quiet, [mute[0], quiet[0], mute[1], ...quiet.slice(1, 3), mute[2], quiet[3]]]) {
    const m = madeUp(quiet), p = await page(d, m); await p.open();
    await d.act(async () => { d.q('.nt-log-list').focus(); await tick(); }); // he reads: whatever is new would be counted
    m.change(rows); await p.five(); assert.equal(p.rows().length, 4); assert.equal(!!d.q('[data-novie-log-new]'), false);
    seen.push(drawn(p)); p.tab.close(); await d.mount(null);
  }
  assert.equal(seen[1], seen[0]);
}));

test('opened with the password: her door gives the same log, every line of it, and the page claims nothing else', () => withDom(server, {}, async (d) => {
  const rows = [e(3, 'chat', 1, { open: true, line: 'planning' }), e(2, 'heartbeat', 5, over()), e(1, 'job', 9, over(30, 'failed', 'Weather'))], seen = [];
  for (const how of ['passkey', 'password']) {
    const m = madeUp(rows); m.she.with = how; m.she.list = [SIGNED('s_me', { with: how, here: true })];
    const p = await page(d, m); await p.open(); seen.push([p.rows(), p.pane().textContent]); assert.equal(p.rows().length, 3); p.tab.close(); await d.mount(null);
  }
  assert.deepEqual(seen[1], seen[0]);
}));

test('on a phone what else is told of her door stands on the open log, not behind it, and goes back to the talk with it', () => withDom(server, {}, async (d) => {
  const m = madeUp([e(1, 'job', 1, over())]); m.she.with = 'passkey'; m.she.list = [SIGNED('s_me', { with: 'passkey', here: true })];
  const p = await page(d, m, { wide: false }); await p.open(); assert.ok(p.pane()); const told = () => d.qa('[data-novie-new-sign-in]').map((x) => !!x.closest('[data-novie-log]'));
  assert.deepEqual(told(), []);
  m.she.list = [SIGNED('s_x', { new: true }), ...m.she.list]; await p.look(); await d.waitFor(() => told().length, { what: 'the notice' });
  assert.deepEqual([told(), !!p.pane()], [[true], true]);
  await d.click(p.button()); assert.deepEqual([told(), !!p.pane()], [[false], false]);
}));

test('on a phone opened with the password a device that asks can’t be answered: the log doesn’t wait for it, and it is said there', () => withDom(server, {}, async (d) => {
  const m = madeUp([e(1, 'job', 1, over())]); m.she.with = 'password'; m.she.list = [SIGNED('s_me', { here: true })]; m.she.keys = ASKS();
  const p = await page(d, m, { wide: false }); assert.equal(p.button().hasAttribute('aria-disabled'), false);
  await p.open(); assert.deepEqual([!!p.pane(), d.qa('[data-novie-needs="device"]').map((x) => !!x.closest('[data-novie-log]'))], [true, [true]]);
  m.she.runs = ['r_1']; m.she.approval = CARD(); await p.look(); assert.deepEqual([!!p.pane(), !!d.q('[data-novie-ask]')], [false, true], 'her question still comes first');
}));

test('what she wrote first does not count as seen under the log; sending closes it', () => withDom(server, {}, async (d) => {
  const m = madeUp([e(1, 'job', 1, over())]), p = await page(d, m, { wide: false }); await p.open();
  m.she.messages = [{ message: 'm_1', at: ago(0), who: 'novie', text: 'I had an idea.', cut: false, pictures: 0, began: true }];
  m.she.special = async (x) => (x === '/status' ? ok({ unlocked: true, until: ago(-300), novie: 'awake', wakes: null, runs: [], waiting: [], approval: null, chat: 't_1', log: 1, began: { message: 'm_1', at: ago(0), mark: '1766900000000', seen: false } }) : null);
  await p.look(); await d.act(async () => { for (const w of m.watched ?? []) w.tell(true); await new Promise((r) => { setTimeout(r, 250); }); });
  assert.deepEqual([m.asked.includes('/seen'), d.qa('[data-novie-began]').length], [false, 1]);
  await d.setValue(d.q('[data-novie-box]'), 'Hello'); await d.click(d.q('[data-novie-send]')); await d.act(() => tick());
  assert.equal(!!p.pane(), false);
}));

test('while he reads, what is new is counted and leads up; untouched it just comes', () => withDom(server, {}, async (d) => {
  const first = Array.from({ length: 30 }, (_, i) => e(i + 10, 'job', i + 5, over())), m = madeUp(first), p = await page(d, m); await p.open();
  const el = d.q('.nt-log-list'), fresh = () => d.q('[data-novie-log-new]')?.textContent.trim(); let top = 0;
  Object.defineProperty(el, 'scrollTop', { configurable: true, get: () => top, set: (v) => { top = v; } });
  m.change([e(1, 'chat', 0, over()), ...first]); await p.five(); assert.equal(fresh(), undefined);
  await d.act(async () => { top = 300; el.dispatchEvent(new d.w.Event('scroll')); await tick(); });
  m.change([e(3, 'chat', 0, over()), e(2, 'chat', 0, { open: true }), ...m.she.rows]); await p.five(); assert.equal(fresh(), '2 new');
  await d.click(d.q('[data-novie-log-new]')); assert.deepEqual([top, fresh()], [0, undefined]);
}));

test('a round that ends comes at the time it began, 150 lines down: into what he has loaded, or with "Show older", once and in its place', () => withDom(server, {}, async (d) => {
  const rows = Array.from({ length: 420 }, (_, i) => e(i + 1000, 'job', i + 1, over())), late = { ...e(7, 'heartbeat', 0, over()), at: rows[149].at }, all = [...rows.slice(0, 150), late, ...rows.slice(150)], names = (list) => list.map((x) => x.entry);
  for (const loads of [0, 1, 2]) {
    const m = madeUp(rows), p = await bare(d, m); for (let i = 0; i < loads; i += 1) await p.older();
    const held = p.ids().length; assert.equal(held, 100 * (loads + 1));
    m.change(all); await p.five();
    assert.deepEqual(p.ids(), names(all.slice(0, held + (loads ? 1 : 0))), `${held} loaded`);
    while (p.log().older) await p.older();
    assert.deepEqual(p.ids(), names(all), `${held} loaded, and all the way down`);
  }
}));

test('"1 new" for a line that turns up further down, at the top too; what he has loaded himself is not new; a press leads to it', () => withDom(server, {}, async (d) => {
  const rows = Array.from({ length: 260 }, (_, i) => e(i + 1000, 'job', i + 1, over())), m = madeUp(rows), p = await page(d, m); await p.open();
  const el = d.q('.nt-log-list'), fresh = () => d.q('[data-novie-log-new]')?.textContent.trim(), set = (entry, at) => ({ ...e(entry, 'heartbeat', 0, over()), at }); let top = 0;
  // Every line is 20 high, the view 200.
  Object.defineProperty(el, 'scrollTop', { configurable: true, get: () => top, set: (v) => { top = v; } });
  const real = d.w.Element.prototype.getBoundingClientRect, box = (t, h) => ({ top: t, bottom: t + h, left: 0, right: 100, width: 100, height: h });
  d.w.Element.prototype.getBoundingClientRect = function place() { if (this === el) return box(0, 200); const i = this.hasAttribute('data-line') && el.contains(this) ? [...el.querySelectorAll('[data-line]')].indexOf(this) : -1; return i < 0 ? real.call(this) : box(i * 20 - top, 20); };
  const goes = (to) => d.act(async () => { top = to; el.dispatchEvent(new d.w.Event('scroll')); await tick(); });
  try {
    await goes(1000); await d.click(d.q('[data-novie-log-older]')); await d.act(() => tick(20)); assert.deepEqual([p.rows().length, fresh()], [200, undefined]);
    await goes(0);
    m.change([...rows.slice(0, 150), set(7, rows[149].at), ...rows.slice(150)]); await p.five(); assert.equal(fresh(), '1 new', 'at the top, untouched');
    await d.click(d.q('[data-novie-log-new]')); assert.equal(fresh(), undefined); assert.ok(top > 2800 && top < 3010, String(top));
    m.change([set(8, ago(0)), ...m.she.rows.slice(0, 180), set(9, m.she.rows[179].at), ...m.she.rows.slice(180)]); await p.five(); assert.equal(fresh(), '2 new', 'one at the top, one below');
    await d.click(d.q('[data-novie-log-new]')); assert.deepEqual([top, fresh()], [0, '1 new'], 'the press led to the first, and the other still counts');
    await d.click(d.q('[data-novie-log-new]')); assert.ok(top > 3400 && top < 3630, String(top)); assert.equal(fresh(), undefined);
  } finally { d.w.Element.prototype.getBoundingClientRect = real; }
}));

const card = (memUsedBytes) => ({ id: 'c1', kind: 'gpu', name: 'Card', inference: true, memTotalBytes: 32 * 1024 ** 3, memUsedBytes });
const HEARS = [[], [{ model: 'A', state: 'busy', tokensPerSecond: 41.2 }], [{ model: 'A', state: 'idle' }, { model: 'B', state: 'loading' }], undefined];
test('nothing on it moves with what the engine does: no model, no memory, and it isn’t even asked', async () => {
  const at = new Date().toISOString(), seen = [];
  for (const [n, activity] of HEARS.entries()) {
    let asked = 0;
    await withDom(server, { handler: (rel) => { if (!/engine/.test(rel)) return undefined; asked += 1; return activity && { measuredAt: at, activity, machines: [{ machineId: 'm', devices: [card(n * 1024 ** 3)] }] }; } }, async (d) => {
      const p = await page(d, madeUp([e(1, 'job', 1, over())])); await p.open(); await d.act(() => new Promise((r) => { setTimeout(r, 60); }));
      seen.push(d.q('[data-novie-log-engine]').innerHTML.replace(/id="[^"]*"/g, '')); assert.equal(d.q('[data-novie-log-engine] a').getAttribute('href'), '#/engine');
    });
    assert.equal(asked, 0);
  }
  assert.deepEqual([...new Set(seen)].length, 1);
});
