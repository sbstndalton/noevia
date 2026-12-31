#!/usr/bin/env node
// Client unit + planted-fault tests for /next's look-only in-app bar hiding rules.
// Contract agreed with the desktop window builder:
//   <html data-noevia-app-bar="strip"> -> hide everyday bottom bar (keep Hers unless data-noevia-app-bar-hers),
//                                         return bottom space/safe-area/composer padding, hide side .nx-side-places (tablet 768-899).
//   <html data-noevia-app-bar="side">  -> hide side .nx-side-brand-row and .nx-side-places, leave 116 px free at top.
//   absent / any other value / NoeviaApp/1 alone -> draw everything as in a browser.
'use strict';

const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');

const ROOT = path.resolve(__dirname, '../..');
const FRAME_CSS = path.join(ROOT, 'src/v2/next/frame.css');
const SIDE_CSS = path.join(ROOT, 'src/v2/next/side/side.css');
const FRAME_TSX = path.join(ROOT, 'src/v2/next/Frame.tsx');
const SIDE_TSX = path.join(ROOT, 'src/v2/next/side/NextSideBar.tsx');
const SHELL_TSX = path.join(ROOT, 'src/v2/shell/AppShell.tsx');

function validateInAppRules({ frameCss, sideCss, frameTsx, sideTsx, shellTsx }) {
  const errors = [];

  // 1. Everyday bottom bar hidden under strip, Hers kept unless data-noevia-app-bar-hers.
  if (!/html\[data-front="next"\]\[data-noevia-app-bar="strip"\]\s+\.nx-bar\[data-next-bar\]:not\(\[data-hers\]\)/.test(frameCss)) {
    errors.push('strip must hide everyday .nx-bar[data-next-bar]:not([data-hers])');
  }
  if (/html\[data-front="next"\]\[data-noevia-app-bar="strip"\]\s+\.nx-bar\[data-next-bar\]\s*\{/.test(frameCss)) {
    errors.push('strip must not hide [data-hers] unconditionally without data-noevia-app-bar-hers');
  }
  if (!/\[data-noevia-app-bar="strip"\]\[data-noevia-app-bar-hers\]\s+\.nx-bar\[data-next-bar\]\[data-hers\]/.test(frameCss)) {
    errors.push('hers bar must hide only under data-noevia-app-bar="strip" + data-noevia-app-bar-hers');
  }

  // 2. Freed space returned (bar margin, --nx-bar, --bar-bottom, margin-bottom, .nx-tray, .pb-safe).
  if (!/--nx-bar:\s*0px\b/.test(frameCss)) {
    errors.push('strip must reset --nx-bar to 0px');
  }
  if (!/--bar-bottom:\s*0px\b/.test(frameCss)) {
    errors.push('strip must reset --bar-bottom to 0px');
  }
  if (!/margin-bottom:\s*0\s*;/.test(frameCss)) {
    errors.push('strip must reset margin-bottom to 0');
  }
  if (!/margin:\s*0\s*;/.test(frameCss)) {
    errors.push('strip must reset hidden bar margin to 0 so ResizeObserver measures 0');
  }
  if (!/\[data-noevia-app-bar="strip"\]\s+\.nx-tray\s*\{[^}]*bottom:\s*10px/.test(frameCss)) {
    errors.push('strip must reclaim safe-area bottom gap on .nx-tray');
  }
  if (!/\[data-noevia-app-bar="strip"\]\s+\.pb-safe\s*\{[^}]*padding-bottom:\s*0/.test(frameCss)) {
    errors.push('strip must reclaim safe-area bottom padding on .pb-safe');
  }

  // 3. No transition inside in-app rules so bar hides/returns immediately without animating.
  const inAppFrame = frameCss.slice(frameCss.indexOf('data-noevia-app-bar'));
  if (/transition\s*:/.test(inAppFrame)) {
    errors.push('frame.css in-app rules must not add transitions');
  }

  // 4. Side bar rules: .nx-side-places hidden under BOTH strip (768-899 tablet) and side (>= 900).
  if (!/:is\(\[data-noevia-app-bar="strip"\],\s*\[data-noevia-app-bar="side"\]\)\s+\.nx-bar\.nx-side\[data-next-side\]\s+\.nx-side-places\s*\{[^}]*display:\s*none/.test(sideCss)) {
    errors.push('side.css must hide .nx-side-places under both strip and side');
  }
  if (!/\[data-noevia-app-bar="side"\]\s+\.nx-bar\.nx-side\[data-next-side\]\s*\{[^}]*padding-top:\s*116px/.test(sideCss)) {
    errors.push('side.css must leave 116px free at top under side');
  }
  if (!/\[data-noevia-app-bar="side"\]\s+\.nx-bar\.nx-side\[data-next-side\]\s+\.nx-side-brand-row\s*\{[^}]*display:\s*none/.test(sideCss)) {
    errors.push('side.css must hide .nx-side-brand-row under side only');
  }
  if (/:is\(\[data-noevia-app-bar="strip"\],\s*\[data-noevia-app-bar="side"\]\)[^{]*\.nx-side-brand-row/.test(sideCss)) {
    errors.push('side.css must not hide .nx-side-brand-row under strip (tablet 768-899 keeps brand row)');
  }
  // Phone sheet must stay untouched.
  if (/data-noevia-app-bar[^\n{]*\.nx-menu-panel/.test(sideCss)) {
    errors.push('side.css must not hide anything inside the phone sheet .nx-menu-panel');
  }

  // 5. Never key off NoeviaApp/1 UA alone in CSS or components (ignore CSS comments).
  const stripComments = (s) => s.replace(/\/\*[\s\S]*?\*\//g, '');
  for (const [label, src] of [['frame.css', stripComments(frameCss)], ['side.css', stripComments(sideCss)], ['Frame.tsx', frameTsx], ['NextSideBar.tsx', sideTsx], ['AppShell.tsx', shellTsx]]) {
    if (/NoeviaApp/.test(src)) {
      errors.push(`${label} must not key bar hiding off NoeviaApp UA`);
    }
  }

  return errors;
}

const real = () => ({
  frameCss: fs.readFileSync(FRAME_CSS, 'utf8'),
  sideCss: fs.readFileSync(SIDE_CSS, 'utf8'),
  frameTsx: fs.readFileSync(FRAME_TSX, 'utf8'),
  sideTsx: fs.readFileSync(SIDE_TSX, 'utf8'),
  shellTsx: fs.readFileSync(SHELL_TSX, 'utf8'),
});

test('real /next CSS and frame files satisfy the data-noevia-app-bar contract', () => {
  assert.deepEqual(validateInAppRules(real()), []);
});

test('planted faults are each caught by the contract validator', () => {
  const base = real();

  // Fault A: hiding [data-hers] unconditionally under strip
  const faultA = {
    ...base,
    frameCss: `${base.frameCss}\nhtml[data-front="next"][data-noevia-app-bar="strip"] .nx-bar[data-next-bar] { display: none; }`,
  };
  assert.ok(validateInAppRules(faultA).some((e) => e.includes('unconditionally')));

  // Fault B: keying off NoeviaApp/1 UA in Frame.tsx
  const faultB = { ...base, frameTsx: `${base.frameTsx}\n// NoeviaApp/1` };
  assert.ok(validateInAppRules(faultB).some((e) => e.includes('NoeviaApp UA')));

  // Fault C: missing --bar-bottom: 0px reset
  const faultC = { ...base, frameCss: base.frameCss.replace(/--bar-bottom:\s*0px/g, '--bar-bottom: 71px') };
  assert.ok(validateInAppRules(faultC).some((e) => e.includes('--bar-bottom')));

  // Fault D: hiding .nx-side-places only under side (breaks 820 px tablet under strip)
  const faultD = {
    ...base,
    sideCss: base.sideCss.replace(':is([data-noevia-app-bar="strip"], [data-noevia-app-bar="side"])', '[data-noevia-app-bar="side"]'),
  };
  assert.ok(validateInAppRules(faultD).some((e) => e.includes('both strip and side')));

  // Fault E: missing padding-top: 116px under side
  const faultE = { ...base, sideCss: base.sideCss.replace('padding-top: 116px', 'padding-top: 12px') };
  assert.ok(validateInAppRules(faultE).some((e) => e.includes('116px')));

  // Fault F: hiding .nx-side-brand-row under strip
  const faultF = {
    ...base,
    sideCss: `${base.sideCss}\nhtml[data-front="next"]:is([data-noevia-app-bar="strip"], [data-noevia-app-bar="side"]) .nx-side-brand-row { display: none; }`,
  };
  assert.ok(validateInAppRules(faultF).some((e) => e.includes('must not hide .nx-side-brand-row under strip')));
});

test('tasksWaitingAttribute formats 0..999 and clears on lock, sign-out, unreachable, or unknown', () => {
  const esbuild = require('esbuild');
  const compiled = esbuild.buildSync({
    entryPoints: [path.join(ROOT, 'src/v2/shell/nav-tasks.ts')],
    bundle: true,
    platform: 'node',
    format: 'cjs',
    external: ['react'],
    write: false,
  });
  const mod = { exports: {} };
  const fakeRequire = (id) => (id === 'react' ? { useEffect() {}, useSyncExternalStore() { return null; } } : require(id));
  new Function('require', 'module', 'exports', compiled.outputFiles[0].text)(fakeRequire, mod, mod.exports);
  const { tasksWaitingAttribute } = mod.exports;

  const open = { next: true, signedIn: true, novieKnown: true, novieOn: true, herOpen: true, hasTasks: true, count: 3 };
  assert.equal(tasksWaitingAttribute(open), '3');
  assert.equal(tasksWaitingAttribute({ ...open, count: 0 }), '0');
  assert.equal(tasksWaitingAttribute({ ...open, count: 1500 }), '999');
  assert.equal(tasksWaitingAttribute({ ...open, count: 4.9 }), '4');
  assert.equal(tasksWaitingAttribute({ ...open, count: null }), null);
  assert.equal(tasksWaitingAttribute({ ...open, count: -1 }), null);
  assert.equal(tasksWaitingAttribute({ ...open, count: Number.NaN }), null);
  assert.equal(tasksWaitingAttribute({ ...open, herOpen: false }), null);
  assert.equal(tasksWaitingAttribute({ ...open, signedIn: false }), null);
  assert.equal(tasksWaitingAttribute({ ...open, novieKnown: false }), null);
  assert.equal(tasksWaitingAttribute({ ...open, novieOn: false }), null);
  assert.equal(tasksWaitingAttribute({ ...open, hasTasks: false }), null);
  assert.equal(tasksWaitingAttribute({ ...open, next: false }), null);

  // Verify AppShell writes and removes the attribute on cleanup.
  const shellSrc = fs.readFileSync(SHELL_TSX, 'utf8');
  assert.match(shellSrc, /setAttribute\('data-noevia-tasks-waiting',\s*tasksWaitingAttr\)/);
  assert.match(shellSrc, /removeAttribute\('data-noevia-tasks-waiting'\)/);
});

test('shouldPollWhileHidden keeps the Tasks count fresh once a minute only inside the app', () => {
  const esbuild = require('esbuild');
  const compiled = esbuild.buildSync({
    entryPoints: [path.join(ROOT, 'src/v2/data/novie-asks.ts')],
    bundle: true,
    platform: 'node',
    format: 'cjs',
    external: ['react', '@novnc/novnc'],
    loader: { '.css': 'empty' },
    define: { 'import.meta.glob': 'Object' /* vite's; the logo's drawings are not needed here */ },
    write: false,
  });
  const mod = { exports: {} };
  new Function('require', 'module', 'exports', compiled.outputFiles[0].text)(require, mod, mod.exports);
  const { shouldPollWhileHidden, ASKS_MS } = mod.exports;

  assert.equal(shouldPollWhileHidden('hidden', 'strip'), true);
  assert.equal(shouldPollWhileHidden('hidden', 'side'), true);
  assert.equal(shouldPollWhileHidden('hidden', null), false);
  assert.equal(shouldPollWhileHidden('hidden', 'bogus'), false);
  assert.equal(shouldPollWhileHidden('visible', 'strip'), false);
  assert.equal(ASKS_MS.hidden, 60_000);
  assert.ok(ASKS_MS.overdue > ASKS_MS.hidden);

  const asksSrc = fs.readFileSync(path.join(ROOT, 'src/v2/data/novie-asks.ts'), 'utf8');
  assert.match(asksSrc, /unlocked === false\)\s*\{[^}]*clearNavTasksCount\(\)/);
  assert.doesNotMatch(asksSrc, /unlocked === false\)\s*\{[^}]*tellNavTasks\(\{ on: true/);
  assert.match(asksSrc, /Date\.now\(\) - lastGoodAt > ASKS_MS\.overdue[^{]*\{[^}]*clearNavTasksCount\(\)/);
  assert.doesNotMatch(asksSrc, /Date\.now\(\) - lastGoodAt > ASKS_MS\.overdue[^{]*\{[^}]*tellNavTasks\(\{ on: true/);
});
