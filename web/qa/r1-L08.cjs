#!/usr/bin/env node
// Loop 8 (L08 · Lane S Sky · A19): Saturn quieter behind scrolled prose, >= 7:1 body contrast, clears on exit.
// Runs against the REAL built /next page (zero CSS overrides) using synthetic stub data only.
// Checks:
//  1. #/chat/<id> (dark #000 @ 390x844 & 1440x900, light Paper @ 390x844)
//  2. #/agents (Novie talk, dark #000 @ 390x844, light Paper @ 390x844)
//  3. 10x scroll down/back: exact contrast behind prose (>= 7:1), no bright dot crossing glyphs,
//     no whole-scene dimming above prose, clean restore on exit/scroll-back, 0 forced layouts per dot
//  4. prefers-reduced-motion: reduce (>= 7:1 immediately, 0 moving frames)
//  5. still-when-asking (pending approval card on #/agents: still sky, >= 7:1 behind prose)
'use strict';
const crypto = require('node:crypto');
const fs = require('node:fs');
const path = require('node:path');
const { spawn } = require('node:child_process');
const { takePort } = require('./ports.cjs');

const DIST = path.resolve(process.env.QA_DIST || path.join(__dirname, '..', 'dist'));
const SHOTS = process.env.QA_SHOTS ? path.resolve(process.env.QA_SHOTS) : '';
const REPORT = process.env.L08_REPORT ? path.resolve(process.env.L08_REPORT) : '';
const MODE = process.env.L08_MODE || 'check'; // 'measure' or 'check'
const pw = require(process.env.PLAYWRIGHT_MODULE || 'playwright');

let passed = 0;
let failed = 0;
const findings = [];
const check = (ok, label, detail) => {
  if (ok) passed += 1;
  else failed += 1;
  findings.push({ ok, label, detail });
  console.log(`${ok ? 'PASS' : 'FAIL'}: ${label}${detail === undefined ? '' : ` ${JSON.stringify(detail)}`}`);
};
const wait = (ms) => new Promise((r) => setTimeout(r, ms));

