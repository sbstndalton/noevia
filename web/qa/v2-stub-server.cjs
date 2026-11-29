#!/usr/bin/env node
// Offline QA backend for UI v2 (src/v2): serves a v2 build and answers the API calls v2 makes with
// synthetic data, in memory, so sign-in, the chat list, streaming, Stop, Retry/Continue, Regenerate,
// Edit & re-run and Settings can be click-tested without a live server. Synthetic data only.
//   npm run build:v2 && node qa/v2-stub-server.cjs [port]   → http://127.0.0.1:<port>/ui-v2.html
//   QA_ENGINE=http://127.0.0.1:18000/v1 QA_ENGINE_MODEL=<model> routes chat to a live llama.cpp engine (via ssh -L); QA_DIST=<dir> serves another build. Sign in as qa-v2 / qa-v2-password.
'use strict';
const http = require('node:http');
const fs = require('node:fs');
const path = require('node:path');

const PORT = Number(process.argv[2] || process.env.QA_PORT || 31520);
const DIST = path.resolve(process.env.QA_DIST || path.join(__dirname, '..', 'dist-v2'));
const USER = { id: 'u-qa', username: 'qa-v2', displayName: 'QA Tester', role: 'admin', disabled: false, diaryEnabled: true, onboarded: true };
const now = Date.now();
const state = {
  signedIn: false,
  freeChats: [
    { id: 'qa-c1', title: 'QA V2 KV offload notes', preview: 'hello', updatedAt: now - 12 * 60000, pinned: true },
    { id: 'qa-c2', title: 'QA V2 grocery plan', preview: 'plan', updatedAt: now - 2 * 3600000 },
    { id: 'qa-c3', title: 'QA V2 archived chat', preview: 'old', updatedAt: now - 5 * 86400000, archived: true },
  ],
  projects: [{ id: 'proj-qa1', name: 'QA HomeLab', goal: '', instructions: '', memories: [], files: [], routing: 'auto', chats: [
    { id: 'qa-p1', title: 'QA V2 Unraid shares', preview: 'shares', updatedAt: now - 86400000 },
  ] }],
  history: {
    'qa-c1': [
      { role: 'user', content: 'QA: how should I offload KV for the 27B?' },
      { role: 'assistant', content: 'Synthetic answer: keep f16 KV on the second card and spill the rest to RAM.', model: 'Synthetic-27B', reasoning: 'Synthetic thinking.', reasoningMs: 2100, stats: { tokensPerSecond: 41.2, completionTokens: 18, elapsedMs: 900 } },
    ],
  },
  revision: {},
  reasoningDefault: 'default',
  routingDefault: 'auto',
  sampling: true,
  chatCalls: 0,
  prefs: { notifications: { replyFinished: true, approvalNeeded: true }, sendKey: 'enter', locale: 'system' },
  decisions: [],
  lastChat: null,
  codeTasks: [{ id: 'qa-t1', projectId: 'proj-qa1', projectName: 'QA HomeLab', title: 'QA synthetic code task', status: 'waiting_approval', stage: 'edit', updatedAt: now - 60000, approvalAction: 'write file' }, { id: 'qa-t2', projectId: 'proj-qa1', projectName: 'QA HomeLab', title: 'QA second task', status: 'running', stage: 'test', updatedAt: now - 30000, approvalAction: null }],
  // Agents (noevia#3423, S1 real shapes). AGENTS_BACKEND=1 serves them, AGENTS_BACKEND=off404 404s every /api/agents/* path.
  agentsFeed: [
    { id: '5f0c1d9e8a7b6c5d4e3f2a1b0c9d8e7f', kind: 'briefing', channel: 'brief', title: 'Daily brief', createdAt: now - 3600000, readAt: null, dismissedAt: null, runId: '9a8b7c6d5e4f3a2b1c0d9e8f7a6b5c4d',
      points: ['1 agent run finished since the last brief.', '0 unread feed items, 0 waiting for you.', 'Engine: qwen3.8-27b is loaded.'],
      links: [{ id: '9a8b7c6d5e4f3a2b1c0d9e8f7a6b5c4d', title: 'Daily brief', state: 'done' }], source: 'facts' },
    { id: '0a1b2c3d4e5f60718293a4b5c6d7e8f9', kind: 'update', channel: 'brief', title: 'Brief delayed: no model loaded', createdAt: now - 1800000, readAt: now - 1700000, dismissedAt: null, runId: '8b7c6d5e4f3a2b1c0d9e8f7a6b5c4d3e',
      body: 'The brief waits until a chat model is loaded. Noevia does not load one for it.',
      links: [{ id: '8b7c6d5e4f3a2b1c0d9e8f7a6b5c4d3e', title: 'Brief run', state: 'failed' }] },
    { id: '1c2d3e4f5a6b7c8d9e0f1a2b3c4d5e6f', kind: 'update', channel: 'brief', title: 'Old run no longer listed', createdAt: now - 900000, readAt: null, dismissedAt: null, runId: 'ffffffffffffffffffffffffffffffff',
      body: 'This update links to a run that has been removed.', links: [{ id: 'ffffffffffffffffffffffffffffffff', title: 'Removed run', state: null }] },
  ],
  agentsRuns: [
    { id: '9a8b7c6d5e4f3a2b1c0d9e8f7a6b5c4d', title: 'Daily brief', channel: 'brief', state: 'done', elapsedMs: 4210, bucket: 'finished', trigger: 'manual', kind: 'brief', createdAt: now - 3600000, archived: false },
    { id: '8b7c6d5e4f3a2b1c0d9e8f7a6b5c4d3e', title: 'Brief run', channel: 'brief', state: 'failed', elapsedMs: 900, bucket: 'finished', trigger: 'manual', kind: 'brief', createdAt: now - 7200000, archived: false },
    { id: '7c6d5e4f3a2b1c0d9e8f7a6b5c4d3e2f', title: 'Older brief', channel: 'brief', state: 'done', elapsedMs: 3900, bucket: 'finished', trigger: 'schedule', kind: 'brief', createdAt: now - 86400000, archived: true },
  ],
  agentsSettings: { paused: false, fullAuto: false, dailyTokenCap: 300000, usedToday: 508, runTokenCap: 50000, maxRunSecs: 600 },
  // QA switches, set with POST /api/qa-agents {noModel,busy,cap,fail500}.
  agentsFlags: { noModel: false, busy: false, cap: false, fail500: false, holdBusy: false },
  agentsLog: { list: [], detail: [], errors: [] },
};

