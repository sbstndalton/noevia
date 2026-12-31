'use strict';
// Strict parity & boundary tests for @noevia/look (packages/noevia-look/) vs web/src/v2/lib/dots/,
// web/src/v2/next/alive/, and web/src/v2/next/logo.ts.
const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const { createServer } = require('./vite-ssr-server.cjs');

const REPO_ROOT = path.resolve(__dirname, '..', '..', '..');
const WEB_ROOT = path.join(REPO_ROOT, 'web');
const PKG_ROOT = path.join(REPO_ROOT, 'packages', 'noevia-look');
const PKG_SRC = path.join(PKG_ROOT, 'src');
const WEB_V2 = path.join(WEB_ROOT, 'src', 'v2');

function* walkFiles(dir) {
  for (const entry of fs.readdirSync(dir, { withFileTypes: true })) {
    const full = path.join(dir, entry.name);
    if (entry.isDirectory()) yield* walkFiles(full);
    else yield full;
  }
}

let server;
let look;
let webEngine;
let webPictures;
let webLights;
let webWords;
let webDust;
let webMoon;
let webRoom;
let webTheme;
let webAliveMotion;
let webLogo;

test.before(async () => {
  server = await createServer({
    configFile: false,
    root: WEB_ROOT,
    server: { fs: { allow: [REPO_ROOT] } },
    appType: 'custom',
    plugins: [(await import('@vitejs/plugin-react')).default()],
  });
  look = await server.ssrLoadModule(path.join(PKG_SRC, 'index.ts'));
  webEngine = await server.ssrLoadModule('/src/v2/lib/dots/engine.ts');
  webPictures = await server.ssrLoadModule('/src/v2/lib/dots/pictures.ts');
  webLights = await server.ssrLoadModule('/src/v2/lib/dots/lights.ts');
  webWords = await server.ssrLoadModule('/src/v2/lib/dots/words.ts');
  webDust = await server.ssrLoadModule('/src/v2/lib/dots/dust.ts');
  webMoon = await server.ssrLoadModule('/src/v2/lib/dots/moon.ts');
  webRoom = await server.ssrLoadModule('/src/v2/lib/dots/room.ts');
  webTheme = await server.ssrLoadModule('/src/v2/shell/theme.ts');
  webAliveMotion = await server.ssrLoadModule('/src/v2/next/alive/motion.ts');
  webLogo = await server.ssrLoadModule('/src/v2/next/logo.ts');
});

test.after(async () => {
  await server?.close();
});

test('package.json is private, ESM, zero-dependency, and React-free', () => {
  const pkg = JSON.parse(fs.readFileSync(path.join(PKG_ROOT, 'package.json'), 'utf8'));
  assert.equal(pkg.name, '@noevia/look');
  assert.equal(pkg.private, true);
  assert.equal(pkg.type, 'module');
  assert.equal(pkg.dependencies, undefined);
  assert.equal(pkg.peerDependencies, undefined);
  assert.equal(pkg.optionalDependencies, undefined);
  assert.doesNotMatch(JSON.stringify(pkg), /"react(?:-dom)?"/);

  for (const [subpath, target] of Object.entries(pkg.exports)) {
    assert.ok(fs.existsSync(path.join(PKG_ROOT, target)), `missing export target for ${subpath}: ${target}`);
  }
});

test('zero React, i18n, router, or escaping imports anywhere in packages/noevia-look/src', () => {
  const files = [...walkFiles(PKG_SRC)];
  assert.ok(files.length >= 25, `expected extracted files, found ${files.length}`);
  for (const file of files) {
    if (!/\.(ts|tsx|js|mjs|cjs)$/.test(file)) continue;
    const text = fs.readFileSync(file, 'utf8');
    const rel = path.relative(PKG_ROOT, file);
    for (const m of text.matchAll(/(?:import|export)\s+[^'"]*?from\s+['"]([^'"]+)['"]|import\s*\(\s*['"]([^'"]+)['"]\s*\)/g)) {
      const spec = m[1] || m[2];
      assert.doesNotMatch(spec, /^react(?:-dom|-router)?(?:\/|$)/, `${rel} imports React/router: ${spec}`);
      assert.doesNotMatch(spec, /i18n/i, `${rel} imports i18n: ${spec}`);
      if (spec.startsWith('.')) {
        const resolved = path.resolve(path.dirname(file), spec);
        assert.ok(resolved.startsWith(PKG_SRC + path.sep), `${rel} escapes package src via ${spec}`);
      }
    }
  }
  const indexSrc = fs.readFileSync(path.join(PKG_SRC, 'index.ts'), 'utf8');
  assert.doesNotMatch(indexSrc, /draw-worker-client|draw-blocks\.worker/, 'worker modules stay behind ./worker subpath');
});

