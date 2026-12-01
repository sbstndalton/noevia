'use strict';
const test = require('node:test'), assert = require('node:assert/strict');
const { EventEmitter } = require('node:events');
const { startEscapedDescendant } = require('./native-verifier-descendant.cjs');

const fakeSpawn = (calls) => (command, args, options) => {
  const child = new EventEmitter(); child.unref = () => { child.unrefCalled = true; };
  calls.push({ command, args, options, child });
  return child;
};

test('the marker waits for the spawn event, not for the spawn call', () => {
  const calls = [], announced = [];
  const child = startEscapedDescendant('detached', () => announced.push('ESCAPED_DESCENDANT_STARTED'), { spawn: fakeSpawn(calls) });
  assert.deepEqual(announced, [], 'nothing is announced before the descendant is known to run');
  assert.equal(child.unrefCalled, true);
  assert.equal(calls[0].options.detached, true);
  assert.equal(calls[0].options.stdio, 'ignore');
  child.emit('spawn');
  assert.deepEqual(announced, ['ESCAPED_DESCENDANT_STARTED']);
});

test('pipe keeps the descendant on the case stdout and stderr', () => {
  const calls = [];
  startEscapedDescendant('pipe', () => {}, { spawn: fakeSpawn(calls) });
  assert.deepEqual(calls[0].options.stdio, ['ignore', 1, 2]);
});

test('a spawn failure fails the case and never prints the marker', () => {
  const calls = [], announced = [], failures = [];
  const child = startEscapedDescendant('detached', () => announced.push('x'), { spawn: fakeSpawn(calls), fail: (e) => failures.push(e) });
  const error = Object.assign(new Error('spawn EAGAIN'), { code: 'EAGAIN' });
  child.emit('error', error);
  assert.deepEqual(failures, [error]);
  assert.deepEqual(announced, []);
});

test('by default a spawn failure is thrown out of the event, as before', () => {
  const calls = [];
  const child = startEscapedDescendant('detached', () => assert.fail('must not announce'), { spawn: fakeSpawn(calls) });
  assert.throws(() => child.emit('error', new Error('spawn ENOMEM')), /ENOMEM/);
});

test('a real spawn of a missing executable reports an error and no marker', async () => {
  const announced = [];
  const failure = await new Promise((resolve) => {
    startEscapedDescendant('detached', () => announced.push('x'), { execPath: '/nonexistent/node', fail: resolve });
  });
  assert.equal(failure.code, 'ENOENT');
  assert.deepEqual(announced, []);
});

test('a real spawn announces once the descendant runs, in its own session', async () => {
  const child = await new Promise((resolve, reject) => {
    const started = startEscapedDescendant('detached', () => resolve(started), { fail: reject });
  });
  try {
    assert.ok(child.pid > 0);
    process.kill(child.pid, 0);
    const stat = require('node:fs').readFileSync('/proc/' + child.pid + '/stat', 'utf8');
    const fields = stat.slice(stat.lastIndexOf(') ') + 2).trim().split(/\s+/);
    assert.equal(Number(fields[3]), child.pid, 'the descendant leads its own session');
  } finally { try { process.kill(child.pid, 'SIGKILL'); } catch { /* already gone */ } }
});