const MIME = { '.html': 'text/html; charset=utf-8', '.js': 'text/javascript', '.css': 'text/css', '.svg': 'image/svg+xml', '.woff2': 'font/woff2', '.png': 'image/png' };

function body(req) {
  return new Promise((resolve) => {
    let raw = '';
    req.on('data', (c) => { raw += c; });
    req.on('end', () => { try { resolve(raw ? JSON.parse(raw) : {}); } catch { resolve({}); } });
  });
}

const MD_REPLY = '## Plan\n\nHere is **bold**, *italic* and `inline code`, plus a [link](https://example.com).\n\n- first item\n- second item\n  - nested item\n\n1. one\n2. two\n\n```js\nconst kv = "f16";\nconsole.log(kv);\n```\n\n| Card | VRAM |\n| --- | --- |\n| B50 | 16 GB |\n| B50 #2 | 16 GB |\n\n> a quoted note\n\nDone.';

// Dev-only generative-UI fixtures: a message starting "/ui <kind>" streams a 'ui' event (render_ui preview).
const UI_FIXTURES = {
  choices: { v: 1, root: { type: 'choices', id: 'pick', mode: 'single', prompt: 'Which KV layout should I test first?', options: [{ id: 'a', label: 'f16 on card 2', description: 'Fastest, needs 12 GB' }, { id: 'b', label: 'Spill to RAM', description: 'Slower, fits anywhere' }, { id: 'c', label: 'Compaction' }] } },
  form: { v: 1, root: { type: 'form', id: 'cfg', title: 'Run settings', submitLabel: 'Start run', fields: [{ id: 'name', kind: 'text', label: 'Run name', required: true }, { id: 'ctx', kind: 'number', label: 'Context (K tokens)', min: 8, max: 262, required: true }, { id: 'model', kind: 'select', label: 'Model', options: [{ id: 'q', label: 'Synthetic-27B' }, { id: 'f', label: 'Synthetic-Flash' }] }, { id: 'kv', kind: 'checkbox', label: 'Keep KV in f16' }] } },
  table: { v: 1, root: { type: 'table', title: 'GPU memory', columns: [{ id: 'c', label: 'Card' }, { id: 'v', label: 'VRAM' }, { id: 'u', label: 'Used' }], rows: [['B50 #1', '16 GB', '12.4 GB'], ['B50 #2', '16 GB', '3.1 GB'], ['Link: https://example.com/x', '-', 'plain text only']] } },
  chart: { v: 1, root: { type: 'chart', title: 'Tokens per second', kind: 'bar', xLabel: 'Quant', yLabel: 'tok/s', points: [{ label: 'Q8', value: 31 }, { label: 'Q6', value: 38 }, { label: 'Q5', value: 44 }, { label: 'Q4', value: 52 }, { label: 'Q3', value: 61 }] } },
  diagram: { v: 1, root: { type: 'diagram', title: 'Request flow', nodes: [{ id: 'u', label: 'Browser' }, { id: 'w', label: 'Web server' }, { id: 'r', label: 'Router' }, { id: 'f', label: 'Fast model' }, { id: 's', label: 'Smart model' }, { id: 'o', label: 'Reply stream' }], edges: [{ from: 'u', to: 'w' }, { from: 'w', to: 'r' }, { from: 'r', to: 'f', label: 'simple' }, { from: 'r', to: 's', label: 'hard' }, { from: 'f', to: 'o' }, { from: 's', to: 'o' }] } },
  approval: { v: 1, nodes: [{ type: 'approval', id: 'ap', title: 'Restart the worker container?', rows: [{ key: 'Action', value: 'docker restart qa-worker' }, { key: 'Reason', value: 'Health check failed twice' }, { key: 'Risk', value: 'Jobs in flight are retried' }] }, { type: 'code', title: 'Command', text: 'docker restart qa-worker # <safe as text>' }, { type: 'diff', title: 'Config change', text: '- restart: no\n+ restart: unless-stopped' }] },
  progress: { v: 1, root: { type: 'progress', title: 'Release steps', steps: [{ label: 'Build web image', state: 'done' }, { label: 'Run tests', state: 'done' }, { label: 'Deploy to staging', state: 'active' }, { label: 'Switch traffic', state: 'pending' }, { label: 'Smoke test', state: 'failed' }] } },
  explainer: { v: 1, nodes: [{ type: 'explainer', heading: 'What is KV cache?', blocks: ['The KV cache stores the attention keys and values of every token already read, so the model does not recompute them.', 'It grows with context length, which is why long chats need more memory.'], tryIt: { type: 'choices', id: 'try', mode: 'multi', prompt: 'Try it: what would you like to see?', options: [{ id: 'sz', label: 'Size for 128K context' }, { id: 'sp', label: 'How spilling to RAM works' }] } }, { type: 'checklist', id: 'todo', title: 'Next steps', items: [{ id: '1', label: 'Measure f16 speed', checked: true }, { id: '2', label: 'Measure compaction' }] }] },
  bad: { v: 1, root: { type: 'form', id: 'x', fields: [{ id: 'a', kind: 'text', label: '<img src=x onerror=alert(1)>' }], injected: true } },
};

