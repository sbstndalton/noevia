#!/usr/bin/env node
// Loop 6 (L06 · Lane S Sky · A17, N15, O8): Instant quiet silhouette & first-second verification.
// Proves on the built /next app (synthetic stub backend only, 1 s delayed feeds + 250 ms cold SkyBehind chunk):
//  1. #/chat (390x844 phone & 1440x900 desktop): dots visible <= 200 ms after first paint, 0 empty sky frames
//     (including across Suspense -> SkyBehind -> MovingBackground atomic handoff), layout jump <= 2 px,
//     Saturn centroid jump <= 2 px on handoff and when 1 s real data arrives, 0 false working lights, 0 half suns.
//  2. #/agents/tasks (known=false -> true with 1 s delay): neutral Saturn visible <= 200 ms, 0 empty frames,
//     unknown state stays 100% still (0 pixel diffs) with 0 false working lights, releases only on real data.
//  3. Reduced motion (prefers-reduced-motion: reduce): visible <= 200 ms, 0 empty frames, 0 pixel diffs over 1 s.
//  4. #/diary (sealed negative control, picture="moon"): 0 [data-sky-silhouette] nodes ever mounted, 0 task lights.
//  5. 320x640 de-DE 200% (fontSize=32px, L07 cross-file guard): 0 silhouette, 0 Saturn drawn over y=14px greeting.
//  6. #/agents (Novie talk, Option A diagnostic — NovieChat.tsx/NovieDots.tsx held for Train 1): logs first-paint,
//     100/250/500/1000/1300 ms readings without blocking Option A scope.
'use strict';
const crypto = require('node:crypto');
const fs = require('node:fs');
const path = require('node:path');
const { spawn } = require('node:child_process');
const { takePort } = require('./ports.cjs');

const DIST = path.resolve(process.env.QA_DIST || path.join(__dirname, '..', 'dist'));
const OUT = process.env.QA_SHOTS ? path.resolve(process.env.QA_SHOTS) : null;
const { chromium } = require(process.env.PLAYWRIGHT_MODULE || 'playwright');

const FEED_DELAY_MS = Number(process.env.L06_FEED_DELAY_MS || 1000);
const CHUNK_DELAY_MS = Number(process.env.L06_CHUNK_DELAY_MS || 500);

let passed = 0;
let failed = 0;
const check = (ok, what, seen) => {
  if (ok) passed += 1;
  else failed += 1;
  console.log(`${ok ? 'PASS' : 'FAIL'}: ${what}${ok || seen === undefined ? '' : ` ${JSON.stringify(seen)}`}`);
  return ok;
};
const wait = (ms) => new Promise((r) => setTimeout(r, ms));

function findSkyBehindAsset() {
  const dir = path.join(DIST, 'v2-assets');
  if (!fs.existsSync(dir)) return null;
  const files = fs.readdirSync(dir);
  return files.find((f) => /^SkyBehind-.*\.js$/.test(f)) || null;
}

async function startStub(port) {
  const base = `http://localhost:${port}`;
  const child = spawn(process.execPath, [path.join(__dirname, 'v2-stub-server.cjs'), String(port)], {
    env: {
      ...process.env,
      QA_DIST: DIST,
      AGENTS_BACKEND: '1',
      QA_AGENT_STATES: '1',
      QA_DIARY_TALK: '1',
      QA_CODE: '1',
      QA_TRY_NEW: '1',
      QA_NEXT: '1',
      QA_NOVIE_TAB: '1',
      QA_FRAMING: '1',
      QA_STEER_QUEUE: '1',
    },
    stdio: 'ignore',
  });
  for (let i = 0; i < 120; i += 1) {
    try {
      if ((await fetch(`${base}/api/ready`)).status < 500) {
        return {
          base,
          stop: () => child.kill(),
          door: async (set) => (await fetch(`${base}/api/qa-novie-tab`, {
            method: 'POST',
            headers: { 'content-type': 'application/json' },
            body: JSON.stringify(set ? { set } : {}),
          })).json(),
        };
      }
    } catch { /* starting */ }
    await wait(100);
  }
  child.kill();
  throw new Error('stub server did not start');
}

