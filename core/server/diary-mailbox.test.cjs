'use strict';
// The Diary's mailbox: messages sent while she answers, or while nobody can, get one answer together. Made-up words and days only.
const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs'), os = require('node:os'), path = require('node:path');
const { EventEmitter } = require('node:events');
const { createDiaryTalk } = require('./diary-talk.cjs');
const { atomicJson } = require('./workspace.cjs');

const DAY = '2030-05-04', NEXT = '2030-05-05';
const ID = (n) => `${String(n).padStart(8, '0')}-0000-4000-8000-000000000000`;
const N = (id) => Number(id.slice(0, 8));
const settle = async () => { for (let i = 0; i < 40; i++) await new Promise((r) => { setImmediate(r); }); };
const json = (body, status = 200) => new Response(JSON.stringify(body), { status });

function clock(at = Date.parse(`${DAY}T22:00:00-05:00`)) {
  const c = { at, timers: new Set() };
  c.now = () => c.at;
  c.setTimer = (run, ms) => { const timer = { run, due: c.at + ms }; c.timers.add(timer); return timer; };
  c.clearTimer = (timer) => { c.timers.delete(timer); };
  /** Time goes by, and what is due then happens. */
  c.pass = async (ms) => {
    const end = c.at + ms;
    for (;;) {
      const first = [...c.timers].filter((x) => x.due <= end).sort((a, b) => a.due - b.due)[0];
      if (!first) break;
      c.at = Math.max(c.at, first.due); c.timers.delete(first); first.run(); await settle();
    }
    c.at = end; await settle();
  };
  return c;
}

/** A Diary service that answers when it is told to. `reads: false`: an older one that knows nothing of `waiting`. */
function service() {
  const s = { asked: [], notes: [], open: [], gone: new Set(), lost: new Set(), away: null, hold: false, reads: true };
  s.call = async (route, body, { signal } = {}) => {
    if (route.endsWith('/words')) return s.gone.has(body.id) ? json({ code: 'entryGone' }, 410) : json({ ok: true, xid: body.id, queued: false, hash: 'h' });
    if (route.endsWith('/summary')) { s.notes.push(N(body.id)); (s.noted ??= []).push(body); if (s.noNote) return json({ ok: true, xid: body.id, text: '', edited: false, none: true }); return json({ ok: true, xid: body.id, text: 'A note.', edited: false }); }
    const waiting = body.waiting || [];
    s.asked.push({ ids: [...waiting, body].map((m) => N(m.id)), body });
    const events = (list) => new Response(list.map((e) => `data: ${JSON.stringify(e)}\n\n`).join(''));
    if (s.away) return events([...(s.away === 'contextUnavailable' ? [] : [{ type: 'status', text: 'Generating companion response…' }]), { type: 'error', code: s.away }, { type: 'done' }]);
    if (s.gone.has(body.id)) return events([{ type: 'error', code: 'entryGone' }, { type: 'done' }]);
    if (s.hold) await new Promise((go, no) => { s.open.push(go); signal?.addEventListener('abort', () => { s.open = s.open.filter((x) => x !== go); no(new Error('gone')); }); });
    const missing = waiting.filter((m) => s.gone.has(m.id) || s.lost.has(m.id));
    return events([{ type: 'diary', reply: `Answer ${s.asked.length}.`, truncated: false, ...(waiting.length && s.reads ? { answered: [...waiting.filter((m) => !missing.includes(m)), body].map((m) => m.id), gone: missing.filter((m) => s.gone.has(m.id)).map((m) => m.id), notSaved: missing.filter((m) => s.lost.has(m.id)).map((m) => m.id), corrected: s.corrected || {} } : {}) }, { type: 'done' }]);
  };
  /** The answer that is being made comes. */
  s.speak = async () => { s.open.shift()(); await settle(); };
  return s;
}