function streamReply(res, text, opts = {}) {
  res.writeHead(200, { 'content-type': 'text/event-stream', 'cache-control': 'no-store' });
  const send = (d) => res.write(`data: ${JSON.stringify(d)}\n\n`);
  send({ type: 'meta', model: 'Synthetic-27B' });
  send({ type: 'reasoning', text: opts.md ? 'Plan:\n\n1. **Compare** the two options\n2. Pick `f16` KV\n\n- note one\n- note two' : 'Synthetic reasoning for the QA reply.' });
  if (opts.tool) {
    send({ type: 'tool', index: 0, name: 'web_search', args: '{"q":"QA synthetic"}' });
    send({ type: 'tool_result', index: 0, name: 'web_search', text: 'Synthetic search result.', public: true });
  }
  const words = text.split(' ');
  let i = 0;
  const timer = setInterval(() => {
    if (res.destroyed) { clearInterval(timer); return; }
    if (i < words.length) { send({ type: 'delta', text: (i ? ' ' : '') + words[i] }); i += 1; return; }
    clearInterval(timer);
    if (opts.ui) send({ type: 'ui', uiId: opts.ui.uiId, spec: opts.ui.spec });
    if (opts.cut) { res.end(); return; } // connection ends before 'done' → the client marks it failed
    send({ type: 'usage', promptTokens: 120, completionTokens: words.length, totalTokens: 120 + words.length, tokensPerSecond: 38.5 });
    send({ type: 'done', model: 'Synthetic-27B' });
    if (opts.title) send({ type: 'title', title: opts.title });
    res.end();
  }, opts.slow ? 250 : 40);
}

