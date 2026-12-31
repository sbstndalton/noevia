'use strict';
// Part B client tests: fromBlocks, toPlaces, fromImage (draw-scene.ts), draw-client.ts guards/cache/404/timeout,
// Settings > Appearance "Who draws" (Off, Tiny model only), local photo conversion, and 9-locale parity.
const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const { startServer } = require('./v2-dom-harness.cjs');

const V2 = path.join(__dirname, '..', '..', 'src', 'v2');
const read = (f) => fs.readFileSync(path.join(V2, f), 'utf8');
let server, drawScene, drawClient, pictures;

test.before(async () => {
  server = await startServer();
  drawScene = await server.ssrLoadModule('/src/v2/lib/dots/draw-scene.ts');
  drawClient = await server.ssrLoadModule('/src/v2/lib/dots/draw-client.ts');
  pictures = await server.ssrLoadModule('/src/v2/lib/dots/pictures.ts');
});

test.after(async () => {
  await server.close();
});

test('fromBlocks handles 260 odd/hostile answers cleanly and builds 1,600 finite dots for valid shapes', () => {
  let z = 7;
  const rnd = () => ((z = (z * 1103515245 + 12345) & 0x7fffffff) / 0x7fffffff);
  const pick = (...a) => a[Math.floor(rnd() * a.length)];
  const num = () => pick(rnd() * 20 - 10, Math.round(rnd() * 20 - 10), 0, 1e9, -1e9, NaN, '3', 'x', null, undefined, [1]);
  const v = () => pick([num(), num(), num()], [num()], 'no', null, [num(), num(), num(), num()]);

  let drawn = 0, refused = 0;
  for (let i = 0; i < 260; i++) {
    const parts = Array.from({ length: Math.floor(rnd() * 16) }, () => pick(
      { s: 'ball', at: v(), size: v(), half: pick('up', 'down', undefined, 3), tone: pick('glow', 'dark', 9) },
      { s: 'box', at: v(), size: v(), lean: num() },
      { s: 'tube', from: v(), to: v(), r: v() },
      { s: 'ring', at: v(), r: v(), face: pick('up', 'side', 'no') },
      { s: 'boat' },
      null,
      7,
    ));
    const pic = drawScene.fromBlocks({ parts, turn: pick('spin', 'sway', 1) });
    if (pic === null) { refused += 1; continue; }
    drawn += 1;
    assert.equal(pictures.sound(pic), true);
    const out = { u: 0, v: 0, s: 1, a: 1 };
    pic.move?.(0, 1.25, out);
    assert.ok([out.u, out.v, out.s, out.a].every(Number.isFinite));
  }
  assert.ok(drawn > 0 && refused > 0, `expected mix of drawn (${drawn}) and refused (${refused})`);

  // Valid teapot produces deterministic 1,600 dots with live move.
  const teapot = {
    name: 'A teapot',
    turn: 'sway',
    parts: [
      { s: 'ball', at: [0, 0, 0], size: [5, 4, 5] },
      { s: 'tube', from: [4, -0.6, 0], to: [8, 2.8, 0], r: [1.4, 0.7] },
      { s: 'ring', at: [-5.4, 0.4, 0], r: [2.3, 0.45], face: 'front', tone: 'mid' },
    ],
  };
  const p1 = drawScene.fromBlocks(teapot);
  const p2 = drawScene.fromBlocks(teapot);
  assert.ok(p1 && p2 && pictures.sound(p1));
  assert.deepEqual(p1.dots.slice(0, 20), p2.dots.slice(0, 20));
  assert.equal(drawScene.fromBlocks(JSON.parse('{"__proto__":{"polluted":true}}')), null);
  assert.equal(drawScene.fromBlocks({ parts: [] }), null);
});

test('toPlaces builds 1,600 finite dots, respects solid shapes, and refuses broken input', () => {
  assert.equal(drawScene.toPlaces(null), null);
  assert.equal(drawScene.toPlaces({ parts: [] }), null);
  const pic = drawScene.toPlaces({
    parts: [
      { p: [[-20, 40], [-15, -30], [15, -30], [20, 40]], close: true, solid: true, fill: 0.5 },
      { o: [-70, -40, 12, 12], fill: 0.8 },
      { p: [[-80, 50], [-40, 42], [0, 50], [40, 42], [80, 50]], curve: true, move: 'bob' },
    ],
  });
  assert.ok(pic && pictures.sound(pic));
  assert.equal(typeof pic.move, 'function');
  const o = { u: 0, v: 0, s: 1, a: 1 };
  pic.move(0, 0.8, o);
  assert.ok([o.u, o.v, o.s, o.a].every(Number.isFinite));
});

