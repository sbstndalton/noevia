'use strict';
// A made-up server for one project's Code whose messages wait on the server (hub design/code-goes-on, PAGE-SHAPES 2 to 7). Shared by tests/client/v2-code-queue.test.cjs and
// qa/v2-code-queue.cjs. `routes(rel, method, body)` gives `{ status, body }`, or undefined for an address that isn't this one's. All names and numbers are made up.
function queueServer(over = {}) {
  let n = 0;
  const s = {
    project: 'p1', queue: true, goesOn: true, now: false, tasks: [], messages: [], added: [], held: null, left: [], calls: [], starts: [], refuse: {}, chainFails: null, /** Without it nothing begins by itself. */ runs: false, ...over,
  };
  const no = (status, code) => ({ status, body: { error: 'Made-up words of the server.', ...(code ? { code } : {}) } });
  const ended = (x) => ['completed', 'failed', 'cancelled', 'interrupted'].includes(x.status);
  s.task = (over2 = {}) => ({ id: `t${++n}`, status: 'running', stage: null, error: null, createdAt: Date.now(), updatedAt: Date.now(), task: 'Tidy the notes', request: 'Tidy the notes', branch: 'noevia/task', capabilities: ['read_repository', 'edit_file'], steps: [], plan: null, assistantOutput: null, approval: null, meta: null, identityHash: null, result: null, continues: null, chain: 't1', files: null, ...over2 });
  const last = () => s.tasks.at(-1);
  const row = (x) => ({ ...x, last: x === last(), holds: !ended(x) || undefined, ...(s.queue ? { queued: s.messages.length, queueHeld: s.held } : {}) });
  const view = () => ({ held: s.held, messages: s.messages.map((m, i) => ({ capabilities: ['read_repository'], domains: [], position: i + 1, at: 1, ...m, state: m.state ?? (s.held ? 'held' : 'waiting') })), ...(s.now || s.added.length ? { added: s.added } : {}) });
  /** The next waiting message becomes a task, as the server does it when the one before has ended. */
  s.begin = () => { const m = s.messages.shift(); if (!m) return; const before = last(); s.tasks.push(s.task({ task: m.text.slice(0, 120), request: m.text, continues: before.id, messageId: m.messageId, updatedAt: Date.now() })); };
  s.stateOf = () => ({ repositories: [{ id: 'api' }], capabilities: ['read_repository', 'edit_file', 'execute_command'], defaultCapabilities: ['read_repository', 'edit_file'], harnesses: [{ id: 'pi', label: 'pi', version: '1' }], promptPreparation: [{ id: 'direct', label: 'x', available: true, reason: 'x' }], sandboxed: true, network: false, networkState: 'unconfigured', tasks: s.tasks.map(row), ...(s.goesOn ? { goesOn: true } : {}), ...(s.queue ? { queue: true, queuesLeft: s.left } : {}) });
  s.routes = (rel, method = 'GET', body = undefined) => {
    const base = `/api/projects/${s.project}/code`;
    if (rel === '/api/code/tasks' || rel === '/api/code/active') { const all = s.tasks.filter((x) => rel.endsWith('tasks') || !ended(x)).map((x) => ({ id: x.id, projectId: s.project, projectName: s.name ?? 'Kitchen', title: x.task, status: x.status, stage: null, updatedAt: x.updatedAt, approvalAction: x.approval?.action ?? null, chain: x.chain, last: x === last(), queued: s.messages.length, queueHeld: s.held })); return { status: 200, body: { tasks: all, total: all.length } }; }
    if (rel === base && method === 'GET') return { status: 200, body: s.stateOf() };
    if (rel === base) {
      const what = body.queue ?? 'start'; s.calls.push({ what, ...body });
      const r = s.refuse[what]; if (r) { delete s.refuse[what]; return no(r[0], r[1]); }
      const at = s.messages.findIndex((m) => m.messageId === body.messageId);
      if (what === 'start') { s.starts.push(body); s.tasks.push(s.task({ task: body.prompt.slice(0, 120), request: body.prompt, messageId: body.messageId ?? null, continues: body.continues ?? null, chain: body.continues ? 't1' : `t${n + 1}` })); return { status: 202, body: { taskId: last().id, branch: 'noevia/task' } }; }
      if (!s.queue) return no(409, 'off');
      if (what === 'add') { if (s.messages.length >= 10) return no(409, 'queue_full'); s.messages.push({ messageId: body.messageId, text: body.prompt, capabilities: body.capabilities }); return { status: 202, body: { chain: 't1', messageId: body.messageId, state: s.held ? 'held' : 'waiting', position: s.messages.length } }; }
      if (what === 'now') { if (!s.now) return no(409, 'off'); s.added.push({ messageId: body.messageId, text: body.prompt, state: 'step' }); return { status: 202, body: { messageId: body.messageId, state: 'step' } }; }
      if (what === 'go_on') { if (!s.held) return no(409, 'not_held'); s.held = null; s.fresh = body.startFresh === true; if (s.runs) s.begin(); return { status: 200, body: { ok: true } }; }
      if (what === 'remove') { const i = s.added.findIndex((m) => m.messageId === body.messageId); if (i >= 0) return { status: 200, body: { message: s.added.splice(i, 1)[0] } }; }
      const old = what === 'remove' && s.left.find((q) => q.chain === body.continues); if (old) { s.left = s.left.filter((q) => q !== old); return { status: 200, body: { message: old.messages[0] } }; }
      if (at < 0) return s.tasks.some((x) => x.messageId === body.messageId) ? no(409, 'begun') : no(404, 'not_found');
      if (what === 'change') { if (body.was !== undefined && body.was !== s.messages[at].text) return { status: 409, body: { error: 'Made-up.', code: 'changed', message: s.messages[at] } }; s.messages[at].text = body.prompt; return { status: 200, body: { message: s.messages[at] } }; }
      const [m] = s.messages.splice(at, 1);
      if (what === 'move') { s.messages.splice(body.position - 1, 0, m); return { status: 200, body: { queue: view() } }; }
      return { status: 200, body: { message: m } };
    }
    const m = new RegExp(`^${base}/([^/?]+)(\\?chain=1|/(changes|approve|cancel))?$`).exec(rel);
    const x = m && s.tasks.find((y) => y.id === m[1]); if (!m) return undefined; if (!x) return no(404);
    if (m[2] === '?chain=1') return s.chainFails ? no(409, s.chainFails) : { status: 200, body: { chain: 't1', tasks: s.tasks.map(row), workspace: null } };
    if (m[3] === 'changes') return { status: 200, body: { available: false, code: 'no_change' } };
    if (m[3] === 'cancel') { Object.assign(x, { status: 'cancelled', updatedAt: Date.now() }); if (s.messages.length) s.held = 'stopped'; for (const a of s.added) if (a.state !== 'read') a.state = 'not_read'; return { status: 200, body: x }; }
    if (m[3] === 'approve') { Object.assign(x, { status: 'running', approval: null, updatedAt: Date.now() }); s.held = null; return { status: 200, body: { ok: true } }; }
    return { status: 200, body: { ...row(x), ...(s.queue ? { queue: view() } : {}), ...(s.now && x === last() ? { now: true } : {}) } };
  };
  return s;
}
module.exports = { queueServer };
