'use strict';
// Her tab (src/v2/data/novie-tab.ts) without a network: the made-up server of his tasks behind it (made-up-tasks.cjs), with a line that can be cut. For the client tests of both faces of Tasks.
const crypto = require('node:crypto');
const { madeUpTasks } = require('./made-up-tasks.cjs');
const tick = async (n = 10) => { for (let i = 0; i < n; i += 1) await new Promise((r) => { setImmediate(r); }); };

/** `line.cut` breaks the line: `before` nothing arrives, `after` the server has it and the answer is lost. `stuck`: whether a write arrived gets no answer. `hangs`: no answer ever comes. */
function madeUp() {
  let now = null;
  const clock = () => now ?? Date.now(), its = madeUpTasks({ now: clock }), line = { cut: null, refuse: null, hangs: false, stuck: false, tries: true, away: null }, posts = [], timers = [], visible = { now: true };
  let unlocked = true, card = null;
  const say = (v, status = 200) => new Response(JSON.stringify(v), { status, headers: { date: new Date(clock()).toUTCString() } });
  const deps = {
    fetch: async (url, init = {}) => {
      const [p, query = ''] = url.replace('/api/novie-tab', '').split('?'), q = Object.fromEntries(new URLSearchParams(query)), method = init.method ?? 'GET', b = init.body ? JSON.parse(init.body) : {};
      if (method === 'POST') posts.push({ p, b });
      if (line.cut === 'before') throw new Error('offline');
      if (line.away) return say({ event: 'error', code: line.away, retry_after: null }, 503);
      if (p === '/status') return say(unlocked ? { unlocked: true, until: new Date(clock() + 3600_000).toISOString(), novie: 'awake', wakes: null, runs: [], waiting: [], doing: null, chat: 't_1', files: false, steer: false, added: [], approval: card, ...(its.on ? { tasks: its.number } : {}) } : { unlocked: false });
      if (p === '/history') return say({ messages: [], older: null });
      if (p === '/chats') return say({ event: 'error', code: 'bad_request', retry_after: null }, 400);
      if (p === '/approval') { const mine = card && b.task === card.task && b.request === card.request && b.run === card.run; if (!mine) return say({ event: 'error', code: 'not_found' }, 409); if (b.step === 'begin') return say({ challenge_id: 'c_1', options: {}, expires: card.expires }); card = null; return say({ choice: b.choice }); }
      if (line.refuse && p === '/task' && method === 'POST') { const no = line.refuse; line.refuse = null; return say({ event: 'error', retry_after: null, ...no }, no.code === 'locked' ? 423 : 409); }
      if (p === '/task-write' && line.stuck) return say({ event: 'error', code: 'door_failed' }, 503);
      const [status, v] = its.handle(method, p, q, b, unlocked);
      if (line.hangs && method === 'POST') { line.hangs = false; return new Promise(() => {}); }
      if (line.cut === 'after') throw new Error('offline');
      return say(v, status);
    },
    touch: async () => ({ id: 'k' }), uuid: () => crypto.randomUUID(), tab: () => 't1', now: clock, visible: () => visible.now, opening: { take: () => false, still: () => false },
    later: (fn, ms) => { const it = { fn, ms }; timers.push(it); return () => { const i = timers.indexOf(it); if (i >= 0) timers.splice(i, 1); }; },
  };
  const told = []; deps.shell = (said) => told.push(said); deps.tries = () => line.tries;
  /** Lets what waits for a while happen now. */
  const later = async () => { for (const it of timers.splice(0)) it.fn(); await tick(30); };
  return { its, told, line, posts, deps, later, visible, hers: its.hers, tasks: its.all, writes: (act) => posts.filter((x) => x.p === '/task' && x.b.act === act).map((x) => x.b), lock: () => { unlocked = false; }, unlock: () => { unlocked = true; }, ask: (c) => { card = c; }, goes: (ms) => { now = clock() + ms; } };
}
module.exports = { madeUp, tick };