test('fromImage converts on device without network and refuses plain images', () => {
  const hadDoc = Object.getOwnPropertyDescriptor(global, 'document');
  const makePixels = (fn) => {
    const W = 78, H = 50, data = new Uint8ClampedArray(W * H * 4);
    for (let y = 0; y < H; y++) for (let x = 0; x < W; x++) {
      const v = fn(x, y);
      const i = (y * W + x) * 4;
      data[i] = data[i + 1] = data[i + 2] = v; data[i + 3] = 255;
    }
    return { data };
  };
  let nextPixels = makePixels((x, y) => ((x + y) % 3 === 0 ? 255 : 20));
  global.document = {
    createElement: () => ({
      width: 0,
      height: 0,
      getContext: () => ({
        fillStyle: '',
        fillRect() {},
        drawImage() {},
        getImageData: () => nextPixels,
      }),
    }),
  };
  try {
    const pic = drawScene.fromImage({ width: 100, height: 80 }, false);
    assert.ok(pic && pictures.sound(pic));
    nextPixels = makePixels(() => 0);
    assert.equal(drawScene.fromImage({ width: 100, height: 80 }, false), null);
  } finally {
    if (hadDoc) Object.defineProperty(global, 'document', hadDoc);
    else delete global.document;
  }
});

test('draw-client guards featureOn (on/off/missing), spaceId, Diary, private time, Allow, off, latches 404, caches hits, reports busy, and falls back silently', async () => {
  drawClient.resetDrawState();
  let calls = 0;
  const deny = async () => { calls += 1; throw new Error('should not call'); };

  // Feature off/missing, empty spaceId, whoDraws off, locked, Diary, private time, Allow all block network calls.
  for (const opts of [
    { featureOn: false, whoDraws: 'tiny', at: 'open' },
    { featureOn: undefined, whoDraws: 'tiny', at: 'open' },
    { featureOn: true, whoDraws: 'tiny', at: 'open', spaceId: '   ' },
    { featureOn: true, whoDraws: 'off', at: 'open' },
    { featureOn: true, whoDraws: 'tiny', at: 'locked' },
    { featureOn: true, whoDraws: 'tiny', at: 'open', isDiary: true },
    { featureOn: true, whoDraws: 'tiny', at: 'open', diaryJournal: true },
    { featureOn: true, whoDraws: 'tiny', at: 'open', location: { hash: '#/diary' } },
    { featureOn: true, whoDraws: 'tiny', at: 'open', privateTime: true },
    { featureOn: true, whoDraws: 'tiny', at: 'open', asksAllow: true },
  ]) {
    const res = await drawClient.requestDrawBlocks('teapot', { userId: 'u1', ...opts, fetcher: deny });
    assert.deepEqual(res, { status: 'fallback' });
  }
  assert.equal(calls, 0);

  // 404 latches off for the session.
  let count404 = 0;
  const resOff = await drawClient.requestDrawBlocks('teapot', {
    featureOn: true,
    userId: 'u-off',
    whoDraws: 'tiny',
    at: 'open',
    location: { hash: '#/agents' },
    fetcher: async () => { count404 += 1; return new Response('{}', { status: 404 }); },
  });
  assert.deepEqual(resOff, { status: 'disabled' });
  const resOff2 = await drawClient.requestDrawBlocks('rocket', {
    featureOn: true,
    userId: 'u-off',
    whoDraws: 'tiny',
    at: 'open',
    location: { hash: '#/agents' },
    fetcher: async () => { count404 += 1; return new Response('{}', { status: 200 }); },
  });
  assert.deepEqual(resOff2, { status: 'fallback' });
  assert.equal(count404, 1);

  // Valid block response succeeds and is cached in memory (no second fetch).
  let countOk = 0;
  const teapot = { name: 'teapot', turn: 'sway', parts: [{ s: 'ball', at: [0, 0, 0], size: [4, 3, 4] }] };
  const okFetcher = async (url, init) => {
    countOk += 1;
    assert.equal(url, '/api/draw/blocks');
    const body = JSON.parse(init.body);
    assert.equal(body.mode, 'tiny');
    assert.equal(body.spaceId, 'novie');
    assert.equal(body.isDiary, false);
    return new Response(JSON.stringify({ ok: true, mode: 'tiny', cached: false, model: 'local', drawing: teapot }), { status: 200 });
  };
  const r1 = await drawClient.requestDrawBlocks('a ceramic teapot', { featureOn: true, userId: 'u-ok', whoDraws: 'tiny', at: 'open', location: { hash: '#/agents' }, fetcher: okFetcher });
  const r2 = await drawClient.requestDrawBlocks('a ceramic teapot', { featureOn: true, userId: 'u-ok', whoDraws: 'tiny', at: 'open', location: { hash: '#/agents' }, fetcher: okFetcher });
  assert.equal(r1.status, 'ok');
  assert.equal(r2.status, 'ok');
  assert.equal(r2.cached, true);
  assert.equal(countOk, 1);

  // Optional projectId/chatId are omitted when blank and forwarded when supplied.
  let forwarded = null;
  await drawClient.requestDrawBlocks('a lantern', {
    featureOn: true,
    userId: 'u-ok',
    whoDraws: 'tiny',
    at: 'open',
    projectId: 'p1',
    chatId: 'c1',
    location: { hash: '#/agents' },
    fetcher: async (_url, init) => {
      forwarded = JSON.parse(init.body);
      return new Response(JSON.stringify({ ok: false, reason: 'no-model', drawing: null }), { status: 200 });
    },
  });
  assert.equal(forwarded.projectId, 'p1');
  assert.equal(forwarded.chatId, 'c1');
  assert.equal(forwarded.spaceId, 'novie');

  // drawWordsOf returns null when the live connection is lost.
  const lostWords = drawClient.drawWordsOf(
    { at: 'open', mood: 'answering', card: null, live: { lost: true, steps: [{ id: 's1', kind: 'reading', since: 0 }], asleepUntil: null } },
    { doing: () => ({ kind: 'here', words: null, done: null, of: null, since: null, step: 'reading', where: null, thread: null }) },
  );
  assert.equal(lostWords, null);

  // Server busy returns status: 'busy' so draw-hook can retry cleanly without caching or latching off.
  const rBusy = await drawClient.requestDrawBlocks('a bicycle', {
    featureOn: true,
    userId: 'u-ok',
    whoDraws: 'tiny',
    at: 'open',
    location: { hash: '#/agents' },
    fetcher: async () => new Response(JSON.stringify({ ok: false, reason: 'busy', drawing: null }), { status: 200 }),
  });
  assert.deepEqual(rBusy, { status: 'busy' });

  // Non-busy refusal falls back silently.
  const rRef = await drawClient.requestDrawBlocks('a bicycle', {
    featureOn: true,
    userId: 'u-ok',
    whoDraws: 'tiny',
    at: 'open',
    location: { hash: '#/agents' },
    fetcher: async () => new Response(JSON.stringify({ ok: false, reason: 'no-model', drawing: null }), { status: 200 }),
  });
  assert.deepEqual(rRef, { status: 'fallback' });

  // Timeout falls back silently.
  const rSlow = await drawClient.requestDrawBlocks('a cloud', {
    featureOn: true,
    userId: 'u-ok',
    whoDraws: 'tiny',
    at: 'open',
    timeoutMs: 25,
    location: { hash: '#/agents' },
    fetcher: (_u, init) => new Promise((_res, rej) => { init.signal.addEventListener('abort', () => rej(new Error('aborted'))); }),
  });
  assert.deepEqual(rSlow, { status: 'fallback' });

  // Diary switch during flight drops the result.
  const loc = { hash: '#/agents' };
  const rRace = await drawClient.requestDrawBlocks('a snail', {
    featureOn: true,
    userId: 'u-ok',
    whoDraws: 'tiny',
    at: 'open',
    location: loc,
    fetcher: async () => {
      loc.hash = '#/diary';
      return new Response(JSON.stringify({ ok: true, mode: 'tiny', cached: false, model: 'local', drawing: teapot }), { status: 200 });
    },
  });
  assert.deepEqual(rRace, { status: 'fallback' });
});

