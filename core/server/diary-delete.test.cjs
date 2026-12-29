'use strict';
// He deletes a message or a day of the Diary talk (diary-delete.cjs): the file first, then the record; whatever fails in between is
// never called deleted; and nothing that was still under way brings it back. Made-up words, days and accounts only.
const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs'), os = require('node:os'), path = require('node:path');
const { EventEmitter } = require('node:events');
const { createDiaryTalk } = require('./diary-talk.cjs');
const { atomicJson } = require('./workspace.cjs');
const jobs = require('./diary-jobs.cjs');

const DAY = '2030-05-04', NEXT = '2030-05-05', BEFORE = '2030-05-03';
const ID = (n) => `${String(n).padStart(8, '0')}-0000-4000-8000-000000000000`;
const N = (id) => Number(id.slice(0, 8));
const settle = async () => { for (let i = 0; i < 60; i++) await new Promise((r) => { setImmediate(r); }); };
const json = (body, status = 200) => new Response(JSON.stringify(body), { status });

/** The Diary service, with a file of its own: what it wrote once and no longer has, it writes never again. */
function service() {
  const s = { file: new Map(), once: new Set(), calls: [], asked: [], open: [], notes: [], hold: false, holdNote: false, refuse: null, onDelete: null, noAbort: false };
  const wait = (list, signal) => new Promise((go, no) => { list.push(go); if (!s.noAbort) signal?.addEventListener('abort', () => no(new Error('gone'))); });
  s.call = async (route, body, { signal } = {}) => {
    s.calls.push([route.split('/').at(-1), structuredClone(body)]);
    const there = s.file.get(body.id);
    if (route.endsWith('/words')) {
      if (s.holdWords) await s.holdWords;
      if (body.ask) return there ? json({ ok: true }) : s.once.has(body.id) ? json({ code: 'entryGone' }, 410) : json({ code: 'notSaved' }, 409);
      if (!there && s.once.has(body.id)) return json({ code: 'entryGone' }, 410);
      if (!there) { s.once.add(body.id); s.file.set(body.id, { day: body.entryDay, text: body.text, note: '' }); }
      return json({ ok: true, xid: body.id, queued: false, hash: 'h' });
    }
    if (route.endsWith('/delete')) {
      if (s.onDelete) await s.onDelete(body);
      if (s.refuse) { const r = s.refuse; s.refuse = null; if (r === 'lost') throw new Error('no connection'); return json({ code: r.code, changed: r.changed }, r.status); }
      const ids = body.wholeDay ? [...s.file].filter(([, e]) => e.day === body.entryDay).map(([id]) => id) : body.ids;
      for (const id of [...ids, ...body.ids]) { s.once.add(id); s.file.delete(id); }
      for (const n of body.notes) { const e = s.file.get(n.id); if (e && e.note === n.text) e.note = ''; }
      return json({ ok: true, gone: true });
    }
    if (route.endsWith('/summary')) {
      if (s.holdNote) await wait(s.notes, signal);
      const e = s.file.get(body.id);
      if (!e) return json({ code: 'entryGone' }, 410);
      e.note = `Note of: ${body.answer}`;
      return json({ ok: true, xid: body.id, text: e.note, edited: false });
    }
    const waiting = body.waiting || [];
    s.asked.push({ ids: [...waiting, body].map((m) => N(m.id)), body });
    if (s.hold) await wait(s.open, signal);
    const say = [{ type: 'diary', reply: `Answer to ${[...waiting, body].map((m) => m.text).join(' + ')}`, truncated: false, ...(waiting.length ? { answered: [...waiting, body].map((m) => m.id), gone: [], notSaved: [], corrected: {} } : {}) }, { type: 'done' }];
    return new Response(say.map((e) => `data: ${JSON.stringify(e)}\n\n`).join(''));
  };
  return s;
}

