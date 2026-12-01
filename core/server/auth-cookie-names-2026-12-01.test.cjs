'use strict';
// 2026-12-01 rename, phase 1: core's gate reads the session from noevia_session or cowork_session and checks the CSRF
// header against noevia_csrf when present, else cowork_csrf; both CSRF cookies present with different values never
// validate (no mixing an old cookie with a token minted for the new one). Synthetic accounts only.
const assert = require('node:assert/strict');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const test = require('node:test');
const { createAuth } = require('./auth.cjs');
const { seedAccount } = require('../tests/server/seed-account.cjs');

function fixture(t) {
  const root = fs.mkdtempSync(path.join(os.tmpdir(), 'noevia-cookie-names-'));
  const warn = console.warn;
  console.warn = () => {};
  let auth;
  try { auth = createAuth({ dataDir: root, publicOrigin: 'https://noevia.example.test' }); } finally { console.warn = warn; }
  t.after(() => { auth.db.close(); fs.rmSync(root, { recursive: true, force: true }); });
  return { auth, seeded: seedAccount(root, { username: 'owner' }) };
}

test('old/old, new/new and both-equal pass; mixed and missing are refused', (t) => {
  const { auth, seeded } = fixture(t);
  const { session, csrf } = seeded;
  assert.ok(session && csrf, 'seedAccount returns the session and csrf tokens');
  const req = (cookie, header = csrf) => ({ headers: { cookie, 'x-csrf-token': header } });
  const check = (r) => { const a = auth.authenticate(r); return !!a && auth.csrfValid(r, a); };
  assert.equal(check(req(`cowork_session=${session}; cowork_csrf=${csrf}`)), true, 'old/old');
  assert.equal(check(req(`noevia_session=${session}; noevia_csrf=${csrf}`)), true, 'new/new');
  assert.equal(check(req(`cowork_session=${session}; cowork_csrf=${csrf}; noevia_session=${session}; noevia_csrf=${csrf}`)), true, 'both equal');
  assert.equal(check(req(`noevia_session=${session}; cowork_csrf=${csrf}`)), true, 'one pair member of each name, same value');
  assert.equal(check(req(`noevia_session=${session}; cowork_csrf=${csrf}; noevia_csrf=stale`)), false, 'mixed CSRF cookies');
  assert.equal(check(req(`noevia_session=${session}; noevia_csrf=stale`, 'stale')), false, 'a token that is not the session\'s');
  assert.equal(check(req(`noevia_session=${session}`)), false, 'no CSRF cookie');
  assert.equal(check(req(`noevia_session=${session}; noevia_csrf=${csrf}`, '')), false, 'no CSRF header');
  assert.equal(auth.authenticate(req('noevia_session=; cowork_session=nope')), null);
  assert.ok(auth.authenticate(req(`noevia_session=; cowork_session=${session}`)), 'an empty new cookie falls back to the old');
});
