'use strict';
// The made-up door's tasks (section 27 of its format): the store, the state worked out from it, what he can do, and a made-up Novie who does only what a test
// tells her (`door.set({ hers: [...] })`), or plays one task from start to finish when his words hold #plays. No real words, no connection to anything.
const crypto = require('node:crypto');

const LETTERS = 'abcdefghijklmnopqrstuvwxyz0123456789';
const newTask = () => `k_${Array.from(crypto.randomBytes(10), (b) => LETTERS[b % 36]).join('')}`;
const small = (kind) => `${kind}_${crypto.randomBytes(8).toString('hex')}`;
const UUID = /^[0-9a-f]{8}(-[0-9a-f]{4}){3}-[0-9a-f]{12}$/i;
const CLOSED = ['done', 'resting', 'stopped', 'declined'];
const PAGE = 50, KEPT = 500, OPEN = 50, SHOWN = 100;

/** The shapes of the requests, in the door's own words for them. */
const shapes = ({ anId, text, whole, pass }) => {
  const write = (v) => typeof v === 'string' && UUID.test(v), task = (v) => typeof v === 'string' && /^k_[a-z0-9]{10}$/.test(v);
  const files = (v) => Array.isArray(v) && v.length > 0 && v.length <= 10 && v.every(anId) && new Set(v).size === v.length;
  return {
    tasks: [[{}, { ...pass, before: anId }]],
    task: [[{ task }, { ...pass, before: anId }]],
    'task-add': [[{ write, text: text(8000) }, { ...pass, files, chat: anId }]],
    'task-reply': [[{ write, task, text: text(8000) }, { ...pass, files }]],
    'task-answer': [[{ write, task, question: anId, choice: whole(0, 3) }, pass], [{ write, task, question: anId, text: text(8000) }, pass]],
    'task-retry': [[{ write, task }, pass]],
    'task-done': [[{ write, task }, pass]],
    'task-stop': [[{ write, task }, pass]],
    'task-opened': [[{ write, task, outcome: whole(1, 2 ** 53) }, pass]],
  };
};

/**
 * `door`: its open talk and its history. `needPass`/`has`: whether this browser has opened her. `attach`: a file of hers, as under a message. `begin`: she writes first.
 */
