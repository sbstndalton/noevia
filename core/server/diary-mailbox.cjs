'use strict';
// The Diary's mailbox (diary-talk.cjs): which saved messages of an account have no answer yet, and when the next answer
// begins. One answer at a time for each account, to all that wait. Nothing here reads or writes his words: it holds the
// names of records ('<day>/<id>.json'), beside them on disk (diary-conversations/mailbox.json) so that a restart goes on.
const path = require('node:path');
const fs = require('node:fs');
const { atomicJson } = require('./workspace.cjs');

const FILE = 'mailbox.json';
const REL = /^\d{4}-\d{2}-\d{2}\/[0-9a-f-]{36}\.json$/;
/** More than one waits, or he is typing: the answer begins once it has been quiet for this long, and after LONGEST in any case. */
const QUIET_MS = 20_000, LONGEST_MS = 2 * 60_000;
/** No answer came: tried again by itself, later each time and then every ten minutes. For a reason that passes, a day long. */
const AGAIN_MS = [30_000, 2 * 60_000, 10 * 60_000];
const PASSING = new Set(['busyModel', 'companionAway', 'contextFailed', 'busy', 'modelNotServed']);
const PASSING_TRIES = 150, OTHER_TRIES = 3;
/** A message he stopped, or that got no answer, is read with a later one for this long. One that waits is never dropped. */
const OLD_MS = 36 * 60 * 60_000;
const MOST = 20;
const LOOK_BACK = 7; // days

/** `start(dir, row, call, diagnose)` begins the answer of a record; false: not now. `may()`: whether the account in scope still has
 *  its Diary and the talk; asked before each answer that nobody asked for. If not, everything stays as it is until he writes, or a restart. */