function diary(t, { dir, svc = service(), log = () => {}, endsMs } = {}) {
  const own = dir || fs.mkdtempSync(path.join(os.tmpdir(), 'talk-delete-'));
  if (!dir) t.after(() => fs.rmSync(own, { recursive: true, force: true }));
  const time = { at: Date.parse(`${DAY}T22:00:00-05:00`), timers: new Set() };
  const talk = createDiaryTalk({ now: () => time.at, setTimer: (run, ms) => { const x = { run, due: time.at + ms }; time.timers.add(x); return x; }, clearTimer: (x) => time.timers.delete(x), pause: async () => {}, log, endsMs });
  const ask = (body) => {
    const res = Object.assign(new EventEmitter(), { events: [], destroyed: false, writableEnded: false, write(line) { res.events.push(line); return true; }, end() { res.writableEnded = true; } });
    res.over = talk.handle({ res, body: { save: 'words-first', ...body }, dir: own, on: true, call: svc.call, json: (r, status, said) => { r.said = { status, ...said }; }, wire: { open() {}, frame: (e) => e, stop() {} } }).then(() => { res.done = true; return res.said; });
    return res;
  };
  const d = { dir: own, svc, time, talk, ask };
  d.later = async (ms) => { const end = time.at + ms; for (;;) { const x = [...time.timers].filter((y) => y.due <= end).sort((a, b) => a.due - b.due)[0]; if (!x) break; time.at = Math.max(time.at, x.due); time.timers.delete(x); x.run(); await settle(); } time.at = end; await settle(); };
  d.send = async (n, day = DAY, text = `words ${n}`) => { time.at += 1; const r = ask({ exchangeId: ID(n), entryDay: day, entryTime: `${day}T22:00:00-05:00`, message: text }); await settle(); return r; };
  d.delete = (n, day = DAY) => ask({ delete: true, exchangeId: ID(n), entryDay: day }).over;
  d.deleteDay = (day = DAY, asked) => ask({ delete: true, wholeDay: true, entryDay: day, ...(asked ? { asked: asked.map(ID) } : {}) }).over;
  d.finish = (day = DAY) => ask({ delete: true, finish: true, entryDay: day }).over;
  d.path = (n, day = DAY) => path.join(own, 'diary-conversations', day, `${ID(n)}.json`);
  d.row = (n, day = DAY) => { try { return JSON.parse(fs.readFileSync(d.path(n, day), 'utf8')); } catch { return null; } };
  d.read = async (day = DAY) => (await ask({ read: true, entryDay: day }).over).exchanges;
  /** Every byte that is kept beside the talk, for a word that must be nowhere. */
  d.kept = () => fs.readdirSync(own, { recursive: true, withFileTypes: true }).filter((e) => e.isFile()).map((e) => fs.readFileSync(path.join(e.parentPath, e.name), 'utf8')).join('\n');
  d.asked = () => svc.asked.map((a) => a.ids);
  return d;
}

test('the file first, then the record: only after the service said that it is gone', async (t) => {
  const d = diary(t); await d.send(1); await d.send(2);
  let then; d.svc.onDelete = () => { then = d.row(1); };
  assert.deepEqual(await d.delete(1), { status: 200, deleted: true });
  assert.deepEqual([then.content, then.deleting.wholeDay], ['Answer to words 1', false], 'the whole answer is still there while the file is written');
  assert.deepEqual([d.row(1), (await d.read()).map((r) => N(r.id)), d.kept().includes('words 1')], [null, [2], false]);
  assert.deepEqual(d.svc.calls.at(-1), ['delete', { entryDay: DAY, ids: [ID(1)], notes: [] }]);
  assert.equal(d.row(2).content, 'Answer to words 2');
});

for (const [name, refuse, status, code, changed] of [
  ['the storage is away', { status: 503, code: 'storageAway', changed: false }, 503, 'storageAway', false],
  ['the storage went away in the middle', { status: 503, code: 'storageAway', changed: true }, 503, 'storageAway', true],
  ['the login is refused', { status: 424, code: 'storageLogin', changed: false }, 424, 'storageLogin', false],
  ['the service is not there', 'lost', 503, 'companionAway', true],
  ['the service answers nonsense', { status: 200 }, 503, 'companionAway', true],
  ['an older service', { status: 404 }, 409, 'serviceTooOld', false],
  ['changed by hand', { status: 409, code: 'byHand', changed: false }, 409, 'byHand', false],
  ['a heading where another day may begin', { status: 409, code: 'unclear', changed: false }, 409, 'unclear', false],
]) test(`not deleted, and nothing says so: ${name}; the record stays, and the same again finishes it`, async (t) => {
  const d = diary(t); await d.send(1); d.svc.refuse = refuse;
  const said = await d.delete(1);
  assert.deepEqual([said.status, said.code, said.changed, said.deleted], [status, code, changed, undefined]);
  assert.deepEqual([d.row(1).content, d.row(1).deleting !== undefined], ['Answer to words 1', changed], 'marked only where it was begun');
  assert.equal((await d.read())[0].deletingNow, undefined);
  assert.deepEqual([await d.delete(1), d.row(1)], [{ status: 200, deleted: true }, null]);
});

test('a record that cannot be deleted is not called deleted', { skip: process.getuid?.() === 0 ? 'root may delete everything' : false }, async (t) => {
  const d = diary(t); await d.send(1);
  const folder = path.dirname(d.path(1));
  d.svc.onDelete = () => { fs.chmodSync(folder, 0o500); };
  const said = await d.delete(1); fs.chmodSync(folder, 0o700); d.svc.onDelete = null;
  assert.deepEqual([said.status, said.code, said.changed, d.row(1).content], [500, 'recordLeft', true, 'Answer to words 1']);
  assert.deepEqual([await d.delete(1), d.row(1)], [{ status: 200, deleted: true }, null]);
});

