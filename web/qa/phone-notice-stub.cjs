'use strict';
// Made-up `/api/notices*` backend for QA and browser scripts, matching lanes/server/phone-notice/PLAN.md.
// Activated in v2-stub-server.cjs when QA_PHONE_NOTICE is set (1|off|nokind|failing|toomany|error|refuse).
// POST /api/qa-notices { mode?, devices?, key?, hereCount? } updates or reads test state.
const crypto = require('node:crypto');

// Made-up 65-byte uncompressed P-256 public key (0x04 + 64 deterministic bytes), base64url encoded.
const DEFAULT_KEY = Buffer.concat([Buffer.from([0x04]), Buffer.alloc(64, 0x42)]).toString('base64url');
const ALLOWED_HOSTS = new Set(['web.push.apple.com', 'fcm.googleapis.com']);

/** What the server offers (notices.rs, SUBSCRIBABLE). */
const KINDS = ['novie-wrote', 'new-device', 'password-changed', 'wrong-tries'];
module.exports = (initialMode) => {
  if (!initialMode) return { serve: () => false, flag: () => ({}) };

  let mode = initialMode === '1' ? 'ok' : initialMode;
  let key = DEFAULT_KEY;
  let hereCount = 0;
  let testCount = 0;
  let devices = [
    {
      id: 'nd_other_1',
      name: 'Tablet',
      added: '2026-12-20T14:30:00.000Z',
      this: false,
      kinds: [...KINDS],
      state: 'ok',
    },
  ];

  const resetForMode = (next) => {
    mode = next;
    if (next === 'failing') {
      devices = [
        {
          id: 'nd_this_fail',
          name: 'iPhone',
          added: '2026-12-18T09:15:00.000Z',
          this: true,
          kinds: [...KINDS],
          state: 'failing',
          since: '2026-12-24T18:00:00.000Z',
        },
        {
          id: 'nd_other_1',
          name: 'Tablet',
          added: '2026-12-20T14:30:00.000Z',
          this: false,
          kinds: [...KINDS],
          state: 'ok',
        },
      ];
    } else if (next === 'toomany') {
      devices = Array.from({ length: 10 }, (_, i) => ({
        id: `nd_full_${i + 1}`,
        name: `Phone ${i + 1}`,
        added: '2026-12-15T10:00:00.000Z',
        this: false,
        kinds: [...KINDS],
        state: 'ok',
      }));
    }
  };
  resetForMode(mode);

  const sendJson = (res, status, body) => {
    res.writeHead(status, { 'content-type': 'application/json', 'cache-control': 'no-store' });
    res.end(JSON.stringify(body));
  };
  const sendEmpty = (res, status) => {
    res.writeHead(status, { 'cache-control': 'no-store' });
    res.end();
  };

  const validEndpoint = (raw) => {
    if (mode === 'refuse') return false;
    try {
      const u = new URL(String(raw || ''));
      return u.protocol === 'https:' && (!u.port || u.port === '443') && ALLOWED_HOSTS.has(u.hostname);
    } catch {
      return false;
    }
  };

  return {
    /** What `GET /api/features` says: nothing of it on a server that has no notices. */
    flag: () => (mode === 'off' ? {} : { notices: true }),
    serve(req, res, p, b) {
      if (p === '/api/qa-notices') {
        if (req.method === 'POST') {
          if (typeof b.mode === 'string') resetForMode(b.mode);
          if (Array.isArray(b.devices)) devices = b.devices;
          if (typeof b.key === 'string') key = b.key;
          if (b.resetCounts) { hereCount = 0; testCount = 0; }
        }
        sendJson(res, 200, { mode, key, devices, hereCount, testCount });
        return true;
      }
      if (!p.startsWith('/api/notices')) return false;

      if (mode === 'off') { sendJson(res, 404, { error: 'Not found' }); return true; }
      if (p === '/api/notices' && req.method === 'GET') {
        if (mode === 'error') { sendJson(res, 500, { error: 'Unavailable' }); return true; }
        const kinds = mode === 'nokind' ? [] : [...KINDS];
        sendJson(res, 200, { key, kinds, devices, ...(mode === 'held' ? { held: true } : {}) });
        return true;
      }
      if (p === '/api/notices/devices' && req.method === 'POST') {
        if (!validEndpoint(b.endpoint)) { sendJson(res, 400, { error: 'not_a_push_service', code: 'not_a_push_service' }); return true; }
        if (devices.length >= 10 && !devices.some((d) => d.this)) {
          sendJson(res, 409, { error: 'too_many', code: 'too_many' });
          return true;
        }
        const existing = devices.find((d) => d.this);
        if (existing) {
          existing.name = typeof b.name === 'string' && b.name ? b.name : existing.name;
          existing.kinds = Array.isArray(b.kinds) ? b.kinds : [...KINDS];
          existing.state = 'ok';
          delete existing.since;
          sendJson(res, 201, { id: existing.id });
          return true;
        }
        const id = `nd_${crypto.randomBytes(6).toString('hex')}`;
        devices.unshift({
          id,
          name: typeof b.name === 'string' && b.name ? b.name : 'Phone',
          added: new Date().toISOString(),
          this: true,
          kinds: Array.isArray(b.kinds) ? b.kinds : [...KINDS],
          state: 'ok',
        });
        sendJson(res, 201, { id });
        return true;
      }
      const delMatch = /^\/api\/notices\/devices\/([^/]+)$/.exec(p);
      if (delMatch && req.method === 'DELETE') {
        const id = decodeURIComponent(delMatch[1]);
        const idx = devices.findIndex((d) => d.id === id);
        if (idx < 0) { sendJson(res, 404, { error: 'Not found' }); return true; }
        devices.splice(idx, 1);
        sendEmpty(res, 204);
        return true;
      }
      const testMatch = /^\/api\/notices\/devices\/([^/]+)\/test$/.exec(p);
      if (testMatch && req.method === 'POST') {
        const id = decodeURIComponent(testMatch[1]);
        if (!devices.some((d) => d.id === id)) { sendJson(res, 404, { error: 'Not found' }); return true; }
        if (mode === 'ratelimit') { sendJson(res, 429, { error: 'rate_limited', code: 'rate_limited' }); return true; }
        testCount += 1;
        sendEmpty(res, 202);
        return true;
      }
      if (p === '/api/notices/here' && req.method === 'POST') {
        hereCount += 1;
        sendEmpty(res, 204);
        return true;
      }
      sendJson(res, 404, { error: 'Not found' });
      return true;
    },
  };
};
