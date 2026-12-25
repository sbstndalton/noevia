'use strict';
// A made-up server for a person's own Code folders, with the shapes agreed for GET /api/code/folders and what hangs on it. Shared by tests/client/v2-code-import.test.cjs and
// qa/v2-code-import.cjs. `routes(rel, method, body)` gives `{ status, body }`, or undefined for an address that isn't this one's. All names and numbers are made up.
const DAY = 86400000;
const CAN = { import: true, empty: true, refresh: true, rename: true, remove: true };
const LOCAL = { kind: 'local', assistants: ['Coding assistant'] };
const folder = (over) => ({ id: 'f_1', name: 'Garden plan', kind: 'import', project: { id: 'garden', name: 'Garden plan' }, files: 42, bytes: 183000, importedAt: Date.UTC(2026, 11, 20, 12), newer: null, running: false, unaccepted: 0, closed: null, ...over });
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
  const look = (id) => {
    const p = { name: s.projects[id] ?? id, files: 42, bytes: 183000, leftOut: LEFT, goesTo: s.goesTo, allowed: true, code: null, ...s.preview[id] };
    if (s.folders.some((f) => f.project?.id === id)) Object.assign(p, { allowed: false, code: 'already_imported' });
    // Here the server stops counting.
    if (['empty', 'too_large', 'too_many'].includes(p.code)) Object.assign(p, { name: null, files: 0, bytes: 0, leftOut: [] });
    return { projectId: id, ...p, token: p.allowed ? token(id) : null };
  };
  const make = (body) => {
    if (s.folders.some((f) => f.name.toLowerCase() === body.name.toLowerCase())) return no(409, 'name_taken');
    const made = body.empty ? folder({ id: `f_${++n}`, name: body.name, kind: 'empty', project: null, files: 0, bytes: 0 })
      : folder({ id: `f_${++n}`, name: body.name, project: { id: body.projectId, name: s.projects[body.projectId] ?? body.projectId }, files: look(body.projectId).files, bytes: look(body.projectId).bytes, importedAt: Date.now() });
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
    if (rest === '/preview') return once('preview') ?? { status: 200, body: look(body.projectId) };
    if (rest === '' && method === 'POST') {
      const r = once('make'); if (r) return r;
      if (body.empty) return make(body);
      if (body.token !== tokens.get(body.projectId)) return no(409, 'preview_changed');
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
  return s;
}
module.exports = { foldersServer, folder, CAN, LEFT, LOCAL };