test('exact API & constant parity with web/src/v2/lib/dots (incl. quietRest, DUST_STEP, Float64Array planet cache)', () => {
  assert.equal(look.COUNT, webEngine.COUNT);
  assert.equal(look.COUNT, 2400);
  assert.equal(look.PICTURE, webPictures.PICTURE);
  assert.equal(look.HORIZON, webPictures.HORIZON);
  assert.equal(look.FIELD, webPictures.FIELD);
  assert.equal(look.LIGHT, webEngine.LIGHT);
  assert.equal(look.MAX_TASKS, webEngine.MAX_TASKS);
  assert.equal(look.SWARM, webEngine.SWARM);
  assert.deepEqual(look.TAIL, webEngine.TAIL);
  assert.deepEqual(look.MOTION, webEngine.MOTION);
  assert.equal(look.MOTION.quietRest, 45);
  assert.equal(look.MOTION.quietEase, 4);
  assert.equal(look.MOTION.quietWake, 1);
  assert.equal(look.MOTION.drifts, 60);
  assert.equal(look.MOTION.idleRest, 300);

  assert.equal(look.SAT, webPictures.SAT);
  assert.deepEqual(look.RING, webPictures.RING);
  assert.deepEqual(look.MOON_LINE, webPictures.MOON_LINE);
  assert.equal(look.ROOM, webLights.ROOM);
  assert.equal(look.EDGE, webLights.EDGE);
  assert.equal(look.BURST, webLights.BURST);
  assert.deepEqual(look.ARRIVE_FLOW, webLights.ARRIVE_FLOW);
  assert.deepEqual(look.DONE_FLOW, webLights.DONE_FLOW);
  assert.deepEqual(look.PLANET_SKY, webLights.PLANET_SKY);

  const pkgEngineSrc = fs.readFileSync(path.join(PKG_SRC, 'dots', 'engine.ts'), 'utf8');
  const webEngineSrc = fs.readFileSync(path.join(WEB_V2, 'lib', 'dots', 'engine.ts'), 'utf8');
  assert.match(pkgEngineSrc, /const DUST_STEP = 1\.0;/);
  assert.equal(pkgEngineSrc, webEngineSrc, 'engine.ts stays byte-identical in Step 1');

  const pkgPicsSrc = fs.readFileSync(path.join(PKG_SRC, 'dots', 'pictures.ts'), 'utf8');
  const webPicsSrc = fs.readFileSync(path.join(WEB_V2, 'lib', 'dots', 'pictures.ts'), 'utf8');
  assert.match(pkgPicsSrc, /new Float64Array\(NB\)/, 'PR #5076 sphere Float64Array cache preserved');
  assert.match(pkgPicsSrc, /new Float64Array\(NR\)/, 'PR #5076 ring Float64Array cache preserved');
  assert.equal(pkgPicsSrc, webPicsSrc, 'pictures.ts stays byte-identical in Step 1');

  const scenes = Object.keys(webPictures.PICTURES).sort();
  assert.deepEqual(Object.keys(look.PICTURES).sort(), scenes);
  assert.equal(scenes.length, 10);
  for (const name of scenes) {
    const a = look.PICTURES[name];
    const b = webPictures.PICTURES[name];
    assert.deepEqual(a.line, b.line, `${name}.line mismatch`);
    assert.equal(a.dots.length, look.PICTURE);
    assert.deepEqual(a.dots, b.dots, `${name}.dots mismatch`);
    assert.equal(a.letters, b.letters, `${name}.letters mismatch`);
    assert.equal(a.planet, b.planet, `${name}.planet mismatch`);
  }

  // Planet animated frame at t = 12.3 matches coordinate-by-coordinate.
  const o1 = { u: 0, v: 0, s: 0, a: 0 };
  const o2 = { u: 0, v: 0, s: 0, a: 0 };
  for (let k = 0; k < look.PICTURE; k += 17) {
    look.PICTURES.planet.move(k, 12.3, o1);
    webPictures.PICTURES.planet.move(k, 12.3, o2);
    assert.deepEqual(o1, o2, `planet.move(${k}, 12.3) mismatch`);
  }
});