function diary(t, { dir, svc = service(), time = clock(), ...more } = {}) {
  const own = dir || fs.mkdtempSync(path.join(os.tmpdir(), 'diary-mail-'));
  if (!dir) t.after(() => fs.rmSync(own, { recursive: true, force: true }));
  const talk = createDiaryTalk({ now: time.now, setTimer: time.setTimer, clearTimer: time.clearTimer, pause: async () => {}, log: () => {}, ...more });
  const ask = (body) => {
    const res = Object.assign(new EventEmitter(), { events: [], destroyed: false, writableEnded: false, write(line) { res.events.push(line); return true; }, end() { res.writableEnded = true; } });
    res.leave = () => { res.destroyed = true; res.emit('close'); };
    res.over = talk.handle({ res, body: { save: 'words-first', ...body }, dir: own, on: true, call: svc.call, json: (r, status, said) => { r.said = { status, ...said }; }, wire: { open() {}, frame: (e) => e, stop() {} } }).then(() => { res.done = true; });
    return res;
  };
  const d = { dir: own, svc, time, talk, ask };
  const stamp = () => new Date(time.at - 5 * 60 * 60_000).toISOString().slice(0, 19) + '-05:00';
  d.send = async (n, { day, text = `message ${n}`, at = stamp() } = {}) => { time.at += 1; const r = ask({ exchangeId: ID(n), entryDay: day || at.slice(0, 10), entryTime: at, message: text }); await settle(); return r; };
  d.follow = async (n, day = DAY) => { const r = ask({ follow: true, exchangeId: ID(n), entryDay: day }); await settle(); return r; };
  d.stop = async (n, day = DAY) => { const r = ask({ stop: true, exchangeId: ID(n), entryDay: day }); await settle(); return r.said; };
  d.row = (n, day = DAY) => JSON.parse(fs.readFileSync(path.join(own, 'diary-conversations', day, `${ID(n)}.json`), 'utf8'));
  d.states = (...ns) => ns.map((n) => d.row(n).answer.state);
  d.box = () => JSON.parse(fs.readFileSync(path.join(own, 'diary-conversations', 'mailbox.json'), 'utf8')).files.map((f) => N(f.slice(11)));
  d.asked = () => svc.asked.map((a) => a.ids);
  return d;
}
const types = (r) => r.events.map((e) => [e.type, e.part || e.code].filter(Boolean).join(':'));

test('one message alone is answered at once, and nothing waits', async (t) => {
  const d = diary(t);
  const r = await d.send(1);
  assert.deepEqual([types(r), d.asked(), d.box(), 'waiting' in d.svc.asked[0].body], [['saved:words', 'answer', 'answered', 'saved:summary', 'done'], [[1]], [], false]);
});

test('what he sends while she answers is saved at once, waits, and gets one answer together', async (t) => {
  const d = diary(t); d.svc.hold = true;
  const one = await d.send(1);
  const two = await d.send(2), three = await d.send(3);
  assert.deepEqual([types(two), types(three), two.done], [['saved:words', 'waiting', 'done'], ['saved:words', 'waiting', 'done'], true], 'his lines end, the page needs none for each');
  assert.deepEqual([d.states(1, 2, 3), d.row(2).state, d.box()], [['running', 'waiting', 'waiting'], 'waiting', [1, 2, 3]]);
  await d.svc.speak(); assert.ok(types(one).includes('answered'));
  assert.deepEqual(d.asked(), [[1]], 'two wait: she gives him time to finish');
  await d.time.pass(21_000);
  assert.deepEqual([d.asked(), d.states(2, 3), d.row(2).answer.with], [[[1], [2, 3]], ['waiting', 'running'], ID(3)]);
  await d.svc.speak();
  assert.deepEqual([d.row(2).answer, d.row(2).state, d.row(3).content, d.row(3).with, d.box()], [{ state: 'with', id: ID(3), day: DAY }, 'complete', 'Answer 2.', [`${DAY}/${ID(2)}.json`], []]);
  assert.deepEqual(d.svc.notes, [1, 3], 'one note, under the last');
  const sent = d.svc.asked[1].body;
  assert.deepEqual(sent.waiting.map((m) => [m.text, m.entryDay]), [['message 2', DAY]]); assert.ok(sent.waiting[0].entryTime.startsWith(`${DAY}T22:00`));
});

test('the note is asked for with all messages of the answer, each with its time, also when it is made up for after a restart', async (t) => {
  const d = diary(t); d.svc.hold = true; const call = d.svc.call; let away = true;
  d.svc.call = async (route, body, o) => { if (route.endsWith('/summary') && away) { (d.svc.noted ??= []).push(body); return json({ code: 'summaryFailed' }, 502); } return call(route, body, o); };
  await d.send(1); await d.send(2, { text: "mum called. it's back" }); await d.time.pass(5 * 60_000); await d.send(3, { text: 'I cleaned the kitchen. twice' });
  await d.svc.speak(); await d.time.pass(21_000); await d.svc.speak();
  const asked = () => d.svc.noted.filter((b) => N(b.id) === 3).at(-1), all = [{ id: ID(2), text: "mum called. it's back", entryDay: DAY, entryTime: d.row(2).entryTime }];
  assert.deepEqual([d.row(3).with, d.row(3).summary.state, asked().waiting], [[`${DAY}/${ID(2)}.json`], 'failed', all], 'THE NOTE KNOWS ONLY THE NEWEST MESSAGE');
  assert.equal('waiting' in d.svc.noted.find((b) => N(b.id) === 1), false, 'one alone is asked for as before');
  away = false; const later = diary(t, { dir: d.dir, svc: d.svc, time: d.time }); d.time.timers.clear(); d.svc.noted.length = 0;
  d.time.at += 24 * 60 * 60_000; await later.talk.resumeNotes(d.dir, d.svc.call); await settle();
  assert.deepEqual([d.row(3).summary.state, asked().waiting, asked().later], ['saved', all, true]);
  // One he deleted since is not told, and a record that is gone holds nobody up.
  fs.rmSync(path.join(d.dir, 'diary-conversations', DAY, `${ID(2)}.json`)); atomicJson(path.join(d.dir, 'diary-conversations', DAY, `${ID(3)}.json`), { ...d.row(3), summary: { state: 'failed', tries: 1, at: 1 } });
  await later.talk.resumeNotes(d.dir, d.svc.call); assert.deepEqual([d.row(3).summary.state, 'waiting' in asked()], ['saved', false]);
});