// Optional live-engine mode: QA_ENGINE=http://host:port/v1 QA_ENGINE_MODEL=<name> forwards /api/chat to a real
// OpenAI-compatible llama.cpp server and maps its stream onto the same SSE events (synthetic QA account only).
const ENGINE = process.env.QA_ENGINE || '';
const ENGINE_MODEL = process.env.QA_ENGINE_MODEL || '';
async function streamEngine(res, b) {
  res.writeHead(200, { 'content-type': 'text/event-stream', 'cache-control': 'no-store' });
  const send = (d) => res.write(`data: ${JSON.stringify(d)}\n\n`);
  const msgs = [...(b.history || []).filter((h) => h && h.role && typeof h.content === 'string').map((h) => ({ role: h.role, content: h.content })), { role: 'user', content: String(b.message || '') }];
  const ctl = new AbortController();
  res.on('close', () => ctl.abort());
  send({ type: 'meta', model: ENGINE_MODEL });
  try {
    const r = await fetch(`${ENGINE}/chat/completions`, { method: 'POST', headers: { 'content-type': 'application/json' }, signal: ctl.signal,
      body: JSON.stringify({ model: ENGINE_MODEL, messages: msgs, stream: true, max_tokens: Number(process.env.QA_ENGINE_MAX_TOKENS || 400), stream_options: { include_usage: true } }) });
    if (!r.ok || !r.body) { send({ type: 'error', message: `engine HTTP ${r.status}` }); return res.end(); }
    const dec = new TextDecoder(); let buf = ''; let n = 0; const t0 = Date.now();
    for await (const chunk of r.body) {
      buf += dec.decode(chunk, { stream: true });
      let i;
      while ((i = buf.indexOf('\n')) >= 0) {
        const line = buf.slice(0, i).trim(); buf = buf.slice(i + 1);
        if (!line.startsWith('data:')) continue;
        const data = line.slice(5).trim();
        if (data === '[DONE]') continue;
        let j; try { j = JSON.parse(data); } catch { continue; }
        const d = j.choices && j.choices[0] && j.choices[0].delta;
        if (d && d.reasoning_content) send({ type: 'reasoning', text: d.reasoning_content });
        if (d && d.content) { n += 1; send({ type: 'delta', text: d.content }); }
        if (j.usage) send({ type: 'usage', promptTokens: j.usage.prompt_tokens, completionTokens: j.usage.completion_tokens, totalTokens: j.usage.total_tokens, tokensPerSecond: Math.round((j.usage.completion_tokens / Math.max(0.001, (Date.now() - t0) / 1000)) * 10) / 10 });
      }
    }
    send({ type: 'done', model: ENGINE_MODEL });
    if (!(b.history && b.history.length)) send({ type: 'title', title: 'Live engine QA chat' });
  } catch (e) { if (!ctl.signal.aborted) send({ type: 'error', message: String(e.message || e) }); }
  res.end();
}