async function unlockNovie(ctx, { base, door }) {
  const sha = (v) => crypto.createHash('sha256').update(v).digest();
  const { key } = await door();
  const ask = (data) => ctx.request.post(`${base}/api/novie-tab/unlock`, { data });
  const { challenge_id, options } = await (await ask({ step: 'begin' })).json();
  const said = Buffer.from(JSON.stringify({ type: 'webauthn.get', challenge: options.challenge, origin: base, crossOrigin: false }));
  const data = Buffer.concat([sha(options.rpId), Buffer.from([5, 0, 0, 0, 0])]);
  const signature = crypto.sign('sha256', Buffer.concat([data, sha(said)]), crypto.createPrivateKey({ key: Buffer.from(key.privateKey, 'base64'), format: 'der', type: 'pkcs8' }));
  const res = await ask({
    step: 'answer',
    challenge_id,
    credential: {
      id: key.id,
      rawId: key.id,
      type: 'public-key',
      response: {
        clientDataJSON: said.toString('base64url'),
        authenticatorData: data.toString('base64url'),
        signature: signature.toString('base64url'),
        userHandle: null,
      },
    },
  });
  const setCookie = res.headersArray().find((h) => /^set-cookie$/i.test(h.name));
  const m = setCookie && /noevia_novie_pass=([^;]+)/.exec(setCookie.value);
  if (m) {
    await ctx.addCookies([{ name: 'noevia_novie_pass', value: m[1], domain: 'localhost', path: '/api/novie-tab', httpOnly: true }]);
  }
}