test('no note is a finished answer: kept, told once without a failure, and never asked for again, also after a restart', async (t) => {
  const d = diary(t); d.svc.noNote = true;
  const r = await d.send(1), end = r.events.find((e) => e.part === 'summary');
  assert.deepEqual([types(r), end.text, d.row(1).summary, d.row(1).state], [['saved:words', 'answer', 'answered', 'saved:summary', 'done'], '', { state: 'saved', text: '', edited: false, none: true }, 'complete'], 'NO NOTE IS CALLED A FAILURE');
  await d.time.pass(24 * 60 * 60_000); assert.deepEqual(d.svc.notes, [1], 'no later try');
  const later = diary(t, { dir: d.dir, svc: d.svc, time: d.time }); await later.talk.resumeNotes(d.dir, d.svc.call); await later.time.pass(24 * 60 * 60_000);
  const again = await later.send(1, { day: DAY, at: d.row(1).entryTime }), looks = await later.follow(1);
  assert.deepEqual([d.svc.notes, d.asked(), types(again).filter((x) => x.includes('failed')), types(looks).includes('saved:summary')], [[1], [[1]], [], true], 'IT IS ASKED FOR AGAIN');
});

test('one that waits alone is answered right after, unless he is typing', async (t) => {
  const d = diary(t); d.svc.hold = true;
  await d.send(1); await d.send(2); await d.svc.speak();
  assert.deepEqual(d.asked(), [[1], [2]]);
  await d.send(3); await d.time.pass(5_000);
  d.ask({ typing: true }); await settle(); await d.svc.speak();
  assert.equal(d.asked().length, 2); await d.time.pass(21_000); assert.deepEqual(d.asked()[2], [3]);
});

test('however long he goes on, after two minutes she begins', async (t) => {
  const d = diary(t); d.svc.hold = true;
  await d.send(1); await d.send(2); await d.send(3); await d.svc.speak();
  for (let n = 4; n < 13; n++) { await d.time.pass(15_000); if (d.asked().length > 1) break; await d.send(n); }
  assert.equal(d.asked().length, 2); assert.ok(d.asked()[1].length >= 8);
});

test('a night over midnight: one answer, each with its own day, and the next one knows them all', async (t) => {
  const d = diary(t); d.svc.away = 'contextUnavailable';
  await d.send(1); assert.deepEqual(d.states(1), ['failed']);
  await d.time.pass(3 * 60 * 60_000); d.svc.away = null; d.svc.asked = []; d.svc.hold = true;
  await d.send(2);
  assert.deepEqual([d.asked(), d.svc.asked[0].body.waiting[0].entryDay, d.svc.asked[0].body.entryDay], [[[1, 2]], DAY, NEXT]);
  await d.svc.speak();
  assert.deepEqual(d.row(1).answer, { state: 'with', id: ID(2), day: NEXT });
  await d.send(3);
  assert.deepEqual(d.svc.asked[1].body.talk, [{ id: ID(2), day: NEXT, user: 'message 2', assistant: 'Answer 1.', also: [{ id: ID(1), day: DAY, user: 'message 1' }] }]);
});

test('the engine is away: tried again by itself with growing gaps, and answered when it is back', async (t) => {
  const d = diary(t); d.svc.away = 'contextUnavailable';
  const r = await d.send(1); assert.ok(types(r).includes('answer_failed:contextFailed'));
  assert.equal(d.row(1).answer.again, true); await d.time.pass(29_000); assert.equal(d.asked().length, 1);
  await d.time.pass(2_000); assert.equal(d.asked().length, 2);
  await d.time.pass(60 * 60_000); assert.equal(d.asked().length, 8, 'two and ten minutes later, then every ten');
  d.svc.away = null; await d.time.pass(10 * 60_000);
  assert.deepEqual([d.states(1), d.box(), d.time.timers.size], [['complete'], [], 0]);
});

