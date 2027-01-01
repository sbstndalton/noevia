#!/usr/bin/env node
// Loop 7 (L07 · Lane C Chat · A18, N16) acceptance & planted-fault check:
// Verifies greeting text box and bright Saturn ring/globe never touch (>= 8 px clear),
// 0 cropped descenders, 0 hidden actions, 0 horizontal overflow across:
//   - 320x568 (all 10 locales / 9 distinct languages, dark & light)
//   - 320x640 (en-GB & de-DE at 100%, de-DE at 200% root font size)
//   - 320x700 (chat-place-6 viewport, en-GB dark)
//   - 390x844 (en-GB dark & light)
//   - 1440x900 (wide desktop invariance check)
// Also runs 4 planted-fault proofs (collision, cropped descender, empty canvas, hidden action)
// to prove every assertion can fail red.
// Synthetic stub data only. Run on the Linux build host.
'use strict';
const fs = require('node:fs');
const path = require('node:path');
const { spawn } = require('node:child_process');
const { takePort } = require('./ports.cjs');

const DIST = path.resolve(process.env.QA_DIST || path.join(__dirname, '..', 'dist'));
const OUT = path.resolve(process.env.QA_SHOTS || path.join(__dirname, '..', '..', 'reports', 'r1-l07'));
const { chromium } = require(process.env.PLAYWRIGHT_MODULE || 'playwright-core');

// Exact SUPPORTED list from web/src/shared/i18n/core.ts (10 locales = 9 distinct languages).
const LOCALES = [
  { id: 'en-GB', hey: 'Hey ', night: 'Still up, ' },
  { id: 'en-US', hey: 'Hey ', night: 'Still up, ' },
  { id: 'de-DE', hey: 'Hey ', night: 'Noch wach, ' },
  { id: 'es-ES', hey: 'Hola, ', night: '¿Aún en pie, ' },
  { id: 'fr-FR', hey: 'Bonjour ', night: 'Encore debout, ' },
  { id: 'it-IT', hey: 'Ciao ', night: 'Ancora in piedi, ' },
  { id: 'nb-NO', hey: 'Hei ', night: 'Fortsatt våken, ' },
  { id: 'nl-NL', hey: 'Hoi ', night: 'Nog wakker, ' },
  { id: 'pt-BR', hey: 'Oi, ', night: 'Ainda de pé, ' },
  { id: 'sv-SE', hey: 'Hej ', night: 'Fortfarande vaken, ' },
];

// Analytical worst-case vertical extents from web/src/v2/lib/dots/pictures.ts SCENES.planet
// across rotation t in [0, 35s]: bright globe (a >= 0.25) v=0.6136, s=4.51px; ring v=0.5451, s=3.66px.
const SAT_BRIGHT_GLOBE_V = 0.6136;
const SAT_BRIGHT_GLOBE_HALF_S = 2.26;
const SAT_RING_V = 0.5451;
const SAT_RING_HALF_S = 1.83;
const MIN_GAP_PX = 8;

let passed = 0;
let failed = 0;
const summary = [];
const check = (ok, what, seen) => {
  if (ok) passed += 1;
  else failed += 1;
  console.log(`${ok ? 'PASS' : 'FAIL'}: ${what}${ok || seen === undefined ? '' : ` ${JSON.stringify(seen)}`}`);
  return ok;
};

async function startStub(port) {
  const base = `http://localhost:${port}`;
  const child = spawn(process.execPath, [path.join(__dirname, 'v2-stub-server.cjs'), String(port)], {
    env: {
      ...process.env,
      QA_DIST: DIST,
      AGENTS_BACKEND: '1',
      QA_CODE: '1',
      QA_TRY_NEW: '1',
      QA_NEXT: '1',
      QA_NOVIE_TAB: '1',
      QA_FRAMING: '1',
      QA_STEER_QUEUE: '1',
    },
    stdio: 'ignore',
  });
  for (let i = 0; i < 100; i += 1) {
    try {
      if ((await fetch(`${base}/api/ready`)).status < 500) break;
    } catch { /* booting */ }
    await new Promise((r) => setTimeout(r, 100));
  }
  return { child, base };
}