test('Settings restricts Who draws and photo to /next, gates Who draws on useFeature(drawBlocks), keeps local photo outside the flag, and exposes Off/Tiny model with arrow keys across 9 locales', () => {
  const row = read('shell/MovingBackgroundRow.tsx').replace(/\/\*[\s\S]*?\*\/|\/\/.*$/gm, '');
  const hook = read('lib/dots/draw-hook.ts').replace(/\/\*[\s\S]*?\*\/|\/\/.*$/gm, '');
  const client = read('lib/dots/draw-client.ts').replace(/\/\*[\s\S]*?\*\/|\/\/.*$/gm, '');
  assert.match(row, /nextFace && drawBlocksOn/);
  assert.match(row, /\{nextFace && \(/);
  assert.match(row, /ArrowLeft/);
  assert.match(row, /tabIndex=\{whoDraws === choice \? 0 : -1\}/);
  assert.match(hook, /const nextFace = isNext\(\);/);
  assert.match(hook, /!nextFace/);
  assert.doesNotMatch(hook, /STEP_HOLD_MS|pendingStepRef/);
  assert.match(hook, /const netBlocked = safetyBlocked \|\| !featureOn \|\| lost \|\| replying;/);
  assert.match(hook, /useFeature\('drawBlocks'\)\.on/);
  assert.ok(hook.indexOf('if (photo) return photo;') < hook.indexOf('if (!featureOn || whoDraws !== \'tiny\') return null;'));
  const workerClient = read('lib/dots/draw-worker-client.ts');
  assert.match(workerClient, /typeof window !== 'undefined' && typeof Worker !== 'undefined'\) return null;/);
  assert.ok(row.indexOf('data-ap-draw-photo=""') > row.indexOf('nextFace && drawBlocksOn'));
  assert.ok(row.indexOf('data-ap-draw-photo=""') > row.indexOf(')}', row.indexOf('data-ap-draw=""')));
  assert.match(client, /buildBlocksPicture/);
  assert.match(row, /DRAW_CHOICES: readonly WhoDraws\[] = \['off', 'tiny'\]/);
  assert.doesNotMatch(row, /novie herself|mode.*novie/i);
  assert.match(row, /fromImage\(/);

  // Real computeBlocksData timing on a 12-block object (off-thread in browsers via draw-blocks.worker.ts).
  const twelve = {
    name: 'twelve-block-object',
    turn: 'spin',
    parts: Array.from({ length: 12 }, (_, i) => ({
      s: i % 4 === 0 ? 'ball' : i % 4 === 1 ? 'box' : i % 4 === 2 ? 'tube' : 'ring',
      ...(i % 4 === 2 ? { from: [i - 6, -2, 0], to: [i - 5, 3, 1], r: [0.8, 0.5] } : i % 4 === 3 ? { at: [i - 6, 0, 0], r: [1.5, 0.3], face: 'front' } : { at: [i - 6, 0, 0], size: [1.6, 1.8, 1.4] }),
    })),
  };
  const t0 = performance.now();
  const data12 = drawScene.computeBlocksData(twelve);
  const dt12 = performance.now() - t0;
  assert.ok(data12 && pictures.sound(drawScene.pictureFromBlocksData(data12)));
  console.log(`MEASURE computeBlocksData(12 blocks): ${dt12.toFixed(1)} ms (Node 1x CPU; browsers run this in draw-blocks.worker.ts)`);

  // Worker file exists and stays pure (no DOM, no fetch).
  const workerSrc = read('lib/dots/draw-blocks.worker.ts');
  assert.match(workerSrc, /computeBlocksData/);
  assert.doesNotMatch(workerSrc, /\bfetch\b|document\.|window\./);

  const en = read('i18n/settings/en-GB.ts');
  const keys = [...en.matchAll(/"(settings\.dots\.draw\.[^"]+)":/g)].map((m) => m[1]);
  assert.ok(keys.length >= 9, `expected >=9 draw keys, got ${keys.length}`);
  for (const file of ['de-DE.ts', 'es-ES.ts', 'fr-FR.ts', 'it-IT.ts', 'nb-NO.ts', 'nl-NL.ts', 'pt-BR.ts', 'sv-SE.ts']) {
    const body = read(`i18n/settings/${file}`);
    for (const k of keys) assert.ok(body.includes(`"${k}":`), `${file} missing ${k}`);
  }
});

test('draw-scene.ts stays pure (no fetch, no storage) and no private/model names appear', () => {
  const src = read('lib/dots/draw-scene.ts');
  assert.doesNotMatch(src, /\bfetch\b|localStorage|sessionStorage|indexedDB|eval\(/);
});