test('while the engine is away a new message is tried at once, together with the old one', async (t) => {
  const d = diary(t); d.svc.away = 'busyModel'; await d.send(1); await d.time.pass(60_000); d.svc.away = null;
  await d.send(2); assert.deepEqual([d.asked().at(-1), d.states(1, 2)], [[1, 2], ['with', 'complete']]);
});

test('an answer that fails for its own reasons is tried three times and no more, until he writes or asks', async (t) => {
  const d = diary(t); d.svc.away = 'modelFailed'; await d.send(1); await d.time.pass(24 * 60 * 60_000);
  assert.deepEqual([d.asked().length, d.time.timers.size, 'again' in d.row(1).answer], [3, 0, false]);
  d.svc.away = null; await d.send(1, { at: d.row(1).entryTime });
  assert.deepEqual(d.states(1), ['complete']);
});

test('several that wait and always fail end too', async (t) => {
  const d = diary(t); d.svc.hold = true; await d.send(1); await d.send(2); await d.send(3); d.svc.hold = false; d.svc.away = 'modelFailed';
  await d.svc.speak(); await d.time.pass(24 * 60 * 60_000);
  assert.deepEqual([d.asked().length, d.time.timers.size, d.states(2)], [4, 0, ['waiting']]);
});

test('Stop: nothing begins by itself, and the message goes along with the next one', async (t) => {
  const d = diary(t); d.svc.hold = true; await d.send(1);
  assert.equal((await d.stop(1)).stopped, true); await d.time.pass(60 * 60_000);
  assert.deepEqual([d.states(1), d.asked()], [['stopped'], [[1]]]);
  await d.send(2); assert.deepEqual(d.asked()[1], [1, 2]);
  await d.stop(2); assert.deepEqual(d.states(1, 2), ['stopped', 'stopped']);
  await d.time.pass(40 * 60 * 60_000); await d.send(3); assert.deepEqual(d.asked()[2], [3], 'after a day and a half it is over');
});

test('an older service that knows nothing of several: each one gets its answer, one after the other', async (t) => {
  const d = diary(t); d.svc.reads = false; d.svc.hold = true; await d.send(1); await d.send(2); await d.send(3); d.svc.hold = false; await d.svc.speak();
  await d.time.pass(60_000);
  assert.deepEqual([d.states(1, 2, 3), d.box()], [['complete', 'complete', 'complete'], []]);
});

test('deleted, never written, corrected while waiting', async (t) => {
  const d = diary(t); d.svc.hold = true; await d.send(1); for (const n of [2, 3, 4, 5]) await d.send(n);
  d.svc.hold = false; d.svc.gone.add(ID(2)); d.svc.lost.add(ID(3)); d.svc.corrected = { [ID(4)]: 'as it stands now' };
  await d.svc.speak(); await d.time.pass(21_000);
  assert.deepEqual([d.row(2).words, d.row(3).words, d.row(4).corrected, d.row(4).answer.state, d.row(5).with, d.box()],
    [{ state: 'saved', code: 'entryGone' }, { state: 'failed', code: 'notSaved' }, 'as it stands now', 'with', [`${DAY}/${ID(4)}.json`], []]);
});

test('the newest one was deleted: the others are answered all the same', async (t) => {
  const d = diary(t); d.svc.hold = true; await d.send(1); await d.send(2); await d.send(3); d.svc.hold = false; d.svc.gone.add(ID(3));
  await d.svc.speak(); await d.time.pass(21_000); await d.time.pass(21_000);
  assert.deepEqual([d.asked(), d.states(2), d.box()], [[[1], [2, 3], [2]], ['complete'], []]);
});

test('a message he puts on an older day is answered by itself', async (t) => {
  const d = diary(t); d.svc.hold = true; await d.send(1); await d.send(2); await d.send(3, { day: '2030-04-01' }); await d.send(4);
  d.svc.hold = false; await d.svc.speak(); await d.time.pass(5 * 60_000);
  assert.deepEqual([d.asked().slice(1).sort(), d.row(3, '2030-04-01').answer.state], [[[2, 4], [3]], 'complete']);
});

test('a restart in the middle: what waited goes on, nothing is answered twice, and nothing old begins', async (t) => {
  const d = diary(t); d.svc.hold = true; await d.send(1); await d.send(2); await d.send(3);
  // Killed here. A record from before the mailbox, cut off long ago, lies beside them.
  atomicJson(path.join(d.dir, 'diary-conversations', DAY, `${ID(9)}.json`), { ...d.row(1), id: ID(9) });
  const again = diary(t, { dir: d.dir, time: clock(d.time.at + 60_000) });
  await again.talk.resumeNotes(d.dir, again.svc.call); await again.time.pass(5 * 60_000);
  assert.deepEqual([again.asked(), again.states(1, 2, 3, 9), again.box()], [[[1, 2, 3]], ['with', 'with', 'complete', 'running'], []]);
});

