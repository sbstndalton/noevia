'use strict';

// Tests for auth.cjs and device-auth.cjs cookie-name selection, duplicate handling, and the
// NOEVIA_OLD_COOKIE_NAMES switch. Synthetic accounts and tokens only.

const assert = require('node:assert/strict');
const crypto = require('node:crypto');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const test = require('node:test');
const Database = require('better-sqlite3');
const { createAuth } = require('./auth.cjs');
const device = require('./device-auth.cjs');
const { seedAccount, seedDeviceToken } = require('../tests/server/seed-account.cjs');

const ORIGIN = 'https://noevia.example.test';
const digest = (v) => crypto.createHash('sha256').update(String(v)).digest('hex');

function withEnv(value, fn) {
  const had = Object.prototype.hasOwnProperty.call(process.env, 'NOEVIA_OLD_COOKIE_NAMES');
  const prev = process.env.NOEVIA_OLD_COOKIE_NAMES;
  if (value === undefined) delete process.env.NOEVIA_OLD_COOKIE_NAMES;
  else process.env.NOEVIA_OLD_COOKIE_NAMES = value;
  try {
    return fn();
  } finally {
    if (had) process.env.NOEVIA_OLD_COOKIE_NAMES = prev;
    else delete process.env.NOEVIA_OLD_COOKIE_NAMES;
  }
}

function makeFixture(t, envVal, publicOrigin = ORIGIN) {
  const root = fs.mkdtempSync(path.join(os.tmpdir(), 'noevia-cookie-names-'));
  const warn = console.warn;
  console.warn = () => {};
  let auth;
  try {
    auth = withEnv(envVal, () => createAuth({ dataDir: root, publicOrigin }));
  } finally {
    console.warn = warn;
  }
  t.after(() => { auth.db.close(); fs.rmSync(root, { recursive: true, force: true }); });
  const userId = seedAccount(root, { username: 'qa-cookie' }).id;
  const now = Date.now();
  const db = new Database(path.join(root, 'cowork.db'));
  try {
    const ins = db.prepare(
      'INSERT INTO sessions(id_hash,user_id,csrf_hash,created_at,last_seen_at,expires_at,user_agent,ip) VALUES(?,?,?,?,?,?,?,?)'
    );
    ins.run(digest('new-sess'), userId, digest('new-csrf'), now, now, now + 3_600_000, 'qa', '127.0.0.1');
    ins.run(digest('old-sess'), userId, digest('old-csrf'), now, now, now + 3_600_000, 'qa', '127.0.0.1');
  } finally {
    db.close();
  }
  return { root, auth, userId, now };
}

test('invalid NOEVIA_OLD_COOKIE_NAMES is rejected at auth creation', (t) => {
  const root = fs.mkdtempSync(path.join(os.tmpdir(), 'noevia-cookie-invalid-'));
  t.after(() => fs.rmSync(root, { recursive: true, force: true }));
  const warn = console.warn;
  console.warn = () => {};
  try {
    for (const bad of ['yes', 'true', 'false', '2', ' 0']) {
      assert.throws(
        () => withEnv(bad, () => createAuth({ dataDir: root, publicOrigin: ORIGIN })),
        /NOEVIA_OLD_COOKIE_NAMES/
      );
    }
  } finally {
    console.warn = warn;
  }
});

test('Release A: new name wins without fallback, doubled new refused, doubled old keeps last-wins', (t) => {
  const f = makeFixture(t, '1');
  const req = (cookie, csrf) => ({ headers: { cookie, ...(csrf !== undefined ? { 'x-csrf-token': csrf } : {}) } });

  // New name alone works; old name alone works.
  assert.ok(f.auth.authenticate(req('__Host-noevia_session=new-sess')));
  assert.ok(f.auth.authenticate(req('cowork_session=old-sess')));

  // When new name is present (even empty or invalid), old name is never consulted.
  assert.equal(f.auth.authenticate(req('__Host-noevia_session=; cowork_session=old-sess')), null);
  assert.equal(f.auth.authenticate(req('__Host-noevia_session=invalid; cowork_session=old-sess')), null);

  // Doubled new name is refused; doubled old name keeps last-wins in Release A.
  assert.equal(f.auth.authenticate(req('__Host-noevia_session=new-sess; __Host-noevia_session=new-sess')), null);
  assert.equal(f.auth.authenticate(req('cowork_session=invalid; cowork_session=old-sess'))?.user.id, f.userId);
  assert.equal(f.auth.authenticate(req('cowork_session=old-sess; cowork_session=invalid')), null);

  // CSRF: new first, no fallback when present, doubled new refused, doubled old last-wins.
  const newAuthn = f.auth.authenticate(req('__Host-noevia_session=new-sess'));
  assert.equal(f.auth.csrfValid(req('__Host-noevia_csrf=new-csrf; cowork_csrf=old-csrf', 'new-csrf'), newAuthn), true);
  assert.equal(f.auth.csrfValid(req('__Host-noevia_csrf=bad; cowork_csrf=new-csrf', 'new-csrf'), newAuthn), false);
  assert.equal(f.auth.csrfValid(req('__Host-noevia_csrf=new-csrf; __Host-noevia_csrf=new-csrf', 'new-csrf'), newAuthn), false);
  assert.equal(f.auth.csrfValid(req('cowork_csrf=bad; cowork_csrf=new-csrf', 'new-csrf'), newAuthn), true);
});

