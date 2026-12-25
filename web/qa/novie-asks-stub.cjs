'use strict';
// A made-up server for Novie's questions to other companies' models, with exactly the shapes agreed for /api/novie-door/ask and /asks. Shared by
// tests/client/v2-novie-asks.test.cjs and qa/v2-novie-asks.cjs. `routes(rel, method, body)` gives `{ status, body }`, or undefined for an address that isn't this one's.
// A body with a field the shapes don't have is refused, so that the page can't send one unnoticed. All names, prices and texts are made up.
const NOW = () => Math.floor(Date.now() / 1000);
const MODELS = [{ id: 'synth-large', inCentsPerM: 400, outCentsPerM: 2000, priceRead: '2026-12-24' }, { id: 'synth-small', inCentsPerM: 50, outCentsPerM: 250, priceRead: '2026-12-24' }];
const provider = (over) => ({ id: 'claude', name: 'Synth One', on: false, way: 'signin', ways: ['signin', 'key'], model: null, models: [], state: 'ready', hasKey: false, ...over });
const PROVIDERS = () => [provider(), provider({ id: 'chatgpt', name: 'Synth Two', ways: ['signin'] }), provider({ id: 'gemini', name: 'Synth Three' })];
let n = 0;
const asked = (over) => ({ id: (++n).toString(16).padStart(32, '0'), at: NOW() - n * 600, provider: 'claude', model: 'Synth One Large', way: 'signin', state: 'done', question: 'Why does a lighthouse lamp turn?', questionCut: false, answer: 'So that every ship sees it for a moment.', answerCut: false, seconds: 9, cents: null, ...over });
const CUT = 2000;
const PAGE = 50;

function asksServer(over = {}) {
  const s = {
    off: false, calls: [], providers: PROVIDERS(), limits: { hour: 6, day: 20, monthCents: null },
    used: { hour: 0, day: 0, monthCents: 0, reservedCents: 0, resets: { hour: null, day: null, month: Date.UTC(2027, 0, 1, 5) / 1000 } }, refusedToday: { count: 0, last: null, at: null }, asks: [],
    /** One refusal each, taken once: `{ change: { status, body } }`. */
    refuse: {}, ...over,
  };
  const no = (status, error) => ({ status, body: { error } });
  const once = (what) => { const r = s.refuse[what]; if (r) delete s.refuse[what]; return r; };
  const only = (body, fields) => body && typeof body === 'object' && Object.keys(body).sort().join() === [...fields].sort().join();
  const priced = (p) => { p.models = p.way === 'key' ? MODELS : []; };
  /** The server's word on a provider, from what is so. A state set by hand stays. */
  const settle = (p) => {
    if (p.way !== 'key') { if (['no_key', 'no_limit'].includes(p.state)) p.state = 'ready'; return; }
    if (!['ready', 'no_key', 'no_limit'].includes(p.state)) return;
    p.state = !p.hasKey ? 'no_key' : s.limits.monthCents === null ? 'no_limit' : 'ready';
    if (p.state !== 'ready') p.on = false;
  };
  const state = () => {
    const run = s.asks.find((a) => a.state === 'running');
    return { status: 200, body: structuredClone({ providers: s.providers, limits: s.limits, used: s.used, running: run ? { id: run.id, provider: run.provider, at: run.at } : null, refusedToday: s.refusedToday }) };
  };
  s.end = (id, over) => Object.assign(s.asks.find((a) => a.id === id), over);
  s.routes = (rel, method = 'GET', body) => {
    const [p, query = ''] = rel.split('?');
    if (!/^\/api\/novie-door\/asks?(\/|$)/.test(p)) return undefined;
    s.calls.push({ method, rel, body });
    if (s.off) return no(404, 'not found');
    const rest = p.slice('/api/novie-door'.length);
    if (rest === '/ask' && method === 'GET') return once('state') ?? state();
    if (rest === '/ask' && method === 'POST') {
      const r = once('change'); if (r) return r;
      if (only(body, ['limits']) && only(body.limits, ['hour', 'day', 'monthCents'])) { s.limits = { ...body.limits }; s.providers.forEach(settle); return state(); }
      const at = s.providers.find((x) => x.id === body?.provider);
      if (at && only(body, ['provider', 'on']) && typeof body.on === 'boolean') {
        if (body.on && at.way === 'key' && s.limits.monthCents === null) return no(409, 'no_limit');
        at.on = body.on; if (body.on && at.state === 'switched_off') { at.state = 'ready'; delete at.why; delete at.at; } return state();
      }
      if (at && only(body, ['provider', 'way', 'model']) && at.ways.includes(body.way) && (body.model === null || typeof body.model === 'string')) { at.way = body.way; at.model = body.model; if (at.way === 'key' && !at.model) at.on = false; priced(at); settle(at); return state(); }
      return no(400, 'bad request');
    }
    if (rest === '/ask/key') {
      const id = method === 'PUT' ? body?.provider : new URLSearchParams(query).get('provider');
      const at = s.providers.find((x) => x.id === id);
      if (!at || (method === 'PUT' && !(only(body, ['provider', 'key']) && body.key))) return no(400, 'bad request');
      const r = once('key'); if (r) return r;
      at.hasKey = method === 'PUT'; settle(at); return { status: 204, body: null };
    }
    if (rest === '/asks' && method === 'GET') {
      const r = once('list'); if (r) return r;
      const before = new URLSearchParams(query).get('before');
      const from = before ? s.asks.findIndex((a) => a.id === before) + 1 : 0;
      const some = s.asks.slice(from, from + PAGE);
      const short = (a) => ({ ...a, question: a.question.slice(0, CUT), questionCut: a.question.length > CUT, answer: a.answer?.slice(0, CUT) ?? null, answerCut: (a.answer?.length ?? 0) > CUT });
      return { status: 200, body: { asks: some.map(short), next: from + PAGE < s.asks.length ? some.at(-1).id : null } };
    }
    if (rest === '/asks' && method === 'DELETE') { const r = once('all'); if (r) return r; s.asks = []; return { status: 204, body: null }; }
    const m = /^\/asks\/([0-9a-f]{32})(\/stop)?$/.exec(rest);
    const one = m && s.asks.find((a) => a.id === m[1]);
    if (!one) return no(404, 'not found');
    if (m[2] && method === 'POST') { const r = once('stop'); if (r) return r; if (one.state === 'running') Object.assign(one, { state: 'stopped', seconds: 4 }); return { status: 202, body: null }; }
    if (!m[2] && method === 'GET') return once('one') ?? { status: 200, body: { ...one } };
    if (!m[2] && method === 'DELETE') { const r = once('delete'); if (r) return r; s.asks = s.asks.filter((a) => a !== one); return { status: 204, body: null }; }
    return no(405, 'method not allowed');
  };
  return s;
}
module.exports = { asksServer, asked, provider, MODELS };