function createMailbox({ now = Date.now, setTimer = setTimeout, clearTimer = clearTimeout, log = console.warn, rowOf, isLive, start, close = () => undefined, may = () => true, paused = () => false }) {
  const boxes = new Map();
  const relOf = (row) => `${row.day}/${row.id}.json`;

  function boxOf(dir) {
    let box = boxes.get(dir);
    if (!box) {
      let kept = null;
      try { kept = JSON.parse(fs.readFileSync(path.join(dir, 'diary-conversations', FILE), 'utf8')).files; } catch { /* the records say it, below */ }
      if (!Array.isArray(kept)) kept = found(dir);
      box = { dir, rels: new Set((Array.isArray(kept) ? kept : []).filter((r) => typeof r === 'string' && REL.test(r))), busy: null, timer: null, came: 0, free: 0, typed: 0, now: false, tries: 0, again: 0, tired: false, call: null, diagnose: null, listeners: new Set() };
      boxes.set(dir, box);
    }
    return box;
  }
  /** The box file is gone or broken: the records of the last days say themselves that they wait. */
  function found(dir) {
    const rels = [];
    try {
      for (const day of fs.readdirSync(path.join(dir, 'diary-conversations')).filter((d) => /^\d{4}-\d{2}-\d{2}$/.test(d)).sort().slice(-LOOK_BACK))
        for (const name of fs.readdirSync(path.join(dir, 'diary-conversations', day))) {
          const rel = `${day}/${name}`;
          if (REL.test(rel)) try { const { answer } = rowOf(dir, rel) || {}; if (answer?.state === 'waiting' || answer?.again === true) rels.push(rel); } catch { /* cannot be read */ }
        }
    } catch { /* no talk yet */ }
    return rels;
  }
  /** A box that cannot be written holds nobody up: this process knows it, and after a restart the records say it (`found`). */
  const keep = (box) => { try { atomicJson(path.join(box.dir, 'diary-conversations', FILE), { files: [...box.rels].sort() }); } catch (e) { log(`[diary] the mailbox could not be written (${e?.code || e?.name || 'error'})`); } };
  function drop(box, rels) { let any = false; for (const rel of rels) any = box.rels.delete(rel) || any; if (any) keep(box); }

  /** The records without an answer, oldest first. What has one, or is gone, leaves the box here. */
  function open(box, except) {
    const found = [], over = [];
    for (const rel of box.rels) {
      if (rel !== except && isLive(box.dir, rel)) continue; // its words are being saved right now, or it is being answered
      let row;
      try { row = rowOf(box.dir, rel); } catch { continue; } // cannot be read now: it stays
      if (row?.deleting) continue; // he deletes it, and that isn't finished: nobody reads it
      const state = row?.answer?.state;
      if (!row || row.words?.state === 'failed' || row.words?.code === 'entryGone' || ['complete', 'with'].includes(state) || (['stopped', 'failed'].includes(state) && now() - row.startedAt > OLD_MS)) { if (rel !== except) over.push(rel); continue; }
      if (rel !== except && row.words?.state === 'pending') continue; // cut off before anybody knew that it is saved: the page sends it again
      if (rel !== except && answeredBy(box.dir, row)) { try { close(box.dir, row); } catch { continue; } over.push(rel); continue; }
      found.push(row);
    }
    if (over.length) drop(box, over);
    return found.sort((a, b) => a.startedAt - b.startedAt || (a.id < b.id ? -1 : 1));
  }
  /** Killed after the answer was kept and before this record said so: the other one names it. */
  function answeredBy(dir, row) {
    const id = row.answer?.with;
    if (!id) return null;
    for (const day of new Set([row.day, ...(/^\d{4}-\d{2}-\d{2}$/.test(row.answer.day) ? [row.answer.day] : []), new Date(now()).toISOString().slice(0, 10), new Date(Date.parse(`${row.day}T12:00:00Z`) + 24 * 60 * 60_000).toISOString().slice(0, 10)])) {
      try { const lead = rowOf(dir, `${day}/${id}.json`); if (lead?.answer?.state === 'complete' && Array.isArray(lead.with) && lead.with.includes(relOf(row))) return lead; } catch { /* not that day */ }
    }
    return null;
  }
  /** Written on the day it stands in. One he put on an older day is answered by itself. */
  const ownDay = (row) => String(row.entryTime).slice(0, 10) === row.day;
  /** Asks for an answer by itself: waiting, or cut off by a restart. Stopped and failed ones only go along. */
  const asks = (row) => row.answer?.again === true || !['stopped', 'failed'].includes(row.answer?.state);
  const together = (rows, row) => (ownDay(row) ? rows.filter(ownDay) : [row]);

  /** His message is saved and wants its answer. The others to answer with it, oldest first; null: it has to wait. */
  function take(dir, row, call, diagnose) {
    const box = boxOf(dir), rel = relOf(row);
    box.call = call; box.diagnose = diagnose; box.came = now(); box.typed = 0; box.tired = false;
    if (!box.rels.has(rel)) { box.rels.add(rel); keep(box); }
    if (box.busy) return null;
    const rows = open(box, rel), group = together(rows, row);
    if (group.at(-1)?.id !== row.id) return null; // the answer stands under the newest
    // Others wait for it to be quiet. After a failed try nothing is waited for: his new message is a reason to try now.
    if (!box.now && !box.again && rows.some((r) => r.id !== row.id && asks(r))) return null;
    clear(box);
    box.busy = rel; box.now = false; box.again = 0;
    for (const tell of [...box.listeners]) tell();
    return group.filter((r) => r.id !== row.id).slice(0, MOST - 1);
  }

  /** The answer of `row` has ended, one way or the other. True: it is tried again by itself. */
  function answered(dir, row) {
    const box = boxOf(dir), { state, code } = row.answer || {};
    box.busy = null; box.free = now(); box.again = 0;
    if (state === 'complete' || state === 'stopped' || ['entryGone', 'notSaved'].includes(code)) {
      box.tries = 0;
      if (state !== 'stopped') drop(box, [relOf(row)]);
      return false;
    }
    box.tries += 1;
    if (box.tries < (PASSING.has(code) ? PASSING_TRIES : OTHER_TRIES)) box.again = now() + (AGAIN_MS[box.tries - 1] ?? AGAIN_MS.at(-1));
    else { box.tries = 0; box.tired = true; } // until he writes, or asks for it
    return !box.tired;
  }

  function clear(box) { if (box.timer) clearTimer(box.timer); box.timer = null; }
  function wait(box, ms) {
    clear(box);
    box.timer = setTimer(() => { box.timer = null; next(box.dir); }, Math.max(0, ms));
    box.timer?.unref?.();
  }

  /** Begins the next answer, or says when to look again. */
  function next(dir) {
    const box = boxOf(dir);
    if (box.busy || !box.call || (box.tired && !box.now) || paused(dir)) return;
    try {
      if (!may()) return clear(box);
      const rows = open(box), at = now();
      const first = rows.find(asks);
      if (!first) return clear(box);
      if (!box.now && box.again > at) return wait(box, box.again - at);
      const group = together(rows, first);
      if (!box.now && !box.again && (group.filter(asks).length > 1 || at - box.typed < QUIET_MS)) {
        const until = Math.min(Math.max(box.came, box.typed) + QUIET_MS, Math.max(box.free, first.startedAt) + LONGEST_MS);
        if (until > at) return wait(box, until - at);
      }
      box.now = true; // for `take`, which the answer that begins here asks
      if (start(dir, group.at(-1), box.call, box.diagnose)) return;
    } catch (e) { log(`[diary] an answer could not begin (${e?.code || e?.name || 'error'})`); }
    box.now = false;
    wait(box, AGAIN_MS[0]);
  }

  /** Resolves when the next answer begins, or when the one who waits for it has gone. */
  function begins(dir, res) {
    const box = boxOf(dir);
    return new Promise((resolve) => {
      const over = () => { box.listeners.delete(over); res.off('close', over); resolve(); };
      box.listeners.add(over); res.on('close', over);
    });
  }

  return {
    take, answered, next, begins, answeredBy,
    /** Its words are saved now, or he stopped it before an answer began: it is in the box, and nothing begins by this. */
    along: (dir, row) => { const box = boxOf(dir), rel = relOf(row); if (!box.rels.has(rel)) { box.rels.add(rel); keep(box); } },
    /** The answer that was being made has ended without a word about it: what it was for waits as before. */
    letGo: (dir) => { boxOf(dir).busy = null; },
    /** These were deleted. */
    drop: (dir, rels) => { const box = boxOf(dir); drop(box, rels); for (const tell of [...box.listeners]) tell(); },
    /** He asked for it himself: it begins with the next look. */
    now: (dir) => { boxOf(dir).now = true; },
    typing: (dir) => { boxOf(dir).typed = now(); },
    waits: (dir) => { const box = boxes.get(dir); return !!box && (!!box.busy || !!box.timer); },
    /** After a start: what waited goes on. */
    resume: (dir, call) => { const box = boxOf(dir); box.call ||= call; if (box.rels.size) next(dir); },
  };
}

module.exports = { createMailbox, FILE, QUIET_MS, LONGEST_MS, AGAIN_MS };