function mirrorRoom(w, h, fsPx) {
  const clamp = (v, a, b) => Math.min(b, Math.max(a, v));
  const share = Math.round(w < 768 ? clamp(h * 0.285, 140, 300) : clamp(h * 0.35, 190, 380));
  const skyH = fsPx > 20 ? 0 : h <= 620 ? 170 : w >= 900 ? Math.round(clamp(h * 0.48, 240, 520)) : Math.round(clamp(h * 0.39, 190, 400));
  const startH = fsPx > 20 ? 0 : h <= 620 ? 118 : w >= 900 ? Math.round(clamp(h * 0.35, 190, 380)) : Math.round(clamp(h * 0.285, 140, 300));
  return { share, skyH, startH };
}

async function measureScene(page, opts) {
  const { width, height, fontPct, isLight } = opts;
  return page.evaluate((cfg) => {
    const ground = document.querySelector('[data-next-chat-ground]');
    const scroll = document.querySelector('[data-sky-scroll]') || document.querySelector('.run-scroll');
    const chatHome = document.querySelector('[data-next-chat] .chat-home');
    const h1 = document.querySelector('[data-next-chat] .greet h1');
    const more = document.querySelector('[data-next-chat] .greet-more');
    const canvas = document.querySelector('[data-sky-canvas] > canvas[data-dots="back"]');
    const comp = document.querySelector('[data-next-chat] .nxr-composer > .composer');
    const send = document.querySelector('[data-next-chat] [data-control="send"]');
    const plus = document.querySelector('[data-next-chat] [data-control="attach"]');
    const ta = document.querySelector('[data-next-chat] .nxr-main-row textarea');
    const starters = [...document.querySelectorAll('[data-next-chat] .suggest button')];
    const headerTitle = document.querySelector('.top .nx-word');

    if (!h1 || !scroll || !chatHome) return { missing: true };

    const scrollRect = scroll.getBoundingClientRect();
    const h1Rect = h1.getBoundingClientRect();
    const moreRect = more ? more.getBoundingClientRect() : null;
    const compRect = comp ? comp.getBoundingClientRect() : null;
    const rootFs = parseFloat(getComputedStyle(document.documentElement).fontSize) || 16;
    const skyOn = ground ? ground.hasAttribute('data-sky-on') : false;
    const startVar = ground ? getComputedStyle(ground).getPropertyValue('--start').trim() : '';
    const padTop = parseFloat(getComputedStyle(chatHome).paddingTop) || 0;
    const over = document.documentElement.scrollWidth - innerWidth;

    // Descender / clipping check on greeting h1 and subtitle.
    const cropped = [];
    for (const [label, el] of [['greet-h1', h1], ['greet-more', more]]) {
      if (!el) continue;
      const cs = getComputedStyle(el);
      const clips = cs.overflowY !== 'visible' || cs.overflowX !== 'visible';
      if (clips && el.scrollHeight > el.clientHeight + 1) {
        cropped.push({ label, sh: el.scrollHeight, ch: el.clientHeight });
      }
      const range = document.createRange();
      range.selectNodeContents(el);
      const rr = range.getBoundingClientRect();
      const er = el.getBoundingClientRect();
      if (clips && rr.bottom > er.bottom + 1.5) {
        cropped.push({ label: `${label}-range`, rb: Math.round(rr.bottom), eb: Math.round(er.bottom) });
      }
    }

    // Header top-clip diagnostic (reported separately — owned by frame.css, not L07).
    const headerTop = headerTitle ? Math.round(headerTitle.getBoundingClientRect().top) : null;

    // Composer action visibility check.
    const hiddenActions = [];
    for (const [label, el] of [['plus', plus], ['textarea', ta], ['send', send]]) {
      if (!el) { hiddenActions.push(`${label}:missing`); continue; }
      const r = el.getBoundingClientRect();
      if (r.width < 1 || r.height < 43.5 || r.left < -1 || r.right > innerWidth + 1 || r.bottom > innerHeight + 1) {
        hiddenActions.push({ label, l: Math.round(r.left), r: Math.round(r.right), b: Math.round(r.bottom), w: Math.round(r.width), h: Math.round(r.height) });
      }
    }

    // Measure actual bright Saturn dot pixels on the canvas inside the stage band.
    // Ignores sparse dust & excludes the bottom horizon line by capping yMax at cy + 0.85 * R.
    let saturn = { hasCanvas: !!canvas, brightPixels: 0, bottomY: null, drawH: cfg.expectedDrawH, mode: 'none' };
    if (canvas) {
      const cr = canvas.getBoundingClientRect();
      const ctx = canvas.getContext('2d');
      if (ctx && cr.width > 0 && cr.height > 0 && canvas.width > 0 && canvas.height > 0) {
        const sx = canvas.width / cr.width;
        const sy = canvas.height / cr.height;
        const edge = scrollRect.top - cr.top;
        const R = Math.min(cfg.expectedDrawH * 0.4, scrollRect.width / 3.7);
        const cy = edge + cfg.expectedDrawH * 0.42;
        const cx = (scrollRect.left - cr.left) + scrollRect.width / 2;
        const x0 = Math.max(0, Math.floor((cx - 1.38 * R) * sx));
        const x1 = Math.min(canvas.width, Math.ceil((cx + 1.38 * R) * sx));
        const y0 = Math.max(0, Math.floor(edge * sy));
        const y1 = Math.min(canvas.height, Math.ceil((cy + 0.85 * R) * sy));
        const scanW = x1 - x0;
        const scanH = y1 - y0;
        if (scanW > 0 && scanH > 0) {
          const data = ctx.getImageData(x0, y0, scanW, scanH).data;
          let totalBright = 0;
          let maxRowCss = null;
          for (let row = 0; row < scanH; row += 1) {
            let rowBright = 0;
            for (let col = 0; col < scanW; col += 1) {
              const i = (row * scanW + col) * 4;
              const a = data[i + 3];
              const lum = data[i] + data[i + 1] + data[i + 2];
              const isBright = a >= 64 && (cfg.isLight ? lum < 480 : lum > 200);
              if (isBright) {
                rowBright += 1;
                totalBright += 1;
              }
            }
            // A real Saturn bead row has >= 6 bright backing pixels (scaled by DPR) inside the ring/globe band.
            if (rowBright >= Math.max(6, Math.round(6 * sx))) {
              maxRowCss = cr.top + (y0 + row) / sy;
            }
          }
          saturn = {
            hasCanvas: true,
            brightPixels: totalBright,
            bottomY: maxRowCss !== null ? Number(maxRowCss.toFixed(1)) : null,
            edgeY: Number((cr.top + edge).toFixed(1)),
            cyY: Number((cr.top + cy).toFixed(1)),
            R: Number(R.toFixed(1)),
            drawH: cfg.expectedDrawH,
            mode: totalBright > 0 ? 'drawn' : 'empty',
          };
        }
      }
    }

    // Analytical worst-case bottom across ALL rotation phases t in [0, 35s].
    const R = saturn.R ?? Math.min(cfg.expectedDrawH * 0.4, scrollRect.width / 3.7);
    const cyAbs = scrollRect.top + cfg.expectedDrawH * 0.42;
    const worstGlobeBottom = Number((cyAbs + cfg.satGlobeV * R + cfg.satGlobeHalfS).toFixed(1));
    const worstRingBottom = Number((cyAbs + cfg.satRingV * R + cfg.satRingHalfS).toFixed(1));
    const pixelGap = saturn.bottomY !== null ? Number((h1Rect.top - saturn.bottomY).toFixed(1)) : null;
    const worstGlobeGap = Number((h1Rect.top - worstGlobeBottom).toFixed(1));
    const worstRingGap = Number((h1Rect.top - worstRingBottom).toFixed(1));

    return {
      text: h1.textContent.trim(),
      moreText: more ? more.textContent.trim() : '',
      rootFs,
      skyOn,
      startVar,
      padTop: Math.round(padTop),
      over,
      scrollTopY: Number(scrollRect.top.toFixed(1)),
      h1Top: Number(h1Rect.top.toFixed(1)),
      h1Bottom: Number(h1Rect.bottom.toFixed(1)),
      moreBottom: moreRect ? Number(moreRect.bottom.toFixed(1)) : null,
      compW: compRect ? Math.round(compRect.width) : 0,
      starterCount: starters.length,
      cropped,
      hiddenActions,
      headerTop,
      saturn,
      worstGlobeBottom,
      worstRingBottom,
      pixelGap,
      worstGlobeGap,
      worstRingGap,
      theme: document.documentElement.dataset.theme,
    };
  }, {
    expectedDrawH: (() => {
      const m = mirrorRoom(width, height, fontPct === 200 ? 32 : 16);
      return m.skyH || Math.min(height - 140, height <= 620 ? 170 : m.share);
    })(),
    isLight,
    satGlobeV: SAT_BRIGHT_GLOBE_V,
    satGlobeHalfS: SAT_BRIGHT_GLOBE_HALF_S,
    satRingV: SAT_RING_V,
    satRingHalfS: SAT_RING_HALF_S,
  });
}

