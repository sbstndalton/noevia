'use strict';
// Follow-up visual check from 78.1 side-by-side pictures: open-task scroll boxes keep glow/edge room without shifting cards.
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const test = require('node:test');

const root = path.resolve(__dirname, '../..');
const read = (rel) => fs.readFileSync(path.join(root, rel), 'utf8');

test('78.1: desktop open-task scroll boxes reserve room for card overhang and glow with equal negative margin', () => {
  const css = read('src/v2/next/tasks/next-tasks.css');
  assert.match(css, /\.nxt\[data-inside\] \.nxt-list > \.nxt-scroll\s*\{\s*margin-inline:\s*-24px -14px;\s*padding-inline:\s*24px 14px;\s*\}/);
  assert.match(css, /\.nxt\[data-inside\] \.nxt-one > \.nxt-scroll\s*\{\s*margin-inline:\s*-14px;\s*padding-inline:\s*14px;\s*\}/);
  // Row 10's flat page padding stays intact so cards never move.
  assert.match(css, /\.nxt\[data-inside\] \.nxt-board-page,\s*\.nxt\[data-inside\] \.nxt-tv\s*\{\s*padding-inline:\s*0;\s*\}/);
});
