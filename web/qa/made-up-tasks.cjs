'use strict';
// The server's part for his tasks (rs/bins/noevia-server/src/novie_tab/tasks.rs) as the page's tests need it: the same routes, words and rules, with a made-up Novie who does what a test
// says. What the real one does is tested in rs/bins/noevia-server/tests/suite_2/novie_tab_tasks.rs. Made-up words only.
const crypto = require('node:crypto');
const HEAD = (id) => `[Noevia task ${id}]\n`, FOOT = '\n\n[Noevia: If you need one answer from me first, end with a last block.]';

function madeUpTasks({ now = () => Date.now() } = {}) {
  const all = new Map(), writes = new Map();
  const it = { on: true, reads: true, number: 1, asked: [], acts: [] };
  const changed = (t) => { it.number += 1; if (t) t.updated = Math.max(now(), t.updated + 1); };
  const line = (who, text, more = {}) => ({ message: `m_${crypto.randomBytes(8).toString('hex')}`, who, at: new Date(now()).toISOString(), text, cut: false, ...more });
  const withHer = (t) => t.state === 'waiting' || t.state === 'working' || t.state === 'checking' || (t.state === 'needs_you' && t.why === 'approval');
  const asks = (t) => t.state === 'needs_you' && !withHer(t), over = (t) => ['ready', 'failed', 'stopped', 'unclear'].includes(t.state);
  const row = ({ talk: _, ...t }) => ({ ...t, can: t.can ?? { reply: over(t), stop: withHer(t) || asks(t), retry: over(t) && t.state !== 'ready', done: over(t), delete: !withHer(t) } });
  const to = (t, state, more = {}) => { Object.assign(t, { state, why: null, question: null, choices: [], result: null, cut: false, stopping: false, since: now(), ...more }); changed(t); return t; };
  const says = (t, text) => { t.round += 1; t.talk.push(line('him', text, { along: [HEAD(t.task), FOOT] })); to(t, 'working'); };
  /** The app's own line, after a helper of hers is done: nothing of his is in it. */
  const told = (t) => { t.round += 1; t.talk.push(line('him', '', { along: [HEAD(t.task), '\n\n[Noevia: Your helper is done.]'] })); to(t, 'working'); };
  const find = (which) => { const t = all.get(which) ?? [...all.values()].find((x) => x.title === which); if (!t) throw new Error(`no such task: ${which}`); return t; };
  /** What Novie does, by the name of the task. */
  const hers = {
    asks: (which, question, choices = [], before = null) => { const t = find(which); t.talk.push(line('novie', `${before ? `${before}\n\n` : ''}TASK-QUESTION: ${question}${choices.map((c) => `\n- ${c}`).join('')}`)); return to(t, 'needs_you', { why: 'question', question, choices, result: before?.slice(0, 500) ?? null, cut: (before?.length ?? 0) > 500 }); },
    ends: (which, text, more = {}) => { const t = find(which); t.talk.push(line('novie', text, more.made ? { made: more.made } : {})); const { made: _, ...rest } = more; return to(t, 'ready', { result: text.slice(0, 500), cut: text.length > 500, ...rest }); },
    is: (which, state, more = {}) => to(find(which), state, more),
    helperDone: (which) => told(find(which)),
    wantsToRun: (which) => to(find(which), 'needs_you', { why: 'approval' }),
  };
  /** A task that is there already. */
  const add = (title, id = crypto.randomUUID()) => { const t = { task: id, title, round: 0, kept: true, updated: now() }; all.set(id, t); t.talk = []; says(t, title); return t; };
  const no = (code, status = 409) => [status, { event: 'error', code, retry_after: null }];
  /** One request of the page: the status and the answer. `open`: her unlock is good. */
  it.handle = (method, path, query, body, open) => {
    if (!it.on) return no('bad_request', 404);
    it.asked.push(`${method} ${path}`);
    if (path === '/task' && method === 'POST') {
      const { act, write, task, text, question, choice } = body, t = all.get(task);
      it.acts.push(body);
      const done = () => { writes.set(write, t); changed(t); return [200, open ? { task: row(t) } : { stopping: true }]; };
      if (act === 'stop') { if (!t) return no('not_found'); if (writes.has(write)) return done(); if (asks(t)) to(t, 'stopped'); else if (withHer(t)) t.stopping = true; else return no('moved_on'); return done(); }
      if (!open) return no('locked', 423);
      if (act === 'delete') { if (t && withHer(t)) return no('moved_on'); all.delete(task); for (const [w, x] of writes) if (x === t) writes.delete(w); changed(); return [200, { deleted: true }]; }
      if (writes.has(write)) return [200, { task: row(writes.get(write)) }];
      const busy = [...all.values()].some((x) => withHer(x) && x !== t);
      if (act === 'add') { if (busy) return no('one_at_a_time'); const mine = add(text.trim()); writes.set(write, mine); changed(mine); return [200, { task: row(mine) }]; }
      if (!t) return no('not_found');
      if (act === 'done') { if (!over(t) && t.state !== 'done') return no('moved_on'); to(t, 'done', { result: t.result }); return done(); }
      const words = act === 'answer' ? (asks(t) && question === t.round ? text ?? t.choices[choice] : null) : act === 'reply' ? (over(t) ? text : null) : act === 'retry' && over(t) && t.state !== 'ready' ? t.talk.findLast((l) => l.who === 'him').text : null;
      if (words == null) return no('moved_on');
      if (busy) return no('one_at_a_time');
      says(t, words); return done();
    }
    if (!open) return no('locked', 423);
    if (path === '/task-write') return [200, { arrived: writes.has(query.write) }];
    if (path === '/tasks') { const rows = [...all.values()].sort((a, b) => b.updated - a.updated).map(row); return [200, { tasks: rows, needs_you: rows.filter((r) => r.state === 'needs_you').length, number: it.number }]; }
    const t = all.get(query.task);
    return t ? [200, { task: { ...row(t), talk: it.reads ? structuredClone(t.talk) : null, older: null } }] : no('not_found');
  };
  return Object.assign(it, { hers, add, find, all: () => [...all.values()], changed });
}
module.exports = { madeUpTasks, HEAD, FOOT };