// In-page continuous rAF sampler starting before first paint.
function installProbeScript(routeKind) {
  window.__l06 = {
    routeKind,
    t0: null,
    frames: [],
    sawSilhouette: false,
    sawBackCanvas: false,
    bothAfterBack: 0,
    nonAtomicRemovals: 0,
    anySilAdded: 0,
    maxSilCount: 0,
    stillCheck: null,
    feedReleasedT: null,
  };

  // Track every silhouette mount/removal atomically, including intra-frame commits missed by rAF.
  const silObserver = new MutationObserver((mutations) => {
    const st = window.__l06;
    if (!st) return;
    for (const m of mutations) {
      for (const n of m.addedNodes) {
        if (n && n.nodeType === 1 && (n.matches?.('canvas[data-sky-silhouette]') || n.querySelector?.('canvas[data-sky-silhouette]'))) {
          st.anySilAdded += 1;
        }
      }
      for (const n of m.removedNodes) {
        if (n && n.nodeType === 1 && (n.matches?.('canvas[data-sky-silhouette]') || n.querySelector?.('canvas[data-sky-silhouette]'))) {
          const back = document.querySelector('canvas[data-dots="back"]');
          const backReady = !!(back && back.width >= 2 && back.height >= 2);
          if (!backReady) st.nonAtomicRemovals += 1;
        }
      }
    }
  });
  silObserver.observe(document, { childList: true, subtree: true });

  function sampleCanvas(c, stageLeftCss) {
    if (!c || c.width < 2 || c.height < 2 || c.hidden || getComputedStyle(c).display === 'none') {
      return { drawn: false, bright: 0, yellow: 0, green: 0, cx: null, cy: null, ringBright: 0, hash: 0 };
    }
    const rect = c.getBoundingClientRect();
    if (rect.width < 1 || rect.height < 1) {
      return { drawn: false, bright: 0, yellow: 0, green: 0, cx: null, cy: null, ringBright: 0, hash: 0 };
    }
    const ctx = c.getContext('2d', { willReadFrequently: true });
    if (!ctx) return { drawn: false, bright: 0, yellow: 0, green: 0, cx: null, cy: null, ringBright: 0, hash: 0 };
    const w = c.width;
    const h = c.height;
    const sx = w / rect.width;
    const sy = h / rect.height;
    const yMax = Math.min(h, Math.round(Math.min(rect.height, 440) * sy));
    const xStart = Math.max(0, Math.round((stageLeftCss || 0) * sx));
    const data = ctx.getImageData(0, 0, w, yMax).data;
    let bright = 0;
    let yellow = 0;
    let green = 0;
    let sumX = 0;
    let sumY = 0;
    let sumW = 0;
    let hash = 0;
    let minX = Infinity;
    let maxX = -Infinity;
    for (let y = 0; y < yMax; y += 2) {
      for (let x = xStart; x < w; x += 2) {
        const i = (y * w + x) * 4;
        const a = data[i + 3];
        if (a < 20) continue;
        const r = data[i];
        const g = data[i + 1];
        const b = data[i + 2];
        hash = ((hash * 33) ^ ((r + g + b + a) & 255) ^ (x + y)) >>> 0;
        if (a > 70 && (r + g + b) > 140) {
          bright += 1;
          sumX += x * a;
          sumY += y * a;
          sumW += a;
          if (x < minX) minX = x;
          if (x > maxX) maxX = x;
        }
        // Task light detection (amber needs_you or green ready):
        if (a > 120 && r - b > 65 && g - b > 35 && r > 150) yellow += 1;
        if (a > 120 && g - r > 45 && g - b > 35 && g > 130) green += 1;
      }
    }
    const cx = sumW > 0 ? Number(((sumX / sumW) / sx).toFixed(2)) : null;
    const cy = sumW > 0 ? Number(((sumY / sumW) / sy).toFixed(2)) : null;
    const spanX = maxX > minX ? Math.round((maxX - minX) / sx) : 0;
    return { drawn: bright > 20, bright, yellow, green, cx, cy, spanX, hash };
  }

  function readyForRoute() {
    if (routeKind === 'chat') return !!document.querySelector('[data-sky-reserve], [data-sky-silhouette], [data-next-chat]');
    if (routeKind === 'tasks') return !!document.querySelector('.nxt');
    if (routeKind === 'diary') return !!document.querySelector('[data-diary-ground]');
    if (routeKind === 'agents') return !!document.querySelector('[data-novie-tab], [data-sky-ground]');
    return !!document.querySelector('[data-sky-ground]');
  }

  function step(now) {
    const st = window.__l06;
    if (st.t0 === null && readyForRoute()) {
      st.t0 = now;
    }
    if (st.t0 !== null && now - st.t0 <= 1650) {
      const t = Math.round(now - st.t0);
      const host = document.querySelector('[data-sky-canvas]');
      const hostVisible = !!host && !host.hidden && getComputedStyle(host).display !== 'none';
      const sils = host ? [...host.querySelectorAll('canvas[data-sky-silhouette]')] : [];
      if (sils.length > st.maxSilCount) st.maxSilCount = sils.length;
      const sil = hostVisible ? sils[0] || null : null;
      const back = hostVisible ? host.querySelector('canvas[data-dots="back"]') : null;
      const sc = document.querySelector('[data-sky-scroll]') || document.querySelector('[data-next-chat-ground]') || document.querySelector('.nxt');
      const stageLeft = sc ? sc.getBoundingClientRect().left : 0;

      const backSample = sampleCanvas(back, stageLeft);
      const silSample = sampleCanvas(sil, stageLeft);
      const active = backSample.drawn ? backSample : silSample;
      const source = backSample.drawn ? 'back' : silSample.drawn ? 'silhouette' : 'empty';

      if (silSample.drawn) st.sawSilhouette = true;
      if (backSample.drawn) st.sawBackCanvas = true;
      if (backSample.drawn && sils.length > 0) st.bothAfterBack += 1;

      const mb = document.querySelector('[data-moving-background]');
      const chatHome = document.querySelector('[data-next-chat] .chat-home');
      const greet = document.querySelector('[data-next-chat] .greet h1');
      const stageEl = document.querySelector('[data-sky-stage]');
      const layoutAnchor = greet || chatHome || stageEl;
      const untransformedTop = (el) => {
        let dy = 0;
        let cur = el;
        while (cur && cur !== document.documentElement) {
          const tr = getComputedStyle(cur).transform;
          if (tr && tr !== 'none') dy += new DOMMatrixReadOnly(tr).f;
          cur = cur.parentElement;
        }
        return Number((el.getBoundingClientRect().top - dy).toFixed(2));
      };
      const visualTop = layoutAnchor
        ? Number((stageEl && !greet && !chatHome ? layoutAnchor.getBoundingClientRect().bottom : layoutAnchor.getBoundingClientRect().top).toFixed(2))
        : null;
      const layoutTop = layoutAnchor
        ? (stageEl && !greet && !chatHome ? Number((untransformedTop(layoutAnchor) + layoutAnchor.getBoundingClientRect().height).toFixed(2)) : untransformedTop(layoutAnchor))
        : null;
      const skyGround = document.querySelector('[data-next-chat-ground], .nxt, .nxm-ground, [data-diary-ground]');
      st.frames.push({
        t,
        source,
        hasSilNode: sils.length > 0,
        hasBackNode: !!back,
        bright: active.bright,
        yellow: active.yellow,
        green: active.green,
        cx: active.cx,
        cy: active.cy,
        spanX: active.spanX,
        hash: active.hash,
        layoutTop,
        visualTop,
        scrollTopEdge: sc ? Number(sc.getBoundingClientRect().top.toFixed(2)) : null,
        skyOn: !!skyGround?.hasAttribute('data-sky-on'),
        mbPic: mb?.getAttribute('data-moving-background') ?? null,
        mbWorks: mb?.hasAttribute('data-works') ?? false,
      });
    }
    if (st.t0 === null || now - st.t0 <= 1700) {
      requestAnimationFrame(step);
    }
  }
  requestAnimationFrame(step);
}