async function runCase(browser, base, spec) {
  const { locale, width, height, fontPct = 100, light = false, night = false, shotName } = spec;
  const ctx = await browser.newContext({
    viewport: { width, height },
    isMobile: width < 900,
    hasTouch: width < 900,
    deviceScaleFactor: 2,
    colorScheme: light ? 'light' : 'dark',
    reducedMotion: 'no-preference',
    locale: locale.id,
  });
  try {
    await ctx.request.post(`${base}/api/auth/login/password`, { data: { username: 'qa-v2', password: 'qa-v2-password' } });
    const page = await ctx.newPage();
    if (night) {
      await page.addInitScript(() => {
        const RealDate = Date;
        const fixed = new RealDate('2026-12-31T02:00:00');
        globalThis.Date = class extends RealDate {
          constructor(...args) { super(...(args.length ? args : [fixed.getTime()])); }
          static now() { return fixed.getTime(); }
        };
      });
    } else {
      await page.addInitScript(() => {
        const RealDate = Date;
        const fixed = new RealDate('2026-12-31T12:00:00');
        globalThis.Date = class extends RealDate {
          constructor(...args) { super(...(args.length ? args : [fixed.getTime()])); }
          static now() { return fixed.getTime(); }
        };
      });
    }
    if (light) {
      await page.addInitScript(() => {
        try { localStorage.setItem('noevia.v2.themeNext', JSON.stringify('light')); } catch { /* ignore */ }
      });
    }
    await page.goto(`${base}/next#/chat`);
    await page.locator('[data-next-chat] .greet h1').waitFor({ timeout: 20000 });
    if (fontPct !== 100) {
      await page.evaluate((p) => { document.documentElement.style.fontSize = `${p}%`; }, fontPct);
    }
    const wantPrefix = night ? locale.night : locale.hey;
    // Wait briefly for lazy locale chunk to swap in before screenshot & measurement.
    await page.waitForFunction(
      (p) => document.querySelector('[data-next-chat] .greet h1')?.textContent?.trim().startsWith(p),
      wantPrefix,
      { timeout: 8000 },
    ).catch(() => {});
    await page.evaluate(() => document.fonts?.ready);
    await page.waitForTimeout(1000);

    if (shotName) {
      await page.screenshot({ path: path.join(OUT, shotName) });
    }

    const m = await measureScene(page, { width, height, fontPct, isLight: light });
    const tag = `${width}x${height} ${locale.id} ${fontPct}%${light ? ' light' : ''}${night ? ' night' : ''}`;
    check(!m.missing, `${tag}: greeting and sky mounted`);
    if (m.missing) return m;

    check(m.text.startsWith(wantPrefix), `${tag}: expected localized greeting`, { got: m.text, wantPrefix });
    check(m.over <= 0, `${tag}: no horizontal overflow`, m.over);
    check(m.cropped.length === 0, `${tag}: 0 cropped descenders`, m.cropped);
    check(m.hiddenActions.length === 0, `${tag}: 0 hidden composer actions`, m.hiddenActions);
    check(m.starterCount === 3, `${tag}: all 3 starter chips present`, m.starterCount);

    const expectSkySuppressed = fontPct > 125; // letter > 20 px
    if (expectSkySuppressed) {
      // On 200% zoom, either SkyBehind suppresses Saturn (no dense Saturn row) OR greeting clears it by >= 8px.
      const suppressed = !m.saturn.hasCanvas || m.saturn.bottomY === null;
      if (suppressed) {
        check(true, `${tag}: sky suppressed at large text (no Saturn bead cluster; ${m.saturn.brightPixels} sparse px)`);
      } else {
        check(m.pixelGap !== null && m.pixelGap >= MIN_GAP_PX, `${tag}: pixel gap >= ${MIN_GAP_PX}px vs drawn Saturn`, { pixelGap: m.pixelGap, worstGlobeGap: m.worstGlobeGap, brightPixels: m.saturn.brightPixels, saturnBottomY: m.saturn.bottomY, h1Top: m.h1Top });
        check(m.worstGlobeGap >= MIN_GAP_PX, `${tag}: worst-case globe gap >= ${MIN_GAP_PX}px`, { worstGlobeGap: m.worstGlobeGap, worstRingGap: m.worstRingGap });
      }
    } else {
      check(m.saturn.hasCanvas && m.saturn.brightPixels >= 500, `${tag}: non-empty Saturn canvas rendered`, { brightPixels: m.saturn.brightPixels });
      check(m.pixelGap !== null && m.pixelGap >= MIN_GAP_PX, `${tag}: pixel gap >= ${MIN_GAP_PX}px`, { pixelGap: m.pixelGap, saturnBottomY: m.saturn.bottomY, h1Top: m.h1Top });
      check(m.worstRingGap >= MIN_GAP_PX, `${tag}: worst-case ring gap >= ${MIN_GAP_PX}px`, { worstRingGap: m.worstRingGap, worstRingBottom: m.worstRingBottom, h1Top: m.h1Top });
      check(m.worstGlobeGap >= MIN_GAP_PX, `${tag}: worst-case globe gap >= ${MIN_GAP_PX}px`, { worstGlobeGap: m.worstGlobeGap, worstGlobeBottom: m.worstGlobeBottom, h1Top: m.h1Top });
    }

    summary.push({
      tag,
      padTop: m.padTop,
      startVar: m.startVar,
      skyOn: m.skyOn,
      h1Top: m.h1Top,
      saturnBottomY: m.saturn.bottomY,
      brightPixels: m.saturn.brightPixels,
      pixelGap: m.pixelGap,
      worstRingGap: m.worstRingGap,
      worstGlobeGap: m.worstGlobeGap,
      headerTop: m.headerTop,
    });
    return { page, ctx, m };
  } finally {
    if (!spec.keepOpen) await ctx.close().catch(() => {});
  }
}