test('killed in the middle: nobody answers it, nothing goes on by itself, the page can say it, and the same again finishes it', async (t) => {
  const d = diary(t); d.svc.hold = true; await d.send(1); await d.send(2); d.svc.hold = false;
  d.svc.onDelete = () => new Promise(() => {}); void d.delete(2); await settle();
  const e = diary(t, { dir: d.dir, svc: Object.assign(d.svc, { onDelete: null }) });
  const calls = d.svc.calls.length;
  await e.talk.resumeNotes(e.dir, d.svc.call); await settle(); await e.later(24 * 60 * 60_000);
  assert.deepEqual(d.svc.calls.slice(calls).filter(([r]) => r === 'delete'), [], 'only he deletes');
  assert.deepEqual([e.asked().slice(1), e.row(2).answer.state, (await e.read()).find((r) => r.id === ID(2)).deleting.wholeDay], [[[1]], 'waiting', false]);
  assert.equal((await e.send(2)).said.code, 'deleting', 'and sent again it is not answered either');
  assert.deepEqual([await e.delete(2), e.row(2), e.row(1).answer.state], [{ status: 200, deleted: true }, null, 'complete']);
});

for (const noAbort of [false, true]) test(`deleted while it is being answered: the answer ${noAbort ? 'comes all the same' : 'ends'}, and nothing of it is kept`, async (t) => {
  const d = diary(t); d.svc.hold = true; d.svc.noAbort = noAbort;
  const page = await d.send(1); const going = d.delete(1); await settle();
  if (noAbort) { d.svc.open[0](); await settle(); }
  assert.deepEqual(await going, { status: 200, deleted: true });
  for (const go of d.svc.open) go();
  await settle(); await d.later(60 * 60_000);
  assert.deepEqual([d.row(1), d.kept().includes('words 1'), page.done, d.asked(), d.svc.file.size], [null, false, true, [[1]], 0]);
});

test('deleted while its note is being made: a late note changes nothing', async (t) => {
  const d = diary(t); d.svc.holdNote = true; await d.send(1);
  assert.equal(d.row(1).summary.state, 'running');
  assert.deepEqual(await d.delete(1), { status: 200, deleted: true });
  for (const go of d.svc.notes) go();
  d.svc.holdNote = false; await settle(); await d.later(24 * 60 * 60_000);
  assert.deepEqual([d.row(1), d.svc.file.size, d.svc.calls.filter(([r]) => r === 'summary').length, d.kept().includes('words 1')], [null, 0, 1, false]);
});

test('a note that is tried again later finds nothing to do', async (t) => {
  const d = diary(t); const call = d.svc.call; d.svc.call = (route, ...x) => (route.endsWith('/summary') ? json({}, 502) : call(route, ...x));
  await d.send(1); assert.equal(d.row(1).summary.state, 'failed');
  assert.equal((await d.delete(1)).deleted, true);
  d.svc.call = call; await d.later(24 * 60 * 60_000);
  assert.deepEqual([d.row(1), d.svc.calls.filter(([r]) => r === 'summary')], [null, []]);
});

test('one that waits in the mailbox is never read, and the others are answered without it', async (t) => {
  const d = diary(t); d.svc.hold = true; await d.send(1); await d.send(2); await d.send(3);
  assert.equal((await d.delete(2)).deleted, true);
  assert.equal(d.kept().includes(ID(2)), false, 'the box does not know it either');
  d.svc.hold = false; await settle(); await d.later(5 * 60_000);
  assert.deepEqual([d.asked(), d.kept().includes('words 2')], [[[1], [1, 3]], false], 'what was being written may have read it, so it began anew');
  assert.deepEqual([d.row(3).answer.state, d.row(1).answer], ['complete', { state: 'with', id: ID(3), day: DAY }]);
});

test('an answer that is being made has read the talk before it: it begins anew without what he deleted', async (t) => {
  const d = diary(t); await d.send(1); d.svc.hold = true; const page = await d.send(2);
  assert.deepEqual(d.svc.asked[1].body.talk.map((x) => x.user), ['words 1']);
  d.svc.onDelete = () => { d.svc.hold = false; };
  assert.equal((await d.delete(1)).deleted, true); await settle(); await d.later(60_000);
  assert.deepEqual([d.svc.asked[2].body.talk, d.row(2).content, page.events.map((e) => e.type).slice(-2)], [[], 'Answer to words 2', ['waiting', 'done']]);
});

