'use strict';
// noevia#2275: a start that fails says at which step and with which code, and never a message, address or secret.
const test = require('node:test'), assert = require('node:assert/strict');
const { startupFault } = require('./startup-fault.cjs');

const SECRET = 'synthetic-secret-71c';
test('names the step, the chain of codes and the place in our own code', () => {
  const cause = Object.assign(new TypeError(`fetch failed http://user:${SECRET}@192.0.2.7/x`), { cause: Object.assign(new Error(SECRET), { code: 'ECONNREFUSED' }) });
  const err = Object.assign(new Error(`busy ${SECRET}`), { code: 'PROJECTS_BUSY', status: 503, cause });
  const line = startupFault('auto-roles pairing', err);
  assert.match(line, /^step=auto-roles pairing cause=PROJECTS_BUSY<TypeError<ECONNREFUSED status=503 at=startup-fault\.test\.cjs:\d+$/);
});

test('a reason of our own is told; one with anything else in it is not', () => {
  assert.match(startupFault('feature runtime', Object.assign(new Error('x'), { code: 'A_CODE', why: 'hello: timeout' })), / why=hello: timeout( |$)/);
  for (const why of [`http://192.0.2.7/${SECRET}`, `line\nbreak`, 'x'.repeat(61), { toString: () => SECRET }]) {
    assert.doesNotMatch(startupFault('feature runtime', Object.assign(new Error('x'), { why })), /why=/);
  }
});

test('nothing a message, a name, a code or a stack carries gets into the line', () => {
  const nasty = [
    Object.assign(new Error(`${SECRET}\n    at evil (${SECRET}.cjs:1:1)`), { code: `${SECRET}/x`, status: SECRET }),
    Object.assign(new Error('x'), { name: `Bad ${SECRET}`, stack: SECRET }),
    SECRET, null, undefined, 7, { code: { [SECRET]: 1 } },
    new Proxy({}, { get() { throw new Error(SECRET); } }),
  ];
  for (const err of nasty) {
    const line = startupFault('listen', err);
    assert.match(line, /^step=listen cause=\w+/);
    assert.ok(!line.includes(SECRET) && !line.includes('\n'), line);
  }
  const loop = new Error('x'); loop.cause = loop;
  assert.ok(startupFault('listen', loop).length < 300);
});
