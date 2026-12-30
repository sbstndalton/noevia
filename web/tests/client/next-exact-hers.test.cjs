'use strict';
// Exact-concept look and layout checks for Novie's pages in the next front end (piece F, next/exact-hers).
// Covers The talk, What she made, Her screen, Her place, Channels, Earlier, and What opens her (looks only).
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const test = require('node:test');
const postcss = require('postcss');

const root = path.resolve(__dirname, '../..');
const read = (rel) => fs.readFileSync(path.join(root, rel), 'utf8');
const parse = (rel) => postcss.parse(read(rel));

function declsFor(sheet, selector) {
  const out = {};
  const want = selector.replace(/\s+/g, ' ').trim();
  sheet.walkRules((rule) => {
    const matches = rule.selectors.some((s) => s.replace(/\s+/g, ' ').trim() === want);
    if (!matches) return;
    rule.each((node) => {
      if (node.type === 'decl') out[node.prop] = node.value.replace(/\s+/g, ' ').trim();
    });
  });
  return out;
}

test('talk: empty .nt-sky collapses so messages start at --start without a 40 px gap', () => {
  const css = parse('src/v2/next/chat/chat.css');
  assert.equal(declsFor(css, 'html[data-front="next"] .nt > .nt-sky:empty')['min-height'], '0');
});

test('what opens her: .nx-group matches concept margin-inline (-4px) and padding-inline (14px)', () => {
  const css = parse('src/v2/next/menu/opens/opens.css');
  const d = declsFor(css, 'html[data-front="next"] .nx-opens .nx-group');
  assert.equal(d['margin-inline'], '-4px');
  assert.equal(d['padding-inline'], '14px');
});
