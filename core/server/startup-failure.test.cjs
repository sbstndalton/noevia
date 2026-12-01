'use strict';
// noevia#2275: the startup failure line names its cause.
const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const { describeStartupFailure } = require('./startup-failure.cjs');

test('the cause is named: class, code and the first line of the message', () => {
  const refused = Object.assign(new Error('connect ECONNREFUSED 127.0.0.1:20021\n    at TCPConnectWrap.afterConnect'), { code: 'ECONNREFUSED' });
  assert.equal(describeStartupFailure(refused), 'Error ECONNREFUSED: connect ECONNREFUSED 127.0.0.1:20021');
  assert.equal(describeStartupFailure(new TypeError('x is not a function')), 'TypeError: x is not a function');
  assert.equal(describeStartupFailure('plain text'), 'string: plain text');
  assert.equal(describeStartupFailure(undefined), 'unknown error');
});

test('credentials in a URL and long or multi-line messages are not logged', () => {
  const text = describeStartupFailure(new Error('GET http://user:pw-secret@host:1/x?token=abc123 failed'));
  assert.doesNotMatch(text, /pw-secret|abc123|user:/);
  assert.match(text, /host:1/);
  assert.ok(describeStartupFailure(new Error('x'.repeat(5000))).length <= 300);
  assert.doesNotMatch(describeStartupFailure(new Error('a\nSECRET-LINE-TWO')), /SECRET-LINE-TWO/);
});

test('index.cjs reports the cause on the live boot path instead of the bare line', () => {
  const index = fs.readFileSync(path.join(__dirname, 'index.cjs'), 'utf8');
  assert.match(index, /\.catch\(\(error\) => \{ console\.error\(`\[startup\] readiness or initialisation failed: \$\{require\('\.\/startup-failure\.cjs'\)\.describeStartupFailure\(error\)\}`\)/);
  assert.doesNotMatch(index, /console\.error\('\[startup\] readiness or initialisation failed'\)/);
});