test('killed after the answer was kept and before the others said so: they are not answered again', async (t) => {
  const d = diary(t); d.svc.hold = true; await d.send(1); await d.send(2); await d.send(3); d.svc.hold = false; await d.svc.speak(); await d.time.pass(21_000);
  const file = path.join(d.dir, 'diary-conversations', DAY, `${ID(2)}.json`);
  atomicJson(file, { ...d.row(2), answer: { state: 'waiting', with: ID(3) }, state: 'waiting' });
  atomicJson(path.join(d.dir, 'diary-conversations', 'mailbox.json'), { files: [`${DAY}/${ID(2)}.json`] });
  const again = diary(t, { dir: d.dir, time: clock(d.time.at) });
  await again.talk.resumeNotes(d.dir, again.svc.call); await again.time.pass(5 * 60_000);
  assert.deepEqual([again.asked(), again.box()], [[], []]);
});

test('following one that waits: told so, then where its answer stands; the newest gets the answer itself', async (t) => {
  const d = diary(t); d.svc.hold = true; await d.send(1); await d.send(2); await d.send(3);
  const older = await d.follow(2), newest = await d.follow(3), left = await d.follow(3); left.leave(); await settle();
  assert.deepEqual([types(older), older.done, left.done], [['waiting'], undefined, true]);
  await d.svc.speak(); await d.time.pass(21_000);
  assert.deepEqual([types(older), older.events[1].xid], [['waiting', 'with', 'done'], ID(3)]);
  await d.svc.speak();
  assert.deepEqual(types(newest), ['waiting', 'saved:words', 'answer', 'answered', 'saved:summary', 'done']);
  assert.deepEqual(types(await d.follow(2)), ['with', 'done']);
});

test('sent again while it waits or after its answer: nothing is asked twice', async (t) => {
  const d = diary(t); d.svc.hold = true; await d.send(1); await d.send(2); const at = d.row(2).entryTime; await d.send(3);
  assert.deepEqual(types(await d.send(2, { at })), ['saved:words', 'waiting', 'done']);
  await d.svc.speak(); assert.deepEqual(d.asked(), [[1], [2, 3]], 'he asked for it: no waiting for more'); await d.svc.speak();
  assert.deepEqual(types(await d.send(2, { at })), ['saved:words', 'with', 'done']); assert.equal(d.asked().length, 2);
});

test('the engine\'s maintenance goes first, and a missing note gives way to what waits', async (t) => {
  let shut = false; let inside = 0;
  const d = diary(t, { enter: () => { if (shut) throw new Error('maintenance'); inside += 1; return () => { inside -= 1; }; } });
  d.svc.hold = true; await d.send(1); await d.send(2); shut = true; await d.svc.speak(); await d.time.pass(25_000);
  assert.equal(d.asked().length, 1); shut = false; await d.time.pass(10_000); assert.equal(d.asked().length, 2);
  await d.svc.speak(); assert.equal(inside, 0);
});

test('more than twenty: twenty at a time, and none is left', async (t) => {
  const d = diary(t); d.svc.hold = true; for (let n = 1; n <= 31; n++) await d.send(n); d.svc.hold = false; await d.svc.speak(); await d.time.pass(10 * 60_000);
  assert.deepEqual([d.asked().map((x) => x.length), d.box(), new Set(d.asked().flat()).size], [[1, 20, 10], [], 31]);
});

test('two accounts: neither waits for the other, and neither sees the other', async (t) => {
  const a = diary(t); const b = diary(t, { time: a.time }); a.svc.hold = true; await a.send(1); await a.send(2); await b.send(3);
  assert.deepEqual([b.states(3), a.states(2), b.box()], [['complete'], ['waiting'], []]);
});

test('asked again for an older one: the answer stands under the newest all the same', async (t) => {
  const d = diary(t); d.svc.hold = true; await d.send(1); await d.stop(1); await d.send(2); await d.stop(2);
  const r = await d.send(1, { at: d.row(1).entryTime });
  assert.deepEqual([types(r), d.asked().at(-1)], [['saved:words', 'waiting', 'done'], [1, 2]]);
  await d.svc.speak(); assert.deepEqual(d.states(1, 2), ['with', 'complete']);
});

