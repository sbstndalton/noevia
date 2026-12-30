'use strict';
// He deletes a message of the Diary talk, or a whole day: POST /api/chat { save: 'words-first', delete: true, entryDay, exchangeId | wholeDay }.
// With wholeDay `asked` names the messages he was asked about: if there are others by now, nothing is deleted and he is asked anew.
// `finish` instead of wholeDay goes on with a day that was begun: exactly the messages he was asked about then, nothing written since. The service gets the time of
// the mark (`begun`): what it had of the day then and the app has no record of goes too, once it stands in no file.
// Only on his own request; nothing here or elsewhere deletes a record by itself. In this order:
//   1. what is being made of it ends (an answer that has read it, its note), and nothing new begins for the account meanwhile
//   2. its record is marked: from here on nobody answers it, and after a crash the page can say that it isn't finished
//   3. the Diary service takes it out of the file, reads the file again and says that it is gone (services/diary/agent/deletion.py)
//   4. only then the record with the whole answer goes, and "deleted" is said
// Whatever fails before 4 leaves the record where it is, and the same request can be sent again. The mark is taken back only
// where the service says that nothing was changed, and never from a record that an earlier try had marked: that one may have.
// NOVIE: her own chat of the day would go between 1 and 3 (`erase`, wholeDay), after a touch of its own (`forget`). It is no part of this yet.
const fs = require('node:fs');
const path = require('node:path');
const { atomicJson } = require('./workspace.cjs');