/** 1 is answered; 2, 3 and 4 have one answer together, under 4. */
async function together(t) {
  const d = diary(t); d.svc.hold = true; await d.send(1); await d.send(2); await d.send(3); await d.send(4); d.svc.hold = false; d.svc.open.shift()(); await settle(); await d.later(60_000);
  assert.deepEqual([d.asked(), d.row(2).answer, d.row(4).content, d.svc.file.get(ID(4)).note.length > 0], [[[1], [2, 3, 4]], { state: 'with', id: ID(4), day: DAY }, 'Answer to words 2 + words 3 + words 4', true]);
  return d;
}

for (const n of [2, 4]) test(`an answer to several goes with ${n === 4 ? 'the one it stands under' : 'any of them'}: the others keep their words and can be asked again`, async (t) => {
  const d = await together(t), rest = [2, 3, 4].filter((x) => x !== n);
  assert.equal((await d.delete(n)).deleted, true);
  assert.deepEqual(rest.map((x) => [d.row(x).answer, d.row(x).content, d.row(x).with, d.row(x).summary, d.svc.file.get(ID(x)).note]), rest.map(() => [{ state: 'failed', code: 'answerDeleted' }, '', undefined, { state: 'none' }, '']));
  assert.deepEqual([d.kept().includes(`words ${n}`), d.row(1).content], [false, 'Answer to words 1']);
  await d.later(60 * 60_000); assert.equal(d.asked().length, 2, 'no answer begins that he did not ask for');
  await d.send(rest[1], DAY, `words ${rest[1]}`); await d.later(60_000);
  assert.deepEqual([d.asked()[2], d.row(rest[1]).content], [rest, `Answer to words ${rest[0]} + words ${rest[1]}`]);
});

test('a day: every record of it goes, also those of the old way, and no other day', async (t) => {
  const d = diary(t); await d.send(1, BEFORE); await d.send(2); await d.send(3); await d.send(4, NEXT);
  const old = jobs.start({ dir: d.dir }, { entryDay: DAY, exchangeId: 'made-up-old-exchange', message: 'words of the old way' }); old.event({ type: 'done' }); old.finish();
  fs.writeFileSync(`${d.path(2)}.123.tmp`, 'words 2, half written');
  fs.writeFileSync(`${d.path(8)}.123.tmp`, 'words 8, killed before its record was there');
  const before = [d.path(1, BEFORE), d.path(4, NEXT)].map((f) => fs.readFileSync(f, 'utf8'));
  assert.deepEqual(await d.deleteDay(), { status: 200, deleted: true });
  assert.deepEqual([fs.existsSync(path.dirname(d.path(2))), ['words 2', 'words 3', 'words 8', 'words of the old way'].filter((w) => d.kept().includes(w))], [false, []]);
  assert.deepEqual([d.path(1, BEFORE), d.path(4, NEXT)].map((f) => fs.readFileSync(f, 'utf8')), before);
  assert.deepEqual([...d.svc.file.keys()].map(N), [1, 4]);
  assert.deepEqual(d.svc.calls.at(-1), ['delete', { entryDay: DAY, ids: [ID(2), ID(3)], wholeDay: true, notes: [] }]);
});

test('a page that listens to one that waits is let go when its day is deleted', async (t) => {
  const d = diary(t); d.svc.hold = true; await d.send(1); await d.send(2);
  const page = d.ask({ follow: true, exchangeId: ID(2), entryDay: DAY }); await settle(); assert.equal(page.done, undefined);
  assert.equal((await d.deleteDay()).deleted, true); await settle();
  assert.deepEqual([page.done, page.events.map((e) => e.type)], [true, ['waiting', 'idle', 'done']]);
});

test('an answer over midnight: the one on the other day stays, words and all; a message whose answer went says so', async (t) => {
  const make = async () => { const d = diary(t); d.svc.hold = true; await d.send(1); await d.send(2); await d.send(3, NEXT); d.svc.hold = false; d.svc.open.shift()(); await settle(); await d.later(60_000); assert.deepEqual(d.row(3, NEXT).with, [`${DAY}/${ID(2)}.json`]); return d; };
  const one = await make(); const lead = fs.readFileSync(one.path(3, NEXT), 'utf8');
  assert.equal((await one.deleteDay(DAY)).deleted, true);
  assert.deepEqual([fs.readFileSync(one.path(3, NEXT), 'utf8') === lead, one.svc.calls.at(-1)[1].notes], [true, []]);
  const two = await make();
  assert.equal((await two.deleteDay(NEXT)).deleted, true);
  assert.deepEqual([two.row(2).answer, two.row(2).message, two.svc.file.has(ID(2))], [{ state: 'failed', code: 'answerDeleted' }, 'words 2', true]);
});

