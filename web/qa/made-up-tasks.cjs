'use strict';
// The server's part for his tasks (rs/bins/noevia-server/src/novie_tab/tasks.rs) as the page's tests need it: the same routes, words and rules, with a made-up Novie who does what a test
// says. Supports independent flags for row 7 (line), row 8 (tell), row 9 (versions), and row 10 (files), all off by default so older-server behavior stays exact.
const crypto = require('node:crypto');
const HEAD = (id) => `[Noevia task ${id}]\n`, FOOT = '\n\n[Noevia: If you need one answer from me first, end with a last block.]';

function madeUpTasks({ now = () => Date.now(), flags: initialFlags = {} } = {}) {
  const all = new Map(), writes = new Map();
  const flags = {
    tell: !!initialFlags.tell,
    line: !!initialFlags.line,
    files: !!initialFlags.files,
    versions: !!initialFlags.versions,
  };
  const lineRows = [];
  const lineWords = new Map();
  const it = { on: true, reads: true, number: 1, asked: [], acts: [], flags };
  const changed = (t) => { it.number += 1; if (t) t.updated = Math.max(now(), t.updated + 1); };
  const line = (who, text, more = {}) => ({ message: `m_${crypto.randomBytes(8).toString('hex')}`, who, at: new Date(now()).toISOString(), text, cut: false, ...more });
  const withHer = (t) => t.state === 'waiting' || t.state === 'working' || t.state === 'checking' || (t.state === 'needs_you' && t.why === 'approval');
  const asks = (t) => t.state === 'needs_you' && !withHer(t), over = (t) => ['ready', 'put_off', 'failed', 'stopped', 'unclear'].includes(t.state);
  const queuedOf = (id) => (flags.line ? lineRows.find((r) => r.task === id) ?? null : null);
  const row = ({ talk: _, steps: _s, helps: _h, told: _t, versions: _v, ...t }) => {
    const queued = !!queuedOf(t.task);
    const can = t.can ?? {
      reply: over(t),
      stop: withHer(t) || asks(t),
      retry: over(t) && t.state !== 'ready',
      done: over(t),
      ...(flags.tell ? { tell: t.state === 'working' && !queued } : {}),
      ...(flags.versions ? { not_quite: !queued && t.state === 'ready', reopen: !queued && t.state === 'done' } : {}),
    };
    return { ...t, put_off: t.put_off ?? null, can };
  };
  const fullTask = (t) => ({
    ...row(t),
    talk: it.reads ? structuredClone(t.talk) : null,
    older: null,
    ...(flags.tell ? { steps: t.steps ?? null, helps: t.helps ?? null, told: structuredClone(t.told ?? []) } : {}),
    ...(flags.versions ? {
      versions: (t.versions ?? []).map((v) => ({
        version: v.version,
        round: v.round,
        at: v.at,
        summary: v.gone ? null : v.summary,
        cut: v.gone ? false : !!v.cut,
        kept: v.kept !== false,
        file_count: v.gone ? null : (v.file_count ?? v.files?.length ?? 0),
      })),
    } : {}),
  });
  const to = (t, state, more = {}) => { Object.assign(t, { state, why: null, question: null, choices: [], put_off: null, result: null, cut: false, stopping: false, since: now(), ...more }); changed(t); return t; };
  const says = (t, text, files = []) => { t.round += 1; t.talk.push(line('him', text, { along: [HEAD(t.task), FOOT], ...(flags.files && files.length ? { files } : {}) })); to(t, 'working'); };
  const find = (which) => { const t = all.get(which) ?? [...all.values()].find((x) => x.title === which); if (!t) throw new Error(`no such task: ${which}`); return t; };
  const pushVersion = (t, text) => {
    const vNum = (t.versions?.length ?? 0) + 1;
    t.versions = t.versions ?? [];
    t.versions.push({ version: vNum, round: t.round, at: now(), summary: text.slice(0, 500), text, cut: text.length > 500, kept: true, gone: false, file_count: 0, files: [] });
  };
  /** What Novie does, by the name of the task. */
  const hers = {
    asks: (which, question, choices = [], before = null) => { const t = find(which); t.talk.push(line('novie', `${before ? `${before}\n\n` : ''}TASK-QUESTION: ${question}${choices.map((c) => `\n- ${c}`).join('')}`)); return to(t, 'needs_you', { why: 'question', question, choices, result: before?.slice(0, 500) ?? null, cut: (before?.length ?? 0) > 500 }); },
    putsOff: (which, words, before = null) => { const t = find(which); t.talk.push(line('novie', `${before ? `${before}\n\n` : ''}TASK-NOT-NOW: ${words}`)); return to(t, 'put_off', { put_off: words, result: before?.slice(0, 500) ?? null, cut: (before?.length ?? 0) > 500 }); },
    ends: (which, text, more = {}) => { const t = find(which); t.talk.push(line('novie', text, more.made ? { made: more.made } : {})); const { made: _, ...rest } = more; pushVersion(t, text); return to(t, 'ready', { result: text.slice(0, 500), cut: text.length > 500, ...rest }); },
    is: (which, state, more = {}) => to(find(which), state, more),
    wantsToRun: (which) => to(find(which), 'needs_you', { why: 'approval' }),
    steps: (which, list, more = false) => { const t = find(which); t.steps = { more, list }; changed(t); return t; },
    helps: (which, list) => { const t = find(which); t.helps = list; changed(t); return t; },
    toldState: (which, writeId, state) => { const t = find(which); const x = (t.told ?? []).find((e) => e.write === writeId); if (x) x.state = state; changed(t); return t; },
    queueLine: (item) => { lineRows.push({ fits: true, since: now(), ...item }); it.number += 1; },
  };
  /** A task that is there already. */
  const add = (title, id = crypto.randomUUID(), files = []) => {
    const t = { task: id, title, round: 0, kept: true, updated: now(), talk: [], steps: null, helps: null, told: [], versions: [] };
    all.set(id, t);
    says(t, title, files);
    return t;
  };
  const no = (code, status = 409) => [status, { event: 'error', code, retry_after: null }];
  const linePayload = () => {
    const busy = [...all.values()].some(withHer);
    return { max: 20, why: busy ? 'busy' : null, rows: structuredClone(lineRows) };
  };
  /** One request of the page: the status and the answer. `open`: her unlock is good. */
  it.handle = (method, path, query, body, open) => {
    if (!it.on) return no('bad_request', 404);
    it.asked.push(`${method} ${path}`);
    if (path === '/task' && method === 'POST') {
      const { act, write, task, text, question, choice, files, before } = body, t = all.get(task);
      it.acts.push(body);
      const done = () => { writes.set(write, t); changed(t); return [200, open ? { task: row(t) } : { stopping: true }]; };
      if (act === 'stop') { if (!t) return no('not_found'); if (writes.has(write)) return done(); if (asks(t)) to(t, 'stopped'); else if (withHer(t)) t.stopping = true; else return no('moved_on'); return done(); }
      if (!open) return no('locked', 423);
      if (writes.has(write)) return [200, { task: row(writes.get(write)) }];

      if (act === 'tell') {
        if (!flags.tell) return no('bad_request', 400);
        if (!t || t.state !== 'working') return no('moved_on');
        t.told = [...(t.told ?? []), { write, text, state: 'waits' }];
        return done();
      }
      if (act === 'move') {
        if (!flags.line) return no('bad_request', 400);
        const from = lineRows.findIndex((r) => r.task === task);
        const toIdx = lineRows.findIndex((r) => r.task === before);
        if (from >= 0 && toIdx >= 0 && from !== toIdx) {
          const [moved] = lineRows.splice(from, 1);
          lineRows.splice(toIdx, 0, moved);
          it.number += 1;
        }
        writes.set(write, t ?? null);
        return [200, { line: linePayload() }];
      }
      if (act === 'take_back') {
        if (!flags.line) return no('bad_request', 400);
        const idx = lineRows.findIndex((r) => r.task === task);
        if (idx < 0) return no('not_found');
        lineRows.splice(idx, 1);
        const savedText = lineWords.get(task) ?? '';
        lineWords.delete(task);
        it.number += 1;
        return [200, { text: savedText, line: linePayload() }];
      }
      if (act === 'start') {
        if (!flags.line) return no('bad_request', 400);
        const idx = lineRows.findIndex((r) => r.task === task);
        if (idx < 0) return no('moved_on');
        const [item] = lineRows.splice(idx, 1);
        const busy = [...all.values()].some(withHer);
        if (busy) {
          lineRows.unshift(item);
          it.number += 1;
          return [200, { in_line: item, place: 1, line: linePayload() }];
        }
        const started = add(item.title, item.task);
        writes.set(write, started);
        it.number += 1;
        return [200, { task: row(started), line: linePayload() }];
      }
      if (act === 'not_quite' || act === 'reopen') {
        if (!flags.versions) return no('bad_request', 400);
        if (!t) return no('not_found');
        if (typeof text !== 'string' || !text.trim()) return no('text_required', 400);
        const expected = act === 'not_quite' ? 'ready' : 'done';
        if (t.state !== expected || queuedOf(t.task)) return no('moved_on');
        says(t, text.trim());
        return done();
      }

      const busy = [...all.values()].some((x) => withHer(x) && x !== t);
      const sentFiles = flags.files && Array.isArray(files) ? files : [];
      if (act === 'add') {
        if (busy) {
          if (flags.line && body.line) {
            const qId = crypto.randomUUID();
            const item = { task: qId, title: text.trim(), kind: 'add', since: now(), fits: true };
            lineRows.push(item);
            lineWords.set(qId, text.trim());
            it.number += 1;
            return [200, { in_line: item, place: lineRows.length, line: linePayload() }];
          }
          return no('one_at_a_time');
        }
        const mine = add(text.trim(), crypto.randomUUID(), sentFiles);
        writes.set(write, mine);
        changed(mine);
        return [200, { task: row(mine) }];
      }
      if (!t) return no('not_found');
      if (act === 'done') { if (!over(t) && t.state !== 'done') return no('moved_on'); to(t, 'done', { result: t.result }); return done(); }
      const allowEmptyReply = flags.files && act === 'reply' && sentFiles.length > 0;
      const words = act === 'answer' ? (asks(t) && question === t.round ? text ?? t.choices[choice] : null) : act === 'reply' ? (over(t) ? (text ?? (allowEmptyReply ? '' : null)) : null) : act === 'retry' && over(t) && t.state !== 'ready' ? t.talk.findLast((l) => l.who === 'him').text : null;
      if (words == null || (act === 'answer' && !String(words).trim())) return no('moved_on');
      if (busy) return no('one_at_a_time');
      says(t, words, sentFiles); return done();
    }
    if (!open) return no('locked', 423);
    if (path === '/task-write') return [200, { arrived: writes.has(query.write) }];
    if (path === '/task-version') {
      if (!flags.versions) return no('bad_request', 400);
      const t = all.get(query.task);
      const v = t?.versions?.find((x) => x.version === Number(query.version));
      return v ? [200, { task: t.task, version: v.version, round: v.round, at: v.at, text: v.gone ? null : v.text, cut: !!v.cut, kept: v.kept !== false, gone: !!v.gone, file_count: v.file_count ?? 0, files: v.files ?? [] }] : no('not_found');
    }
    if (path === '/tasks') {
      const rows = [...all.values()].sort((a, b) => b.updated - a.updated).map(row);
      return [200, {
        tasks: rows,
        needs_you: rows.filter((r) => r.state === 'needs_you').length,
        number: it.number,
        ...(flags.line ? { line: linePayload() } : {}),
        ...(flags.files ? { files: { max_count: 10, max_bytes: 25 * 1024 * 1024, accept: ['image/png', 'image/jpeg', 'image/gif', 'image/webp', 'text/plain'] } } : {}),
        ...(flags.versions ? { versions: true } : {}),
      }];
    }
    const t = all.get(query.task);
    return t ? [200, { task: fullTask(t) }] : no('not_found');
  };
  const allowedTypes = new Set(['image/png', 'image/jpeg', 'image/gif', 'image/webp', 'text/plain', 'text/markdown', 'text/csv', 'application/json']);
  /** Validates task upload metadata against server rules (PDFs refused with pdf_not_yet for first switch-on). */
  it.checkUpload = (said) => {
    const p = new URLSearchParams(said);
    if (p.get('for') !== 'task') return 'bad_type';
    const mime = p.get('type')?.trim().toLowerCase().split(';')[0];
    if (mime === 'application/pdf') return 'pdf_not_yet';
    if (mime && !allowedTypes.has(mime)) return 'bad_type';
    return null;
  };
  return Object.assign(it, { hers, add, find, all: () => [...all.values()], changed, lineRows, lineWords });
}
module.exports = { madeUpTasks, HEAD, FOOT };
