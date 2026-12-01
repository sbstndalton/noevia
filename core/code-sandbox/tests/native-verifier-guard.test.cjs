'use strict';
const test = require('node:test'), assert = require('node:assert/strict');
const { PassThrough } = require('node:stream');
const { boundedText, teardown } = require('./native-verifier-guard.cjs');

test('a stream over the limit is recorded, not thrown from the data handler', () => {
  const stream = new PassThrough(), box = boundedText(10);
  stream.on('data', (chunk) => box.add(chunk));
  stream.write('123456789');
  assert.equal(box.exceeded, false);
  assert.doesNotThrow(() => stream.write('0'));
  assert.equal(box.exceeded, true);
  assert.equal(box.text, '1234567890');
  stream.write('more');
  assert.equal(box.text, '1234567890', 'nothing is kept past the limit');
  stream.destroy();
});

test('the limit matches the old assertion: length below the limit is fine, equal is over', () => {
  const box = boundedText(4);
  box.add('abc'); assert.equal(box.exceeded, false);
  box.add('d'); assert.equal(box.exceeded, true);
});

test('a failing teardown replaces nothing when the case already failed', () => {
  const logged = [];
  assert.doesNotThrow(() => teardown(() => { throw new Error('compose down failed'); }, new Error('case failed'), (m) => logged.push(m)));
  assert.equal(logged.length, 1);
  assert.match(logged[0], /compose down failed/);
});

test('a failing teardown is the failure when the case passed', () => {
  assert.throws(() => teardown(() => { throw new Error('compose down failed'); }, undefined, () => {}), /compose down failed/);
});

test('a teardown that works does nothing else', () => {
  let ran = 0;
  teardown(() => { ran++; }, new Error('case failed'), () => assert.fail('no log'));
  teardown(() => { ran++; }, undefined, () => assert.fail('no log'));
  assert.equal(ran, 2);
});