test('the page is told whether an answer on another day has a note, and the record does not change', async (t) => {
  for (const [how, want] of [['a note', true], ['being written', true], ['no note', undefined], ['failed', undefined]]) {
    const d = diary(t); const call = d.svc.call;
    if (how === 'being written') d.svc.holdNote = true;
    if (how === 'no note') d.svc.call = (route, b, x) => (route.endsWith('/summary') ? json({ ok: true, xid: b.id, text: '', edited: false, none: true }) : call(route, b, x));
    if (how === 'failed') d.svc.call = (route, ...x) => (route.endsWith('/summary') ? json({}, 502) : call(route, ...x));
    d.svc.hold = true; await d.send(1); await d.send(2); await d.send(3, NEXT); d.svc.hold = false; d.svc.open.shift()(); await settle(); await d.later(60_000);
    // Read as it lies there: a missing note would be made up for otherwise.
    const kept = fs.readFileSync(d.path(2), 'utf8'), said = await d.read(), row = said.find((r) => N(r.id) === 2);
    assert.deepEqual([how, row.answer], [how, { state: 'with', id: ID(3), day: NEXT, ...(want ? { note: true } : {}) }]);
    // A yes and nothing else: not a word of that day's message, answer or note, and all the rest is the record as it is kept.
    assert.equal(JSON.stringify(said).includes('words 3'), false); assert.equal(d.row(3, NEXT).content.includes('words 3'), true);
    const { note, ...answer } = row.answer; assert.deepEqual({ ...row, answer }, JSON.parse(kept)); assert.equal(note, want);
    assert.equal(fs.readFileSync(d.path(2), 'utf8'), kept);
    for (const go of d.svc.notes) go(); await settle();
  }
  const same = await together(t); assert.equal((await same.read()).some((r) => r.answer.note), false, 'on the same day the page sees it itself');
});

test('a double press is one deletion; pressed again later it is still deleted, and nothing else', async (t) => {
  const d = diary(t); await d.send(1); await d.send(2);
  assert.deepEqual(await Promise.all([d.delete(1), d.delete(1)]), [{ status: 200, deleted: true }, { status: 200, deleted: true }]);
  assert.equal(d.svc.calls.filter(([r]) => r === 'delete').length, 1);
  assert.deepEqual([await d.delete(1), d.row(2).content], [{ status: 200, deleted: true }, 'Answer to words 2']);
  assert.deepEqual((await Promise.all([d.deleteDay(), d.deleteDay()])).map((x) => x.deleted), [true, true]);
  assert.equal((await d.deleteDay()).code, 'noTalk');
});

test('two different ones at the same moment go one after the other', async (t) => {
  const d = await together(t); let at = 0, most = 0;
  d.svc.onDelete = async () => { most = Math.max(most, ++at); await settle(); at--; };
  assert.deepEqual((await Promise.all([d.delete(1), d.delete(2), d.delete(3)])).map((x) => x.deleted), [true, true, true]);
  assert.deepEqual([most, [1, 2, 3].map((n) => d.row(n)), d.row(4).answer.code], [1, [null, null, null], 'answerDeleted']);
});

test('the same id of another account stays', async (t) => {
  const svc = service(), a = diary(t, { svc }), b = diary(t); await a.send(1); await b.send(1);
  assert.equal((await a.delete(1)).deleted, true);
  assert.deepEqual([a.row(1), b.row(1).content, b.svc.file.size], [null, 'Answer to words 1', 1]);
});

test('a second device that sends it once more: told that it is gone, and no record is made of it', async (t) => {
  const d = diary(t); await d.send(1); await d.delete(1);
  const r = await d.send(1);
  assert.deepEqual([r.events.map((e) => `${e.type}:${e.code || ''}`), d.row(1), d.asked()], [['words_failed:entryGone', 'done:'], null, [[1]]]);
  assert.deepEqual((await d.ask({ follow: true, exchangeId: ID(1), entryDay: DAY }).over, d.row(1)), null);
});

test('what he sends while a day is being deleted is saved afterwards and stays', async (t) => {
  const d = diary(t); await d.send(1); let go; d.svc.onDelete = () => new Promise((r) => { go = r; });
  const going = d.deleteDay(); await settle(); const page = await d.send(2);
  assert.deepEqual([d.svc.file.has(ID(2)), (await d.read())[0].deletingNow], [false, true]);
  go(); await going; await settle();
  assert.deepEqual([page.done, d.row(1), d.row(2).content, [...d.svc.file.keys()].map(N)], [true, null, 'Answer to words 2', [2]]);
});

test('words that are just being saved: first they are, then they go', async (t) => {
  const d = diary(t); let go; d.svc.holdWords = new Promise((r) => { go = r; });
  await d.send(1); const going = d.delete(1); await settle(); go(); d.svc.holdWords = null;
  assert.equal((await going).deleted, true); await settle();
  assert.deepEqual([d.row(1), d.svc.file.size, d.asked()], [null, 0, []]);
});

