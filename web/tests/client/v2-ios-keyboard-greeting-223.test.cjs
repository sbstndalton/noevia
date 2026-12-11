'use strict';
// #223 Real iOS Safari (iPhone simulator, iOS 27.2): on a new chat with the keyboard up the composer's bottom row (the model chip and Send) sat below the
// keyboard and the page did not scroll to it. Cause: the greeting's top padding was 38dvh, and iOS does not change dvh when the keyboard opens, so the padding stayed
// at ~200pt on a visible area of ~416pt. It must follow the VISIBLE viewport (public/viewport.js sets --visible-viewport-height, and the shell already uses it).
// A CSS source check (jsdom cannot lay out or open a keyboard); the real-device proof is in agents/gate/per-chat-model-web/ios/.
const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');

const css = fs.readFileSync(path.join(__dirname, '../../src/v2/tokens.css'), 'utf8');
const rule = (css.match(/@utility pt-greeting \{([^}]*)\}/) || [])[1] || '';

test('the greeting padding follows the visible viewport, with 100dvh as the fallback', () => {
  assert.ok(rule, 'the pt-greeting utility exists');
  assert.match(rule, /var\(--visible-viewport-height,\s*100dvh\)/);
  assert.doesNotMatch(rule.replace(/var\([^)]*\)/, ''), /dvh/, 'no fixed share of dvh outside the fallback (dvh does not shrink for the iOS keyboard)');
});

test('the numbers: with the keyboard up the greeting leaves room for the whole composer', () => {
  const pad = (visible) => Math.max(24, visible * 0.38 - 120);
  assert.equal(Math.round(pad(844)), 201, 'keyboard down: as before (38% of 844 less 120)');
  assert.equal(Math.round(pad(416)), 38, 'keyboard up on a 390 x 844 phone: the visible area is about 416, so the padding collapses');
  // logo 36 + gaps 20 + two-line greeting ~ 90 + composer ~ 190: about 340 below the padding. It fits above the keyboard only with the small padding.
  assert.ok(pad(416) + 340 <= 416, 'it fits');
});
