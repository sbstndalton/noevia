'use strict';
// noevia#3565: on the empty New chat screen (iPhone), a long message made the composer grow under the keyboard and hid Send. With the keyboard up the
// visible area is ~320 px, less than the greeting + composer. Fix: on a phone, while the composer has focus the logo and greeting collapse, so the composer
// and its Send row own the visible area. noevia#3566: the "Jump to latest" pill covered the filing-suggestion text and the chat title; on a phone it is a small
// round button at the right edge (its words stay for screen readers). Source-level checks (jsdom cannot lay out or open a keyboard); real-device proof is in
// agents/gate/web-ios-empty-composer/.
const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');

const chat = fs.readFileSync(path.join(__dirname, '../../src/v2/surfaces/Chat.tsx'), 'utf8');

test('#3565: on a phone the greeting block collapses while the empty-state composer has focus', () => {
  const wrapper = chat.match(/<div className="([^"]*pt-greeting[^"]*)">/);
  assert.ok(wrapper, 'the empty-state wrapper exists');
  assert.match(wrapper[1], /\bgroup\/home\b/, 'the wrapper is the group');
  assert.match(wrapper[1], /max-md:focus-within:pt-3/, 'the top padding shrinks while focused');
  const mark = chat.match(/<NoeviaMark className="([^"]*)" \/>\n\s*<h1 className="([^"]*)"/);
  assert.ok(mark, 'logo and greeting found');
  assert.match(mark[1], /max-md:group-focus-within\/home:hidden/, 'logo hides while focused');
  assert.match(mark[2], /max-md:group-focus-within\/home:hidden/, 'greeting hides while focused');
});

test('#3566: the jump pill is a right-edge round button on a phone and keeps its words for screen readers', () => {
  const i = chat.indexOf('onClick={jump}');
  assert.ok(i > 0);
  const block = chat.slice(chat.lastIndexOf('<div className="pointer-events-none', i), i + 200);
  assert.match(block, /max-md:justify-end/, 'right edge on a phone');
  assert.match(block, /max-md:size-11/, 'a 44 px round button');
  assert.match(block, /aria-label=\{t\('chat\.jumpToLatest'\)\}/);
  assert.match(block, /max-md:sr-only/, 'the words are hidden visually only');
});