test('decoupled dust, moon, room, alive, and logo match canonical helpers exactly', () => {
  const grounds = [
    { bg: '#000000', text: '#f7f2f3', muted: '#b8a9ad', subtle: '#8f7d82', accent: '#df7b90', danger: '#ff8a80' },
    { bg: '#0a0a0c', text: '#eff4f6', muted: '#acc2ca', subtle: '#8fa6ae', accent: '#93c7da', danger: '#ff8a80' },
    { bg: '#ffffff', text: '#111111', muted: '#555555', subtle: '#666666', accent: '#6d2336', danger: '#b3261e' },
  ];
  for (const g of grounds) {
    assert.equal(look.dustColour(g), webDust.dustColour(g));
    assert.deepEqual(look.tooLow(g, g.muted), webDust.tooLow(g, g.muted));
    assert.equal(look.contrast(g.text, g.bg), webTheme.contrast(g.text, g.bg));
    assert.equal(look.mix(g.muted, g.bg, look.MOTION.dim), webTheme.mix(g.muted, g.bg, webEngine.MOTION.dim));
  }

  const d = new Date('2026-12-31T05:00:00Z');
  assert.equal(look.moonPhase(d), webMoon.moonPhase(d));
  assert.deepEqual(look.moonPicture(d), webPictures.moonPicture(d));

  for (const [w, h] of [[390, 844], [568, 320], [1280, 720], [1440, 900]]) {
    assert.equal(look.share(w, h), webRoom.share(w, h));
    assert.equal(look.sky(w, h), webRoom.sky(w, h));
    assert.equal(look.start(w, h), webRoom.start(w, h));
    assert.equal(look.pictureHeight(w, h, 400), webRoom.pictureHeight(w, h, 400));
  }

  assert.deepEqual(look.ALIVE, webAliveMotion.ALIVE);
  assert.equal(look.isDiaryHash('#/diary/2026-12-31'), true);
  assert.equal(look.isDiaryHash('#/chat'), false);

  for (const width of [20, 32, 50, 80, 160]) {
    const level = look.levelFor(width);
    assert.equal(level, webLogo.levelFor(width));
    assert.equal(
      look.logoInside(level, { working: true, needs: true, ready: true }),
      webLogo.logoInside(level, { working: true, needs: true, ready: true }),
    );
  }
  assert.equal(typeof look.Words, 'function');
  assert.equal(look.measureWords, look.measure);
});