function nearestFrame(frames, targetMs) {
  if (!frames.length) return null;
  let best = frames[0];
  let bestDiff = Math.abs(best.t - targetMs);
  for (const f of frames) {
    const d = Math.abs(f.t - targetMs);
    if (d < bestDiff) { best = f; bestDiff = d; }
  }
  return best;
}

async function runScenario(browser, server, opts) {
  const {
    name,
    route,
    routeKind,
    viewport = { width: 390, height: 844 },
    isMobile = true,
    locale = 'en-GB',
    reducedMotion = 'no-preference',
    delayFeeds = true,
    delayChunk = true,
    skyBehindAsset,
    extraContextArgs = {},
    unlock = true,
  } = opts;

  const ctx = await browser.newContext({
    viewport,
    deviceScaleFactor: isMobile ? 2 : 1,
    isMobile,
    hasTouch: isMobile,
    colorScheme: 'dark',
    reducedMotion,
    locale,
    ...extraContextArgs,
  });

  try {
    await ctx.request.post(`${server.base}/api/auth/login/password`, {
      data: { username: 'qa-v2', password: 'qa-v2-password' },
    });
    if (unlock) await unlockNovie(ctx, server);

    const page = await ctx.newPage();
    const errors = [];
    let chunkDelayedCount = 0;
    let feedDelayedCount = 0;
    page.on('pageerror', (e) => errors.push(String(e)));

    if (delayChunk && skyBehindAsset) {
      await page.route(`**/v2-assets/${skyBehindAsset}`, async (r) => {
        chunkDelayedCount += 1;
        await wait(CHUNK_DELAY_MS);
        await r.continue();
      });
    }
    if (delayFeeds) {
      const feedPattern = routeKind === 'tasks'
        ? /\/api\/novie-tab\/tasks/
        : /\/api\/(novie-tab\/(status|tasks|history)|chats(\?|$))/;
      await page.route(feedPattern, async (r) => {
        feedDelayedCount += 1;
        await wait(FEED_DELAY_MS);
        await page.evaluate(() => {
          const st = window.__l06;
          if (st && st.feedReleasedT === null && st.t0 !== null) st.feedReleasedT = Math.round(performance.now() - st.t0);
        }).catch(() => {});
        await r.continue();
      });
    }

    await page.addInitScript(installProbeScript, routeKind);
    await page.goto(`${server.base}/next${route}`, { waitUntil: 'domcontentloaded' });
    await wait(routeKind === 'diary' || routeKind === 'tasks' ? 3200 : 1800);

    if (OUT) {
      fs.mkdirSync(OUT, { recursive: true });
      await page.screenshot({ path: path.join(OUT, `${name}.png`) });
    }

    const res = await page.evaluate(() => window.__l06);
    const frames = res.frames || [];
    const samples = {
      first: frames[0] || null,
      ms100: nearestFrame(frames, 100),
      ms250: nearestFrame(frames, 250),
      ms500: nearestFrame(frames, 500),
      ms1000: nearestFrame(frames, 1000),
      ms1300: nearestFrame(frames, 1300),
    };
    const firstDots = frames.find((f) => f.source !== 'empty');
    const emptyFrames = frames.filter((f) => f.source === 'empty').length;
    const halfSunFrames = frames.filter((f) => f.mbPic === 'rest').length;
    const preFeedFrames = frames.filter((f) => f.t < FEED_DELAY_MS - 80);
    const falseLights = preFeedFrames.filter((f) => f.yellow > 15 || f.green > 15).length;

    const tops = frames.map((f) => f.layoutTop).filter((v) => typeof v === 'number');
    const layoutJump = tops.length ? Number((Math.max(...tops) - Math.min(...tops)).toFixed(2)) : 0;
    const vtops = frames.map((f) => f.visualTop).filter((v) => typeof v === 'number');
    const visualJump = vtops.length ? Number((Math.max(...vtops) - Math.min(...vtops)).toFixed(2)) : 0;

    // Centroid jump across silhouette -> back handoff, and across 1 s data arrival.
    const lastSil = [...frames].reverse().find((f) => f.source === 'silhouette' && f.cx !== null);
    const firstBack = frames.find((f) => f.source === 'back' && f.cx !== null);
    const handoffJump = lastSil && firstBack
      ? Number(Math.hypot(firstBack.cx - lastSil.cx, firstBack.cy - lastSil.cy).toFixed(2))
      : null;

    const beforeData = nearestFrame(frames.filter((f) => f.t <= FEED_DELAY_MS - 50 && f.cx !== null), FEED_DELAY_MS - 120);
    const afterData = nearestFrame(frames.filter((f) => f.t >= FEED_DELAY_MS + 120 && f.cx !== null), FEED_DELAY_MS + 250);
    const dataJump = beforeData && afterData
      ? Number(Math.hypot(afterData.cx - beforeData.cx, afterData.cy - beforeData.cy).toFixed(2))
      : null;

    // Distinct pixel hashes over a stillness window (for unknown / reduced motion), starting once handoff settles.
    const settleT = firstBack ? firstBack.t + 100 : 350;
    const preFeedEndT = typeof res.feedReleasedT === 'number'
      ? Math.min(FEED_DELAY_MS - 80, res.feedReleasedT - 40)
      : FEED_DELAY_MS - 80;
    const preFeedBackFrames = frames.filter((f) => f.t >= settleT && f.t <= preFeedEndT && f.source === 'back');
    const preFeedBackHashes = new Set(preFeedBackFrames.map((f) => f.hash));
    const allBackWindow = frames.filter((f) => f.t >= settleT && f.t <= 1400 && f.source === 'back');
    const allBackHashes = new Set(allBackWindow.map((f) => f.hash));
    const hashChanges = [];
    let prevH = null;
    for (const f of allBackWindow) {
      if (f.hash !== prevH) {
        hashChanges.push({ t: f.t, bright: f.bright, cx: f.cx, cy: f.cy, hash: f.hash });
        prevH = f.hash;
      }
    }

    return {
      name,
      errors,
      chunkDelayedCount,
      feedDelayedCount,
      frameCount: frames.length,
      firstDotsMs: firstDots ? firstDots.t : null,
      emptyFrames,
      halfSunFrames,
      falseLights,
      layoutJump,
      visualJump,
      handoffJump,
      dataJump,
      sawSilhouette: res.sawSilhouette,
      sawBackCanvas: res.sawBackCanvas,
      bothAfterBack: res.bothAfterBack,
      nonAtomicRemovals: res.nonAtomicRemovals,
      anySilAdded: res.anySilAdded,
      maxSilCount: res.maxSilCount,
      preFeedBackHashCount: preFeedBackHashes.size,
      preFeedEndT,
      feedReleasedT: res.feedReleasedT,
      allBackHashCount: allBackHashes.size,
      hashChanges,
      lastSil: lastSil && { t: lastSil.t, cx: lastSil.cx, cy: lastSil.cy, edge: lastSil.scrollTopEdge, bright: lastSil.bright },
      firstBack: firstBack && { t: firstBack.t, cx: firstBack.cx, cy: firstBack.cy, edge: firstBack.scrollTopEdge, bright: firstBack.bright },
      samples,
    };
  } finally {
    await ctx.close();
  }
}