test('Release B (NOEVIA_OLD_COOKIE_NAMES=0): old names are ignored by auth and device-auth', (t) => {
  const f = makeFixture(t, '0');
  const req = (cookie, csrf) => ({ headers: { cookie, ...(csrf !== undefined ? { 'x-csrf-token': csrf } : {}) } });

  assert.equal(f.auth.authenticate(req('cowork_session=old-sess')), null);
  const newAuthn = f.auth.authenticate(req('__Host-noevia_session=new-sess'));
  assert.ok(newAuthn);
  assert.equal(f.auth.csrfValid(req('cowork_csrf=new-csrf', 'new-csrf'), newAuthn), false);
  assert.equal(f.auth.csrfValid(req('__Host-noevia_csrf=new-csrf', 'new-csrf'), newAuthn), true);

  // device-auth.cjs: with =0, old cookie beside a device bearer is NOT treated as a session cookie.
  const tokens = seedDeviceToken(f.root, f.userId, { clientName: 'Unit Mac', now: f.now });
  const deviceAuth = device.createDeviceAuth({
    db: f.auth.db, publicUser: f.auth.publicUser, guard: f.auth.rustAuth, now: () => f.now,
    audit: () => {},
  });
  const gate = device.createRequestAuth({ enabled: () => true, deviceAuth, authService: f.auth });
  withEnv('0', () => {
    const withOld = { headers: { authorization: `Bearer ${tokens.access}`, cookie: 'cowork_session=old-sess' } };
    const withNew = { headers: { authorization: `Bearer ${tokens.access}`, cookie: '__Host-noevia_session=new-sess' } };
    assert.ok(gate.authenticate(withOld));
    assert.equal(gate.csrfValid(withOld, gate.authenticate(withOld)), true);
    assert.equal(gate.authenticate(withNew), null);
  });
});

test('unset switch on an https-only install: old names are ignored', (t) => {
  const f = makeFixture(t, undefined);
  const req = (cookie, csrf) => ({ headers: { cookie, ...(csrf !== undefined ? { 'x-csrf-token': csrf } : {}) } });
  const newAuthn = f.auth.authenticate(req('__Host-noevia_session=new-sess'));
  assert.ok(newAuthn);
  // Together, so a run without the change shows every refusal.
  assert.deepEqual({
    oldCookieNames: f.auth.oldCookieNames,
    oldSessionSignsIn: f.auth.authenticate(req('cowork_session=old-sess')) !== null,
    oldCsrfCounts: !!f.auth.csrfValid(req('cowork_csrf=new-csrf', 'new-csrf'), newAuthn),
    newCsrfCounts: !!f.auth.csrfValid(req('__Host-noevia_csrf=new-csrf', 'new-csrf'), newAuthn),
  }, { oldCookieNames: false, oldSessionSignsIn: false, oldCsrfCounts: false, newCsrfCounts: true });
});

test('unset switch keeps the old names with a plain-http address or none', (t) => {
  const old = { headers: { cookie: 'cowork_session=old-sess' } };
  for (const origin of ['http://127.0.0.1:8021', '']) {
    const f = makeFixture(t, undefined, origin);
    assert.equal(f.auth.oldCookieNames, true, origin || 'no address');
    assert.ok(f.auth.authenticate(old), origin || 'no address');
  }
  // An earlier or an additional plain-http address counts too, though the main one is https.
  const f = makeFixture(t, undefined);
  const warn = console.warn;
  console.warn = () => {};
  t.after(() => { console.warn = warn; });
  const again = (opts) => withEnv(undefined, () => createAuth({ dataDir: f.root, publicOrigin: ORIGIN, ...opts }));
  const extra = again({ additionalOrigins: ['http://192.0.2.11:8021'] });
  assert.equal(extra.oldCookieNames, true);
  extra.db.close();
  const db = new Database(path.join(f.root, 'cowork.db'));
  db.prepare("INSERT OR REPLACE INTO settings(key,value) VALUES('previous_origins',?)").run('["http://192.0.2.11:8021"]');
  db.close();
  const moved = again({});
  assert.equal(moved.oldCookieNames, true);
  assert.ok(moved.authenticate(old));
  moved.db.close();
});