test('entries that are not of this talk are refused, and nothing is asked of the service that changes anything', async (t) => {
  const d = diary(t); const id = ID(7);
  const old = jobs.start({ dir: d.dir }, { entryDay: DAY, exchangeId: id, message: 'words of the old way' });
  assert.deepEqual([(await d.delete(7)).code, (await d.deleteDay()).code], ['noTalk', 'noTalk']);
  await d.send(1); assert.equal((await d.deleteDay()).code, 'busy', 'one of the old way is being written');
  old.event({ type: 'done' }); old.finish();
  d.svc.file.set(ID(9), { day: DAY, text: 'by hand' }); assert.equal((await d.delete(9)).code, 'noTalk');
  for (const body of [{ entryDay: 'x', exchangeId: ID(1) }, { entryDay: DAY }, { entryDay: DAY, exchangeId: '../../x' }, { entryDay: '../..', wholeDay: true }, { entryDay: DAY, exchangeId: ID(1), wholeDay: true }]) assert.equal((await d.ask({ delete: true, ...body }).over).status, 400);
  assert.deepEqual([d.svc.calls.filter(([r]) => r === 'delete'), d.row(1).content, d.row(7).message], [[], 'Answer to words 1', 'words of the old way']);
});

test('the log says nothing of it', async (t) => {
  const said = []; const d = diary(t, { log: (x) => said.push(String(x)) }); await d.send(1); d.svc.refuse = 'lost'; await d.delete(1); await d.delete(1);
  assert.equal(said.some((x) => x.includes('words') || x.includes(ID(1)) || x.includes(DAY)), false);
});

test('no record goes without his asking, however old it is and whatever became of its entry', async (t) => {
  const d = diary(t); await d.send(1); d.svc.file.delete(ID(1));
  const row = d.row(1); atomicJson(d.path(1), { ...row, startedAt: 1 });
  await d.talk.resumeNotes(d.dir, d.svc.call); await d.read(); await d.later(400 * 24 * 60 * 60_000); await d.read();
  assert.equal(d.row(1).content, 'Answer to words 1');
});

test('half deleted, then the storage is still away: the mark stays, he can still finish it', async (t) => {
  const d = diary(t); await d.send(1);
  d.svc.onDelete = () => { d.svc.file.delete(ID(1)); };            // the file has lost it ...
  d.svc.refuse = { status: 503, code: 'storageAway', changed: true }; // ... and the second reading failed
  const one = await d.delete(1);
  d.svc.onDelete = null; d.svc.refuse = { status: 503, code: 'storageAway', changed: false }; // he presses again, still away
  const two = await d.delete(1);
  assert.ok(d.row(1).deleting, 'the mark is gone: the page hides the message, and answer, journal and search keep it');
  assert.equal(two.changed, true);
});

test('half deleted, and the mark stays, too, when the account is busy at the second press', async (t) => {
  const d = diary(t); await d.send(1);
  d.svc.refuse = 'lost'; await d.delete(1); assert.ok(d.row(1).deleting);
  const call = d.svc.call; d.svc.call = (r, ...x) => r.endsWith('/delete') ? json({ code: 'busy', changed: false }, 503) : call(r, ...x);
  await d.delete(1); assert.ok(d.row(1).deleting);
});

test('a day cut off when only a record of the old way is left can be finished', async (t) => {
  const d = diary(t); await d.send(1);
  const old = jobs.start({ dir: d.dir }, { entryDay: DAY, exchangeId: 'made-up-old-exchange', message: 'words of the old way' }); old.event({ type: 'done' }); old.finish();
  const of_ = path.join(path.dirname(d.path(1)), 'made-up-old-exchange.json'); atomicJson(of_, { ...JSON.parse(fs.readFileSync(of_, 'utf8')), startedAt: Date.parse('2031-01-01') });
  const real = fs.rmSync; let n = 0;
  fs.rmSync = (f, ...x) => { if (String(f).includes(DAY) && ++n === 2) throw Object.assign(new Error('x'), { code: 'EIO' }); return real(f, ...x); };
  let one; try { one = await d.deleteDay(); } finally { fs.rmSync = real; }
  const left = fs.readdirSync(path.dirname(d.path(1)));
  const two = await d.deleteDay();
  assert.equal(two.deleted, true);
});

test('another half deleted one is not said to be going on now', async (t) => {
  const d = diary(t); await d.send(1); await d.send(2); d.svc.refuse = 'lost'; await d.delete(1);
  let go; d.svc.onDelete = () => new Promise((r) => { go = r; }); const g = d.delete(2); await settle();
  const seen = await d.read(); go(); await g;
  assert.equal(seen.find((r) => r.id === ID(1)).deletingNow, undefined);
});