test('ACTION-MOVEMENT event contract, scene mapping, hold machine, and lights store', () => {
  const now = 1_000_000;
  assert.equal(look.ACTION_STALE_MS, 15_000);
  assert.equal(look.ACTION_KINDS.length, 14);
  for (const kind of look.ACTION_KINDS) {
    assert.ok(Object.hasOwn(look.ACTION_SCENES, kind), `missing scene map for kind ${kind}`);
    assert.ok(Object.hasOwn(look.PICTURES, look.ACTION_SCENES[kind]), `invalid scene for kind ${kind}`);
    const out = look.sceneForAction({ run: 'r1', at: now, kind, state: 'working' }, now);
    assert.equal(out.picture, look.ACTION_SCENES[kind]);
    assert.equal(out.works, true);
  }

  // Null, stale, unknown kind, and pause states stand still safely.
  assert.deepEqual(look.sceneForAction(null, now), { picture: 'planet', works: false });
  assert.deepEqual(look.sceneForAction({ run: 'r1', at: now - 15_001, kind: 'code', state: 'working' }, now), { picture: 'planet', works: false });
  assert.deepEqual(look.sceneForAction({ run: 'r1', at: now, kind: 'not-a-kind', state: 'working' }, now), { picture: 'planet', works: true });
  for (const s of ['needs_you', 'stopping', 'stopped', 'failed', 'unknown']) {
    assert.deepEqual(look.sceneForAction({ run: 'r1', at: now, kind: 'code', state: s }, now), { picture: 'planet', works: false });
  }

  // Sanitization strips unsafe who values and rejects malformed events.
  assert.equal(look.sanitizeActionEvent(null, now), null);
  assert.equal(look.sanitizeActionEvent({ run: '', at: now, kind: 'code', state: 'working' }, now), null);
  const unsafe = look.sanitizeActionEvent({ run: 'r1', at: now, kind: 'code', state: 'working', who: 'https://example.test/secret', n: 1 }, now);
  assert.equal(unsafe.who, undefined);
  for (const badWho of ['user@example.test', 'helper\x00name', 'helper\x1b[31m', 'helper\x7f', 'helper\r\n', 'helper\tname']) {
    assert.equal(look.isSafeWho(badWho), false, `expected unsafe who rejected: ${JSON.stringify(badWho)}`);
    assert.equal(
      look.sanitizeActionEvent({ run: 'r1', at: now, kind: 'code', state: 'working', who: badWho }, now).who,
      undefined,
    );
  }
  assert.equal(look.isSafeWho(' helper-a '), true);
  assert.deepEqual(
    look.sceneForAction({ run: 'r1', at: now, kind: 'code', state: 'unexpected' }, now),
    { picture: 'planet', works: false },
  );
  const safe = look.sanitizeActionEvent({ run: 'r1', at: now, kind: 'code', state: 'working', who: 'helper-a', n: 2 }, now);
  assert.equal(safe.who, 'helper-a');
  assert.equal(look.shouldAcceptEvent(unsafe, safe), true);
  assert.equal(look.shouldAcceptEvent(safe, unsafe), false);

  // Pure hold state machine: instant from quiet, 1200 ms min hold, 600 ms between steps (counting down!), immediate stop.
  const h0 = look.createHoldState('planet', 0);
  const instant = look.stepHold(h0, { picture: 'code', works: true }, 100);
  assert.equal(instant.shown.picture, 'code');
  assert.equal(instant.waitMs, 0);
  const held = look.stepHold(instant.state, { picture: 'read', works: true }, 500);
  assert.equal(held.shown.picture, 'code');
  assert.equal(held.waitMs, 800);
  const halted = look.stepHold(instant.state, { picture: 'read', works: false }, 500);
  assert.equal(halted.shown.picture, 'code');
  assert.equal(halted.shown.works, false);
  const between = look.stepHold(instant.state, { picture: 'planet', works: true, between: true }, 2000);
  assert.equal(between.shown.picture, 'code');
  assert.equal(between.waitMs, 600);
  assert.deepEqual(between.state.pending, { picture: 'planet', since: 2000 });
  const betweenStillWaiting = look.stepHold(between.state, { picture: 'planet', works: true, between: true }, 2599);
  assert.equal(betweenStillWaiting.shown.picture, 'code');
  assert.equal(betweenStillWaiting.waitMs, 1);
  assert.deepEqual(betweenStillWaiting.state.pending, { picture: 'planet', since: 2000 });
  const betweenDone = look.stepHold(betweenStillWaiting.state, { picture: 'planet', works: true, between: true }, 2600);
  assert.equal(betweenDone.shown.picture, 'planet');
  assert.equal(betweenDone.shown.works, true);
  assert.equal(betweenDone.shown.between, true);
  assert.equal(betweenDone.waitMs, 0);
  assert.equal(betweenDone.state.pending, undefined);
  const betweenEarly = look.stepHold(instant.state, { picture: 'planet', works: true, between: true }, 200);
  assert.equal(betweenEarly.shown.picture, 'code');
  assert.equal(betweenEarly.waitMs, 1100);
  assert.deepEqual(betweenEarly.state.pending, { picture: 'planet', since: 200 });
  const betweenEarlyDone = look.stepHold(betweenEarly.state, { picture: 'planet', works: true, between: true }, 1300);
  assert.equal(betweenEarlyDone.shown.picture, 'planet');
  assert.equal(betweenEarlyDone.waitMs, 0);
  assert.equal(betweenEarlyDone.state.pending, undefined);
  const betweenReset = look.stepHold(between.state, { picture: 'rest', works: true, between: true }, 2300);
  assert.equal(betweenReset.shown.picture, 'code');
  assert.equal(betweenReset.waitMs, 600);
  assert.deepEqual(betweenReset.state.pending, { picture: 'rest', since: 2300 });
  const betweenCleared = look.stepHold(betweenEarly.state, { picture: 'read', works: true }, 500);
  assert.equal(betweenCleared.shown.picture, 'code');
  assert.equal(betweenCleared.state.pending, undefined);

  // Framework-free lights store.
  let notified = 0;
  const off = look.subscribeTaskLights(() => { notified += 1; });
  look.setTaskLights([{ id: 't1', state: 'working' }], true, []);
  assert.equal(notified, 1);
  assert.equal(look.getTaskLights().known, true);
  assert.equal(look.getTaskLights().tasks.length, 1);
  look.resetTaskLights();
  assert.equal(look.getTaskLights().tasks.length, 0);
  off();
});