http.createServer(async (req, res) => {
  const url = new URL(req.url, 'http://x');
  const p = url.pathname;
  const json = (v, status = 200) => { res.writeHead(status, { 'content-type': 'application/json' }); res.end(JSON.stringify(v)); };
  if (!p.startsWith('/api/')) {
    const file = path.join(DIST, p === '/' ? 'ui-v2.html' : p);
    if (!file.startsWith(DIST) || !fs.existsSync(file) || fs.statSync(file).isDirectory()) { res.writeHead(404); return res.end(); }
    res.writeHead(200, { 'content-type': MIME[path.extname(file)] || 'application/octet-stream' });
    return fs.createReadStream(file).pipe(res);
  }
  const b = ['POST', 'PUT', 'PATCH', 'DELETE'].includes(req.method) ? await body(req) : {};
  if (p === '/api/auth/session') return state.signedIn ? json({ user: USER }) : json({ error: 'not signed in' }, 401);
  if (p === '/api/auth/login/password') {
    if (b.username === 'qa-v2' && b.password === 'qa-v2-password') { state.signedIn = true; return json({ user: USER }); }
    return json({ error: 'Wrong username or password.' }, 401);
  }
  if (p === '/api/auth/logout') { state.signedIn = false; return json({ ok: true }); }
  if (!state.signedIn) return json({ error: 'not signed in' }, 401);
  if (p === '/api/profile' && req.method === 'GET') return json({ user: USER, passkeys: [{ id: 'pk1', name: 'QA passkey', deviceType: 'multiDevice', backedUp: true, createdAt: now }], sessions: [{ id: 's1', createdAt: now, lastSeenAt: now, expiresAt: now + 1e9, current: true }, { id: 's2', createdAt: now, lastSeenAt: now - 3600000, expiresAt: now + 1e9, userAgent: 'QA other browser' }] });
  if (p === '/api/profile') { USER.displayName = b.displayName || USER.displayName; return json({ user: USER }); }
  if (p === '/api/profile/features') { USER.diaryEnabled = !!b.diaryEnabled; return json({ diaryEnabled: USER.diaryEnabled }); }
  if (p === '/api/workspace') return json({ projects: state.projects, freeChats: state.freeChats });
  if (p === '/api/projects' && req.method === 'POST') { const pr = { id: `proj-${Date.now()}`, name: b.name, goal: b.goal || '', instructions: '', memories: [], files: [], routing: 'auto', chats: [] }; state.projects.push(pr); return json(pr); }
  const delProject = /^\/api\/projects\/([^/]+)$/.exec(p);
  if (delProject && req.method === 'DELETE') { state.projects = state.projects.filter((x) => x.id !== delProject[1]); return json({ ok: true }); }
  if (p === '/api/freechats') { state.freeChats = b.chats; return json({ ok: true }); }
  let m;
  if ((m = /^\/api\/projects\/([^/]+)\/chats$/.exec(p))) { const pr = state.projects.find((x) => x.id === m[1]); if (pr) pr.chats = b.chats; return json({ ok: true }); }
  if ((m = /^\/api\/projects\/([^/]+)\/config$/.exec(p))) { const pr = state.projects.find((x) => x.id === m[1]); Object.assign(pr || {}, b); return json({ ok: true }); }
  if ((m = /^\/api\/freechats\/([^/]+)$/.exec(p))) { state.freeChats = state.freeChats.filter((c) => c.id !== m[1]); return json({ ok: true }); }
  if ((m = /^\/api\/chats\/([^/]+)\/move$/.exec(p))) {
    const id = m[1];
    let meta = state.freeChats.find((c) => c.id === id);
    state.freeChats = state.freeChats.filter((c) => c.id !== id);
    for (const pr of state.projects) { meta = meta || pr.chats.find((c) => c.id === id); pr.chats = pr.chats.filter((c) => c.id !== id); }
    if (b.projectId) state.projects.find((x) => x.id === b.projectId).chats.unshift(meta); else state.freeChats.unshift(meta);
    return json({ ok: true, from: null });
  }
  if ((m = /^\/api\/chats\/([^/]+)\/history$/.exec(p))) {
    if (req.method === 'GET') return json({ history: state.history[m[1]] || [], revision: state.revision[m[1]] || 'r0' });
    state.history[m[1]] = b.history; state.revision[m[1]] = `r${Date.now()}`;
    return json({ ok: true, revision: state.revision[m[1]] });
  }
  if ((m = /^\/api\/chats\/([^/]+)\/export$/.exec(p))) { res.writeHead(200, { 'content-type': 'text/markdown', 'content-disposition': 'attachment; filename="qa-chat.md"' }); return res.end('# QA chat\n'); }
  if (p === '/api/chats/search') return json({ chats: (url.searchParams.get('q') || '').includes('kv') ? ['qa-c1'] : [], truncated: false });
  if (p === '/api/chat') {
    state.chatCalls += 1;
    state.lastChat = b;
    if (ENGINE) return streamEngine(res, b);
    const msg = String(b.message || '');
    const uiKind = /^\/ui (\w+)/.exec(msg);
    if (uiKind && UI_FIXTURES[uiKind[1]]) return streamReply(res, `Here is the ${uiKind[1]} preview.`, { ui: { uiId: `ui-${state.chatCalls}-${uiKind[1]}`, spec: UI_FIXTURES[uiKind[1]] } });
    if (msg.includes('markdown')) return streamReply(res, MD_REPLY, { md: true, slow: true });
    if (msg.includes('cut')) return streamReply(res, 'This synthetic reply is cut off before', { cut: true });
    if (msg.includes('slow')) return streamReply(res, 'A slow synthetic reply that keeps going so Stop can be pressed while it streams word by word for a while yet', { slow: true });
    return streamReply(res, `Synthetic reply ${state.chatCalls} to: ${msg.slice(0, 60)}`, { tool: msg.includes('tool'), title: b.history?.length ? undefined : 'QA V2 generated title' });
  }
  if (p === '/api/toolboxes/permitted') return json({ mode: 'chat', boxes: [{ id: 'web-search', label: 'Web search', description: 'Search the web', source: 'builtin', inApp: true, state: 'available', reason: null, active: false, tools: [{ name: 'web_search', description: 'Search', write: false, permission: 'allowed', reason: null }] }, { id: 'nextcloud-files', label: 'Nextcloud files', description: 'Read and write files', source: 'builtin', inApp: true, state: 'available', reason: null, active: true, tools: [{ name: 'files_write', description: 'Write', write: true, permission: 'needs-approval', reason: null }] }, { id: 'drive', label: 'Google Drive', description: 'x', source: 'mcp', state: 'unavailable', reason: 'Not connected', active: false, tools: [] }] });
  if (p === '/api/qa-last-chat') return json(state.lastChat);
  if (p === '/api/account/preferences') { if (req.method === 'PUT') { if (b.sendKey) state.prefs.sendKey = b.sendKey; if (b.notifications) Object.assign(state.prefs.notifications, b.notifications); } return json({ ...state.prefs, updatedAt: null }); }
  const codeTask = /^\/api\/projects\/([^/]+)\/code\/([^/]+)(?:\/(approve|cancel))?$/.exec(p);
  if (codeTask) {
    const t = state.codeTasks.find((x) => x.id === codeTask[2]);
    if (!t) return json({ error: 'not found' }, 404);
    if (codeTask[3] === 'approve') { if (b.approvalId !== 'ap-' + t.id) return json({ error: 'gone' }, 409); state.decisions.push(b.decision); t.status = b.decision === 'deny' ? 'running' : 'running'; t.approvalAction = null; return json({ ok: true }); }
    if (codeTask[3] === 'cancel') { state.codeTasks = state.codeTasks.filter((x) => x.id !== t.id); return json({ id: t.id, status: 'cancelled' }); }
    return json({ id: t.id, status: t.status, steps: [], capabilities: [], plan: null, result: null, approval: t.status === 'waiting_approval' ? { id: 'ap-' + t.id, action: 'write', title: 'Write notes.md', kind: 'write', command: '', paths: ['notes.md'], reason: 'The task wants to save its notes.', arguments: {}, diff: { path: 'notes.md', oldText: null, newText: 'hello from QA' } } : null });
  }
  if (p === '/api/stats') return json({ up: true, tokensPerSecond: 38.5, timeToFirstToken: 0.4, inputTokens: 120, outputTokens: 46, inputTokensTotal: 1200, outputTokensTotal: 460, requestCount: state.chatCalls, cpuPercent: 12, gpuPercent: 63, vramGb: 17.9, memoryGb: 21.4 });
  if (p === '/api/code/active') return json({ tasks: state.codeTasks, total: state.codeTasks.length });
  if (p === '/api/models/installed') return json([
    { name: 'Synthetic-27B', sizeGB: 17.1, loaded: true, labels: [], maxContext: 131072, suggested: true, mtp: { supported: true, enabled: false, reason: '' } },
    { name: 'Synthetic-Flash', sizeGB: 9.4, loaded: false, labels: [], maxContext: 65536, suggested: false },
  ]);
  if (p === '/api/models/load') return json({ ok: true });
  if (p === '/api/reasoning-settings') { if (req.method === 'PUT') state.reasoningDefault = b.default; return json({ default: state.reasoningDefault, effort: 'default', mode: 'real', admin: true }); }
  if (p === '/api/routing-default') { if (req.method === 'PUT') state.routingDefault = b.routing; return json({ routing: state.routingDefault, updated: 0 }); }
  if (p === '/api/sampling-settings') { if (req.method === 'PUT') state.sampling = b.enabled; return json({ enabled: state.sampling, admin: true }); }
  if (p === '/api/auto-roles') return json({ configured: true, roles: { fast: 'Synthetic-Flash', smart: 'Synthetic-27B' } });
  if (p === '/api/routing-mode') return json({ enabled: true, mode: 'local', storedMode: 'local', whenSensitive: 'ask', allowed: ['local', 'hybrid', 'cloud'], admin: true });
  if (p === '/api/chat-framing/preferences') return json({ autoAccept: false, keepReasoningTraces: true });
  if (p === '/api/chat-vault-mirror/preferences') return json({ enabled: false, available: true });
  if (p === '/api/integrations/storage') return json({ kind: 'nextcloud', baseUrl: 'https://qa.invalid', username: 'qa', corpusRoot: 'QA' });
  if (p === '/api/providers/chatgpt') return json({ state: 'disconnected' });
  if (p === '/api/providers') return json({ providers: [{ id: 'qa-prov', label: 'QA endpoint', baseUrl: 'http://qa.invalid/v1', defaultModel: 'qa-model' }] });
  if (p === '/api/qa-agents' && req.method === 'GET') return json({ flags: state.agentsFlags, log: state.agentsLog, now: Date.now() });
  if (p === '/api/qa-agents' && req.method === 'POST') {
    const { addApproval, setPaused, resetLog, releaseBusy, ...flags } = b;
    if (resetLog) state.agentsLog = { list: [], detail: [], errors: [] };
    // holdBusy keeps new runs queued with reason 'busy'; releaseBusy lets the held runs go (queued -> running -> done).
    if (releaseBusy) { state.agentsFlags.holdBusy = false; for (const r of state.agentsRuns) if (r.hold) { r.hold(); r.hold = null; r.reason = null; } }
    Object.assign(state.agentsFlags, flags);
    if (setPaused !== undefined) state.agentsSettings.paused = !!setPaused;
    // S1 never emits approvals; this injects one so the "not available yet" path can be clicked (the approvals route 404s).
    if (addApproval) state.agentsFeed.unshift({ id: 'abcdefabcdefabcdefabcdefabcdef12', kind: 'approval', channel: 'brief', title: 'QA approval', createdAt: Date.now(), readAt: null, dismissedAt: null, agent: 'Noevia agent', action: 'restart worker', detail: 'Injected by the stub.', approval: { id: 'qa-ap-1', state: 'open' } });
    return json({ ok: true, flags: state.agentsFlags });
  }
  if (p.startsWith('/api/agents/') || p === '/api/agents') {
    const mode = process.env.AGENTS_BACKEND || '';
    // Off or not allowed: every agents path is the same 404 as any unknown path (contract).
    if (mode !== '1') return json({ error: 'not found' }, 404);
    if (state.agentsFlags.fail500) { if (req.method === 'GET' && p === '/api/agents/summary') state.agentsLog.errors.push(Date.now()); return json({ error: 'internal error' }, 500); }
    const hex = () => [...Array(32)].map(() => Math.floor(Math.random() * 16).toString(16)).join('');
    const sinceParam = Number(url.searchParams.get('since'));
    if (p === '/api/agents/summary' && req.method === 'GET') {
      const t = Date.now();
      const since = Number.isFinite(sinceParam) && sinceParam > 0 ? sinceParam : t - 12 * 3600000;
      state.agentsSinceSeen = since;
      const live = state.agentsRuns.filter((r) => !r.archived);
      const running = live.filter((r) => r.state === 'running').length;
      const waiting = live.filter((r) => r.state === 'queued' || r.state === 'needs-input').length;
      const feed = state.agentsFeed.filter((f) => !f.dismissedAt);
      const sinceItems = feed.filter((f) => f.createdAt >= since);
      const latest = state.agentsRuns.slice().sort((x, y) => y.createdAt - x.createdAt)[0];
      return json({
        needsYou: live.filter((r) => r.state === 'needs-input').length,
        unread: feed.filter((f) => !f.readAt).length,
        running,
        since,
        away: {
          finished: state.agentsRuns.filter((r) => r.bucket === 'finished' && r.createdAt + r.elapsedMs >= since).length,
          outputs: sinceItems.filter((f) => f.kind === 'briefing').length,
          needs: 0,
          lines: sinceItems.slice(0, 5).map((f) => f.title),
        },
        agent: { name: 'Noevia agent', status: running ? 'running' : waiting ? 'waiting' : 'idle', last: latest ? latest.createdAt + latest.elapsedMs : null },
      });
    }
    if (p === '/api/agents/feed' && req.method === 'GET') {
      const ch = url.searchParams.get('channel') || '';
      const before = Number(url.searchParams.get('before')) || Infinity;
      const limit = Number(url.searchParams.get('limit') || 50);
      const all = state.agentsFeed.filter((f) => (!ch || f.channel === ch) && !f.dismissedAt && f.createdAt < before).sort((x, y) => y.createdAt - x.createdAt);
      const items = all.slice(0, limit);
      return json(items.length === limit && all.length > limit ? { items, next: items[items.length - 1].createdAt } : { items });
    }
    if ((m = /^\/api\/agents\/feed\/([^/]+)\/(read|dismiss)$/.exec(p)) && req.method === 'POST') {
      const item = state.agentsFeed.find((f) => f.id === m[1]);
      if (!item) return json({ error: 'not found' }, 404);
      const t = Date.now();
      if (!item.readAt) item.readAt = t;
      if (m[2] === 'dismiss' && !item.dismissedAt) item.dismissedAt = t;
      state.agentsCalls = (state.agentsCalls || []).concat(`${m[2]}:${m[1]}`);
      return json({ ok: true });
    }
    if (p === '/api/agents/runs' && req.method === 'GET') {
      state.agentsLog.list.push(Date.now());
      const st = url.searchParams.get('state') || '';
      const arch = url.searchParams.get('archived') || '0';
      if (st && !['queued', 'running', 'needs-input', 'done', 'failed', 'cancelled', 'interrupted'].includes(st)) return json({ error: 'bad state', code: 'bad_query' }, 400);
      if (!['0', '1', 'all'].includes(arch)) return json({ error: 'bad archived', code: 'bad_query' }, 400);
      const limit = Number(url.searchParams.get('limit') || 50);
      const runs = state.agentsRuns.filter((r) => (!st || r.state === st) && (arch === 'all' || (arch === '1') === !!r.archived)).sort((x, y) => y.createdAt - x.createdAt).slice(0, limit);
      return json({ runs: runs.map((r) => ({ ...r, elapsedMs: r.state === 'running' ? Date.now() - r.startedAt : r.elapsedMs })) });
    }
    if (p === '/api/agents/runs' && req.method === 'POST') {
      state.agentsCsrf = req.headers['x-csrf-token'] || null;
      if (b.routineId) return json({ error: 'Routines are not available yet.', code: 'routines_unavailable' }, 400);
      if (b.kind !== 'brief') return json({ error: 'bad kind', code: 'bad_kind' }, 400);
      if (state.agentsSettings.paused) return json({ error: 'Agents are paused.', code: 'paused' }, 409);
      if (state.agentsFlags.busy || state.agentsRuns.some((r) => r.state === 'queued' || r.state === 'running')) return json({ error: 'Another agent run is in progress.', code: 'busy' }, 409);
      if (state.agentsFlags.cap) return json({ error: "The agents' token budget for today is used up.", code: 'cap' }, 409);
      const id = hex();
      const run = { id, title: 'Brief run', channel: 'brief', state: 'queued', elapsedMs: 0, bucket: 'active', trigger: 'manual', kind: 'brief', createdAt: Date.now(), archived: false, startedAt: 0 };
      state.agentsRuns.unshift(run);
      if (state.agentsFlags.noModel) {
        run.reason = 'no-model';
        state.agentsFeed.unshift({ id: hex(), kind: 'update', channel: 'brief', title: 'Brief delayed: no model loaded', createdAt: Date.now(), readAt: null, dismissedAt: null, runId: id, body: 'The brief waits until a chat model is loaded. Noevia does not load one for it.', links: [{ id, title: 'Brief run', state: 'queued' }] });
        return json({ runId: id }, 202);
      }
      const tick = (ms, fn) => setTimeout(() => { if (run.state !== 'cancelled') fn(); }, ms).unref();
      const go = () => {
      tick(1500, () => { run.state = 'running'; run.bucket = 'active'; run.startedAt = Date.now(); });
      tick(4500, () => {
        run.state = 'done'; run.bucket = 'finished'; run.elapsedMs = Date.now() - run.startedAt;
        state.agentsFeed.unshift({ id: hex(), kind: 'briefing', channel: 'brief', title: 'Daily brief', createdAt: Date.now(), readAt: null, dismissedAt: null, runId: id, points: ['1 agent run finished since the last brief.', 'Engine: qwen3.8-27b is loaded.'], links: [{ id, title: 'Daily brief', state: 'done' }], source: 'facts' });
      });
      };
      if (state.agentsFlags.holdBusy) { run.reason = 'busy'; run.hold = go; } else go();
      return json({ runId: id }, 202);
    }
    if ((m = /^\/api\/agents\/runs\/([^/]+)\/(cancel|archive)$/.exec(p)) && req.method === 'POST') {
      const run = state.agentsRuns.find((r) => r.id === m[1]);
      if (!run) return json({ error: 'not found' }, 404);
      if (m[2] === 'cancel') {
        if (run.bucket === 'finished') return json({ state: run.state });
        run.state = 'cancelled'; run.bucket = 'finished'; run.elapsedMs = run.startedAt ? Date.now() - run.startedAt : 0;
        return json({ state: 'cancelled' });
      }
      if (run.bucket !== 'finished') return json({ error: 'Run is still active.', code: 'active' }, 409);
      run.archived = b.archived === false ? false : true;
      return json({ ok: true, archived: run.archived });
    }
    if ((m = /^\/api\/agents\/runs\/([^/]+)$/.exec(p)) && req.method === 'GET') {
      const run = state.agentsRuns.find((r) => r.id === m[1]);
      if (!run) return json({ error: 'not found' }, 404);
      state.agentsLog.detail.push({ id: run.id, at: Date.now() });
      const failed = run.state === 'failed';
      const steps = [['budgets', 'Check budgets'], ['wait', 'Wait for a free engine'], ['facts', 'Gather facts'], ['write', 'Write the brief'], ['post', 'Post to the feed']].map(([id, label], i) => ({ id, label, state: run.state === 'done' ? 'done' : failed ? (i < 1 ? 'done' : i === 1 ? 'failed' : 'pending') : i === 0 ? 'done' : i === 1 ? 'running' : 'pending' }));
      return json({ ...run, startedAt: run.startedAt || null, endedAt: null, model: 'qwen3.8-27b', tokensIn: 412, tokensOut: 96, toolCalls: 3, errorCode: failed ? 'no-model' : null, reason: run.state === 'queued' ? run.reason || null : null, steps, tools: [{ at: run.createdAt, tool: 'runs.finished', arg: '1 runs', ok: true }] });
    }
    if (p === '/api/agents/settings' && (req.method === 'GET' || req.method === 'PUT')) {
      if (req.method === 'PUT') {
        const known = ['paused', 'dailyTokenCap', 'fullAuto', 'confirm'];
        if (Object.keys(b).some((k) => !known.includes(k))) return json({ error: 'bad body', code: 'bad_body' }, 400);
        if (b.fullAuto === true) return json({ error: 'Full auto is not available yet.', code: 'full_auto_unavailable' }, 400);
        state.agentsCsrf = req.headers['x-csrf-token'] || null;
        if (typeof b.paused === 'boolean') state.agentsSettings.paused = b.paused;
        if (typeof b.dailyTokenCap === 'number') state.agentsSettings.dailyTokenCap = b.dailyTokenCap;
      }
      return json(state.agentsSettings);
    }
    if (p === '/api/agents/stop' && req.method === 'POST') {
      state.agentsSettings.paused = true;
      let n = 0;
      for (const r of state.agentsRuns) { if (r.bucket !== 'finished') { r.state = 'cancelled'; r.bucket = 'finished'; n += 1; } }
      return json({ ok: true, paused: true, cancelled: n });
    }
    if (p === '/api/agents/audit' && req.method === 'GET') {
      return json({ entries: [{ id: 12, at: Date.now(), runId: state.agentsRuns[0] ? state.agentsRuns[0].id : null, actor: 'agent', action: 'run.end', target: null, outcome: 'done', detailCode: null }] });
    }
    // Approvals and everything else do not exist in S1: 404 like any unknown path.
    return json({ error: 'not found' }, 404);
  }
  return json({ error: `stub: ${p}` }, 404);
}).listen(PORT, '127.0.0.1', () => console.log(`v2 stub on http://127.0.0.1:${PORT}/ui-v2.html (dist ${DIST})`));
