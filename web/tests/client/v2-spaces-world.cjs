'use strict';
// A small in-memory server for the Spaces and Assistants tests: the same rules as the QA stub (a page write carries the version it is based on, a stale one is
// refused with 409; a list write carries the list's revision). Synthetic text only. `calls` records every request that reached it.
const json = (body, status = 200) => new Response(JSON.stringify(body), { status, headers: { 'content-type': 'application/json' } });

function makeWorld({ spaces = true, assistants = true, workspace } = {}) {
  const now = Date.now();
  const w = {
    spacesOn: spaces, assistantsOn: assistants, revision: 1, counter: 100, failNext: null, failList: null,
    spaces: [{ id: 'sp1', name: 'Notes', createdAt: now, updatedAt: now - 3600000 }, { id: 'sp2', name: 'Recipes', createdAt: now, updatedAt: now - 86400000 }],
    pages: {
      sp1: [{ id: 'pg1', title: 'Weekly sync', content: 'First line.', version: 'v1', savedBy: 'you', createdAt: now, updatedAt: now - 3600000 }, { id: 'pg2', title: 'Written by the writer', content: 'Hello.', version: 'v1', savedBy: 'assistant', createdAt: now, updatedAt: now - 7200000 }],
      sp2: [],
    },
    cwRevision: 1,
    specialists: [{ id: 'cw1', name: 'Writer', glyph: '✎', tint: 'primary', brief: 'Keep notes tidy.', projectId: 'pj1', chatId: 'ch1', spaces: ['sp1'], defaultSpace: 'sp1', toolboxes: ['web'], createdAt: now, updatedAt: now }],
    calls: [],
    workspace: workspace || { projects: [{ id: 'pj1', name: 'Writer project', chats: [{ id: 'ch1', title: 'Tidy the notes', updatedAt: now - 60000 }, { id: 'ch2', title: 'Plan the week', updatedAt: now - 7200000 }], files: [] }], freeChats: [] },
  };
  const row = (p) => ({ id: p.id, title: p.title, version: p.version, bytes: Buffer.byteLength(p.content), createdAt: p.createdAt, updatedAt: p.updatedAt, savedBy: p.savedBy });
  w.handler = (rel, method, body) => {
    const u = new URL(rel, 'http://x'); const p = u.pathname;
    if (p === '/api/workspace') return w.workspace;
    // Like noevia-rs (sbstndalton/noevia#2446): an assistant's hidden backing project is named by no /api/projects route.
    if (/^\/api\/projects\/specialist-/.test(p)) { w.calls.push({ method, url: rel, body }); return json({ error: 'no such project' }, 404); }
    const pc = /^\/api\/projects\/([^/]+)\/chats$/.exec(p);
    if (pc && method === 'GET') {
      const proj = (w.workspace.projects || []).find((x) => x.id === decodeURIComponent(pc[1]));
      return proj ? { chats: proj.chats || [] } : json({ error: 'no such project' }, 404);
    }
    if (p.startsWith('/api/spaces') || p.startsWith('/api/specialists')) w.calls.push({ method, url: rel, body });
    if (p === '/api/toolboxes') return { toolboxes: [{ id: 'web', label: 'Web search', description: 'Search the web', source: 'builtin', toolCount: 1, estTokens: 10 }, { id: 'files', label: 'Files', description: 'Read files', source: 'builtin', toolCount: 2, estTokens: 20 }], mcp: {} };
    if (p === '/api/spaces' || p.startsWith('/api/spaces/')) {
      if (!w.spacesOn) return json({ error: 'not found' }, 404);
      if (w.failList === 'spaces' && p === '/api/spaces' && method === 'GET') return json({ error: 'boom' }, 500);
      if (p === '/api/spaces' && method === 'GET') return { revision: w.revision, spaces: w.spaces };
      if (p === '/api/spaces' && method === 'POST') {
        if (w.failNext === 'space-limit') { w.failNext = null; return json({ error: 'limit', code: 'space_limit' }, 409); }
        w.revision += 1; const s = { id: `sp${w.counter += 1}`, name: body.name, createdAt: now, updatedAt: now }; w.spaces.push(s); w.pages[s.id] = []; return json({ revision: w.revision, space: s }, 201);
      }
      let m = /^\/api\/spaces\/([^/]+)$/.exec(p);
      if (m) {
        const s = w.spaces.find((x) => x.id === m[1]);
        if (!s) return json({ error: 'nf', code: 'not_found' }, 404);
        if (body && body.revision !== undefined && body.revision !== w.revision) return json({ error: 'stale', code: 'stale_revision', revision: w.revision }, 409);
        if (method === 'PATCH') { s.name = body.name; w.revision += 1; return { revision: w.revision, space: s }; }
        if (method === 'DELETE') { if (w.pages[s.id].length && !body.withPages) return json({ error: 'not empty', code: 'space_not_empty' }, 409); w.spaces = w.spaces.filter((x) => x !== s); w.revision += 1; return { revision: w.revision }; }
      }
      m = /^\/api\/spaces\/([^/]+)\/pages$/.exec(p);
      if (m) {
        const list = w.pages[m[1]];
        if (!list) return json({ error: 'nf', code: 'not_found' }, 404);
        if (method === 'GET') { const q = (u.searchParams.get('q') || '').toLowerCase(); const hits = list.filter((x) => !q || x.title.toLowerCase().includes(q) || x.content.toLowerCase().includes(q)); const limit = Number(u.searchParams.get('limit')); return { pages: hits.slice(0, limit).map(row), truncated: hits.length > limit }; }
        if (method === 'POST') {
          if (w.failNext === 'page-limit') { w.failNext = null; return json({ error: 'limit', code: 'page_limit' }, 409); }
          const pg = { id: `pg${w.counter += 1}`, title: body.title, content: body.content || '', version: `v${w.counter}`, savedBy: 'you', createdAt: now, updatedAt: now }; list.push(pg); return json({ page: row(pg) }, 201);
        }
      }
      m = /^\/api\/spaces\/([^/]+)\/pages\/([^/]+)$/.exec(p);
      if (m) {
        const list = w.pages[m[1]] || []; const pg = list.find((x) => x.id === m[2]);
        if (!pg) return json({ error: 'nf', code: 'not_found' }, 404);
        if (method === 'GET') { if (w.failNext === 'page-read') { w.failNext = null; return json({ error: 'boom' }, 500); } return { page: row(pg), content: pg.content }; }
        if (method === 'DELETE') { if (w.failNext === 'page-delete') { w.failNext = null; return json({ error: 'boom' }, 500); } w.pages[m[1]] = list.filter((x) => x !== pg); return { ok: true }; }
        if (method === 'PUT') {
          if (w.failNext === 'save') { w.failNext = null; return json({ error: 'Request to /api/spaces failed: 500', code: 'boom' }, 500); }
          if (body.version !== pg.version) return json({ error: 'The page changed.', code: 'stale_revision', version: pg.version }, 409);
          w.counter += 1; pg.title = body.title; pg.content = body.content; pg.version = `v${w.counter}`; pg.updatedAt = Date.now(); return { page: row(pg), changed: true };
        }
      }
      return json({ error: 'nf' }, 404);
    }
    if (p === '/api/specialists' || p.startsWith('/api/specialists/')) {
      if (!w.assistantsOn) return json({ error: 'not found' }, 404);
      if (w.failList === 'specialists' && p === '/api/specialists' && method === 'GET') return json({ error: 'boom' }, 500);
      if (p === '/api/specialists' && method === 'GET') return { revision: w.cwRevision, specialists: w.specialists };
      if (p === '/api/specialists' && method === 'POST') {
        if (w.failNext === 'asst-create') { w.failNext = null; return json({ error: 'Request failed (500).', code: 'boom' }, 500); }
        w.cwRevision += 1; const c = { id: `cw${w.counter += 1}`, ...body, projectId: 'pj1', chatId: null, toolboxes: [], createdAt: now, updatedAt: now }; w.specialists.push(c); return json({ revision: w.cwRevision, specialist: c }, 201);
      }
      const m = /^\/api\/specialists\/([^/]+)$/.exec(p);
      if (m) {
        const c = w.specialists.find((x) => x.id === m[1]);
        if (!c) return json({ error: 'nf', code: 'not_found' }, 404);
        if (method === 'GET') return { revision: w.cwRevision, specialist: c };
        if (body.revision !== w.cwRevision) return json({ error: 'stale', code: 'stale_revision', revision: w.cwRevision }, 409);
        if (method === 'PATCH') { const { revision: _r, ...changes } = body; Object.assign(c, changes); w.cwRevision += 1; return { revision: w.cwRevision, specialist: c }; }
        if (method === 'DELETE') { if (w.failNext === 'asst-delete') { w.failNext = null; return json({ error: 'boom' }, 500); } w.specialists = w.specialists.filter((x) => x !== c); w.cwRevision += 1; return { revision: w.cwRevision }; }
      }
    }
    return undefined;
  };
  return w;
}

/** The whole shell with the providers main.tsx mounts, so the rail, the route fallback and the probes are the real ones. */
async function mountShell(d) {
  (await d.ssr('/src/shared/request-cache.ts')).clearRequestCache();
  const { AppShell } = await d.ssr('/src/v2/shell/AppShell.tsx');
  const { WorkspaceProvider } = await d.ssr('/src/v2/data/workspace.tsx');
  const { ActiveTasksProvider } = await d.ssr('/src/v2/data/active-tasks.tsx');
  const { AgentsAvailabilityProvider } = await d.ssr('/src/v2/data/agents-availability.tsx');
  const { AreasProvider } = await d.ssr('/src/v2/data/areas.tsx');
  const { UnfinishedProvider } = await d.ssr('/src/v2/lib/unfinished.tsx');
  const E = d.React.createElement;
  await d.mount(E(UnfinishedProvider, null, E(WorkspaceProvider, null, E(ActiveTasksProvider, null, E(AgentsAvailabilityProvider, null, E(AreasProvider, null, E(AppShell)))))));
  await d.settle(300);
}

module.exports = { json, makeWorld, mountShell };
