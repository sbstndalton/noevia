'use strict';
// Client tests for /next liveliness helpers (src/v2/next/alive/*):
//   - real transitions trigger washes synced with the dot wave (+650 ms), never on initial load
//   - unknown state and Diary never trigger task washes
//   - reduced motion turns off all washes, glides, and transitions
//   - ApprovalCard / armed guards block any wash, glide, or animation touching Allow UI
//   - FLIP glide moves surviving items, staggers new arrivals (<= 200 ms, <= 6 px), ignores tiny/huge jumps
//   - NextLogo includes `ready` light when known tasks have a ready item
//   - alive.css honours prefers-reduced-motion, data-motion="reduce", and excludes guard selectors
const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');

const ROOT = path.join(__dirname, '..', '..');
const V2 = path.join(ROOT, 'src', 'v2');
const read = (f) => fs.readFileSync(path.join(V2, f), 'utf8');

// Transpile TypeScript modules on demand using esbuild (same pattern as other client tests).
let esbuild;
try { esbuild = require('esbuild'); } catch { esbuild = require(path.join(ROOT, 'node_modules', 'esbuild')); }

async function loadTs(relPath, stubRoutes = false) {
  const full = path.join(V2, relPath);
  const plugins = stubRoutes ? [{
    name: 'stub-lazy-routes',
    setup(build) {
      build.onResolve({ filter: /^\.\.?\// }, (args) => {
        if (args.kind === 'dynamic-import') return { path: args.path, namespace: 'stub-route' };
        return null;
      });
      build.onLoad({ filter: /.*/, namespace: 'stub-route' }, () => ({ contents: 'export default {};', loader: 'js' }));
    },
  }] : [];
  const res = await esbuild.build({
    entryPoints: [full],
    bundle: true,
    format: 'cjs',
    platform: 'node',
    write: false,
    external: ['react'],
    plugins,
  });
  const mod = { exports: {} };
  const fn = new Function('require', 'module', 'exports', res.outputFiles[0].text);
  fn(require, mod, mod.exports);
  return mod.exports;
}

let motion, glide, keepPage;
test.before(async () => {
  motion = await loadTs('next/alive/motion.ts');
  glide = await loadTs('next/alive/glide.ts');
  keepPage = await loadTs('next/alive/keep-page.ts', true);
});

test('diffTaskWashes: never fires on initial load or unchanged states', () => {
  const init = motion.diffTaskWashes(
    null,
    [{ id: 't1', state: 'needs' }, { id: 't2', state: 'ready' }],
    true,
    1000,
    false,
    new Map(),
  );
  assert.equal(init.washes.size, 0, 'initial load must not invent a wash');
  assert.equal(init.states.get('t1'), 'needs');
  assert.equal(init.states.get('t2'), 'ready');

  const same = motion.diffTaskWashes(
    init.states,
    [{ id: 't1', state: 'needs' }, { id: 't2', state: 'ready' }],
    true,
    1500,
    false,
    init.washes,
  );
  assert.equal(same.washes.size, 0, 'unchanged states must not wash');
});

test('diffTaskWashes: fires on real working->needs and working->ready transitions with 650ms delay and expires after 1500ms', () => {
  const prev = new Map([['t1', 'working'], ['t2', 'working']]);
  const r = motion.diffTaskWashes(
    prev,
    [{ id: 't1', state: 'needs' }, { id: 't2', state: 'ready' }],
    true,
    2000,
    false,
    new Map(),
  );
  assert.equal(r.washes.size, 2);
  assert.deepEqual(r.washes.get('t1'), { state: 'needs', at: 2650 });
  assert.deepEqual(r.washes.get('t2'), { state: 'ready', at: 2650 });
  assert.equal(r.changed, true);

  // Before start: positive delay waits for dot wave.
  assert.equal(motion.washDelayMs(r.washes.get('t1'), 2000), 650);
  // Mid-animation: negative delay resumes cleanly.
  assert.equal(motion.washDelayMs(r.washes.get('t1'), 3000), -350);
  // After poolMs (1500 ms past start): expired.
  assert.equal(motion.washDelayMs(r.washes.get('t1'), 4150), null);

  // Pruning drops finished washes.
  const pruned = motion.diffTaskWashes(
    r.states,
    [{ id: 't1', state: 'needs' }, { id: 't2', state: 'ready' }],
    true,
    4200,
    false,
    r.washes,
  );
  assert.equal(pruned.washes.size, 0);
});