async function startStub() {
  const port = takePort();
  const child = spawn(process.execPath, [path.join(__dirname, 'v2-stub-server.cjs'), String(port)], {
    env: {
      ...process.env,
      QA_DIST: DIST,
      AGENTS_BACKEND: '1',
      QA_AGENT_STATES: '1',
      QA_CODE: '1',
      QA_TRY_NEW: '1',
      QA_NEXT: '1',
      QA_NOVIE_TAB: '1',
    },
    stdio: ['ignore', 'ignore', 'pipe'],
  });
  let errBuf = '';
  let exitInfo = null;
  child.stderr.on('data', (chunk) => {
    if (errBuf.length < 16_000) errBuf += chunk.toString();
  });
  child.once('exit', (code, signal) => {
    exitInfo = `code=${code} signal=${signal}`;
  });
  const base = `http://localhost:${port}`;
  for (let i = 0; i < 150; i += 1) {
    if (exitInfo) {
      throw new Error(`stub server exited early (${exitInfo})${errBuf ? `\n${errBuf.trim()}` : ''}`);
    }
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
  throw new Error(`stub server did not start${errBuf ? `\n${errBuf.trim()}` : ''}`);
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
  const header = res.headersArray().find((h) => /^set-cookie$/i.test(h.name));
  const m = header && /noevia_novie_pass=([^;]+)/.exec(header.value);
  if (m) {
    await ctx.addCookies([{ name: 'noevia_novie_pass', value: m[1], domain: 'localhost', path: '/api/novie-tab', httpOnly: true }]);
  }
}

function makeChatHistory() {
  const para = (n) =>
    `Turn ${n}: Clear prose scrolled directly over Saturn dots and ring highlights. ` +
    `Every glyph must stay calmly legible at high contrast while the sky breathes softly behind open space. ` +
    `When these words leave the top of the screen, Saturn returns cleanly to its full natural brightness.`;
  const out = [];
  for (let i = 1; i <= 14; i += 1) {
    out.push({ id: `u-${i}`, role: 'user', content: `Short prompt ${i} about sky contrast and readability.` });
    out.push({ id: `a-${i}`, role: 'assistant', content: `${para(i)}\n\n${para(i + 100)}`, model: 'Synthetic-27B' });
  }
  return out;
}

function makeNovieHistory() {
  const start = Date.now() - 10_000;
  const at = (m) => new Date(start - m * 60_000).toISOString();
  const out = [];
  for (let i = 1; i <= 14; i += 1) {
    out.push({
      message: `u-${i}`,
      at: at(100 - i * 4),
      who: 'him',
      text: `Prompt ${i}: tell me about the night sky behind scrolled lines.`,
      cut: false,
      pictures: 0,
    });
    out.push({
      message: `n-${i}`,
      at: at(99 - i * 4),
      who: 'novie',
      text:
        `Reply ${i}: Quiet prose passing straight across Saturn and its tilted rings should stay easy to read with strong contrast against the brightest dot behind every letter. ` +
        `As soon as the lines scroll away, the planet and its ring clear right back to their full brightness without any lasting dimness.`,
      cut: false,
      pictures: 0,
    });
  }
  return out;
}

async function waitFrames(page, n = 4) {
  await page.evaluate(
    (count) => new Promise((resolve) => {
      let left = count;
      const tick = () => {
        if (--left <= 0) resolve();
        else requestAnimationFrame(tick);
      };
      requestAnimationFrame(tick);
    }),
    n,
  );
}

// Measures real composited pixel luminance & WCAG contrast behind visible bare-ground prose over Saturn.
async function measureScene(page, { tag, proseSelector, scrollSelector, haloPx = 0 }) {
  return page.evaluate(({ tag, proseSelector, scrollSelector, haloPx }) => {
    const lin = (v) => {
      const s = v / 255;
      return s <= 0.03928 ? s / 12.92 : ((s + 0.055) / 1.055) ** 2.4;
    };
    const lum = (rgb) => 0.2126 * lin(rgb[0]) + 0.7152 * lin(rgb[1]) + 0.0722 * lin(rgb[2]);
    const contrast = (a, b) => {
      const [hi, lo] = [lum(a), lum(b)].sort((x, y) => y - x);
      return Number(((hi + 0.05) / (lo + 0.05)).toFixed(3));
    };
    const parseColor = (str) => {
      const m = /rgba?\(\s*([\d.]+)[,\s]+([\d.]+)[,\s]+([\d.]+)(?:[,/\s]+([\d.]+))?\s*\)/.exec(str || '');
      if (!m) return [255, 255, 255, 1];
      return [Number(m[1]), Number(m[2]), Number(m[3]), m[4] === undefined ? 1 : Number(m[4])];
    };
    const blend = (dst, src) => {
      const sa = src[3] / 255;
      if (sa <= 0) return dst;
      return [
        src[0] * sa + dst[0] * (1 - sa),
        src[1] * sa + dst[1] * (1 - sa),
        src[2] * sa + dst[2] * (1 - sa),
      ];
    };

    const htmlCs = getComputedStyle(document.documentElement);
    const bodyCs = getComputedStyle(document.body);
    const bgParsed = parseColor(bodyCs.backgroundColor);
    const ground = bgParsed[3] > 0.5 ? bgParsed.slice(0, 3) : parseColor(htmlCs.backgroundColor).slice(0, 3);

    const scroller = document.querySelector(scrollSelector);
    const back = document.querySelector('canvas[data-dots="back"]');
    const dust = document.querySelector('canvas[data-dots="dust"]');
    const glow = document.querySelector('canvas[data-dots="glow"]');
    if (!scroller || !back) {
      return { tag, error: 'missing scroller or back canvas', hasScroller: !!scroller, hasBack: !!back };
    }

    const readLayer = (canvas) => {
      if (!canvas || canvas.hidden || !canvas.width || !canvas.height) return null;
      const r = canvas.getBoundingClientRect();
      if (r.width <= 0 || r.height <= 0) return null;
      const ctx = canvas.getContext('2d', { willReadFrequently: true });
      if (!ctx) return null;
      return {
        rect: r,
        dprX: canvas.width / r.width,
        dprY: canvas.height / r.height,
        w: canvas.width,
        h: canvas.height,
        data: ctx.getImageData(0, 0, canvas.width, canvas.height).data,
      };
    };

    const Lback = readLayer(back);
    const Ldust = readLayer(dust);
    const Lglow = readLayer(glow);
    if (!Lback) return { tag, error: 'empty back canvas' };

    const sampleLayer = (L, x, y) => {
      if (!L) return [0, 0, 0, 0];
      const px = Math.floor((x - L.rect.left) * L.dprX);
      const py = Math.floor((y - L.rect.top) * L.dprY);
      if (px < 0 || py < 0 || px >= L.w || py >= L.h) return [0, 0, 0, 0];
      const idx = (py * L.w + px) * 4;
      return [L.data[idx], L.data[idx + 1], L.data[idx + 2], L.data[idx + 3]];
    };

    // Sky region metrics (top band where Saturn lives, below header).
    const sRect = scroller.getBoundingClientRect();
    const skyTop = Math.max(Lback.rect.top, sRect.top + 8);
    const skyBot = Math.min(Lback.rect.bottom, sRect.top + 220);
    const skyLeft = Math.max(Lback.rect.left, sRect.left + 8);
    const skyRight = Math.min(Lback.rect.right, sRect.right - 8);
    let skyLitPx = 0;
    let skyLumSum = 0;
    let skyMaxAlpha = 0;
    let skySamples = 0;
    for (let y = Math.floor((skyTop - Lback.rect.top) * Lback.dprY); y < Math.floor((skyBot - Lback.rect.top) * Lback.dprY); y += 2) {
      for (let x = Math.floor((skyLeft - Lback.rect.left) * Lback.dprX); x < Math.floor((skyRight - Lback.rect.left) * Lback.dprX); x += 2) {
        if (x < 0 || y < 0 || x >= Lback.w || y >= Lback.h) continue;
        const idx = (y * Lback.w + x) * 4;
        const a = Lback.data[idx + 3];
        if (a > 35) {
          skyLitPx += 1;
          skyLumSum += a;
          if (a > skyMaxAlpha) skyMaxAlpha = a;
        }
        skySamples += 1;
      }
    }

    // Upper band (first 90 px of scroller) for whole-scene dimming check.
    const topBandBot = Math.min(Lback.rect.bottom, sRect.top + 96);
    let topLitPx = 0;
    let topAlphaSum = 0;
    for (let y = Math.floor((skyTop - Lback.rect.top) * Lback.dprY); y < Math.floor((topBandBot - Lback.rect.top) * Lback.dprY); y += 2) {
      for (let x = Math.floor((skyLeft - Lback.rect.left) * Lback.dprX); x < Math.floor((skyRight - Lback.rect.left) * Lback.dprX); x += 2) {
        if (x < 0 || y < 0 || x >= Lback.w || y >= Lback.h) continue;
        const a = Lback.data[(y * Lback.w + x) * 4 + 3];
        if (a > 35) {
          topLitPx += 1;
          topAlphaSum += a;
        }
      }
    }

    // Scan every visible bare-ground prose line rect inside the sky zone.
    const SOLID_SKIP = '[data-novie-ask], [data-sky-solid], [data-sky-glass], .msg-u, .nt-told, .sr-only, button, svg, img, code, pre';
    const isBare = (el) => {
      if (el.closest(SOLID_SKIP)) return false;
      for (let cur = el; cur && cur !== scroller; cur = cur.parentElement) {
        const bg = parseColor(getComputedStyle(cur).backgroundColor);
        if (bg[3] > 0.05) return false;
      }
      return true;
    };

    let lineCount = 0;
    let minContrastDots = Infinity;
    let minContrastAll = Infinity;
    let maxDotAlpha = 0;
    let worst = null;
    let brightLines = 0;
    let brightPixels = 0;
    const isDark = lum(ground) < 0.25;
    const range = document.createRange();

    for (const root of document.querySelectorAll(proseSelector)) {
      const walk = document.createTreeWalker(root, NodeFilter.SHOW_TEXT);
      while (walk.nextNode()) {
        const node = walk.currentNode;
        const el = node.parentElement;
        if (!node.nodeValue || !node.nodeValue.trim() || !el || !isBare(el)) continue;
        const textColor = parseColor(getComputedStyle(el).color).slice(0, 3);
        range.selectNodeContents(node);
        for (const r of range.getClientRects()) {
          const top = Math.max(r.top - haloPx, skyTop);
          const bottom = Math.min(r.bottom + haloPx, skyBot);
          const left = Math.max(r.left - haloPx, skyLeft);
          const right = Math.min(r.right + haloPx, skyRight);
          if (r.width < 2 || bottom - top < 3 || right - left < 3) continue;
          lineCount += 1;
          let lineMaxA = 0;
          let lineMinCDots = Infinity;
          let lineMinCAll = Infinity;
          let lineWorstInfo = null;
          const x0 = Math.floor((left - Lback.rect.left) * Lback.dprX);
          const x1 = Math.ceil((right - Lback.rect.left) * Lback.dprX);
          const y0 = Math.floor((top - Lback.rect.top) * Lback.dprY);
          const y1 = Math.ceil((bottom - Lback.rect.top) * Lback.dprY);
          for (let py = y0; py < y1; py += 1) {
            const cy = Lback.rect.top + (py + 0.5) / Lback.dprY;
            for (let px = x0; px < x1; px += 1) {
              const cx = Lback.rect.left + (px + 0.5) / Lback.dprX;
              const sBack = sampleLayer(Lback, cx, cy);
              const sDust = sampleLayer(Ldust, cx, cy);
              const sGlow = sampleLayer(Lglow, cx, cy);
              const dotA = Math.max(sBack[3], sDust[3]);
              if (dotA > lineMaxA) lineMaxA = dotA;
              if (dotA > 32) brightPixels += 1;
              // Dots-only composite (no glow canvas) isolates engine.ts / words.ts.
              let bgDots = blend(ground, sDust);
              bgDots = blend(bgDots, sBack);
              const cDots = contrast(textColor, bgDots);
              if (cDots < lineMinCDots) {
                lineMinCDots = cDots;
                lineWorstInfo = {
                  text: node.nodeValue.trim().slice(0, 32),
                  xy: [Math.round(cx), Math.round(cy)],
                  dotA: Math.round(dotA),
                  sBack,
                  sDust,
                  sGlow,
                  ground,
                  textColor,
                  bgDots: bgDots.map((v) => Math.round(v)),
                  cDots,
                };
              }
              // Full composite including glow layer.
              let bgAll = blend(ground, sGlow);
              bgAll = blend(bgAll, sDust);
              bgAll = blend(bgAll, sBack);
              const cAll = contrast(textColor, bgAll);
              if (cAll < lineMinCAll) {
                lineMinCAll = cAll;
                if (lineWorstInfo) lineWorstInfo.cAll = cAll;
              }
            }
          }
          if (lineMaxA > maxDotAlpha) maxDotAlpha = lineMaxA;
          if (lineMaxA > 32) brightLines += 1;
          if (lineMinCDots < minContrastDots) {
            minContrastDots = lineMinCDots;
            worst = lineWorstInfo;
          }
          if (lineMinCAll < minContrastAll) minContrastAll = lineMinCAll;
        }
      }
    }

    return {
      tag,
      isDark,
      theme: htmlCs.getPropertyValue('color-scheme').trim(),
      dataTheme: document.documentElement.getAttribute('data-theme'),
      dataOled: document.documentElement.hasAttribute('data-oled'),
      ground,
      scrollTop: Math.round(scroller.scrollTop),
      scrollHeight: Math.round(scroller.scrollHeight),
      backSize: [Lback.w, Lback.h],
      hasDust: !!Ldust,
      hasGlow: !!Lglow,
      skyLitPx,
      skyAlphaSum: skyLumSum,
      skyMaxAlpha,
      skySamples,
      topLitPx,
      topAlphaSum,
      lineCount,
      maxDotAlpha,
      brightLines,
      brightPixels,
      minContrastDots: Number.isFinite(minContrastDots) ? minContrastDots : null,
      minContrastAll: Number.isFinite(minContrastAll) ? minContrastAll : null,
      worst,
      forcedLayouts: window.__l08Layouts || 0,
    };
  }, { tag, proseSelector, scrollSelector, haloPx });
}

async function runScenario(browser, stub, opts) {
  const { name, route, width, height, scheme, reduced = false, proseSelector, scrollSelector, askMode = false } = opts;
  const ctx = await browser.newContext({
    viewport: { width, height },
    deviceScaleFactor: 2,
    colorScheme: scheme,
    reducedMotion: reduced ? 'reduce' : 'no-preference',
  });
  await ctx.request.post(`${stub.base}/api/auth/login/password`, { data: { username: 'qa-v2', password: 'qa-v2-password' } });
  await ctx.addInitScript(({ scheme }) => {
    try {
      localStorage.setItem('noevia.v2.themeNext', JSON.stringify(scheme));
      localStorage.setItem('noevia.v2.theme', JSON.stringify(scheme));
      localStorage.setItem('noevia.v2.appearance', JSON.stringify({ trueBlack: true }));
      localStorage.setItem('noevia.v2.movingBackground', 'true');
    } catch { /* ignore */ }
    window.__l08Layouts = 0;
    const orig = Element.prototype.getBoundingClientRect;
    Element.prototype.getBoundingClientRect = function patchedRect() {
      window.__l08Layouts += 1;
      return orig.call(this);
    };
  }, { scheme });

  if (route === '#/agents') {
    await stub.door({
      history: makeNovieHistory(),
      byTap: true,
      doing: null,
      ...(askMode ? { card: null } : {}),
    });
    await unlockNovie(ctx, stub);
  } else {
    await ctx.request.post(`${stub.base}/api/chats/qa-c1/history`, {
      data: { history: makeChatHistory() },
    });
  }

  const page = await ctx.newPage();
  const errors = [];
  page.on('pageerror', (e) => errors.push(String(e)));

  await page.goto(`${stub.base}/next${route}`, { waitUntil: 'domcontentloaded' });
  await page.waitForSelector('html[data-front="next"]', { timeout: 20_000 });
  await page.waitForSelector('canvas[data-dots="back"]', { state: 'attached', timeout: 20_000 });
  await page.waitForSelector(scrollSelector, { timeout: 20_000 });
  // Wait for Saturn & fonts to settle.
  await wait(reduced ? 700 : 1800);
  await waitFrames(page, 6);

  if (askMode) {
    // Trigger an approval card so sky stands still.
    await page.locator('[data-novie-box]').fill('#command');
    await page.locator('[data-novie-send]').click();
    await page.waitForSelector('[data-novie-ask]', { timeout: 15_000 });
    await wait(1200);
    await waitFrames(page, 4);
  }

  // Ensure instant scrollTop jumps.
  await page.evaluate((sel) => {
    const sc = document.querySelector(sel);
    if (sc) sc.style.scrollBehavior = 'auto';
  }, scrollSelector);

  // 1. Bare sky at scrollTop = 0 (no scrolled prose covering Saturn yet).
  await page.evaluate((sel) => {
    const sc = document.querySelector(sel);
    if (sc) { sc.scrollTop = 0; sc.dispatchEvent(new Event('scroll')); }
  }, scrollSelector);
  await wait(reduced ? 150 : 600);
  await waitFrames(page, 6);
  const atTop = await measureScene(page, { tag: `${name}/top`, proseSelector, scrollSelector });
  const atTopHalo = await measureScene(page, { tag: `${name}/top-halo`, proseSelector, scrollSelector, haloPx: 3 });

  if (SHOTS) {
    fs.mkdirSync(SHOTS, { recursive: true });
    await page.screenshot({ path: path.join(SHOTS, `${name}-top.png`) });
  }

  // 2. Scroll down so prose directly covers Saturn.
  const scrollTarget = await page.evaluate((sel) => {
    const sc = document.querySelector(sel);
    return sc ? Math.min(Math.max(0, sc.scrollHeight - sc.clientHeight), 340) : 0;
  }, scrollSelector);

  // Count layout reads during one scroll sweep.
  await page.evaluate(() => { window.__l08Layouts = 0; });
  await page.evaluate(({ sel, to }) => {
    const sc = document.querySelector(sel);
    if (sc) { sc.scrollTop = to; sc.dispatchEvent(new Event('scroll')); }
  }, { sel: scrollSelector, to: scrollTarget });
  await wait(reduced ? 150 : 500);
  await waitFrames(page, 6);
  const overProse = await measureScene(page, { tag: `${name}/scrolled`, proseSelector, scrollSelector });
  const overProseHalo = await measureScene(page, { tag: `${name}/scrolled-halo`, proseSelector, scrollSelector, haloPx: 3 });

  // Also sample a few intermediate scroll offsets (10x down/back stress!).
  let worstContrastAcross10 = overProse.minContrastDots ?? Infinity;
  let worstContrastAllAcross10 = overProse.minContrastAll ?? Infinity;
  let worstAlphaAcross10 = overProse.maxDotAlpha ?? 0;
  let worstBrightLines = overProse.brightLines ?? 0;
  let worstHaloAlpha = overProseHalo.maxDotAlpha ?? 0;
  let worstHaloContrast = overProseHalo.minContrastDots ?? Infinity;
  let worstScrollPos = scrollTarget;
  let worstSample = overProse.worst;

  const loops = reduced || askMode ? 2 : 10;
  for (let i = 0; i < loops; i += 1) {
    const to = Math.min(await page.evaluate((sel) => {
      const sc = document.querySelector(sel);
      return sc ? Math.max(0, sc.scrollHeight - sc.clientHeight) : 0;
    }, scrollSelector), 200 + (i % 5) * 140);
    await page.evaluate(({ sel, to }) => {
      const sc = document.querySelector(sel);
      if (sc) { sc.scrollTop = to; sc.dispatchEvent(new Event('scroll')); }
    }, { sel: scrollSelector, to });
    await wait(reduced ? 80 : 180);
    await waitFrames(page, 3);
    const s = await measureScene(page, { tag: `${name}/loop-${i}`, proseSelector, scrollSelector });
    const sh = await measureScene(page, { tag: `${name}/loop-${i}-halo`, proseSelector, scrollSelector, haloPx: 3 });
    if (s.minContrastDots !== null && s.minContrastDots < worstContrastAcross10) {
      worstContrastAcross10 = s.minContrastDots;
      worstScrollPos = to;
      worstSample = s.worst;
    }
    if (s.minContrastAll !== null && s.minContrastAll < worstContrastAllAcross10) {
      worstContrastAllAcross10 = s.minContrastAll;
    }
    if (s.maxDotAlpha > worstAlphaAcross10) worstAlphaAcross10 = s.maxDotAlpha;
    if (s.brightLines > worstBrightLines) worstBrightLines = s.brightLines;
    if (sh.maxDotAlpha > worstHaloAlpha) worstHaloAlpha = sh.maxDotAlpha;
    if (sh.minContrastDots !== null && sh.minContrastDots < worstHaloContrast) worstHaloContrast = sh.minContrastDots;
    // Scroll back to top every cycle to prove clean exit/restore.
    if (i < loops - 1) {
      await page.evaluate((sel) => {
        const sc = document.querySelector(sel);
        if (sc) { sc.scrollTop = 0; sc.dispatchEvent(new Event('scroll')); }
      }, scrollSelector);
      await wait(reduced ? 50 : 100);
    }
  }

  if (SHOTS) {
    await page.evaluate(({ sel, to }) => {
      const sc = document.querySelector(sel);
      if (sc) { sc.scrollTop = to; sc.dispatchEvent(new Event('scroll')); }
    }, { sel: scrollSelector, to: scrollTarget });
    await wait(reduced ? 150 : 400);
    await page.screenshot({ path: path.join(SHOTS, `${name}-scrolled.png`) });
  }

  // 3. Final exit back to top: verify Saturn dots restore cleanly!
  await page.evaluate((sel) => {
    const sc = document.querySelector(sel);
    if (sc) { sc.scrollTop = 0; sc.dispatchEvent(new Event('scroll')); }
  }, scrollSelector);
  await wait(reduced ? 200 : 1200);
  await waitFrames(page, 6);
  const restored = await measureScene(page, { tag: `${name}/restored`, proseSelector, scrollSelector });

  // 4. Whole-scene dimming check: measure a partial scroll where prose covers LOWER Saturn only
  //    (top 96px stays bare sky) and confirm top band still has lit dots.
  let topBandRatio = null;
  if (atTop.topAlphaSum > 0) {
    await page.evaluate(({ sel, to }) => {
      const sc = document.querySelector(sel);
      if (sc) { sc.scrollTop = to; sc.dispatchEvent(new Event('scroll')); }
    }, { sel: scrollSelector, to: 110 });
    await wait(reduced ? 120 : 450);
    await waitFrames(page, 4);
    const partial = await measureScene(page, { tag: `${name}/partial`, proseSelector, scrollSelector });
    topBandRatio = Number((partial.topAlphaSum / atTop.topAlphaSum).toFixed(3));
  }

  const restoreRatio = atTop.skyAlphaSum > 0 ? Number((restored.skyAlphaSum / atTop.skyAlphaSum).toFixed(3)) : null;

  // Report summary.
  const summary = {
    name,
    ground: atTop.ground,
    linesAtScrolled: overProse.lineCount,
    skyLitAtTop: atTop.skyLitPx,
    skyLitRestored: restored.skyLitPx,
    restoreRatio,
    topBandRatio,
    minContrastDots: Number.isFinite(worstContrastAcross10) ? worstContrastAcross10 : null,
    minContrastAll: Number.isFinite(worstContrastAllAcross10) ? worstContrastAllAcross10 : null,
    minContrastHalo3px: Number.isFinite(worstHaloContrast) ? worstHaloContrast : null,
    maxDotAlphaBehindText: worstAlphaAcross10,
    maxDotAlphaHalo3px: worstHaloAlpha,
    brightLines: worstBrightLines,
    worstScrollPos,
    worstSample,
    forcedLayoutsDuringScroll: overProse.forcedLayouts,
    atTopHaloContrast: atTopHalo.minContrastDots,
    errors,
  };

  console.log(`SUMMARY ${name}: ${JSON.stringify(summary)}`);

  if (MODE === 'check') {
    check(errors.length === 0, `${name}: zero page errors`, errors);
    check(atTop.skyLitPx > 100, `${name}: Saturn drawn at scrollTop=0`, { skyLitAtTop: atTop.skyLitPx });
    check(overProse.lineCount >= 2, `${name}: scrolled prose overlaps sky region`, { lineCount: overProse.lineCount });
    if (atTop.isDark) {
      check(summary.minContrastDots !== null && summary.minContrastDots >= 7, `${name}: body contrast >= 7:1 behind scrolled prose (dots-only)`, {
        minContrastDots: summary.minContrastDots,
        minContrastAll: summary.minContrastAll,
        maxDotAlphaBehindText: summary.maxDotAlphaBehindText,
        worstSample: summary.worstSample,
      });
      if (!askMode) {
        check(summary.maxDotAlphaBehindText <= 32, `${name}: no bright Saturn dot (alpha > 32) inside scrolled prose`, {
          maxDotAlphaBehindText: summary.maxDotAlphaBehindText,
          brightLines: summary.brightLines,
        });
        check(summary.maxDotAlphaHalo3px <= 32, `${name}: no bright Saturn dot grazing within 3px of scrolled prose`, {
          maxDotAlphaHalo3px: summary.maxDotAlphaHalo3px,
          minContrastHalo3px: summary.minContrastHalo3px,
        });
      } else {
        console.log(`INFO ${name}: askMode skips <= 32 alpha cap (still sky); minContrastDots=${summary.minContrastDots} maxDotA=${summary.maxDotAlphaBehindText} maxHaloA=${summary.maxDotAlphaHalo3px}`);
      }
    } else {
      console.log(`INFO ${name}: light/Paper check minContrastDots=${summary.minContrastDots} minContrastAll=${summary.minContrastAll} maxDotA=${summary.maxDotAlphaBehindText}`);
      check(summary.minContrastDots !== null && summary.minContrastDots >= 7, `${name}: Paper body contrast >= 7:1 behind scrolled prose (dots-only)`, {
        minContrastDots: summary.minContrastDots,
        minContrastAll: summary.minContrastAll,
        maxDotAlphaBehindText: summary.maxDotAlphaBehindText,
        worstSample: summary.worstSample,
      });
    }
    check(restoreRatio !== null && restoreRatio >= 0.9 && restoreRatio <= 1.15, `${name}: Saturn restores cleanly on exit/scroll-back`, {
      skyLitAtTop: atTop.skyLitPx,
      skyLitRestored: restored.skyLitPx,
      restoreRatio,
    });
    if (topBandRatio !== null) {
      check(topBandRatio >= 0.85, `${name}: no whole-scene dimming above prose`, { topBandRatio });
    }
    check(overProse.forcedLayouts < 500, `${name}: no forced layout per dot on scroll`, { forcedLayouts: overProse.forcedLayouts });
  }

  await ctx.close();
  return summary;
}

(async () => {
  const stub = await startStub();
  const browser = await pw.chromium.launch(process.env.QA_CHROME_PATH ? { executablePath: process.env.QA_CHROME_PATH } : {});
  const all = [];
  try {
    all.push(await runScenario(browser, stub, {
      name: 'chat-dark-390',
      route: '#/chat/qa-c1',
      width: 390,
      height: 844,
      scheme: 'dark',
      proseSelector: '[data-next-chat] .msg-a',
      scrollSelector: '[data-next-chat] [data-sky-scroll]',
    }));
    all.push(await runScenario(browser, stub, {
      name: 'chat-dark-1440',
      route: '#/chat/qa-c1',
      width: 1440,
      height: 900,
      scheme: 'dark',
      proseSelector: '[data-next-chat] .msg-a',
      scrollSelector: '[data-next-chat] [data-sky-scroll]',
    }));
    all.push(await runScenario(browser, stub, {
      name: 'chat-light-390',
      route: '#/chat/qa-c1',
      width: 390,
      height: 844,
      scheme: 'light',
      proseSelector: '[data-next-chat] .msg-a',
      scrollSelector: '[data-next-chat] [data-sky-scroll]',
    }));
    all.push(await runScenario(browser, stub, {
      name: 'novie-dark-390',
      route: '#/agents',
      width: 390,
      height: 844,
      scheme: 'dark',
      proseSelector: '.nt-her',
      scrollSelector: '.nt-scroll',
    }));
    all.push(await runScenario(browser, stub, {
      name: 'novie-light-390',
      route: '#/agents',
      width: 390,
      height: 844,
      scheme: 'light',
      proseSelector: '.nt-her',
      scrollSelector: '.nt-scroll',
    }));
    all.push(await runScenario(browser, stub, {
      name: 'novie-reduced-390',
      route: '#/agents',
      width: 390,
      height: 844,
      scheme: 'dark',
      reduced: true,
      proseSelector: '.nt-her',
      scrollSelector: '.nt-scroll',
    }));
    all.push(await runScenario(browser, stub, {
      name: 'novie-ask-still-390',
      route: '#/agents',
      width: 390,
      height: 844,
      scheme: 'dark',
      askMode: true,
      proseSelector: '.nt-her',
      scrollSelector: '.nt-scroll',
    }));
    if (REPORT) {
      fs.mkdirSync(path.dirname(REPORT), { recursive: true });
      fs.writeFileSync(REPORT, JSON.stringify({ mode: MODE, passed, failed, all, findings }, null, 2));
    }
    console.log(`TOTAL passed=${passed} failed=${failed}`);
  } finally {
    await browser.close();
    stub.stop();
  }
  process.exit(MODE === 'check' && failed > 0 ? 1 : 0);
})().catch((err) => {
  console.error(err);
  process.exit(2);
});
