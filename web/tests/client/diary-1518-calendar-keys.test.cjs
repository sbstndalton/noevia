const srcPath = require('./src-path.cjs');
// #1518: the Diary calendar moves focus with the arrow keys (one roving tab stop, Left/Right a day, Up/Down a
// week), and Escape leaves an open day for its calendar. Synthetic dates only; no Diary content is read.
'use strict';
const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const vm = require('node:vm');
const ts = require('typescript');

const SRC = path.join(__dirname, '../../src');

function load(name) {
  const code = ts.transpileModule(fs.readFileSync(srcPath(name), 'utf8'), { compilerOptions: { module: ts.ModuleKind.CommonJS, target: ts.ScriptTarget.ES2022 } }).outputText;
  const exports = {};
  vm.runInNewContext(code, { exports, Intl, Date });
  return exports;
}
const data = load('diary-data.ts');

test('shiftDay steps whole days across month, year and daylight-saving changes', () => {
  assert.equal(data.shiftDay('2026-10-12', 1), '2026-10-13');
  assert.equal(data.shiftDay('2026-10-12', -7), '2026-10-05', 'Up is one week back');
  assert.equal(data.shiftDay('2026-10-05', 7), '2026-10-12', 'Down is one week forward');
  assert.equal(data.shiftDay('2026-10-01', -1), '2026-09-30', 'Left leaves the month');
  assert.equal(data.shiftDay('2026-12-31', 1), '2027-01-01', 'the year turns');
  assert.equal(data.shiftDay('2026-03-29', 1), '2026-03-30', 'the spring clock change does not skip or repeat a day');
  assert.equal(data.shiftDay('2026-10-25', 1), '2026-10-26', 'the autumn clock change does not either');
});

test('the arrow keys map to one day or one week, and every other key to nothing', () => {
  assert.equal(data.calendarArrowStep('ArrowLeft'), -1);
  assert.equal(data.calendarArrowStep('ArrowRight'), 1);
  assert.equal(data.calendarArrowStep('ArrowUp'), -7);
  assert.equal(data.calendarArrowStep('ArrowDown'), 7);
  for (const key of ['Enter', 'Escape', 'Tab', 'a', 'Home']) assert.equal(data.calendarArrowStep(key), null, key);
});
