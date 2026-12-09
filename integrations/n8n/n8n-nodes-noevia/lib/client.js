'use strict';
/**
 * Small, dependency-free Noevia client for the n8n node.
 * Allowed operations only: chat.send, agent.run, brain.read.
 * Never logs or returns the token; every error text and returned value is redacted.
 */

const OPERATIONS = Object.freeze(['chat.send', 'agent.run', 'brain.read']);
const MAX_RESPONSE_BYTES = 1024 * 1024; // 1 MiB
const DEFAULT_TIMEOUT_MS = 60 * 1000;
const MAX_TIMEOUT_MS = 300 * 1000;

// ASSUMPTION: the server code searched has no brain page read route (only /api/brain/status
// and /api/brain/activity). Until one exists, this is the route we call; change it here only.
const BRAIN_PAGE_ROUTE_PREFIX = '/api/brain/pages/';

const REDACTED = '[redacted]';

class NoeviaError extends Error {
  constructor(message, code) {
    super(message);
    this.name = 'NoeviaError';
    this.code = code || 'noevia_error';
  }
}

function escapeRe(s) {
  return s.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
}

/** Remove the token, any Bearer value and cookie values from a string. */
function redactString(text, token) {
  let s = String(text);
  if (token && String(token).length > 0) s = s.replace(new RegExp(escapeRe(String(token)), 'g'), REDACTED);
  s = s.replace(/\bBearer\s+[^\s"',;]+/gi, 'Bearer ' + REDACTED);
  s = s.replace(/\b(set-cookie|cookie)(["']?\s*[:=]\s*)[^\r\n"]*/gi, '$1$2' + REDACTED);
  return s;
}

/** Deep-redact strings in plain JSON-like values. */
function redactDeep(value, token, depth = 0) {
  if (typeof value === 'string') return redactString(value, token);
  if (depth > 32 || value === null || typeof value !== 'object') return value;
  if (Array.isArray(value)) return value.map((v) => redactDeep(v, token, depth + 1));
  const out = {};
  for (const [k, v] of Object.entries(value)) {
    out[redactString(k, token)] = /^(authorization|cookie|set-cookie|token)$/i.test(k) ? REDACTED : redactDeep(v, token, depth + 1);
  }
  return out;
}

/** Validate and normalise the base URL. Returns {origin, prefix, href}. */
function parseBaseUrl(raw) {
  let u;
  try {
    u = new URL(String(raw || '').trim());
  } catch {
    throw new NoeviaError('Base URL is not a valid URL.', 'bad_base_url');
  }
  if (u.protocol !== 'http:' && u.protocol !== 'https:') throw new NoeviaError('Base URL must be http or https.', 'bad_base_url');
  if (u.username || u.password) throw new NoeviaError('Base URL must not contain credentials.', 'bad_base_url');
  if (!u.hostname) throw new NoeviaError('Base URL has no host.', 'bad_base_url');
  if (u.search || u.hash) throw new NoeviaError('Base URL must not contain a query or fragment.', 'bad_base_url');
  const prefix = u.pathname.replace(/\/+$/, '');
  return { origin: u.origin, prefix, href: u.origin + prefix };
}

function clampTimeout(ms) {
  const n = Number(ms);
  if (!Number.isFinite(n) || n <= 0) return DEFAULT_TIMEOUT_MS;
  return Math.min(Math.floor(n), MAX_TIMEOUT_MS);
}

function validateBrainName(name) {
  const n = String(name == null ? '' : name).trim();
  if (!n || n.length > 200) throw new NoeviaError('Brain page name is required (max 200 characters).', 'bad_page_name');
  if (!/^[\p{L}\p{N} _.\-\/]+$/u.test(n) || n.split('/').some((p) => p === '..' || p === '.')) {
    throw new NoeviaError('Brain page name has characters that are not allowed.', 'bad_page_name');
  }
  return n;
}

/** Build the request description for an operation (no network). */
function buildRequest(op, params, base) {
  if (!OPERATIONS.includes(op)) throw new NoeviaError('Operation not allowed.', 'bad_operation');
  const b = typeof base === 'string' ? parseBaseUrl(base) : base;
  if (op === 'chat.send') {
    const message = String(params.message == null ? '' : params.message);
    if (!message.trim()) throw new NoeviaError('Message is empty.', 'bad_message');
    return {
      method: 'POST',
      url: b.href + '/api/chat',
      accept: 'text/event-stream',
      // Shape follows the web client's streamChat body (mode 'chat', spaceId, message, history).
      body: { mode: 'chat', spaceId: String(params.spaceId || 'chat'), message, history: [], webChip: false },
    };
  }
  if (op === 'agent.run') {
    // The server accepts exactly {"kind":"brief"} and refuses anything else.
    return { method: 'POST', url: b.href + '/api/agents/runs', accept: 'application/json', body: { kind: 'brief' } };
  }
  const name = validateBrainName(params.name);
  const enc = name.split('/').map(encodeURIComponent).join('/');
  return { method: 'GET', url: b.href + BRAIN_PAGE_ROUTE_PREFIX + enc, accept: 'application/json', body: undefined };
}

/** What dryRun returns: the request with the token redacted. */
function describeRequest(req) {
  return {
    method: req.method,
    url: req.url,
    headers: { Authorization: 'Bearer ' + REDACTED, Accept: req.accept, ...(req.body ? { 'Content-Type': 'application/json' } : {}) },
    body: req.body,
  };
}

async function readCapped(res, maxBytes, controller) {
  if (!res.body) return ''; // 204/304 carry no body
  const chunks = [];
  let total = 0;
  const reader = res.body.getReader();
  for (;;) {
    const { done, value } = await reader.read();
    if (done) break;
    total += value.byteLength;
    if (total > maxBytes) {
      controller.abort();
      try { await reader.cancel(); } catch { /* ignore */ }
      throw new NoeviaError('Response is larger than the allowed size.', 'response_too_large');
    }
    chunks.push(Buffer.from(value));
  }
  return Buffer.concat(chunks).toString('utf8');
}

/** Parse an SSE body: returns {text, events}. Throws on an 'error' event. */
function parseSse(raw, token) {
  const events = [];
  for (const chunk of raw.replace(/\r\n/g, '\n').split('\n\n')) {
    const data = chunk.split('\n').filter((l) => l.startsWith('data:')).map((l) => l.slice(5).replace(/^ /, '')).join('\n');
    if (!data) continue;
    try { events.push(JSON.parse(data)); } catch { /* ignore non-JSON frames */ }
  }
  let text = '';
  let done = null;
  for (const e of events) {
    if (!e || typeof e !== 'object') continue;
    if (e.type === 'delta' && typeof e.text === 'string') text += e.text;
    else if (e.type === 'error') throw new NoeviaError('Noevia reported an error: ' + redactString(e.error || e.message || e.code || 'unknown', token), 'noevia_stream_error');
    else if (e.type === 'done') done = e;
  }
  if (!text && done && typeof done.reply === 'string') text = done.reply;
  return { text: redactString(text, token), events: events.length };
}

/** Run one allowed operation. opts: {baseUrl, token, timeoutMs, maxBytes, dryRun, fetchImpl} */
async function run(op, params, opts) {
  const token = opts && opts.token ? String(opts.token) : '';
  try {
    const base = parseBaseUrl(opts && opts.baseUrl);
    const req = buildRequest(op, params || {}, base);
    if (opts.dryRun) return { dryRun: true, request: describeRequest(req) };
    if (!token) throw new NoeviaError('Token is missing.', 'no_token');
    const timeoutMs = clampTimeout(opts.timeoutMs);
    const maxBytes = Math.min(opts.maxBytes || MAX_RESPONSE_BYTES, MAX_RESPONSE_BYTES);
    const controller = new AbortController();
    const timer = setTimeout(() => controller.abort(), timeoutMs);
    try {
      let res;
      try {
        res = await fetch(req.url, {
          method: req.method,
          redirect: 'manual',
          signal: controller.signal,
          headers: { Authorization: 'Bearer ' + token, Accept: req.accept, ...(req.body ? { 'Content-Type': 'application/json' } : {}) },
          body: req.body ? JSON.stringify(req.body) : undefined,
        });
      } catch (e) {
        if (controller.signal.aborted) throw new NoeviaError('Request timed out.', 'timeout');
        throw new NoeviaError('Request failed: ' + (e && e.cause && e.cause.code ? e.cause.code : 'network error'), 'network');
      }
      if (res.status >= 300 && res.status < 400) {
        try { await res.body.cancel(); } catch { /* ignore */ }
        throw new NoeviaError('Server answered with a redirect (' + res.status + '); redirects are not followed.', 'redirect_refused');
      }
      let raw;
      try {
        raw = await readCapped(res, maxBytes, controller);
      } catch (e) {
        if (e instanceof NoeviaError) throw e;
        if (controller.signal.aborted) throw new NoeviaError('Request timed out.', 'timeout');
        throw new NoeviaError('Reading the response failed.', 'network');
      }
      if (!res.ok) {
        let detail = '';
        try { const j = JSON.parse(raw); detail = typeof j.error === 'string' ? j.error : ''; } catch { /* not JSON */ }
        throw new NoeviaError('Noevia answered ' + res.status + (detail ? ': ' + redactString(detail.slice(0, 300), token) : '.'), 'http_' + res.status);
      }
      if (op === 'chat.send') return parseSse(raw, token);
      let json;
      try { json = JSON.parse(raw); } catch { json = { text: raw }; }
      if (op === 'brain.read') return redactDeep({ name: validateBrainName(params.name), page: json }, token);
      return redactDeep(json, token);
    } finally {
      clearTimeout(timer);
    }
  } catch (e) {
    if (e instanceof NoeviaError) throw new NoeviaError(redactString(e.message, token), e.code);
    throw new NoeviaError(redactString('Unexpected error: ' + (e && e.message), token), 'unexpected');
  }
}

module.exports = {
  OPERATIONS, MAX_RESPONSE_BYTES, DEFAULT_TIMEOUT_MS, MAX_TIMEOUT_MS, BRAIN_PAGE_ROUTE_PREFIX,
  NoeviaError, redactString, redactDeep, parseBaseUrl, buildRequest, describeRequest, parseSse, run,
};
