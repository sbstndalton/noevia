'use strict';
// Stub of the PLAN-TASKS-VERSIONS.md contract (rev 2, piece G) for client tests and browser QA.
// Made-up content only; never stores anything on disk.
const crypto = require('node:crypto');

const MAX_BYTES = 16 * 1024;
const UUID_RE = /^[0-9a-f]{8}(-[0-9a-f]{4}){3}-[0-9a-f]{12}$/;

function madeUpVersions({ now = () => Date.now() } = {}) {
  const tasks = new Map();
  const writes = new Map();
  const state = {
    /** Toggle false to simulate an older server without versions support. */
    versionsOn: true,
    /** Toggle true to simulate the waiting line ("line" on GET /tasks). */
    lineOn: false,
    /** Waiting-line rows (task ids queued for next turn). */
    lineRows: [],
    /** Toggle false to simulate missing/expired unlock (423 locked). */
    open: true,
    /** Toggle true to force 503 not_kept on POST /task writes. */
    notKept: false,
    /** Toggle true to simulate another task already running (409 one_at_a_time / in_line). */
    otherBusy: false,
    /** Toggle true to simulate a full waiting line (409 line_full). */
    lineFull: false,
    number: 1,
    acts: [],
    asked: [],
  };

  const bump = (t) => {
    state.number += 1;
    if (t) t.updated = Math.max(now(), t.updated + 1);
  };

  const isQueued = (id) => state.lineRows.some((r) => r.task === id);

  const addTask = (title, id = crypto.randomUUID(), initialState = 'ready') => {
    const t = {
      task: id,
      title,
      state: initialState,
      why: null,
      round: 1,
      question: null,
      choices: [],
      put_off: null,
      result: null,
      cut: false,
      kept: false,
      stopping: false,
      since: now(),
      updated: now(),
      allowed: null,
      helpers: null,
      step: null,
      /** Stored finished versions (oldest-first). Only pushed on ready result. */
      versions: [],
    };
    tasks.set(id, t);
    bump(t);
    return t;
  };

  /** Records a stored finished version (simulates her door finishing a reply). */
  const finishVersion = (idOrTitle, text, { files = [], fileCount = null, summary = undefined, cut = false, gone = false, kept = false } = {}) => {
    const t = find(idOrTitle);
    const version = t.versions.length + 1;
    const at = now();
    const computedSummary = text ? Array.from(text).slice(0, 500).join('') : null;
    const finalSummary = summary === undefined ? computedSummary : summary;
    const storedCount = fileCount === null ? files.length : fileCount;
    t.versions.push({
      version,
      round: t.round,
      at,
      summary: finalSummary,
      text,
      cut: cut || (!!text && Array.from(text).length > 500),
      kept,
      gone,
      fileCount: storedCount,
      files: files.map((f) => ({
        made: f.made,
        name: f.name,
        type: f.type || 'text/plain',
        size: f.size ?? 128,
      })),
    });
    t.state = 'ready';
    t.result = finalSummary;
    t.cut = cut;
    t.stopping = false;
    t.since = at;
    bump(t);
    return version;
  };

  const find = (idOrTitle) => {
    const t = tasks.get(idOrTitle) ?? [...tasks.values()].find((x) => x.title === idOrTitle);
    if (!t) throw new Error(`No such made-up task: ${idOrTitle}`);
    return t;
  };

  const rowOf = (t) => {
    const withHer = t.state === 'waiting' || t.state === 'working' || t.state === 'checking';
    const over = ['ready', 'put_off', 'failed', 'stopped', 'unclear'].includes(t.state);
    const queued = isQueued(t.task);
    const base = {
      task: t.task,
      title: t.title,
      state: t.state,
      why: t.why,
      round: t.round,
      question: t.question,
      choices: t.choices,
      put_off: t.put_off,
      result: t.result,
      cut: t.cut,
      kept: t.kept,
      stopping: t.stopping,
      since: t.since,
      updated: t.updated,
      allowed: t.allowed,
      helpers: t.helpers,
      step: t.step,
      can: {
        reply: over,
        stop: withHer || t.state === 'needs_you',
        retry: over && t.state !== 'ready',
        done: over,
        ...(state.versionsOn
          ? {
              not_quite: !queued && t.state === 'ready',
              reopen: !queued && t.state === 'done',
            }
          : {}),
      },
    };
    if (!state.versionsOn) return base;
    return {
      ...base,
      version_count: t.versions.length,
    };
  };

  const taskOf = (t) => {
    const row = rowOf(t);
    if (!state.versionsOn) return row;
    return {
      ...row,
      versions: t.versions.map((v) => ({
        version: v.version,
        round: v.round,
        at: v.at,
        summary: v.gone ? null : v.summary,
        cut: v.gone ? false : v.cut,
        kept: v.kept,
        file_count: v.gone ? null : v.fileCount,
      })),
    };
  };

  const err = (code, status = 409) => [status, { event: 'error', code, retry_after: null }];

  const handle = (method, pathname, query = {}, body = {}) => {
    state.asked.push(`${method} ${pathname}`);
    if (method === 'GET' && pathname === '/tasks') {
      if (!state.open) return err('locked', 423);
      const list = [...tasks.values()].sort((a, b) => b.updated - a.updated).map(rowOf);
      return [
        200,
        {
          tasks: list,
          needs_you: list.filter((r) => r.state === 'needs_you').length,
          number: state.number,
          ...(state.versionsOn ? { versions: true } : {}),
          ...(state.lineOn ? { line: { max: 20, why: state.otherBusy ? 'busy' : null, rows: state.lineRows } } : {}),
        },
      ];
    }

    if (method === 'GET' && pathname === '/task') {
      if (!state.open) return err('locked', 423);
      const t = tasks.get(query.task);
      if (!t) return err('not_found', 409);
      return [200, { task: { ...taskOf(t), talk: [], older: null } }];
    }

    if (method === 'GET' && pathname === '/task-version') {
      if (!state.open) return err('locked', 423);
      if (!state.versionsOn) return err('bad_request', 400);
      const id = query.task;
      const verNum = Number(query.version);
      if (!UUID_RE.test(id || '') || !Number.isSafeInteger(verNum) || verNum < 1) {
        return err('bad_request', 400);
      }
      const t = tasks.get(id);
      const v = t?.versions.find((x) => x.version === verNum);
      if (!v) return err('not_found', 409);
      return [
        200,
        {
          task: t.task,
          version: v.version,
          round: v.round,
          at: v.at,
          text: v.gone ? null : v.text,
          cut: v.gone ? false : v.cut,
          kept: v.kept,
          gone: v.gone,
          file_count: v.gone ? null : v.fileCount,
          files: v.gone ? [] : v.files.map((f) => ({ ...f })),
        },
      ];
    }

    if (method === 'POST' && pathname === '/task') {
      state.acts.push(body);
      const { act, write, task: id, text, line } = body || {};
      if (!UUID_RE.test(write || '') || !UUID_RE.test(id || '')) return err('bad_request', 400);
      const t = tasks.get(id);

      // Stop needs no unlock and always wins; never adds a version row.
      if (act === 'stop') {
        if (!t) return err('not_found', 409);
        if (t.state === 'waiting' || t.state === 'working' || t.state === 'checking') {
          t.stopping = true;
          t.state = 'stopped';
          bump(t);
        }
        writes.set(write, { act, task: id });
        return [200, state.open ? { task: taskOf(t) } : { stopping: true }];
      }

      if (!state.open) return err('locked', 423);
      if (!t) return err('not_found', 409);

      // Repeated write id simply confirms arrival (no other_text promised after restart).
      if (writes.has(write)) {
        return [200, { task: taskOf(t) }];
      }

      if (act === 'done') {
        if (!['ready', 'put_off', 'failed', 'stopped', 'unclear'].includes(t.state)) {
          return err('moved_on', 409);
        }
        t.state = 'done';
        t.since = now();
        writes.set(write, { act, task: id });
        bump(t);
        return [200, { task: taskOf(t) }];
      }

      if (act === 'not_quite' || act === 'reopen') {
        if (!state.versionsOn) return err('bad_request', 400);
        const allowedKeys = new Set(['act', 'write', 'task', 'text', 'line']);
        if (Object.keys(body).some((k) => !allowedKeys.has(k))) return err('bad_request', 400);
        if (typeof text !== 'string' || !text.trim() || text.includes('\0')) {
          return err('bad_request', 400);
        }
        if (Buffer.byteLength(text, 'utf8') > MAX_BYTES) return err('too_large', 413);
        const expected = act === 'not_quite' ? 'ready' : 'done';
        if (t.state !== expected || isQueued(id)) return err('moved_on', 409);

        const anotherBusy =
          state.otherBusy ||
          [...tasks.values()].some(
            (x) => x.task !== id && (x.state === 'waiting' || x.state === 'working' || x.state === 'checking'),
          );

        if (anotherBusy) {
          if (state.lineOn && line === true) {
            if (state.lineFull) return err('line_full', 409);
            const row = { task: id, title: t.title, kind: act, since: now(), fits: true };
            state.lineRows.push(row);
            writes.set(write, { act, task: id });
            bump(t);
            return [200, { in_line: row, place: state.lineRows.length }];
          }
          return err('one_at_a_time', 409);
        }

        if (state.notKept) return err('not_kept', 503);

        t.round += 1;
        t.state = 'waiting';
        t.stopping = false;
        t.since = now();
        writes.set(write, { act, task: id });
        bump(t);
        return [200, { task: taskOf(t) }];
      }

      return err('bad_request', 400);
    }

    return err('bad_request', 400);
  };

  return {
    state,
    addTask,
    finishVersion,
    find,
    rowOf,
    taskOf,
    handle,
    all: () => [...tasks.values()],
  };
}

module.exports = { madeUpVersions, MAX_BYTES };