test('extracted CSS covers --nx-* tokens, OLED ground, reduced motion, approval guards, logo, and forced-colors', () => {
  const webTokens = fs.readFileSync(path.join(WEB_V2, 'tokens.css'), 'utf8');
  const pkgTokens = fs.readFileSync(path.join(PKG_SRC, 'css', 'tokens.css'), 'utf8');
  const webNx = [...new Set([...webTokens.matchAll(/(--nx-[a-z0-9-]+)\s*:/g)].map((m) => m[1]))].sort();
  const pkgAlive = fs.readFileSync(path.join(PKG_SRC, 'css', 'alive.css'), 'utf8');
  const pkgLogo = fs.readFileSync(path.join(PKG_SRC, 'css', 'logo.css'), 'utf8');
  const pkgForced = fs.readFileSync(path.join(PKG_SRC, 'css', 'forced-colors.css'), 'utf8');

  const combined = pkgTokens + '\n' + pkgAlive;
  for (const tok of webNx) {
    assert.ok(combined.includes(`${tok}:`), `missing extracted token ${tok}`);
  }
  assert.match(pkgTokens, /\[data-theme="dark"\]\[data-oled\]/);
  assert.match(pkgTokens, /--bg:\s*#000000/);

  assert.match(pkgAlive, /:is\(\.nx-card-needs,\s*\.nx-card-ready,\s*\.nx-box\)::before/);
  assert.doesNotMatch(pkgAlive, /:is\([^)]*\.nx-wash[^)]*\)::before/);
  assert.match(pkgAlive, /prefers-reduced-motion:\s*reduce/);
  const rmMatch = pkgAlive.match(/@media\s*\(prefers-reduced-motion:\s*reduce\)\s*\{([\s\S]*?)\n\}/);
  assert.ok(rmMatch, 'missing @media (prefers-reduced-motion: reduce) block');
  const rmBlock = rmMatch[1];
  assert.match(rmBlock, /\.nx-seg-item:not\(:disabled\)/);
  assert.match(rmBlock, /\.nxt-row:not\(:disabled\)/);
  assert.match(rmBlock, /\.nx-seg-item:active:not\(:disabled\)/);
  assert.match(rmBlock, /\.nxt-row:active:not\(:disabled\)/);
  assert.doesNotMatch(rmBlock, /\.nx-seg-item\s*[,{]/);
  assert.doesNotMatch(rmBlock, /\.nxt-row\s*[,{]/);
  assert.match(pkgAlive, /\[data-motion="reduce"\]/);
  for (const guard of ['data-novie-ask', 'data-approval', 'data-action-end', 'data-armed']) {
    assert.ok(pkgAlive.includes(guard), `alive.css missing approval guard ${guard}`);
  }
  for (const cls of ['.nx-logo', '.nx-logo-body', '.nx-logo-blush', '.nx-logo-ring', '.nx-logo-line', '.nx-lit-working', '.nx-lit-needs', '.nx-lit-ready']) {
    assert.ok(pkgLogo.includes(cls), `logo.css missing ${cls}`);
  }
  assert.match(pkgForced, /forced-colors:\s*active/);
  assert.match(pkgForced, /display:\s*none/);
  assert.match(pkgForced, /Highlight/);
});