const ENDS_MS = 30_000; // how long an answer may take to end
const TRIES = 3;
const UUID = /^[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$/;
const WORDS = {
  storageAway: 'The Diary storage cannot be reached. It is not deleted yet.',
  storageLogin: 'The Diary storage refused the saved login. It is not deleted yet.',
  busy: 'The Diary is busy. It is not deleted yet.',
  companionAway: 'The Diary service did not answer. It is not known whether it is deleted.',
  serviceTooOld: 'The Diary service is too old to delete; nothing was deleted.',
  byHand: 'It is not clear in the file where the entry begins or ends; nothing was deleted.',
  unclear: 'Another day may begin at a heading in the file of this day; nothing was deleted.',
  recordLeft: 'The stored answer could not be deleted yet.',
  newer: 'There are newer messages on this day than he was asked about; nothing was deleted.',
  noTalk: 'There is no message of the talk to delete here.',
};
const RESULT = { storageAway: 503, storageLogin: 424, busy: 503, companionAway: 503, serviceTooOld: 409, byHand: 409, unclear: 409, recordLeft: 500, newer: 409, noTalk: 409 };

/** `jobs(dir)`: the exchanges that run for an account. `post(call, route, payload)` as { status, body }. The rest is diary-talk.cjs's own. */
function createEraser({ now, log, box, jobs, post, recordAt, readRow, recordsOf, isTalk, runs, endsMs = ENDS_MS }) {
  /** Per account: what is being deleted, one after the other. */
  const work = new Map();
  const keyOf = (ask) => (ask.wholeDay ? ask.day : ask.finish ? `${ask.day} again` : `${ask.day}/${ask.id}`);
  const relOf = (row) => `${row.day}/${row.id}.json`;
  const failed = (code, changed) => Object.assign(new Error(WORDS[code]), { status: RESULT[code], code, changed });

  /** One deletion after the other for each account. The same one asked for twice at once is one. */
  function erase(dir, ask, call) {
    const key = keyOf(ask);
    const mine = work.get(dir) || { now: new Map(), last: Promise.resolve() };
    work.set(dir, mine);
    const same = mine.now.get(key);
    if (same) return same;
    const run = mine.last.then(() => one(dir, ask, call));
    const over = run.catch(() => undefined).then(() => {
      mine.now.delete(key);
      if (!mine.now.size) { work.delete(dir); box.next(dir); }
    });
    mine.last = over;
    // Told only when the account is open again, so that whoever reads next reads the end of it.
    const said = over.then(() => run);
    mine.now.set(key, said);
    return said;
  }

  async function one(dir, { day, id, wholeDay, finish, asked }, call) {
    /** Without a list only a day that nothing was begun of can be meant whole. */
    const newer = (rows) => wholeDay && rows.some((row) => isTalk(row) && !row.deleting && (asked ? !asked.includes(row.id) : rows.some((x) => x.deleting)));
    const listed = () => (finish ? recordsOf(dir, day).filter((row) => row.deleting?.wholeDay) : wholeDay ? recordsOf(dir, day) : [readRow(recordAt(dir, `${day}/${id}.json`))].filter(Boolean));
    const first = listed();
    if (finish ? !first.length : wholeDay ? !first.some((row) => isTalk(row) || row.deleting) : first.length && !isTalk(first[0])) throw failed('noTalk', false);
    if (!first.length) return already(day, id, call);
    if (newer(first)) throw failed('newer', false);
    if (first.some((row) => !jobs(dir).some((job) => job.row.id === row.id) && runs(dir, relOf(row)))) throw failed('busy', false); // one of the old way is being written
    await quiet(dir, new Set(first.map((row) => row.id)));
    const rows = listed();
    if (!rows.length) { if (wholeDay || finish) throw failed('noTalk', false); return already(day, id, call); }
    if (newer(rows)) throw failed('newer', false);
    const { answers, others } = shared(dir, rows);

    // What an earlier try had marked may have left the file already, whatever this one finds: its mark stays.
    const begun = new Set(rows.filter((row) => row.deleting).map((row) => row.id));
    const unmark = () => { for (const row of rows) if (!begun.has(row.id) && row.deleting) { delete row.deleting; atomicJson(recordAt(dir, relOf(row)), row); } };
    try {
      for (const row of rows) if (!begun.has(row.id)) { atomicJson(recordAt(dir, relOf(row)), { ...row, deleting: { at: now(), wholeDay: wholeDay === true } }); row.deleting = { at: now(), wholeDay: wholeDay === true }; }
    } catch (e) { // no room for the mark: nothing was asked of the service yet
      log(`[diary] a deletion could not begin (${e?.code || e?.name || 'error'})`);
      try { unmark(); } catch { /* one that keeps its mark can be finished */ }
      throw failed('busy', begun.size > 0);
    }
    const { status, body } = await post(call, '/api/entries/delete', { entryDay: day, ids: [...new Set(rows.map((row) => (isTalk(row) ? row.id : row.xid)).filter((x) => UUID.test(x || '')))], ...(wholeDay ? { wholeDay: true } : finish ? { begun: new Date(Math.max(...rows.map((row) => row.deleting.at))).toISOString() } : {}),
      notes: answers.map((row) => ({ id: row.id, text: String(row.summary?.text || '') })) }, 64 * 1024, TRIES);
    if (!(status === 200 && body?.ok === true && body.gone === true)) {
      const code = [404, 405].includes(status) ? 'serviceTooOld' : status === 424 ? 'storageLogin' : status === 409 && ['byHand', 'unclear'].includes(body?.code) ? body.code : status === 503 && ['busy', 'storageAway'].includes(body?.code) ? body.code : 'companionAway';
      const changed = !(code === 'serviceTooOld' || body?.changed === false);
      if (!changed) unmark();
      throw failed(code, changed || begun.size > 0);
    }
    try {
      // Whoever shared the answer first: a crash in between never leaves one that points to an answer that is gone.
      for (const row of [...answers, ...others]) {
        delete row.with;
        atomicJson(recordAt(dir, relOf(row)), Object.assign(row, { answer: { state: 'failed', code: 'answerDeleted' }, summary: { state: 'none' }, content: '', state: 'failed', updatedAt: now() }));
        box.along(dir, row); // read with the next message, as any other without an answer
      }
      for (const row of rows) drop(recordAt(dir, relOf(row)));
      if (wholeDay) empty(path.dirname(recordAt(dir, `${day}/x`)));
      else if (finish) try { fs.rmdirSync(path.dirname(recordAt(dir, `${day}/x`))); } catch (e) { if (e.code !== 'ENOTEMPTY') throw e; }
    } catch (e) {
      log(`[diary] a record could not be deleted (${e?.code || e?.name || 'error'})`);
      throw failed('recordLeft', true);
    }
    box.drop(dir, rows.map(relOf));
    return { deleted: true, ...(body.left === true ? { left: true } : {}) };
  }

  /** No record: deleted a moment ago (a second press, another device), or an entry this talk doesn't know. The service says which. */
  async function already(day, id, call) {
    const { status } = await post(call, '/api/entries/words', { ask: true, id, entryDay: day, entryTime: `${day}T12:00:00Z` }, 64 * 1024, TRIES);
    if (status === 410 || status === 409) return { deleted: true }; // 409: it never got there, so there is nothing of it
    throw failed(status === 200 || status === 202 ? 'noTalk' : 'companionAway', false);
  }

  /** Every answer that is being made ends and waits again: it may have read what goes. So does a note of what goes. */
  async function quiet(dir, ids) {
    const mine = jobs(dir);
    const leads = new Set(mine.filter((job) => (job.row.with || []).some((rel) => ids.has(rel.slice(11, -5)))).map((job) => job.row.id));
    const wait = mine.filter((job) => job.row.answer.state !== 'complete' || ids.has(job.row.id) || leads.has(job.row.id));
    for (const job of wait) job.cancel();
    let timer;
    const late = new Promise((r) => { timer = setTimeout(r, endsMs, true); });
    const over = await Promise.race([Promise.all(wait.map((job) => job.over)).then(() => false), late]);
    clearTimeout(timer);
    if (over) throw failed('busy', false);
  }

  /** Answers that were for several messages. `answers`: records of the same day that stay and hold one that was also for a message
   *  that goes. `others`: messages that stay and have their answer in one of those, or in one that goes. An answer that stands on
   *  another day stays there with all it says. */
  function shared(dir, rows) {
    const go = new Set(rows.map(relOf)), answers = new Map(), others = new Map();
    const at = (rel) => { try { return readRow(recordAt(dir, rel)); } catch { return null; } };
    const members = (lead) => { for (const rel of Array.isArray(lead.with) ? lead.with : []) if (!go.has(rel) && !others.has(rel)) { const row = at(rel); if (row && (row.answer?.id === lead.id || row.answer?.with === lead.id)) others.set(rel, row); } };
    for (const row of rows) {
      if (row.answer?.state === 'complete') members(row);
      const lead = row.answer?.state === 'with' ? at(`${row.answer.day || row.day}/${row.answer.id}.json`) : row.answer?.with ? box.answeredBy(dir, row) : null;
      if (lead && lead.day === row.day && !go.has(relOf(lead)) && !answers.has(relOf(lead))) { answers.set(relOf(lead), lead); members(lead); }
    }
    return { answers: [...answers.values()], others: [...others.values()] };
  }

  /** The file, and what a write that was cut off may have left beside it. */
  function drop(file) {
    const own = path.basename(file), dir = path.dirname(file);
    for (const name of fs.readdirSync(dir)) if (name === own || (name.startsWith(`${own}.`) && name.endsWith('.tmp'))) fs.rmSync(path.join(dir, name));
    if (fs.existsSync(file)) throw Object.assign(new Error('still there'), { code: 'STILL_THERE' });
  }
  function empty(dir) {
    for (const name of fs.readdirSync(dir)) if (/^[a-zA-Z0-9-]{16,80}\.json(?:\.\d+\.tmp)?$/.test(name)) fs.rmSync(path.join(dir, name));
    try { fs.rmdirSync(dir); } catch (e) { if (e.code !== 'ENOTEMPTY') throw e; }
  }

  return {
    erase,
    /** Something is being deleted for this account: no answer and no note begins. */
    busy: (dir) => work.has(dir),
    /** This very message is being deleted now, by itself or with its day; one of an earlier try is not. */
    now: (dir, row) => { const mine = work.get(dir)?.now; return !!mine && (mine.has(`${row.day}/${row.id}`) || mine.has(row.day) || (row.deleting?.wholeDay === true && mine.has(`${row.day} again`))); },
    /** Resolves when nothing is being deleted any more. */
    async over(dir) { while (work.has(dir)) await work.get(dir).last; },
  };
}

module.exports = { createEraser, WORDS };