// What the first review found (#4917).
const again = (d, t) => diary(t, { dir: d.dir, svc: d.svc, time: d.time }); // the server was started anew
const mailbox = (d) => path.join(d.dir, 'diary-conversations', 'mailbox.json');
const alter = (d, n, change, day = DAY) => { const f = path.join(d.dir, 'diary-conversations', day, `${ID(n)}.json`); atomicJson(f, { ...JSON.parse(fs.readFileSync(f, 'utf8')), ...change }); };
const times = (d, n) => d.asked().filter((ids) => ids.includes(n)).length;

for (const how of ['broken', 'gone', 'empty']) test(`the box file is ${how} at a start: what waits still gets its answer`, async (t) => {
  const d = diary(t); d.svc.hold = true; await d.send(1); await d.send(2); await d.send(3);
  if (how === 'gone') fs.rmSync(mailbox(d)); else fs.writeFileSync(mailbox(d), how === 'broken' ? '{"files":["2030' : '');
  d.svc.hold = false; d.svc.asked.length = 0; d.time.timers.clear(); const e = again(d, t); await e.talk.resumeNotes(e.dir, e.svc.call); await e.time.pass(30 * 60_000);
  assert.deepEqual(e.states(2, 3), ['with', 'complete']);
});
test('it said "tried again by itself", then the server was started anew: it is', async (t) => {
  const d = diary(t); d.svc.away = 'busyModel'; await d.send(1); assert.equal(d.row(1).answer.again, true);
  d.time.timers.clear(); d.svc.away = null; const e = again(d, t); await e.talk.resumeNotes(e.dir, e.svc.call); await e.time.pass(60 * 60_000);
  assert.deepEqual(e.states(1), ['complete']);
});
test('stopped on an older day stays stopped, and the other one is tried again', async (t) => {
  const d = diary(t); d.svc.hold = true; await d.send(1, { day: '2030-05-01' }); await d.stop(1, '2030-05-01'); assert.equal(d.row(1, '2030-05-01').answer.state, 'stopped');
  d.svc.hold = false; d.svc.away = 'busyModel'; await d.send(2); d.svc.away = null; await d.time.pass(60 * 60_000);
  assert.deepEqual({ stopped: d.row(1, '2030-05-01').answer.state, other: d.row(2).answer }, { stopped: 'stopped', other: { state: 'complete', by: 'companion', shortened: false } });
});
test('sent again while its words wait for the storage, and its answer comes meanwhile: one answer', async (t) => {
  const d = diary(t); const real = d.svc.call; let slow = null, queued = true;
  d.svc.call = async (route, body, o) => { if (route.endsWith('/words') && N(body.id) === 2) { if (slow) await slow; return json({ ok: true, xid: body.id, queued, hash: 'h' }, queued ? 202 : 200); } return real(route, body, o); };
  const e = again(d, t); e.svc.hold = true; await e.send(1); await e.send(2); await e.send(3); await e.svc.speak(); await e.time.pass(21_000); // 2 and 3 are being answered
  let go; slow = new Promise((r) => { go = r; }); const text = e.row(2); e.ask({ exchangeId: ID(2), entryDay: DAY, entryTime: text.entryTime, message: text.message }); await settle();
  await e.svc.speak(); queued = false; go(); await settle(); e.svc.hold = false; for (const o of e.svc.open.splice(0)) o(); await e.time.pass(10 * 60_000);
  assert.deepEqual([times(e, 2), e.row(2).answer.state], [1, 'with']);
});
test('killed right after the answer was kept, for one that had waited for days: not answered again', async (t) => {
  const d = diary(t); d.svc.hold = true; await d.send(1); await d.send(2); await d.stop(1); d.time.timers.clear();
  // 48 hours later, in the evening in New York; UTC has the next day already
  d.time.at += 47 * 60 * 60_000; const D6 = '2030-05-06'; const later = again(d, t); later.svc.asked.length = 0; later.svc.open.length = 0;
  await later.send(3); await later.time.pass(130_000); const f = path.join(d.dir, 'diary-conversations', DAY, `${ID(2)}.json`), before = fs.readFileSync(f), box = fs.readFileSync(mailbox(d));
  await later.svc.speak(); assert.ok(later.row(3, D6).with.some((x) => x.includes(ID(2)))); fs.writeFileSync(f, before); fs.writeFileSync(mailbox(d), box); // killed right after the answer was kept: the others as they were
  later.time.timers.clear(); later.svc.hold = false; const n = times(later, 2); const e = again(d, t); await e.talk.resumeNotes(e.dir, e.svc.call); await e.time.pass(30 * 60_000);
  assert.equal(times(e, 2), n);
});
test('Stop while his words are being saved, and another answer is being made: it does not begin by itself', async (t) => {
  const d = diary(t); const real = d.svc.call; let go; const slow = new Promise((r) => { go = r; });
  d.svc.call = async (route, body, o) => { if (route.endsWith('/words') && N(body.id) === 2) await slow; return real(route, body, o); };
  const e = again(d, t); e.svc.hold = true; await e.send(1); await e.send(2); const said = await e.stop(2); go(); await settle(); await e.svc.speak(); e.svc.hold = false; for (const o of e.svc.open.splice(0)) o(); await e.time.pass(10 * 60_000);
  assert.equal(said.stopped, true); assert.deepEqual([times(e, 2), e.row(2).answer.state], [0, 'stopped']);
});
test('killed right after his words were saved: it still gets its answer', async (t) => {
  const d = diary(t); d.svc.hold = true; await d.send(1); await d.send(2); assert.deepEqual(d.box(), [1, 2]);
  alter(d, 2, { answer: { state: 'none' }, state: 'running' }); d.time.timers.clear(); d.svc.hold = false;
  const e = again(d, t); await e.talk.resumeNotes(e.dir, e.svc.call); await e.time.pass(30 * 60_000); assert.deepEqual(e.states(1, 2), ['with', 'complete']);
});
test('killed while his words were on their way: nothing is answered that may not be saved, and sent again it is', async (t) => {
  const d = diary(t); d.svc.hold = true; await d.send(1); alter(d, 1, { words: { state: 'pending' }, answer: { state: 'none' }, state: 'running' }); d.time.timers.clear(); d.svc.hold = false; d.svc.asked.length = 0;
  const e = again(d, t); await e.talk.resumeNotes(e.dir, e.svc.call); await e.time.pass(30 * 60_000); assert.deepEqual(e.asked(), []);
  await e.send(1, { at: e.row(1).entryTime }); assert.deepEqual([e.asked(), e.states(1)], [[[1]], ['complete']]);
});
test('his words are in the box before the record calls them saved', async (t) => {
  const d = diary(t); d.svc.hold = true; await d.send(1);
  const boxes = []; const write = fs.writeFileSync;
  t.mock.method(fs, 'writeFileSync', (file, data, ...o) => { let row = null; try { row = JSON.parse(String(data)); } catch { /* no record */ } if (row?.id === ID(2) && row.words?.state === 'saved') boxes.push(d.box()); return write(file, data, ...o); });
  await d.send(2); assert.deepEqual(boxes[0], [1, 2]);
});
test('thirty-one at the same moment: each saved, each answered once', async (t) => {
  const d = diary(t); await Promise.all(Array.from({ length: 31 }, (_, i) => d.send(i + 1))); await d.time.pass(20 * 60_000);
  for (let n = 1; n <= 31; n++) assert.equal(times(d, n), 1, `message ${n}`); assert.ok(d.states(...Array.from({ length: 31 }, (_, i) => i + 1)).every((s) => ['with', 'complete'].includes(s)));
});
test('a record that cannot be read stays, and holds nobody up', async (t) => {
  const d = diary(t); d.svc.hold = true; await d.send(1); await d.send(2); await d.send(3); fs.writeFileSync(path.join(d.dir, 'diary-conversations', DAY, `${ID(2)}.json`), '{'); d.svc.hold = false; await d.svc.speak(); await d.time.pass(5 * 60_000);
  assert.deepEqual([d.row(3).answer.state, d.box()], ['complete', [2]]);
});