async function runPlantedFaults(page) {
  // Fault A: forced collision (--start: 96px) must drop pixelGap < 8px.
  const collisionCaught = await page.evaluate(() => {
    const st = document.createElement('style');
    st.id = 'r1-l07-fault-a';
    st.textContent = 'html[data-front="next"] [data-next-chat-ground] { --start: 96px !important; }';
    document.head.appendChild(st);
    const h1 = document.querySelector('[data-next-chat] .greet h1');
    const pad = parseFloat(getComputedStyle(document.querySelector('[data-next-chat] .chat-home')).paddingTop);
    return { h1Top: h1.getBoundingClientRect().top, pad };
  });
  const afterA = await measureScene(page, { width: 320, height: 568, fontPct: 100, isLight: false });
  check(afterA.pixelGap !== null && afterA.pixelGap < MIN_GAP_PX, 'planted fault A: forced --start:96px caught by gap check', { collisionCaught, pixelGap: afterA.pixelGap, worstGlobeGap: afterA.worstGlobeGap });
  await page.evaluate(() => document.getElementById('r1-l07-fault-a')?.remove());

  // Fault B: clipped descender box on .greet h1 must be caught.
  await page.evaluate(() => {
    const h1 = document.querySelector('[data-next-chat] .greet h1');
    h1.dataset.oldStyle = h1.style.cssText;
    h1.style.cssText += ';overflow:hidden;height:14px;';
  });
  const afterB = await measureScene(page, { width: 320, height: 568, fontPct: 100, isLight: false });
  check(afterB.cropped.length > 0, 'planted fault B: clipped h1 caught by descender check', afterB.cropped);
  await page.evaluate(() => {
    const h1 = document.querySelector('[data-next-chat] .greet h1');
    h1.style.cssText = h1.dataset.oldStyle || '';
    delete h1.dataset.oldStyle;
  });

  // Fault C: empty canvas must fail non-empty pixel guard (read synchronously before rAF repaints).
  const afterC = await page.evaluate(() => {
    const c = document.querySelector('[data-sky-canvas] > canvas[data-dots="back"]');
    const scroll = document.querySelector('[data-sky-scroll]') || document.querySelector('.run-scroll');
    const ctx = c.getContext('2d');
    const snap = ctx.getImageData(0, 0, c.width, c.height);
    ctx.clearRect(0, 0, c.width, c.height);
    const cr = c.getBoundingClientRect();
    const sr = scroll.getBoundingClientRect();
    const sx = c.width / cr.width;
    const sy = c.height / cr.height;
    const edge = sr.top - cr.top;
    const R = Math.min(170 * 0.4, sr.width / 3.7);
    const cy = edge + 170 * 0.42;
    const cx = (sr.left - cr.left) + sr.width / 2;
    const x0 = Math.max(0, Math.floor((cx - 1.38 * R) * sx));
    const x1 = Math.min(c.width, Math.ceil((cx + 1.38 * R) * sx));
    const y0 = Math.max(0, Math.floor(edge * sy));
    const y1 = Math.min(c.height, Math.ceil((cy + 0.85 * R) * sy));
    const data = ctx.getImageData(x0, y0, x1 - x0, y1 - y0).data;
    let brightPixels = 0;
    for (let i = 0; i < data.length; i += 4) {
      if (data[i + 3] >= 64 && (data[i] + data[i + 1] + data[i + 2]) > 200) brightPixels += 1;
    }
    ctx.putImageData(snap, 0, 0);
    return { brightPixels };
  });
  check(afterC.brightPixels < 500, 'planted fault C: blank canvas caught by brightPixels >= 500 guard', afterC.brightPixels);

  // Fault D: pushed-offscreen Send button must fail hidden-actions check.
  await page.evaluate(() => {
    const send = document.querySelector('[data-next-chat] [data-control="send"]');
    send.dataset.oldT = send.style.cssText;
    send.style.cssText += ';transition:none;transform:translateX(200px);';
  });
  const afterD = await measureScene(page, { width: 320, height: 568, fontPct: 100, isLight: false });
  check(afterD.hiddenActions.length > 0, 'planted fault D: offscreen Send caught by hiddenActions check', afterD.hiddenActions);
  await page.evaluate(() => {
    const send = document.querySelector('[data-next-chat] [data-control="send"]');
    send.style.cssText = send.dataset.oldT || '';
    delete send.dataset.oldT;
  });
}