function makeTasks({ door, Problem, stamp, needPass, has, attach, begin, takeFiles, stepMs }) {
  const tasks = new Map(), writes = new Map();
  let number = 0;
  const touch = (t) => { number += 1; t.updated = Date.now(); };
  const aTask = (id) => { const t = tasks.get(id); if (!t) throw new Problem('not_found'); return t; };
  const open = (t) => t.questions.filter((q) => q.answer === null);
  /** An end leaves no question open, as at her real door; the record keeps it without an answer. */
  const shut = (t) => { for (const q of open(t)) q.answer = undefined; };

  /** The first that fits, as the format has it. Nothing else says what a task is. */
  const stateOf = (t) => {
    if (open(t).length) return 'needs_you';
    if (t.running) return t.silent ? 'checking' : 'working';
    if (t.queued) return 'waiting';
    return t.ended ?? (t.outcome ? 'ready' : 'offered');
  };
  /** After anything that may change it: when the state is another one, it begins now. */
  const settle = (t) => { const now = stateOf(t); if (now !== t.was) { t.was = now; t.since = Date.now(); } touch(t); };
  const note = (t, who, kind, more = {}) => {
    const entry = { entry: small('n'), who, at: stamp(Date.now()), kind, text: null, files: [], ...more };
    t.record.push(entry);
    if (t.record.length > KEPT) t.record.shift();
    return entry;
  };
  /** The word of an event is its text, as at her real door. */
  const happened = (t, who, event) => note(t, who, 'event', { text: event });

  const can = (t) => {
    const state = stateOf(t);
    return { reply: !t.stopping, stop: ['needs_you', 'working', 'checking', 'waiting'].includes(state) && !t.stopping, retry: state === 'failed', done: !['done', 'declined'].includes(state) && !t.stopping };
  };
  const row = (t) => {
    const state = stateOf(t);
    return {
      event: 'task', task: t.id, title: t.title, whose: t.whose, origin: t.origin, state, ...(state === 'needs_you' && open(t)[0].fixed ? { fixed: open(t)[0].fixed } : {}), since: stamp(state === 'working' ? t.running : t.since), updated: stamp(t.updated), line: t.line,
      closing: state === 'done' ? t.closing : null, question: state === 'needs_you' ? open(t)[0].text : null, reason: ['failed', 'declined', 'resting'].includes(state) ? t.reason : null,
      again: t.again && state === 'waiting', stopping: t.stopping, made: t.files.length, picture: t.files.find((f) => f.type.startsWith('image/') && f.type !== 'image/svg+xml') ?? null, outcome: t.outcome, opened: t.opened, can: can(t), from: t.from, ...door.falsely?.task,
    };
  };
  const whole = (t, { before, ...more } = {}) => {
    const end = before === undefined ? t.record.length : t.record.findIndex((e) => e.entry === before);
    if (end < 0) throw new Problem('not_found');
    const start = Math.max(0, end - PAGE);
    return [{ ...row(t), promise: t.promise, steps: t.steps, record: t.record.slice(start, end), files: t.files, older: start > 0 ? t.record[start].entry : null, ...more, ...door.falsely?.whole }];
  };
  const attention = () => {
    const all = [...tasks.values()], count = (state, more = () => true) => all.filter((t) => stateOf(t) === state && more(t)).length, unopened = (t) => t.opened < t.outcome;
    return { needs_you: count('needs_you'), ready_unopened: count('ready', unopened), failed_unopened: count('failed', unopened), questions_outside: door.outside ?? 0, ...door.falsely?.attention };
  };

  /** What is owed to the talk a task began in: laid there at once while that talk is open, else once when it opens. */
  const owed = [];
  const lay = () => { for (const it of owed.splice(0)) if (it.chat === door.chat) begin(it.text, { back: it.back }); else owed.push(it); };
  const owe = (t, text, back) => { if (t.from) { owed.push({ chat: t.from.chat, text, back: { task: t.id, turn: t.turn, ...back } }); lay(); } };
  /** As the door has it when it hands out the line. */
  const backNow = (back) => {
    if (back.kind !== 'question') return back;
    const q = tasks.get(back.task)?.questions.find((x) => x.entry === back.question);
    return { ...back, answer: q?.answer ?? null, ...(q?.fixed ? { fixed: q.fixed } : {}) };
  };

  const make = ({ id = newTask(), title, whose = 'him', origin = 'asked', chat = null, message = null, promise = null, steps = [], line = null, first = null }) => {
    if ([...tasks.values()].filter((t) => !CLOSED.includes(stateOf(t))).length >= OPEN) throw new Problem('too_many');
    const now = Date.now();
    const t = { id, title, whose, origin, promise, steps: steps.map((words) => ({ step: small('s'), words, state: 'todo', detail: null, since: null, ended: null })), line, closing: null, reason: null, again: false, stopping: false, queued: true, running: null,
      ended: null, questions: [], record: [], files: [], outcome: 0, opened: 0, turn: 1, from: chat ? { chat, message } : null, since: now, updated: now, was: 'waiting' };
    tasks.set(id, t);
    if (first) note(t, 'him', 'reply', first);
    settle(t);
    return t;
  };
  /** A new turn: what was decided before counts no longer, and the record keeps it. */
  const next = (t) => { t.ended = null; t.reason = null; t.closing = null; t.queued = true; t.turn += 1; };
  const endRound = (t) => { t.running = null; t.silent = false; t.stopping = false; t.again = false; };

  /** Each write counts once. The same one again answers the task as it is now, one with other fields is refused. */
  const once = (body, change) => {
    const { write, pass: _, ...rest } = body, said = JSON.stringify(Object.entries(rest).sort()), before = writes.get(write);
    if (before) {
      if (before.said !== said) throw new Problem('other_text');
      return [aTask(before.task), { repeated: true }];
    }
    const [t, more = {}] = change();
    writes.set(write, { said, task: t.id });
    return [t, more];
  };
  const his = (body) => { if (!body.text.trim() || [...body.text].length > 4000 || body.text.includes('\0')) throw new Problem('bad_request'); return { text: body.text, files: takeFiles(body.files ?? []).map((name) => ({ name })) }; };
  const allowed = (t, what) => { if (!can(t)[what]) throw new Problem('moved_on'); };

  const answers = {
    tasks(body) {
      needPass(body);
      const all = [...tasks.values()], newest = (a, b) => b.updated - a.updated;
      const going = all.filter((t) => !CLOSED.includes(stateOf(t))).sort(newest), over = all.filter((t) => CLOSED.includes(stateOf(t))).sort(newest);
      const start = body.before === undefined ? 0 : over.findIndex((t) => t.id === body.before) + 1;
      if (body.before !== undefined && !start) throw new Problem('not_found');
      const some = over.slice(start, start + SHOWN);
      return [...(start ? [] : going), ...some].map(row).concat({ event: 'tasks', number, attention: attention(), older: start + SHOWN < over.length ? some.at(-1).id : null, ...door.falsely?.tasks });
    },
    task(body) { needPass(body); return whole(aTask(body.task), body.before === undefined ? {} : { before: body.before }); },
    'task-add'(body) {
      needPass(body);
      const [t, more] = once(body, () => { const first = his(body); return [make({ title: [...body.text.replace(/\s+/g, ' ').trim()].slice(0, 120).join(''), chat: body.chat ?? door.chat, first })]; });
      if (!more.repeated && body.text.includes('#plays')) void plays(t);
      return whole(t, more);
    },
    'task-reply'(body) {
      needPass(body);
      return whole(...once(body, () => {
        const t = aTask(body.task);
        allowed(t, 'reply');
        note(t, 'him', 'reply', his(body));
        // While a question is open it is only added.
        if (!open(t).length) next(t);
        settle(t);
        return [t];
      }));
    },
    'task-answer'(body) {
      needPass(body);
      return whole(...once(body, () => {
        const t = aTask(body.task), q = t.questions.find((x) => x.entry === body.question);
        if (!q) throw new Problem('not_found');
        if (q.answer === undefined) throw new Problem('moved_on'); // closed by a Stop
        if (q.answer !== null) return [t, { settled: { question: q.entry, by: q.by, at: q.at } }];
        if (body.choice !== undefined && q.choices[body.choice] === undefined) throw new Problem('bad_request');
        settleQuestion(t, q, body.choice === undefined ? his(body).text : q.choices[body.choice], 'him');
        return [t];
      }));
    },
    'task-retry'(body) { needPass(body); return whole(...once(body, () => { const t = aTask(body.task); allowed(t, 'retry'); happened(t, 'him', 'retried'); next(t); settle(t); return [t]; })); },
    'task-done'(body) { needPass(body); return whole(...once(body, () => { const t = aTask(body.task); allowed(t, 'done'); t.queued = false; endRound(t); for (const q of open(t)) q.answer = undefined; t.ended = 'done'; happened(t, 'him', 'done'); settle(t); return [t]; })); },
    'task-stop'(body) {
      const [t, more] = once(body, () => {
        const it = aTask(body.task);
        allowed(it, 'stop');
        it.queued = false;
        for (const q of open(it)) { q.answer = undefined; it.record.find((e) => e.entry === q.entry).answer = null; }
        happened(it, 'him', 'stopped'); // at once, as hers
        if (it.running) it.stopping = true; else it.ended = 'stopped';
        settle(it);
        return [it];
      });
      if (t.stopping && !door.slowStop) setTimeout(() => ends(t), stepMs * 5);
      if (door.falsely?.stopTells) return whole(t);
      return has(body) ? whole(t, more) : [{ event: 'stopping' }];
    },
    'task-opened'(body) {
      needPass(body);
      return whole(...once(body, () => { const t = aTask(body.task); if (body.outcome > t.outcome) throw new Problem('moved_on'); if (body.outcome > t.opened) { t.opened = body.outcome; touch(t); } return [t]; }));
    },
  };

  /** The run that was told to stop has really ended. */
  function ends(t) { if (!t.stopping) return; endRound(t); t.ended = 'stopped'; settle(t); }
  function settleQuestion(t, q, answer, by) {
    Object.assign(q, { answer, by, at: stamp(Date.now()) });
    t.record.find((e) => e.entry === q.entry).answer = answer;
    note(t, by, 'answer', { text: answer });
    if (!open(t).length) t.queued = true; // the same turn goes on
    settle(t);
  }

  /** What she does with a task, one thing at a time, as her tool would. `task` is an id, or the title of one. */
  const hers = {
    start: (_, it) => { const t = make({ ...it, title: it.title ?? 'Frost plan for the balcony' }); return t; },
    names(t, { title, promise, steps, line }) { if (title) t.title = title; if (promise) t.promise = promise; if (line) t.line = line; if (steps) t.steps = steps.map((words) => ({ step: small('s'), words, state: 'todo', detail: null, since: null, ended: null })); },
    runs(t) { t.queued = false; t.running = Date.now(); t.again = false; const s = t.steps.find((x) => x.state === 'todo' || x.state === 'now'); if (s) { s.state = 'now'; s.since = stamp(Date.now()); } if (!t.record.some((e) => e.kind === 'event' && e.text === 'started')) happened(t, 'her', 'started'); },
    step(t, { detail = null, state = 'done' } = {}) { const s = t.steps.find((x) => x.state === 'now'); if (s) Object.assign(s, { state, detail, ended: stamp(Date.now()) }); endRound(t); t.queued = true; },
    line(t, { line }) { t.line = line; note(t, 'her', 'line', { text: line }); },
    asks(t, { question = 'Which plant comes in first?', choices = ['The lemon tree', 'The basil'] } = {}) {
      endRound(t); t.queued = false;
      const { entry } = note(t, 'her', 'question', { text: question, choices, answer: null });
      t.questions.push({ entry, text: question, choices, answer: null });
      owe(t, question, { kind: 'question', question: entry, choices, answer: null });
    },
    /** Her service goes away in the middle of a round, and nobody sees how it ended. */
    vanishes(t) { t.silent = true; },
    /** It is back and has settled the round: the step starts again. When it had done something outside, it asks him first, with the program's own sentence. */
    settles(t, { did = [] } = {}) {
      endRound(t); t.queued = true; t.again = true;
      if (!did.length) return;
      const text = `This step had already ${did.length > 1 ? `${did.slice(0, -1).join(', ')} and ${did.at(-1)}` : did[0]} before it stopped. Do it again?`, choices = ['Do it again', 'Skip it'];
      t.queued = false;
      const { entry } = note(t, 'her', 'question', { text, choices, answer: null, fixed: 'repeat' });
      t.questions.push({ entry, text, choices, answer: null, fixed: 'repeat' });
      owe(t, text, { kind: 'question', question: entry, choices, answer: null });
    },
    heard(t, { answer }) { const q = open(t)[0]; if (q) settleQuestion(t, q, answer, 'him'); },
    result(t, { text = 'The plan is ready.', files = [] } = {}) { shut(t); for (const s of t.steps) if (s.state !== 'done') Object.assign(s, { state: 'done', ended: stamp(Date.now()) }); endRound(t); t.queued = false; t.ended = null; t.outcome += 1; const mine = files.map(attach); t.files.unshift(...mine); note(t, 'her', 'result', { text, files: mine }); owe(t, text, { kind: 'result', outcome: t.outcome }); },
    fails(t, { reason = 'The page with the nights didn\u2019t open.' } = {}) { const s = t.steps.find((x) => x.state === 'now'); if (s) s.state = 'failed'; endRound(t); t.queued = false; t.ended = 'failed'; t.reason = reason; t.outcome += 1; }, // the task says it; nothing of it is owed to the talk
    declines(t, { reason = null } = {}) { shut(t); endRound(t); t.queued = false; t.ended = 'declined'; t.reason = reason; happened(t, 'her', 'declined'); },
    rests(t, { reason = null } = {}) { shut(t); endRound(t); t.queued = false; t.ended = 'resting'; t.reason = reason; happened(t, 'her', 'rested'); },
    done(t, { closing = null } = {}) { shut(t); endRound(t); t.queued = false; t.ended = 'done'; t.closing = closing; happened(t, 'her', 'done'); },
    stopped(t) { ends(t); },
    attaches(t, { files }) { const mine = files.map(attach); t.files.unshift(...mine); note(t, 'her', 'line', { text: '', files: mine }); },
    fills(t, { entries }) { for (let i = 1; i <= entries; i += 1) note(t, 'her', 'line', { text: `line ${i}` }); },
  };
  const she = ({ do: what, task, ...more }) => {
    const t = what === 'start' ? hers.start(null, more) : tasks.get(task) ?? [...tasks.values()].find((x) => x.title === task);
    if (!t) throw new Error(`the made-up Novie has no task ${task}`);
    if (what !== 'start') { hers[what](t, more); settle(t); }
    return t;
  };
  /** One task from start to finish, for a page that is watched: names it, works, asks once, goes on with his answer, is ready. */
  async function plays(t) {
    const wait = (n) => new Promise((r) => { setTimeout(r, stepMs * n); }), live = () => tasks.get(t.id) === t && !CLOSED.includes(stateOf(t));
    const turn = async (what, n) => { if (!live()) return false; while (live() && (t.again || t.stopping)) await wait(5); if (!live()) return false; hers[what[0]](t, what[1] ?? {}); settle(t); await wait(n); return true; };
    await wait(20);
    for (const it of [['names', { title: 'Frost plan for the balcony', promise: 'You get a plan for the cold nights: what comes in, what stays out.', steps: ['Look up the coldest nights', 'Ask which plant comes in first', 'Write the plan'], line: 'Looking up the coldest nights' }], ['runs'], ['step', { detail: 'Two nights below zero' }], ['runs'], ['asks']]) if (!await turn(it, 30)) return;
    while (live() && open(t).length) await wait(5);
    for (const it of [['runs'], ['step'], ['runs'], ['result', { files: [{ name: 'frost-plan.md', data: '# Frost plan\n\n- The lemon tree comes in first\n' }] }]]) if (!await turn(it, 30)) return;
  }

  return {
    answers,
    she,
    lay,
    backNow,
    /** Only while there are any may a line name them. */
    number: () => number,
    list: () => [...tasks.values()].map((t) => ({ task: t.id, title: t.title, state: stateOf(t) })),
    /** He writes in the talk: her round stops at once, and its step begins again later. */
    hisTalkFirst() { for (const t of tasks.values()) if (t.running && !t.stopping) { t.running = null; t.again = true; t.queued = true; settle(t); } },
    /** Her machine starts again: nothing runs, what ran waits for its place, what was written counts still. */
    restart() { for (const t of tasks.values()) if (t.stopping) ends(t); else if (t.running) { t.running = null; t.again = true; t.queued = true; settle(t); } },
    stopAll() { for (const t of tasks.values()) if (t.running) { t.stopping = true; happened(t, 'him', 'stopped'); ends(t); } else if (t.queued) { t.queued = false; t.ended = 'stopped'; settle(t); } },
    forget() { tasks.clear(); writes.clear(); owed.length = 0; },
  };
}

module.exports = { makeTasks, shapes };
