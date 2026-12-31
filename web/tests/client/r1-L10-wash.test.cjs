'use strict';
// Focused contract test for L10: .nx-alive-wash::after paints strictly behind text via tokens.css (obeying lint-v2.cjs:48).
const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');

const V2 = path.join(__dirname, '..', '..', 'src', 'v2');
const read = (f) => fs.readFileSync(path.join(V2, f), 'utf8').replace(/\/\*[\s\S]*?\*\//g, '');

test('r1-L10: tokens.css places .nx-alive-wash::after at z-index: -1 with isolation: isolate', () => {
  const tokens = read('tokens.css');
  assert.match(tokens, /\.nx-alive-wash\b[^{]*\{[^}]*isolation:\s*isolate/);
  const rule = tokens.match(/html\[data-front="next"\][^{]*\.nx-alive-wash::after[^{]*\{([^}]*)\}/);
  assert.ok(rule, 'tokens.css must define z-index for html[data-front="next"] .nx-alive-wash::after');
  assert.match(rule[1], /z-index:\s*-1\b/, '.nx-alive-wash::after must have z-index: -1');
});

test('r1-L10: alive.css stays clean of z-index and keeps 44% amber / 74% ready pool, 1500ms cubic-bezier(.2,0,.3,1), pointer-events: none, guards and reduced motion', () => {
  const alive = read('next/alive/alive.css');
  assert.doesNotMatch(alive, /z-index/, 'alive.css must obey lint-v2.cjs:48 (no z-index outside tokens.css)');
  assert.match(alive, /\.nx-alive-wash\s*\{[^}]*isolation:\s*isolate/);
  assert.match(alive, /\.nx-alive-wash::after\s*\{[^}]*pointer-events:\s*none/);
  assert.match(alive, /color-mix\(in srgb,\s*var\(--warning\)\s*44%,\s*transparent\)/);
  assert.match(alive, /color-mix\(in srgb,\s*var\(--success\)\s*74%,\s*transparent\)/);
  assert.match(alive, /cubic-bezier\(0\.2,\s*0,\s*0\.3,\s*1\)/);
  assert.match(alive, /prefers-reduced-motion:\s*reduce[\s\S]*\.nx-alive-wash::after[\s\S]*animation:\s*none/);
  assert.match(alive, /\[data-motion="reduce"\][\s\S]*\.nx-alive-wash::after[\s\S]*animation:\s*none/);
  assert.match(alive, /\[data-novie-ask\][\s\S]*\[data-approval\][\s\S]*\[data-action-end\][\s\S]*\[data-armed\][\s\S]*animation:\s*none/);
});

test('r1-L10: motion.ts keeps 650ms pool delay and 1500ms pool duration, no initial hydrate wash', () => {
  const motion = read('next/alive/motion.ts');
  assert.match(motion, /poolMs:\s*1500/);
  assert.match(motion, /poolDelayMs:\s*650/);
  assert.match(motion, /prev !== null && !reduced/);
});
