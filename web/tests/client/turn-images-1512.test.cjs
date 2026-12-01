'use strict';
const srcPath = require('./src-path.cjs');
// #1512: a chat turn names the project image sources it attaches (`turnImageIds`). The server loads
// and describes only those, so a text, CSV, JSON or DOCX message sends `[]` and skips the vision pass.
// Pure rules are checked behaviourally on synthetic ids; the wiring (composer -> ChatView -> App ->
// streamChat, and Retry/Regenerate keeping the original message's ids) is checked at source level,
// the way the rest of tests/client does it.
const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const ts = require('typescript');
const src = (rel) => fs.readFileSync(srcPath(rel), 'utf8');

function load(rel) {
  const exports = {};
  const out = ts.transpileModule(src(rel), { compilerOptions: { module: ts.ModuleKind.CommonJS, target: ts.ScriptTarget.ES2020 } }).outputText;
  new Function('exports', 'require', 'module', out)(exports, () => { throw new Error('no imports expected'); }, { exports });
  return exports;
}
const { addTurnImage, turnImageIdsToSend, TURN_IMAGE_CAP, turnImageId } = load('turn-images.ts');

test('the cap is the server\'s cap: 12 image sources per turn', () => {
  assert.equal(TURN_IMAGE_CAP, 12);
  assert.match(src('turn-images.ts'), /export const TURN_IMAGE_CAP = 12;/);
});

test('an id is usable only when it is a non-empty string of at most 80 characters', () => {
  assert.equal(turnImageId('img-synthetic-1'), 'img-synthetic-1');
  assert.equal(turnImageId('x'.repeat(80)), 'x'.repeat(80));
  assert.equal(turnImageId(''), null);
  assert.equal(turnImageId('x'.repeat(81)), null);
  assert.equal(turnImageId(42), null);
  assert.equal(turnImageId(undefined), null);
});

test('adding an image keeps it once and puts the newest last', () => {
  let ids = addTurnImage([], 'img-a');
  ids = addTurnImage(ids, 'img-b');
  ids = addTurnImage(ids, 'img-a');
  assert.deepEqual(ids, ['img-b', 'img-a']);
});

test('past the cap the oldest id goes, so the newest attachment is the one sent', () => {
  let ids = [];
  for (let i = 0; i < 14; i++) ids = addTurnImage(ids, `img-${i}`);
  assert.equal(ids.length, 12);
  assert.equal(ids[0], 'img-2');
  assert.equal(ids.at(-1), 'img-13');
});

test('an invalid id is ignored and never reaches the server', () => {
  assert.deepEqual(addTurnImage(['img-a'], ''), ['img-a']);
  assert.deepEqual(addTurnImage(['img-a'], 'x'.repeat(81)), ['img-a']);
});

test('what is sent is always an array: empty when the message attaches no images', () => {
  assert.deepEqual(turnImageIdsToSend(undefined), []);
  assert.deepEqual(turnImageIdsToSend(null), []);
  assert.deepEqual(turnImageIdsToSend([]), []);
});

test('what is sent drops invalid and repeated ids and stays within the cap', () => {
  assert.deepEqual(turnImageIdsToSend(['img-a', 'img-a', '', 7, 'img-b']), ['img-a', 'img-b']);
  const many = Array.from({ length: 20 }, (_, i) => `img-${i}`);
  const sent = turnImageIdsToSend(many);
  assert.equal(sent.length, 12);
  assert.equal(sent.at(-1), 'img-19');
});

test('the upload response type carries the image asset id the server returns', () => {
  assert.match(src('api.ts'), /attachment\?: \{ reduction\?: \{ note: string \}; assetId\?: string;/);
});
