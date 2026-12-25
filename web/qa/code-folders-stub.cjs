'use strict';
// A made-up server for a person's own Code folders, with the shapes agreed for GET /api/code/folders and what hangs on it. Shared by tests/client/v2-code-import.test.cjs and
// qa/v2-code-import.cjs. `routes(rel, method, body)` gives `{ status, body }`, or undefined for an address that isn't this one's. All names and numbers are made up.
const DAY = 86400000;
const CAN = { import: true, empty: true, refresh: true, rename: true, remove: true };
const LOCAL = { kind: 'local', assistants: ['Coding assistant'] };
const folder = (over) => ({ id: 'f_1', name: 'Garden plan', kind: 'import', project: { id: 'garden', name: 'Garden plan' }, files: 42, bytes: 183000, importedAt: Date.UTC(2026, 11, 20, 12), newer: null, running: false, unaccepted: 0, closed: null, staysHome: false, ...over });
const LEFT = [{ reason: 'protected', count: 2, names: [] }, { reason: 'too_large', count: 1, names: ['photos/bed.raw'] }];

function foldersServer(over = {}) {
  let n = 100;
  const s = {
    can: { ...CAN }, folders: [], projects: {}, off: false, calls: [],
    /** What a project's preview says; anything not given is as here. */
    preview: {}, newer: {}, goesTo: LOCAL,
    /** One refusal each, taken once: `{ make: { status, body } }`. */
    refuse: {}, /** How many times a job says that it runs; 0: the folder comes with the answer. */ job: 0, counted: false, ...over,
  };
  const no = (status, code, more = {}) => ({ status, body: { error: 'Made-up words of the server.', code, ...more } });
  const once = (what) => { const r = s.refuse[what]; if (r) delete s.refuse[what]; return r; };
  const jobs = new Map();
  const tokens = new Map();
  const token = (id) => { const t = `token-${id}-${++n}`; tokens.set(id, t); return t; };
  const listOf = (mine) => JSON.stringify((mine ?? []).map((m) => [m.name, m.fingerprint]));
  const look = (id, mine = []) => {
    const p = { name: s.projects[id] ?? id, files: 42, bytes: 183000, leftOut: LEFT, goesTo: s.goesTo, allowed: true, code: null, ...s.preview[id] };
    if (s.folders.some((f) => f.project?.id === id)) Object.assign(p, { allowed: false, code: 'already_imported' });
    // Files nobody knows the writer of: `unsure: [{ name, size }]` in the preview; what he said is his counts as going in, and nothing with it may leave.
    p.unsure = (p.unsure ?? []).map((u) => ({ fingerprint: `${u.name.length}`.padStart(64, '0'), ...u })).map((u) => ({ ...u, taken: mine.some((m) => m.name === u.name && m.fingerprint === u.fingerprint) }));
    const took = p.unsure.filter((u) => u.taken); const left = p.unsure.length - took.length;
    p.staysHome = took.length > 0; p.files += took.length; p.bytes += took.reduce((n, u) => n + u.size, 0);
    p.leftOut = [...p.leftOut.filter((l) => l.reason !== 'origin' || p.unsure.length === 0), ...(left > 0 ? [{ reason: 'origin', count: left, names: [] }] : [])];
    if (p.code === 'empty' && took.length > 0) Object.assign(p, { allowed: true, code: null });
    if (p.staysHome && p.goesTo.kind === 'cloud') Object.assign(p, { allowed: false, code: 'local_only' });
    // Here the server stops counting.
    if (['empty', 'too_large', 'too_many'].includes(p.code) && p.unsure.length === 0) Object.assign(p, { name: null, files: 0, bytes: 0, leftOut: [] });
    return { projectId: id, ...p, token: p.allowed ? `${token(id)}${mine.length ? ` ${listOf(mine)}` : ''}` : null };
  };
  const make = (body) => {
    if (s.folders.some((f) => f.name.toLowerCase() === body.name.toLowerCase())) return no(409, 'name_taken');
    const made = body.empty ? folder({ id: `f_${++n}`, name: body.name, kind: 'empty', project: null, files: 0, bytes: 0 })
      : folder({ id: `f_${++n}`, name: body.name, project: { id: body.projectId, name: s.projects[body.projectId] ?? body.projectId }, files: look(body.projectId, body.mine).files, bytes: look(body.projectId, body.mine).bytes, importedAt: Date.now(), staysHome: !!body.mine?.length });
    if (!s.job) { s.folders.push(made); return { status: 201, body: { folder: made } }; }
    jobs.set('job-1', { left: s.job, made });
    return { status: 202, body: { job: 'job-1' } };
  };
  s.routes = (rel, method = 'GET', body = undefined) => {
    const [path, query = ''] = rel.split('?');
    if (!/^\/api\/code\/folders(\/|$)/.test(path)) return undefined;
    s.calls.push({ path, method, body, query });
    if (s.off) return { status: 404, body: { error: 'Not found.' } };
    const rest = path.slice('/api/code/folders'.length);
    if (rest === '' && method === 'GET') return once('list') ?? { status: 200, body: { can: s.can, folders: s.folders } };
    if (rest === '/preview') return once('preview') ?? { status: 200, body: look(body.projectId, body.mine) };
    if (rest === '' && method === 'POST') {
      const r = once('make'); if (r) return r;
      if (body.empty) return make(body);
      if (body.token !== `${tokens.get(body.projectId)}${body.mine?.length ? ` ${listOf(body.mine)}` : ''}`) return no(409, 'preview_changed');
      if ((s.preview[body.projectId]?.goesTo ?? s.goesTo).kind === 'cloud' && body.cloudOk !== true) return no(409, 'cloud_needs_yes');
      return make(body);
    }
    let m = /^\/jobs\/([^/]+)$/.exec(rest);
    if (m) {
      const j = jobs.get(m[1]); if (!j) return no(404, 'gone');
      const r = once('job'); if (r) return r;
      if (j.left-- > 0) return { status: 200, body: { state: 'running', folder: null, code: null, ...(s.counted ? { done: 12, of: j.made.files } : {}) } };
      if (!s.folders.includes(j.made)) s.folders.push(j.made);
      return { status: 200, body: { state: 'done', folder: j.made, code: null } };
    }
    m = /^\/([^/]+)\/files(\/about)?$/.exec(rest);
    if (m) {
      const f = s.folders.find((x) => x.id === m[1]); if (!f) return no(404, 'gone');
      const r = once('zip'); if (r && !m[2]) return r; if (r) s.refuse.zip = r;
      return { status: 200, body: m[2] ? { files: f.files, bytes: f.bytes, leftOut: [], deleted: { count: 0, names: [] }, allowed: true, code: null, ...s.zip } : { made: 'up' } };
    }
    m = /^\/([^/]+)\/assistant$/.exec(rest);
    if (m) {
      if (!s.folders.some((f) => f.id === m[1])) return no(404, 'gone');
      const a = s.assistant;
      if (method === 'GET') return { status: 200, body: a ? { goesTo: { kind: 'cloud', assistants: [a.name] }, assistant: a.id, agreed: s.agreed === a.id, allowed: a.allowed !== false, code: a.allowed === false ? 'local_only' : null } : { goesTo: LOCAL, assistant: null, agreed: true, allowed: true, code: null } };
      if (body.cloudOk !== true) return no(400, 'invalid');
      if (!a || body.assistant !== a.id) return no(409, 'assistant_changed');
      s.agreed = a.id; return { status: 200, body: { ok: true } };
    }
    m = /^\/([^/]+)(\/refresh(\/preview)?)?$/.exec(rest);
    const at = m && s.folders.find((f) => f.id === decodeURIComponent(m[1]));
    if (!at) return no(404, 'gone');
    if (at.kind === 'server') return no(409, 'fixed');
    if (m[3]) return once('look') ?? { status: 200, body: { added: 2, changed: 1, removed: 0, both: [], leftOut: [], goesTo: s.goesTo, allowed: true, code: null, ...s.newer[at.id], token: s.newer[at.id]?.allowed === false ? null : token(at.id) } };
    if (m[2]) {
      const r = once('refresh'); if (r) return r;
      if (body.token !== tokens.get(at.id)) return no(409, 'preview_changed');
      Object.assign(at, { newer: 0, files: at.files + 2 }); return { status: 200, body: { folder: at } };
    }
    if (method === 'PATCH') {
      const r = once('rename'); if (r) return r;
      if (s.folders.some((f) => f !== at && f.name === body.name)) return no(409, 'name_taken');
      at.name = body.name; return { status: 200, body: { folder: at } };
    }
    if (method === 'DELETE') {
      if (at.running) return no(409, 'busy');
      if (new URLSearchParams(query).get('unaccepted') !== String(at.unaccepted)) return no(409, 'unaccepted', { count: at.unaccepted });
      s.folders = s.folders.filter((f) => f !== at); return { status: 200, body: { ok: true } };
    }
    return { status: 405, body: { error: 'method not allowed' } };
  };
  /** The tasks in these folders (/api/code/tasks and /active): started, read, answered and stopped there. `rows`: those of projects, for the lists. */
  Object.assign(s, { /** The assistant outside, `{ id, name, allowed }`, and the id he agreed to. */ assistant: over.assistant ?? null, agreed: over.agreed ?? null, tasks: [], rows: [], changes: undefined, starts: [], taken: [], about: {}, pieces: [], step: 40, decisions: [], cancels: [] });
  const ended = (x) => ['completed', 'failed', 'cancelled', 'interrupted'].includes(x.status);
  const named = (id) => { const f = s.folders.find((x) => x.id === id); return f ? { id: f.id, name: f.name } : null; };
  const rowOf = (x) => ({ id: x.id, projectId: null, projectName: null, folder: named(x.in), title: x.task, status: x.status, stage: x.stage ?? null, createdAt: x.createdAt, updatedAt: x.updatedAt, approvalAction: x.approval?.action ?? null, ...(x.holds === undefined ? {} : { holds: x.holds }) });
  /** `x.lies`: what became of its work, `{ state, canTake, code, head }`; without it the server is from before that. `s.about`: what a download would hold. `s.pieces`: the
   *  whole patches, `[{ path, patch }]`, given out in pieces of `s.step` characters. */
  const viewOf = ({ in: at, lies, ...x }) => ({ ...x, folder: named(at), ...(lies ? { outcome: lies } : {}) });
  s.taskRoutes = (rel, method = 'GET', body = undefined) => {
    const [path] = rel.split('?');
    if (path !== '/api/code/active' && !/^\/api\/code\/tasks(\/|$)/.test(path)) return undefined;
    if (path === '/api/code/active' || (path === '/api/code/tasks' && method === 'GET')) {
      const all = [...s.tasks.map(rowOf), ...s.rows].filter((x) => path === '/api/code/tasks' || !ended(x));
      return { status: 200, body: { tasks: all, total: all.length } };
    }
    if (s.off) return { status: 404, body: { error: 'Not found.' } };
    if (path === '/api/code/tasks') {
      s.starts.push(body);
      const r = once('start'); if (r) return r;
      if (s.assistant && s.agreed !== s.assistant.id) return no(409, s.assistant.allowed === false ? 'local_only' : 'cloud_needs_yes');
      if (!named(body.folder)) return no(404, 'gone');
      if (s.tasks.some((x) => !ended(x) && x.holds !== false && x.in === body.folder)) return no(409, 'busy');
      const id = `t${++n}`;
      s.tasks.push({ id, in: body.folder, status: 'running', stage: null, error: null, createdAt: Date.now(), updatedAt: Date.now(), task: body.prompt.slice(0, 120), branch: `noevia/${id}`, capabilities: body.capabilities, steps: [{ id: 'harness.config', title: 'Pin the harness configuration', status: 'completed' }], plan: null, assistantOutput: null, approval: null, meta: null, identityHash: null, result: null });
      return { status: 202, body: { taskId: id, branch: `noevia/${id}`, repository: body.folder, capabilities: body.capabilities, domains: body.domains, harness: 'pi', promptPreparation: 'direct', sharedContext: false } };
    }
    const m = /^\/api\/code\/tasks\/([^/]+)(?:\/(changes|approve|cancel|accept|files|files\/about|changes\/[^/]+\/\d+\/\d+))?$/.exec(path);
    const x = m && s.tasks.find((y) => y.id === decodeURIComponent(m[1]));
    if (!x) return no(404, 'gone');
    const r = once(m[2] ?? 'task'); if (r) return r;
    if (m[2] !== 'cancel' && s.folders.find((f) => f.id === x.in)?.closed) return no(409, 'protected');
    if (m[2] === 'changes') return { status: 200, body: s.changes ?? { available: false, code: 'no_change' } };
    if (m[2] === 'files/about') return { status: 200, body: { files: 1, bytes: 1830, leftOut: [], deleted: { count: 0, names: [] }, head: x.lies?.head, allowed: true, code: null, ...s.about } };
    if (m[2]?.startsWith('changes/')) {
      const [, head, file, from] = m[2].split('/'); const f = s.pieces[Number(file)];
      if (head !== x.lies?.head) return { status: 200, body: { available: false, code: 'changed' } };
      if (!f) return { status: 200, body: { available: false, code: 'no_file' } };
      const to = Number(from) + s.step; return { status: 200, body: { available: true, files: s.pieces.length, path: f.path, patch: f.patch.slice(Number(from), to), next: to < f.patch.length ? to : null, binary: f.binary ?? null } };
    }
    if (m[2] === 'files') return { status: 200, body: { made: 'up' } };
    if (m[2] === 'accept') {
      if (!x.lies?.canTake) return no(409, x.lies?.code ?? 'gone');
      if (body.head !== x.lies.head) return no(409, 'changed');
      s.taken.push({ task: x.id, ...body }); x.lies = { state: 'taken', canTake: false, code: 'taken', head: x.lies.head }; x.updatedAt = Date.now(); return { status: 200, body: viewOf(x) };
    }
    if (m[2] === 'approve') {
      if (x.approval?.id !== body.approvalId) return no(409, 'refused');
      if (x.approval.asleep && s.assistant && s.agreed !== s.assistant.id) return no(409, s.assistant.allowed === false ? 'local_only' : 'cloud_needs_yes');
      s.decisions.push({ task: x.id, ...body }); Object.assign(x, { status: 'running', approval: null, updatedAt: Date.now() }); return { status: 200, body: { ok: true } };
    }
    if (m[2] === 'cancel') { s.cancels.push(x.id); Object.assign(x, { status: 'cancelled', approval: null, updatedAt: Date.now() }); }
    return { status: 200, body: viewOf(x) };
  };
  return s;
}
module.exports = { foldersServer, folder, CAN, LEFT, LOCAL };
