#!/usr/bin/env node
// Offline QA backend for UI v2 (src/v2): serves a v2 build and answers the API calls v2 makes with
// synthetic data, in memory, so sign-in, the chat list, streaming, Stop, Retry/Continue, Regenerate,
// Edit & re-run and Settings can be click-tested without a live server. Synthetic data only.
//   npm run build:v2 && node qa/v2-stub-server.cjs [port]   → http://127.0.0.1:<port>/ui-v2.html
//   QA_DIST=<dir> serves another build. Sign in as qa-v2 / qa-v2-password.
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
};

const MIME = { '.html': 'text/html; charset=utf-8', '.js': 'text/javascript', '.css': 'text/css', '.svg': 'image/svg+xml', '.woff2': 'font/woff2', '.png': 'image/png' };

function body(req) {
  return new Promise((resolve) => {
    let raw = '';
    req.on('data', (c) => { raw += c; });
    req.on('end', () => { try { resolve(raw ? JSON.parse(raw) : {}); } catch { resolve({}); } });
  });
}

function streamReply(res, text, opts = {}) {
  res.writeHead(200, { 'content-type': 'text/event-stream', 'cache-control': 'no-store' });
  const send = (d) => res.write(`data: ${JSON.stringify(d)}\n\n`);
  send({ type: 'meta', model: 'Synthetic-27B' });
  send({ type: 'reasoning', text: 'Synthetic reasoning for the QA reply.' });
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
    if (opts.cut) { res.end(); return; } // connection ends before 'done' → the client marks it failed
    send({ type: 'usage', promptTokens: 120, completionTokens: words.length, totalTokens: 120 + words.length, tokensPerSecond: 38.5 });
    send({ type: 'done', model: 'Synthetic-27B' });
    if (opts.title) send({ type: 'title', title: opts.title });
    res.end();
  }, opts.slow ? 250 : 40);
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
    const msg = String(b.message || '');
    if (msg.includes('cut')) return streamReply(res, 'This synthetic reply is cut off before', { cut: true });
    if (msg.includes('slow')) return streamReply(res, 'A slow synthetic reply that keeps going so Stop can be pressed while it streams word by word for a while yet', { slow: true });
    return streamReply(res, `Synthetic reply ${state.chatCalls} to: ${msg.slice(0, 60)}`, { tool: msg.includes('tool'), title: b.history?.length ? undefined : 'QA V2 generated title' });
  }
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
  return json({ error: `stub: ${p}` }, 404);
}).listen(PORT, '127.0.0.1', () => console.log(`v2 stub on http://127.0.0.1:${PORT}/ui-v2.html (dist ${DIST})`));