// What the second review found.
const kill = (d) => { d.time.timers.clear(); d.svc.open.length = 0; };
const killedAfterKept = async (t) => { // 2 was read with 3, 3 is kept, 2 doesn't say so yet
  const d = diary(t); d.svc.hold = true; await d.send(1); await d.send(2); await d.send(3); await d.svc.speak(); await d.time.pass(21_000);
  const f = path.join(d.dir, 'diary-conversations', DAY, `${ID(2)}.json`), before = fs.readFileSync(f), box = fs.readFileSync(mailbox(d));
  await d.svc.speak(); fs.writeFileSync(f, before); fs.writeFileSync(mailbox(d), box); kill(d); d.svc.hold = false; return d;
};
test('killed after the answer was kept, then the page sends the message again: not answered twice', async (t) => {
  const d = await killedAfterKept(t), n = times(d, 2), e = again(d, t), row = e.row(2); const r = e.ask({ exchangeId: ID(2), entryDay: DAY, entryTime: row.entryTime, message: row.message }); await settle(); await e.time.pass(10 * 60_000);
  assert.deepEqual([times(e, 2), e.row(2).answer.state], [n, 'with'], types(r).join());
});
test('killed after the answer was kept: its record says so after the restart', async (t) => {
  const d = await killedAfterKept(t), e = again(d, t); await e.talk.resumeNotes(e.dir, e.svc.call); await e.time.pass(10 * 60_000); assert.equal(e.row(2).answer.state, 'with');
});
test('sent again while it is being read, then that answer comes or is stopped: it is neither lost nor doubled', async (t) => {
  for (const how of ['comes', 'stopped']) {
    const d = diary(t); d.svc.hold = true; await d.send(1); await d.send(2); await d.send(3); await d.svc.speak(); await d.time.pass(21_000); const row = d.row(2);
    d.ask({ exchangeId: ID(2), entryDay: DAY, entryTime: row.entryTime, message: row.message }); await settle(); assert.equal(d.row(2).answer.with, ID(3));
    if (how === 'stopped') { await d.stop(3); d.svc.hold = false; assert.deepEqual(d.states(2, 3), ['stopped', 'stopped']); await d.send(4); await d.time.pass(5 * 60_000); assert.deepEqual(d.states(2, 3, 4), ['with', 'with', 'complete']); } else {
      const real = d.svc.call; d.svc.hold = false; d.svc.open.splice(0).forEach((go) => go()); await settle(); void real; assert.deepEqual(d.states(2, 3), ['with', 'complete']); }
  }
});
test('the box file cannot be written: his saved words are not called unsaved', async (t) => {
  const d = diary(t); fs.mkdirSync(mailbox(d), { recursive: true }); let r; try { r = await d.send(1); await r.over; } catch (e) { r ??= { events: [] }; }
  assert.ok(!types(r).some((x) => x.startsWith('words_failed')), types(r).join()); assert.ok(types(r).includes('saved:words'), types(r).join());
});
test('killed while his words were being saved: nothing begins, nothing spins, and sent again it is answered once', async (t) => {
  const d = diary(t); d.svc.hold = true; await d.send(1); alter(d, 1, { words: { state: 'pending' }, answer: { state: 'none' }, state: 'running' }); atomicJson(mailbox(d), { files: [`${DAY}/${ID(1)}.json`] }); kill(d); d.svc.hold = false; d.svc.asked.length = 0;
  const e = again(d, t); await e.talk.resumeNotes(e.dir, e.svc.call); await e.time.pass(60 * 60_000); assert.deepEqual([e.asked(), e.time.timers.size], [[], 0]);
  const row = e.row(1); e.ask({ exchangeId: ID(1), entryDay: DAY, entryTime: row.entryTime, message: row.message }); await settle(); await e.time.pass(60_000); assert.deepEqual([e.asked(), e.row(1).answer.state], [[[1]], 'complete']);
});