test('diffTaskWashes: unknown state keeps previous states and emits no new washes', () => {
  const prev = new Map([['t1', 'working']]);
  const existing = new Map([['t0', { state: 'needs', at: 1500 }]]);
  const r = motion.diffTaskWashes(
    prev,
    [{ id: 't1', state: 'needs' }],
    false,
    1000,
    false,
    existing,
  );
  assert.equal(r.changed, false);
  assert.equal(r.states.get('t1'), 'working');
  assert.equal(r.washes.size, 1);
  assert.equal(r.washes.has('t0'), true);
});

test('diffTaskWashes: reduced motion emits no washes', () => {
  const prev = new Map([['t1', 'working']]);
  const r = motion.diffTaskWashes(
    prev,
    [{ id: 't1', state: 'needs' }],
    true,
    1000,
    true,
    new Map(),
  );
  assert.equal(r.washes.size, 0);
});

test('isDiaryHash: matches Diary routes and never matches non-Diary routes', () => {
  assert.equal(motion.isDiaryHash('#/diary'), true);
  assert.equal(motion.isDiaryHash('#/diary/files'), true);
  assert.equal(motion.isDiaryHash('#/diary?day=2026-12-30'), true);
  assert.equal(motion.isDiaryHash('#/agents'), false);
  assert.equal(motion.isDiaryHash('#/agents/our-tasks'), false);
  assert.equal(motion.isDiaryHash('#/agents/our-tasks/diary-task'), false);
});

test('hasApprovalGuard: detects self, ancestor, and descendant approval/armed markers', () => {
  const make = ({ matches = false, closest = false, query = false } = {}) => ({
    matches: () => matches,
    closest: () => (closest ? {} : null),
    querySelector: () => (query ? {} : null),
  });
  assert.equal(motion.hasApprovalGuard(null), false);
  assert.equal(motion.hasApprovalGuard(make()), false);
  assert.equal(motion.hasApprovalGuard(make({ matches: true })), true);
  assert.equal(motion.hasApprovalGuard(make({ closest: true })), true);
  assert.equal(motion.hasApprovalGuard(make({ query: true })), true);
});

test('glideTo: animates moved rows (340ms spring), staggers arrivals (200ms, -6px), skips approval cards and reduced motion', () => {
  const makeEl = (attrs, box, guard = false) => {
    const calls = [];
    return {
      attrs,
      calls,
      dataset: {},
      className: attrs.className || '',
      textContent: attrs.text || '',
      getAttribute: (k) => attrs[k] ?? null,
      getBoundingClientRect: () => box,
      matches: () => guard,
      closest: () => null,
      querySelector: () => null,
      animate: (frames, opts) => { calls.push({ frames, opts }); return { onfinish: null, oncancel: null }; },
    };
  };
  const movedRow = makeEl({ 'data-task': 'a' }, { left: 16, top: 200, width: 320, height: 60 });
  const tinyRow = makeEl({ 'data-task': 'b' }, { left: 16, top: 260, width: 320, height: 60 });
  const farRow = makeEl({ 'data-task': 'c' }, { left: 16, top: 900, width: 320, height: 60 });
  const newRow = makeEl({ 'data-task': 'd' }, { left: 16, top: 320, width: 320, height: 60 });
  const guardRow = makeEl({ 'data-task': 'e' }, { left: 16, top: 380, width: 320, height: 60 }, true);
  const root = { querySelectorAll: () => [movedRow, tinyRow, farRow, newRow, guardRow] };

  const before = new Map([
    ['task:a', { left: 16, top: 120, width: 320, height: 60 }],
    ['task:b', { left: 16, top: 260.4, width: 320, height: 60 }],
    ['task:c', { left: 16, top: 100, width: 320, height: 60 }],
    ['task:e', { left: 16, top: 300, width: 320, height: 60 }],
  ]);

  // Reduced motion: zero animations.
  const rm = glide.glideTo(root, before, false, true);
  assert.deepEqual(rm, { moved: 0, arrived: 0, skipped: 0 });
  assert.equal(movedRow.calls.length, 0);

  // Full motion:
  const full = glide.glideTo(root, before, false, false);
  assert.equal(full.moved, 1);
  assert.equal(full.arrived, 1);
  assert.equal(movedRow.calls.length, 1);
  assert.equal(movedRow.calls[0].opts.duration, 340);
  assert.equal(movedRow.calls[0].opts.easing, 'cubic-bezier(0.16, 1, 0.3, 1)');
  assert.equal(movedRow.calls[0].frames[0].transform, 'translate(0px, -80px)');
  assert.equal(tinyRow.calls.length, 0, 'sub-pixel shift skipped');
  assert.equal(farRow.calls.length, 0, '>420px jump skipped');
  assert.equal(guardRow.calls.length, 0, 'approval-guarded row never animates');
  assert.equal(newRow.calls.length, 1);
  assert.equal(newRow.calls[0].opts.duration, 200);
  assert.equal(newRow.calls[0].opts.delay, 40);
  assert.equal(newRow.calls[0].frames[0].transform, 'translateY(-6px)');
});