test('a day that was begun: "finish" takes what he was asked about then, and nothing written since', async (t) => {
  const d = diary(t); await d.send(1); await d.send(2); d.svc.refuse = 'lost'; await d.deleteDay(); const marked = d.row(1).deleting.at; await d.later(60_000);
  await d.send(3); assert.equal(d.row(3).answer.state, 'complete');
  assert.deepEqual([(await d.deleteDay()).code, (await d.deleteDay(DAY, [1, 2])).code, d.svc.file.has(ID(3))], ['newer', 'newer', true], 'the whole day would need the question again');
  assert.deepEqual(await d.finish(), { status: 200, deleted: true });
  assert.deepEqual(d.svc.calls.at(-1), ['delete', { entryDay: DAY, ids: [ID(1), ID(2)], begun: new Date(marked).toISOString(), notes: [] }], 'the service is told that it finishes a day, and since when');
  assert.deepEqual([d.row(1), d.row(2), d.row(3).content, d.svc.file.has(ID(3)), (await d.finish()).code], [null, null, 'Answer to words 3', true, 'noTalk']);
  assert.equal((await d.deleteDay(DAY, [3])).deleted, true);
  assert.equal(fs.existsSync(path.dirname(d.path(1))), false);
});

test('messages that came after the question are not taken with the day', async (t) => {
  const d = diary(t); await d.send(1); await d.send(2);
  assert.deepEqual([(await d.deleteDay(DAY, [1])).code, d.svc.calls.some(([r]) => r === 'delete'), d.row(1).deleting], ['newer', false, undefined]);
  assert.equal((await d.deleteDay(DAY, [1, 2])).deleted, true);
});

test('a message whose entry he took out by hand goes with its day, when the page names it', async (t) => {
  const d = diary(t); await d.send(1); await d.send(2); d.svc.file.delete(ID(1));
  assert.deepEqual([await d.deleteDay(DAY, [1, 2]), d.row(1), d.row(2)], [{ status: 200, deleted: true }, null, null]);
});

test('one that came while an answer was still ending is not taken with the day either', async (t) => {
  const d = diary(t); d.svc.hold = true; d.svc.noAbort = true; await d.send(1);
  const going = d.deleteDay(DAY, [1]); await settle();
  // Written by another process of the app, past everything this one holds back.
  atomicJson(d.path(2), { ...d.row(1), id: ID(2), message: 'words 2', answer: { state: 'none' }, state: 'complete' });
  d.svc.hold = false; for (const go of d.svc.open) go(); const said = await going;
  assert.deepEqual([said.code, said.changed, d.row(1).deleting, d.row(2).deleting, d.svc.calls.some(([r]) => r === 'delete')], ['newer', false, undefined, undefined, false]);
});

test('finished while he writes: the new one stays and is answered', async (t) => {
  const d = diary(t); await d.send(1); d.svc.refuse = 'lost'; await d.deleteDay(DAY, [1]); let go; d.svc.onDelete = () => new Promise((r) => { go = r; });
  const finished = d.finish(); await settle(); await d.send(2); go(); await finished; await settle(); await d.later(60_000);
  assert.deepEqual([d.row(1), d.row(2).answer.state, d.svc.file.has(ID(2))], [null, 'complete', true]);
});

test('half deleted: no later answer is given its words, nor those of one it was answered with', async (t) => {
  const d = await together(t);
  d.svc.refuse = 'lost'; await d.delete(1); d.svc.refuse = null; await d.send(5);
  const talk = d.svc.asked.at(-1).body.talk; assert.deepEqual(talk.map((x) => [x.user, x.also.map((y) => y.user)]), [['words 4', ['words 2', 'words 3']]]);
  // One of several, marked by an earlier try: its lead still names it.
  const row = d.row(2); atomicJson(d.path(2), { ...row, deleting: { at: 1, wholeDay: false } }); await d.send(6);
  assert.deepEqual(d.svc.asked.at(-1).body.talk[0].also.map((x) => x.user), ['words 3']);
});

test('the note of an answer to several ends when one of them is deleted, and none is made up later', async (t) => {
  const d = diary(t); d.svc.hold = true; await d.send(1); await d.send(2); await d.send(3); d.svc.hold = false; d.svc.holdNote = true; d.svc.open.shift()(); await settle(); await d.later(60_000);
  for (const go of d.svc.notes.splice(0, 1)) go(); await settle();
  assert.equal(d.row(3).summary.state, 'running');
  assert.equal((await d.delete(2)).deleted, true, 'not held up by the note');
  d.svc.holdNote = false; for (const go of d.svc.notes) go(); await settle(); await d.later(24 * 60 * 60_000);
  assert.deepEqual([d.row(3).summary, d.row(3).content, d.svc.file.get(ID(3)).note], [{ state: 'none' }, '', '']);
});