(async () => {
  const skyBehindAsset = findSkyBehindAsset();
  check(!!skyBehindAsset, 'built dist contains lazy SkyBehind chunk', skyBehindAsset);

  const port = takePort();
  const server = await startStub(port);
  const chromeOpts = process.env.QA_CHROME_PATH ? { executablePath: process.env.QA_CHROME_PATH } : {};
  const browser = await chromium.launch(chromeOpts);

  try {
    // 1. #/chat cold cache + 1 s delayed feeds (390x844 phone)
    const chatPhone = await runScenario(browser, server, {
      name: 'chat-390-cold',
      route: '#/chat',
      routeKind: 'chat',
      viewport: { width: 390, height: 844 },
      isMobile: true,
      skyBehindAsset,
    });
    console.log('SUMMARY chat-390-cold:', JSON.stringify({
      chunkDelayed: chatPhone.chunkDelayedCount,
      feedDelayed: chatPhone.feedDelayedCount,
      frames: chatPhone.frameCount,
      firstDotsMs: chatPhone.firstDotsMs,
      emptyFrames: chatPhone.emptyFrames,
      layoutJump: chatPhone.layoutJump,
      visualJump: chatPhone.visualJump,
      handoffJump: chatPhone.handoffJump,
      lastSil: chatPhone.lastSil,
      firstBack: chatPhone.firstBack,
      dataJump: chatPhone.dataJump,
      falseLights: chatPhone.falseLights,
      halfSunFrames: chatPhone.halfSunFrames,
      bothAfterBack: chatPhone.bothAfterBack,
      samples: Object.fromEntries(Object.entries(chatPhone.samples).map(([k, v]) => [k, v && { t: v.t, src: v.source, bright: v.bright, cx: v.cx, cy: v.cy, top: v.layoutTop, pic: v.mbPic }])),
    }));
    check(chatPhone.errors.length === 0, 'chat-390: 0 page errors', chatPhone.errors);
    check(chatPhone.chunkDelayedCount >= 1 && chatPhone.feedDelayedCount >= 1, 'chat-390: cold chunk & 1s feeds were actually delayed', { c: chatPhone.chunkDelayedCount, f: chatPhone.feedDelayedCount });
    check(chatPhone.sawSilhouette && chatPhone.sawBackCanvas, 'chat-390: silhouette painted first then handed off to real back canvas', { sil: chatPhone.sawSilhouette, back: chatPhone.sawBackCanvas });
    check(chatPhone.firstDotsMs !== null && chatPhone.firstDotsMs <= 200, 'chat-390: dots visible <= 200 ms after first paint', chatPhone.firstDotsMs);
    check(chatPhone.emptyFrames === 0, 'chat-390: 0 empty sky frames across boot + handoff + 1s feed', chatPhone.emptyFrames);
    check(chatPhone.bothAfterBack === 0, 'chat-390: silhouette removed atomically when back canvas paints', chatPhone.bothAfterBack);
    check(chatPhone.nonAtomicRemovals === 0, 'chat-390: 0 non-atomic silhouette removals before back canvas is ready', chatPhone.nonAtomicRemovals);
    check(chatPhone.layoutJump <= 2, 'chat-390: greeting/layout jump <= 2 px', chatPhone.layoutJump);
    check(chatPhone.handoffJump !== null && chatPhone.handoffJump <= 2, 'chat-390: silhouette -> canvas centroid jump <= 2 px', chatPhone.handoffJump);
    check(chatPhone.dataJump !== null && chatPhone.dataJump <= 2, 'chat-390: centroid jump <= 2 px when 1 s data arrives', chatPhone.dataJump);
    check(chatPhone.falseLights === 0, 'chat-390: 0 false working/needs/ready lights before data arrives', chatPhone.falseLights);
    check(chatPhone.halfSunFrames === 0, 'chat-390: 0 half-sun (rest) frames', chatPhone.halfSunFrames);

    // 2. #/chat cold cache + 1 s delayed feeds (1440x900 desktop)
    const chatDesk = await runScenario(browser, server, {
      name: 'chat-1440-cold',
      route: '#/chat',
      routeKind: 'chat',
      viewport: { width: 1440, height: 900 },
      isMobile: false,
      skyBehindAsset,
    });
    console.log('SUMMARY chat-1440-cold:', JSON.stringify({
      chunkDelayed: chatDesk.chunkDelayedCount,
      feedDelayed: chatDesk.feedDelayedCount,
      sawSilhouette: chatDesk.sawSilhouette,
      sawBackCanvas: chatDesk.sawBackCanvas,
      frames: chatDesk.frameCount,
      firstDotsMs: chatDesk.firstDotsMs,
      emptyFrames: chatDesk.emptyFrames,
      layoutJump: chatDesk.layoutJump,
      visualJump: chatDesk.visualJump,
      handoffJump: chatDesk.handoffJump,
      lastSil: chatDesk.lastSil,
      firstBack: chatDesk.firstBack,
      dataJump: chatDesk.dataJump,
      bothAfterBack: chatDesk.bothAfterBack,
    }));
    check(chatDesk.errors.length === 0, 'chat-1440: 0 page errors', chatDesk.errors);
    check(chatDesk.firstDotsMs !== null && chatDesk.firstDotsMs <= 200, 'chat-1440: dots visible <= 200 ms after first paint', chatDesk.firstDotsMs);
    check(chatDesk.emptyFrames === 0, 'chat-1440: 0 empty sky frames', chatDesk.emptyFrames);
    check(chatDesk.bothAfterBack === 0, 'chat-1440: atomic silhouette removal', chatDesk.bothAfterBack);
    check(chatDesk.nonAtomicRemovals === 0, 'chat-1440: 0 non-atomic silhouette removals before back canvas is ready', chatDesk.nonAtomicRemovals);
    check(chatDesk.layoutJump <= 2, 'chat-1440: greeting/layout jump <= 2 px', chatDesk.layoutJump);
    check(chatDesk.handoffJump !== null && chatDesk.handoffJump <= 2, 'chat-1440: silhouette -> canvas centroid jump <= 2 px', chatDesk.handoffJump);
    check(chatDesk.dataJump !== null && chatDesk.dataJump <= 2, 'chat-1440: centroid jump <= 2 px when 1 s data arrives', chatDesk.dataJump);
    check(chatDesk.falseLights === 0 && chatDesk.halfSunFrames === 0, 'chat-1440: 0 false lights and 0 half suns', { lights: chatDesk.falseLights, halfSun: chatDesk.halfSunFrames });

    // 3. #/agents/our-tasks (unknown -> real state with 1 s feed delay): still while unknown, 0 false lights
    const tasksCold = await runScenario(browser, server, {
      name: 'tasks-390-cold',
      route: '#/agents/our-tasks',
      routeKind: 'tasks',
      viewport: { width: 390, height: 844 },
      isMobile: true,
      skyBehindAsset,
    });
    console.log('SUMMARY tasks-390-cold:', JSON.stringify({
      chunkDelayed: tasksCold.chunkDelayedCount,
      feedDelayed: tasksCold.feedDelayedCount,
      sawSilhouette: tasksCold.sawSilhouette,
      sawBackCanvas: tasksCold.sawBackCanvas,
      frames: tasksCold.frameCount,
      firstDotsMs: tasksCold.firstDotsMs,
      emptyFrames: tasksCold.emptyFrames,
      layoutJump: tasksCold.layoutJump,
      handoffJump: tasksCold.handoffJump,
      preFeedBackHashCount: tasksCold.preFeedBackHashCount,
      preFeedEndT: tasksCold.preFeedEndT,
      feedReleasedT: tasksCold.feedReleasedT,
      hashChanges: tasksCold.hashChanges,
      lastSil: tasksCold.lastSil,
      firstBack: tasksCold.firstBack,
      falseLights: tasksCold.falseLights,
      halfSunFrames: tasksCold.halfSunFrames,
    }));
    check(tasksCold.errors.length === 0, 'tasks-390: 0 page errors', tasksCold.errors);
    check(tasksCold.firstDotsMs !== null && tasksCold.firstDotsMs <= 200, 'tasks-390: dots visible <= 200 ms after first paint', tasksCold.firstDotsMs);
    check(tasksCold.emptyFrames === 0, 'tasks-390: 0 empty sky frames', tasksCold.emptyFrames);
    check(tasksCold.bothAfterBack === 0, 'tasks-390: atomic silhouette removal', tasksCold.bothAfterBack);
    check(tasksCold.nonAtomicRemovals === 0, 'tasks-390: 0 non-atomic silhouette removals before back canvas is ready', tasksCold.nonAtomicRemovals);
    check(tasksCold.handoffJump !== null && tasksCold.handoffJump <= 2, 'tasks-390: silhouette -> canvas centroid jump <= 2 px', tasksCold.handoffJump);
    check(tasksCold.preFeedBackHashCount <= 1, 'tasks-390: unknown state stays 100% still until real data arrives', tasksCold.preFeedBackHashCount);
    check(tasksCold.falseLights === 0 && tasksCold.halfSunFrames === 0, 'tasks-390: 0 false lights and 0 half suns while unknown', { lights: tasksCold.falseLights, halfSun: tasksCold.halfSunFrames });

    // 4. Reduced motion on #/chat (cold + 1 s delay): dots <= 200 ms, 0 empty frames, 100% still
    const chatReduced = await runScenario(browser, server, {
      name: 'chat-390-reduced',
      route: '#/chat',
      routeKind: 'chat',
      viewport: { width: 390, height: 844 },
      isMobile: true,
      reducedMotion: 'reduce',
      skyBehindAsset,
    });
    console.log('SUMMARY chat-390-reduced:', JSON.stringify({
      firstDotsMs: chatReduced.firstDotsMs,
      emptyFrames: chatReduced.emptyFrames,
      allBackHashCount: chatReduced.allBackHashCount,
      hashChanges: chatReduced.hashChanges,
      handoffJump: chatReduced.handoffJump,
    }));
    check(chatReduced.errors.length === 0, 'chat-reduced: 0 page errors', chatReduced.errors);
    check(chatReduced.firstDotsMs !== null && chatReduced.firstDotsMs <= 200, 'chat-reduced: dots visible <= 200 ms', chatReduced.firstDotsMs);
    check(chatReduced.emptyFrames === 0, 'chat-reduced: 0 empty sky frames', chatReduced.emptyFrames);
    check(chatReduced.allBackHashCount <= 1, 'chat-reduced: reduced motion stays 100% still', chatReduced.allBackHashCount);

    // 5. #/diary negative control (sealed, picture="moon"): 0 planet silhouettes, 0 false task lights
    const diarySealed = await runScenario(browser, server, {
      name: 'diary-390-sealed',
      route: '#/diary',
      routeKind: 'diary',
      viewport: { width: 390, height: 844 },
      isMobile: true,
      skyBehindAsset,
    });
    console.log('SUMMARY diary-390-sealed:', JSON.stringify({
      chunkDelayed: diarySealed.chunkDelayedCount,
      frames: diarySealed.frameCount,
      maxSilCount: diarySealed.maxSilCount,
      anySilAdded: diarySealed.anySilAdded,
      sawSilhouette: diarySealed.sawSilhouette,
      sawBackCanvas: diarySealed.sawBackCanvas,
      falseLights: diarySealed.falseLights,
    }));
    check(diarySealed.errors.length === 0, 'diary-sealed: 0 page errors', diarySealed.errors);
    check(diarySealed.frameCount > 0, 'diary-sealed: Diary ground actually mounted and sampled', diarySealed.frameCount);
    check(diarySealed.maxSilCount === 0 && diarySealed.anySilAdded === 0 && !diarySealed.sawSilhouette, 'diary-sealed: 0 planet silhouette nodes mounted on Diary', { maxSil: diarySealed.maxSilCount, added: diarySealed.anySilAdded, saw: diarySealed.sawSilhouette });
    check(diarySealed.falseLights === 0, 'diary-sealed: 0 task lights on Diary', diarySealed.falseLights);

    // 6. L07 cross-file guard: 320x640 de-DE 200% (defaultFontSize=32px) — 0 silhouette & 0 Saturn drawn over y=14px greeting
    const bigBrowser = await chromium.launch({
      ...chromeOpts,
      args: ['--blink-settings=defaultFontSize=32'],
    });
    try {
      const chat200 = await runScenario(bigBrowser, server, {
        name: 'chat-320-de-200',
        route: '#/chat',
        routeKind: 'chat',
        viewport: { width: 320, height: 640 },
        isMobile: true,
        locale: 'de-DE',
        skyBehindAsset,
      });
      console.log('SUMMARY chat-320-de-200:', JSON.stringify({
        maxSilCount: chat200.maxSilCount,
        sawSilhouette: chat200.sawSilhouette,
        sawBackCanvas: chat200.sawBackCanvas,
        first: chat200.samples.first && { src: chat200.samples.first.source, bright: chat200.samples.first.bright, top: chat200.samples.first.layoutTop, skyOn: chat200.samples.first.skyOn },
        ms1000: chat200.samples.ms1000 && { src: chat200.samples.ms1000.source, bright: chat200.samples.ms1000.bright, top: chat200.samples.ms1000.layoutTop, skyOn: chat200.samples.ms1000.skyOn },
      }));
      check(chat200.errors.length === 0, 'chat-320-de-200: 0 page errors', chat200.errors);
      check(chat200.maxSilCount === 0 && !chat200.sawSilhouette, 'chat-320-de-200: 0 silhouette at 200% font size (letter > 20)', chat200.maxSilCount);
      check(!chat200.sawBackCanvas, 'chat-320-de-200: SkyBehind sets height=0 at 200% (no Saturn colliding with y=14px greeting)', { sawBack: chat200.sawBackCanvas, ms1000: chat200.samples.ms1000 });
    } finally {
      await bigBrowser.close();
    }

    // 7. #/agents pre-Train-1 diagnostic probe (Option A: NovieChat.tsx / NovieDots.tsx held for Train 1 — logged, not gated)
    const agentsDiag = await runScenario(browser, server, {
      name: 'agents-390-diag',
      route: '#/agents',
      routeKind: 'agents',
      viewport: { width: 390, height: 844 },
      isMobile: true,
      skyBehindAsset,
    });
    console.log('DIAGNOSTIC agents-390-pre-train1 (NovieChat/NovieDots out of L06 Option A lease):', JSON.stringify({
      firstDotsMs: agentsDiag.firstDotsMs,
      emptyFrames: agentsDiag.emptyFrames,
      halfSunFrames: agentsDiag.halfSunFrames,
      samples: Object.fromEntries(Object.entries(agentsDiag.samples).map(([k, v]) => [k, v && { t: v.t, src: v.source, bright: v.bright, pic: v.mbPic }])),
    }));
  } finally {
    await browser.close();
    server.stop();
  }

  console.log(`R1-L06 RESULT: ${passed} passed, ${failed} failed`);
  process.exit(failed > 0 ? 1 : 0);
})();