test('NextLogo passes ready light, alive.css respects reduced motion and guards', () => {
  const logoSrc = read('next/NextLogo.tsx');
  assert.match(logoSrc, /useTaskLights/);
  assert.match(logoSrc, /logoInside\(level,\s*\{[^}]*\bready\b/);
  assert.match(logoSrc, /ready && 'ready'/);

  const css = read('next/alive/alive.css');
  const cssCode = css.replace(/\/\*[\s\S]*?\*\//g, '');
  assert.match(cssCode, /prefers-reduced-motion:\s*reduce/);
  assert.match(cssCode, /data-motion="reduce"/);
  assert.match(cssCode, /\[data-novie-ask\]/);
  assert.match(cssCode, /\[data-armed\]/);
  assert.doesNotMatch(cssCode, /!important|backdrop-filter|filter:\s*blur|z-index|transition:\s*all/);
});

test('prefetchNextPages invokes all loaders safely without throwing on failures', () => {
  let called = 0;
  keepPage.prefetchNextPages([
    () => { called += 1; return Promise.resolve('ok'); },
    () => { called += 1; return Promise.reject(new Error('offline')); },
    () => { called += 1; throw new Error('sync'); },
  ]);
  assert.equal(called, 3);
  assert.ok(keepPage.NEXT_PAGE_LOADERS.length >= 10, 'prefetches all /next routes ahead of time');
  assert.equal(keepPage.sameRoute({ pageKey: 'a', pageSurface: 'agents', hash: '#/agents' }, { pageKey: 'a', pageSurface: 'agents', hash: '#/agents' }), true);
  assert.equal(keepPage.sameRoute({ pageKey: 'a', pageSurface: 'agents', hash: '#/agents' }, { pageKey: 'b', pageSurface: 'diary', hash: '#/diary' }), false);
  const shell = fs.readFileSync(path.join(V2, 'shell/AppShell.tsx'), 'utf8');
  assert.match(shell, /useNextPrefetch\(next\)/);
  assert.match(shell, /useSettledRoute\(\{[^}]*\},\s*next\s*&&\s*!overlaid\)/);
  assert.match(shell, /<Later fallback=\{next \? null : undefined\}>/);
});

test('he has scrolled between two changes of the list: no row glides for it, only what really moved', () => {
  const scroller = { scrollTop: 0 }, row = (id, at) => { const calls = [], el = { at, calls, dataset: {}, className: 'nxt-row', textContent: id, getAttribute: (k) => (k === 'data-task' ? id : null), matches: () => false, querySelector: () => null, closest: (q) => (q === '.nxt-scroll' ? scroller : null),
    getBoundingClientRect: () => ({ left: 16, top: el.at - scroller.scrollTop, width: 320, height: 60 }), animate: (frames) => { calls.push(frames); return {}; } }; return el; };
  const a = row('a', 100), b = row('b', 160), root = { querySelectorAll: () => [a, b] }, before = glide.snapshotBoxes(root);
  scroller.scrollTop = 200; assert.deepEqual(glide.glideTo(root, before, false, false), { moved: 0, arrived: 0, skipped: 0 });
  b.at = 220; assert.equal(glide.glideTo(root, before, false, false).moved, 1); assert.equal(a.calls.length, 0); assert.match(b.calls[0][0].transform, /translate\(0px, -60px\)/);
});

test('with the moving background switched off nothing of the sky is fetched ahead; switched on, it is', async () => {
  const { withDom, startServer } = require('./v2-dom-harness.cjs'), server = await startServer();
  try {
    await withDom(server, {}, async (d) => {
      const page = await d.ssr('/src/v2/next/alive/keep-page.ts'), bg = await d.ssr('/src/v2/lib/moving-background.ts'), sky = () => page.loadersNow().filter((l) => /SkyBehind/.test(String(l))).length;
      assert.ok(page.NEXT_PAGE_LOADERS.every((l) => !/SkyBehind|NovieDots|lib\/dots/.test(String(l))), 'not among the pages');
      bg.setMovingBackground(false); assert.equal(sky(), 0); assert.equal(page.loadersNow().length, page.NEXT_PAGE_LOADERS.length);
      bg.setMovingBackground(true); assert.equal(sky(), 1); assert.equal(page.loadersNow().length, page.NEXT_PAGE_LOADERS.length + 1);
    });
  } finally { await server.close(); }
  assert.match(fs.readFileSync(path.join(V2, 'next/alive/keep-page.ts'), 'utf8'), /loaders: readonly PageLoader\[\] = loadersNow\(\)/);
});
