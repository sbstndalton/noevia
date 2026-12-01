'use strict';
// 2026-12-01 rename, phase 1: core's gate tries noevia_session then cowork_session, and the CSRF header must equal one
// of noevia_csrf / cowork_csrf and hash to the session's own CSRF hash. A stale new cookie (left by a rollback to a
// release that set only the old names) never hides the live old pair. Synthetic accounts only.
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

test('old/old, new/new and both-equal pass; a stale new cookie never hides the live old one; missing is refused', (t) => {
  const { auth, seeded } = fixture(t);
  const { session, csrf } = seeded;
  assert.ok(session && csrf, 'seedAccount returns the session and csrf tokens');
  const req = (cookie, header = csrf) => ({ headers: { cookie, 'x-csrf-token': header } });
  const check = (r) => { const a = auth.authenticate(r); return !!a && auth.csrfValid(r, a); };
  assert.equal(check(req(`cowork_session=${session}; cowork_csrf=${csrf}`)), true, 'old/old');
  assert.equal(check(req(`noevia_session=${session}; noevia_csrf=${csrf}`)), true, 'new/new');
  assert.equal(check(req(`cowork_session=${session}; cowork_csrf=${csrf}; noevia_session=${session}; noevia_csrf=${csrf}`)), true, 'both equal');
  assert.equal(check(req(`noevia_session=${session}; cowork_csrf=${csrf}`)), true, 'one pair member of each name, same value');
  assert.equal(check(req(`noevia_session=${session}; cowork_csrf=${csrf}; noevia_csrf=stale`)), true, 'a stale new CSRF cookie beside the live old one');
  assert.equal(check(req(`noevia_session=${session}; cowork_csrf=${csrf}; noevia_csrf=stale`, 'stale')), false, 'the stale value is not this session\'s token');
  assert.equal(check(req(`noevia_session=stale-session; noevia_csrf=stale; cowork_session=${session}; cowork_csrf=${csrf}`)), true, 'a stale new session cookie beside the live old pair (rollback, then roll forward)');
  assert.equal(check(req(`noevia_session=${session}; noevia_csrf=stale`, 'stale')), false, 'a token that is not the session\'s');
  assert.equal(check(req(`noevia_session=${session}`)), false, 'no CSRF cookie');
  assert.equal(check(req(`noevia_session=${session}; noevia_csrf=${csrf}`, '')), false, 'no CSRF header');
  assert.equal(auth.authenticate(req('noevia_session=; cowork_session=nope')), null);
  assert.ok(auth.authenticate(req(`noevia_session=; cowork_session=${session}`)), 'an empty new cookie falls back to the old');
});