test('the Diary or the talk was switched off meanwhile: nothing begins by itself, and nothing is lost', async (t) => {
  let on = true; const d = diary(t, { may: () => on }); d.svc.hold = true; await d.send(1); await d.send(2); on = false; await d.svc.speak(); await d.time.pass(20 * 60_000);
  assert.deepEqual([d.asked(), d.states(2), d.time.timers.size], [[[1]], ['waiting'], 0]);
  const e = diary(t, { dir: d.dir, time: d.time, may: () => on }); await e.talk.resumeNotes(e.dir, e.svc.call); await e.time.pass(20 * 60_000); assert.deepEqual(e.asked(), []);
  on = true; await e.send(3); await e.time.pass(60_000); assert.deepEqual(e.states(2, 3), ['with', 'complete']);
});

test('"Try again" pressed five times for a failed one while another answer is being made: it is answered once, with that one or right after it, and nothing else is asked', async (t) => {
  for (const day of [DAY, '2030-05-01']) { // on the same day it goes along by itself; on an older day it is answered alone
    const d = diary(t); d.svc.away = 'modelFailed'; await d.send(1, { day, at: `${DAY}T21:00:00-05:00` }); assert.equal(d.row(1, day).answer.state, 'failed');
    d.svc.away = null; d.svc.hold = true; await d.send(2); const told = [];
    for (let i = 0; i < 5; i += 1) { const r = d.ask({ exchangeId: ID(1), entryDay: day, entryTime: `${DAY}T21:00:00-05:00`, message: 'message 1' }); await settle(); told.push(types(r).join()); }
    assert.deepEqual([...new Set(told)], ['saved:words,waiting,done']); assert.equal(d.svc.open.length, 1, 'one answer at a time');
    await d.svc.speak(); if (day !== DAY) await d.svc.speak(); await d.time.pass(24 * 60 * 60_000);
    assert.deepEqual(d.asked(), day === DAY ? [[1], [1, 2]] : [[1], [2], [1]]); assert.deepEqual([d.row(1, day).answer.state, d.row(2).answer.state], [day === DAY ? 'with' : 'complete', 'complete']);
  }
});
