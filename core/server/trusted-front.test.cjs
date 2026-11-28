'use strict';
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const test = require('node:test');
const { trustedFront, trustedFrontAuthority, loopbackAuthority, sameSecret } = require('./trusted-front.cjs');

const SECRET = 'f'.repeat(40);
const req = (over = {}) => ({ socket: { remoteAddress: '127.0.0.1' }, headers: { 'x-noevia-store-token': SECRET }, ...over });

test('only the front\'s own loopback call with the secret is trusted', () => {
  assert.equal(trustedFront(req(), SECRET), true);
  assert.equal(trustedFront(req({ socket: { remoteAddress: '::1' } }), SECRET), true);
  assert.equal(trustedFront(req({ socket: { remoteAddress: '::ffff:127.0.0.1' } }), SECRET), true);
  assert.equal(trustedFront(req({ socket: { remoteAddress: '10.0.0.5' } }), SECRET), false, 'not loopback');
  assert.equal(trustedFront(req({ socket: {} }), SECRET), false);
  assert.equal(trustedFront(req({ headers: {} }), SECRET), false, 'no token');
  assert.equal(trustedFront(req({ headers: { 'x-noevia-store-token': `${SECRET}x` } }), SECRET), false, 'wrong token');
  assert.equal(trustedFront(req({ headers: { 'x-noevia-store-token': SECRET, 'x-forwarded-for': '203.0.113.9' } }), SECRET), false, 'proxied');
  assert.equal(trustedFront(req({ headers: { 'x-noevia-store-token': SECRET, 'x-noevia-client-ip': '203.0.113.9' } }), SECRET), false, 'proxied');
});

test('an empty secret trusts nobody, not even an empty token (the failure of #2218 review H1)', () => {
  assert.equal(sameSecret('', ''), false);
  assert.equal(sameSecret(undefined, ''), false);
  assert.equal(trustedFront(req({ headers: { 'x-noevia-store-token': '' } }), ''), false);
  assert.equal(trustedFront(req(), ''), false);
});

test('the model maintenance lease, the admission lease and the research bridge share this one check', () => {
  for (const f of ['model-maintenance-lease.cjs', 'inference-admission-lease.cjs', 'rust-research-bridge.cjs']) {
    const text = fs.readFileSync(path.join(__dirname, f), 'utf8');
    assert.ok(text.includes("require('./trusted-front.cjs')"), f);
    assert.equal(/const LOOPBACK|function sameSecret/.test(text), false, `${f} carries no copy of the check`);
  }
});

test('the approval bridge Host names this listener on loopback (#3071)', () => {
  for (const ok of ['127.0.0.1:19020', '127.0.0.1', '127.9.0.1:19020', 'localhost:19020', 'LOCALHOST', '[::1]:19020', '[::1]']) {
    assert.equal(loopbackAuthority(ok, 19020), true, ok);
  }
  for (const bad of [undefined, '', 'rebound.example', 'rebound.example:19020', '127.0.0.1.rebound.example:19020',
    '127.0.0.1:19021', '127.0.0.1:', '127.0.0.256:19020', '10.0.0.1:19020', '0.0.0.0:19020', '[::2]:19020', '::1',
    '[::1]19020', '127.0.0.1:19020:1', 'localhost.:19020']) {
    assert.equal(loopbackAuthority(bad, 19020), false, String(bad));
  }
  const at = (host) => req({ socket: { remoteAddress: '127.0.0.1', localPort: 19020 }, headers: { 'x-noevia-store-token': SECRET, host } });
  assert.equal(trustedFrontAuthority(at('127.0.0.1:19020'), SECRET), true);
  assert.equal(trustedFrontAuthority(at('rebound.example:19020'), SECRET), false, 'DNS rebinding');
  assert.equal(trustedFrontAuthority(at(undefined), SECRET), false, 'no Host');
  assert.equal(trustedFrontAuthority({ ...at('127.0.0.1:19020'), headers: { host: '127.0.0.1:19020' } }, SECRET), false, 'no token');
  // trustedFront itself still accepts any Host: the chat-turn relay forwards the client's.
  assert.equal(trustedFront(at('noevia.example'), SECRET), true);
});