test('a note that is due is not made for a half deleted message, nor for any while something is being deleted', async (t) => {
  const d = diary(t); const call = d.svc.call; let away = true; d.svc.call = (route, ...x) => (route.endsWith('/summary') && away ? json({}, 502) : call(route, ...x));
  await d.send(1); await d.send(2); away = false; const notes = () => d.svc.calls.filter(([r]) => r === 'summary').map(([, b]) => N(b.id));
  let go; d.svc.onDelete = () => new Promise((r) => { go = r; }); d.svc.refuse = 'lost';
  const going = d.delete(1); await settle(); await d.later(31_000); assert.deepEqual(notes(), [], 'none while it runs');
  go(); await going; d.svc.onDelete = null; await d.later(24 * 60 * 60_000);
  assert.deepEqual([notes(), d.row(1).summary.state], [[2], 'failed'], 'and none for the half deleted one');
});

test('a later note of an answer on another day is not made from a message that is half deleted, nor from one that is gone', async (t) => {
  for (const half of [true, false]) {
    const d = diary(t); const call = d.svc.call; let away = true; d.svc.call = (route, ...x) => (route.endsWith('/summary') && away ? json({}, 502) : call(route, ...x));
    d.svc.hold = true; await d.send(1); await d.send(2); await d.send(3, NEXT); d.svc.hold = false; d.svc.open.shift()(); await settle(); await d.later(60_000);
    assert.deepEqual([d.row(3, NEXT).with, d.row(3, NEXT).summary.state], [[`${DAY}/${ID(2)}.json`], 'failed']);
    if (half) d.svc.refuse = 'lost'; await d.delete(2); assert.equal(!!d.row(2)?.deleting, half);
    away = false; await d.later(24 * 60 * 60_000);
    const made = d.svc.calls.filter(([r, b]) => r === 'summary' && b.id === ID(3)); assert.ok(made.length > 0 && d.row(3, NEXT).summary.state === 'saved');
    assert.deepEqual(made.map(([, b]) => JSON.stringify(b.waiting || []).includes('words 2')), made.map(() => false));
  }
});

test('an answer that had nothing worth a note goes like any other, with one of its messages', async (t) => {
  const d = diary(t); const call = d.svc.call; d.svc.call = (route, b, x) => (route.endsWith('/summary') ? json({ ok: true, xid: b.id, text: '', edited: false, none: true }) : call(route, b, x));
  d.svc.hold = true; await d.send(1); await d.send(2); await d.send(3); d.svc.hold = false; d.svc.open.shift()(); await settle(); await d.later(60_000);
  assert.deepEqual(d.row(3).summary, { state: 'saved', text: '', edited: false, none: true });
  assert.equal((await d.delete(2)).deleted, true);
  assert.deepEqual([d.row(2), d.row(3).summary, d.row(3).answer.code, d.svc.calls.at(-1)[1].notes], [null, { state: 'none' }, 'answerDeleted', [{ id: ID(3), text: '' }]]);
});

test('an answer that does not end in time: nothing is deleted, and nothing is marked', async (t) => {
  const d = diary(t, { endsMs: 30 }); d.svc.hold = true; d.svc.noAbort = true; await d.send(1);
  const said = await d.delete(1); assert.deepEqual([said.code, said.changed, d.row(1).deleting, d.svc.calls.some(([r]) => r === 'delete')], ['busy', false, undefined, false]);
  d.svc.hold = false; for (const go of d.svc.open) go(); await settle(); assert.equal((await d.delete(1)).deleted, true);
});

test('what a cut off write left beside a single record goes with it', async (t) => {
  const d = diary(t); await d.send(1); await d.send(2); fs.writeFileSync(`${d.path(1)}.77.tmp`, 'words 1, half written');
  assert.equal((await d.delete(1)).deleted, true); assert.equal(d.kept().includes('words 1'), false);
});

test('no room for the mark: nothing is asked of the service, and that is said', { skip: process.getuid?.() === 0 ? 'root may write everything' : false }, async (t) => {
  const d = diary(t); await d.send(1); const folder = path.dirname(d.path(1)); fs.chmodSync(folder, 0o500);
  const said = await d.delete(1); fs.chmodSync(folder, 0o700);
  assert.deepEqual([said.status, said.code, said.changed, d.svc.calls.some(([r]) => r === 'delete')], [503, 'busy', false, false]);
});

test('lines that stay in the day\'s file are told on', async (t) => {
  const d = diary(t); await d.send(1); const call = d.svc.call; d.svc.call = (r, ...x) => (r.endsWith('/delete') ? json({ ok: true, gone: true, left: true }) : call(r, ...x));
  assert.deepEqual(await d.deleteDay(), { status: 200, deleted: true, left: true });
});