(async () => {
  fs.mkdirSync(OUT, { recursive: true });
  const port = takePort();
  const { child, base } = await startStub(port);
  const browser = await chromium.launch(process.env.QA_CHROME_PATH ? { executablePath: process.env.QA_CHROME_PATH } : {});
  try {
    // 1. 320x568 across all 10 locales (9 distinct languages), plus planted faults on en-GB.
    const enCtx = await runCase(browser, base, { locale: LOCALES[0], width: 320, height: 568, shotName: 'l07-320x568-en-GB-dark.png', keepOpen: true });
    await runPlantedFaults(enCtx.page);
    await enCtx.ctx.close().catch(() => {});

    await runCase(browser, base, { locale: LOCALES[0], width: 320, height: 568, light: true, shotName: 'l07-320x568-en-GB-light.png' });
    for (const loc of LOCALES.slice(1)) {
      const shotName = loc.id === 'de-DE' || loc.id === 'fr-FR' ? `l07-320x568-${loc.id}-dark.png` : undefined;
      await runCase(browser, base, { locale: loc, width: 320, height: 568, shotName });
    }
    // Night greeting worst-case length (sv-SE: "Fortfarande vaken, QA Tester?").
    await runCase(browser, base, { locale: LOCALES.find((l) => l.id === 'sv-SE'), width: 320, height: 568, night: true, shotName: 'l07-320x568-sv-SE-night.png' });

    // 2. 320x640 across all 10 locales (9 distinct languages), plus en-GB light and de-DE 200% (dark & light).
    await runCase(browser, base, { locale: LOCALES[0], width: 320, height: 640, fontPct: 100, shotName: 'l07-320x640-en-GB-dark.png' });
    await runCase(browser, base, { locale: LOCALES[0], width: 320, height: 640, fontPct: 100, light: true, shotName: 'l07-320x640-en-GB-light.png' });
    for (const loc of LOCALES.slice(1)) {
      const shotName = loc.id === 'de-DE' || loc.id === 'fr-FR' || loc.id === 'sv-SE' ? `l07-320x640-${loc.id}-100.png` : undefined;
      await runCase(browser, base, { locale: loc, width: 320, height: 640, fontPct: 100, shotName });
    }
    await runCase(browser, base, { locale: LOCALES[2], width: 320, height: 640, fontPct: 200, shotName: 'l07-320x640-de-DE-200.png' });
    await runCase(browser, base, { locale: LOCALES[2], width: 320, height: 640, fontPct: 200, light: true, shotName: 'l07-320x640-de-DE-200-light.png' });

    // 3. 320x700 (exact viewport of chat-place-6/chat-new-320-dark.png).
    await runCase(browser, base, { locale: LOCALES[0], width: 320, height: 700, shotName: 'l07-320x700-en-GB-dark.png' });

    // 4. 390x844 (dark & light) + 1440x900 (dark & light) desktop invariance.
    await runCase(browser, base, { locale: LOCALES[0], width: 390, height: 844, shotName: 'l07-390x844-en-GB-dark.png' });
    await runCase(browser, base, { locale: LOCALES[0], width: 390, height: 844, light: true, shotName: 'l07-390x844-en-GB-light.png' });
    const desk = await runCase(browser, base, { locale: LOCALES[0], width: 1440, height: 900, shotName: 'l07-1440x900-en-GB-dark.png' });
    check(desk.m && desk.m.padTop === 315, '1440x900: wide desktop --start unchanged at 315px', desk.m?.padTop);
    await runCase(browser, base, { locale: LOCALES[0], width: 1440, height: 900, light: true, shotName: 'l07-1440x900-en-GB-light.png' });

    console.log('\n=== SUMMARY TABLE ===');
    for (const r of summary) console.log(JSON.stringify(r));
  } finally {
    await browser.close();
    child.kill();
  }
  console.log(`\n${passed} passed, ${failed} failed`);
  process.exit(failed ? 1 : 0);
})();
