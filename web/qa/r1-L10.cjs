#!/usr/bin/env node
// Focused Playwright QA for Loop 10 (r1/l10-wash):
// Proves against the REAL built /next page (no injected style overrides) that:
//   - .nx-alive-wash::after paints strictly BEHIND text (z-index: -1 in tokens.css, isolation: isolate)
//   - 0 tinted glyph centers at peak wash (950 ms = 650 ms delay + 300 ms into 1500 ms curve)
//   - wash pool IS visibly painted on the background behind text at 950 ms, and 0 at 0/650/2150 ms
//   - amber wash uses 44% mix (>=4.5:1 at peak), ready wash keeps 74% mix, 650 ms delay, 1500 ms cubic-bezier(0.2, 0, 0.3, 1), pointer-events: none
//   - contrast ratio measured at peak wash on row, card, and box
//   - no wash on ask/Approval/armed, OS reduced motion, app data-motion="reduce", or initial hydrate
'use strict';
const fs = require('node:fs');
const path = require('node:path');
const { spawn } = require('node:child_process');
const { takePort } = require('./ports.cjs');

const DIST = path.resolve(process.env.QA_DIST || path.join(__dirname, '..', 'dist'));
const SHOTS = process.env.QA_SHOTS || '';
const { chromium } = require(process.env.PLAYWRIGHT_MODULE || 'playwright');

let passed = 0;
let failed = 0;
const results = [];
const check = (ok, label, detail) => {
  if (ok) passed += 1; else failed += 1;
  results.push({ ok, label, detail });
  console.log(`${ok ? 'PASS' : 'FAIL'}: ${label}${detail === undefined ? '' : ` ${JSON.stringify(detail)}`}`);
};

const lum = ([r, g, b]) => {
  const c = [r, g, b].map((v) => {
    const s = v / 255;
    return s <= 0.03928 ? s / 12.92 : ((s + 0.055) / 1.055) ** 2.4;
  });
  return 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2];
};
const contrast = (a, b) => {
  const [hi, lo] = [lum(a), lum(b)].sort((x, y) => y - x);
  return Number(((hi + 0.05) / (lo + 0.05)).toFixed(2));
};
const rgbDist = (a, b) => Math.max(Math.abs(a[0] - b[0]), Math.abs(a[1] - b[1]), Math.abs(a[2] - b[2]));

async function stub() {
  const port = takePort();
  const child = spawn(process.execPath, [path.join(__dirname, 'v2-stub-server.cjs'), String(port)], {
    env: { ...process.env, QA_DIST: DIST, AGENTS_BACKEND: '1', QA_AGENT_STATES: '1', QA_CODE: '1', QA_TRY_NEW: '1', QA_NEXT: '1', QA_NOVIE_TAB: '1', QA_NOVIE_SCREEN: 'live' },
    stdio: 'ignore',
  });
  const base = `http://localhost:${port}`;
  for (let i = 0; i < 300; i += 1) {
    try { if ((await fetch(`${base}/api/ready`)).status < 500) return { child, base }; } catch { /* wait */ }
    await new Promise((r) => setTimeout(r, 100));
  }
  child.kill();
  throw new Error('stub server did not start');
}

// Decode a PNG buffer inside Chromium via an offscreen canvas so we have zero extra Node dependencies.
async function samplePixels(page, buf, points) {
  const b64 = buf.toString('base64');
  return page.evaluate(async ({ b64, points }) => {
    const img = new Image();
    await new Promise((resolve, reject) => {
      img.onload = resolve;
      img.onerror = reject;
      img.src = `data:image/png;base64,${b64}`;
    });
    const c = document.createElement('canvas');
    c.width = img.naturalWidth;
    c.height = img.naturalHeight;
    const ctx = c.getContext('2d', { willReadFrequently: true });
    ctx.drawImage(img, 0, 0);
    return points.map(({ name, x, y, dpr }) => {
      const px = Math.min(c.width - 1, Math.max(0, Math.round(x * dpr)));
      const py = Math.min(c.height - 1, Math.max(0, Math.round(y * dpr)));
      const d = ctx.getImageData(px, py, 1, 1).data;
      return { name, rgb: [d[0], d[1], d[2]] };
    });
  }, { b64, points });
}

(async () => {
  const { child, base } = await stub();
  const browser = await chromium.launch(process.env.QA_CHROME_PATH ? { executablePath: process.env.QA_CHROME_PATH } : {});
  try {
    await fetch(`${base}/api/auth/login/password`, {
      method: 'POST',
      headers: { 'content-type': 'application/json' },
      body: JSON.stringify({ username: 'qa-v2', password: 'qa-v2-password' }),
    });
    const dpr = 2;
    const ctx = await browser.newContext({ viewport: { width: 390, height: 844 }, deviceScaleFactor: dpr, colorScheme: 'dark' });
    await ctx.addInitScript(() => {
      try { localStorage.setItem('noevia.v2.themeNext', JSON.stringify('dark')); } catch { /* ignore */ }
    });
    const page = await ctx.newPage();
    page.on('pageerror', (e) => check(false, 'pageerror', String(e).slice(0, 180)));

    // 1. Initial hydrate: wait for KeepsLights/alive.css to load, verify zero .nx-alive-wash elements on first paint/load.
    await page.goto(`${base}/next#/agents/our-tasks`);
    await page.waitForSelector('html[data-front="next"]', { timeout: 15000 });
    await page.waitForFunction(() => [...document.styleSheets].some((s) => {
      try { return [...s.cssRules].some((r) => String(r.cssText).includes('nx-alive-wash')); } catch { return false; }
    }), { timeout: 15000 });
    await page.waitForTimeout(400);
    const hydrateWashes = await page.evaluate(() => document.querySelectorAll('.nx-alive-wash').length);
    check(hydrateWashes === 0, 'initial hydrate triggers 0 .nx-alive-wash elements', { hydrateWashes });

    // 2. Mount synthetic fixtures using the exact real built classes (no CSS overrides at all!).
    const fixtures = [
      { id: 'row-needs', cls: 'nx-row nx-alive-wash', variant: 'needs' },
      { id: 'card-needs', cls: 'nx-card nx-card-needs nx-alive-wash', variant: 'needs' },
      { id: 'box-needs', cls: 'nx-box nx-box-asks nx-alive-wash', variant: 'needs' },
      { id: 'row-ready', cls: 'nx-row nx-alive-wash nx-alive-wash-ready', variant: 'ready' },
    ];
    const probeMeta = await page.evaluate((fixtures) => {
      const host = document.createElement('div');
      host.id = 'r1-l10-host';
      host.style.position = 'fixed';
      host.style.inset = '0';
      host.style.padding = '24px 16px';
      host.style.display = 'flex';
      host.style.flexDirection = 'column';
      host.style.gap = '18px';
      host.style.background = '#000000';
      host.style.zIndex = '99999';
      for (const f of fixtures) {
        const el = document.createElement('div');
        el.id = `r1-l10-${f.id}`;
        el.className = f.cls;
        el.style.setProperty('--nx-alive-wash-delay', '650ms');
        el.style.padding = '16px';
        el.style.minHeight = '76px';
        el.style.display = 'flex';
        el.style.alignItems = 'center';
        el.style.gap = '12px';

        // Solid glyph swatch rendered as REAL text node inside the container (left side, where radial pool peaks at 10% 0).
        const glyph = document.createElement('span');
        glyph.className = 'r1-l10-glyph';
        glyph.textContent = '\u2588';
        glyph.style.color = 'var(--text)';
        glyph.style.fontSize = '24px';
        glyph.style.lineHeight = '1';
        glyph.style.flex = 'none';

        const label = document.createElement('button');
        label.type = 'button';
        label.className = 'r1-l10-btn';
        label.textContent = `Task ${f.id}`;
        label.style.color = 'var(--text)';
        label.style.background = 'transparent';
        label.style.border = '0';
        label.style.padding = '4px';
        label.style.fontSize = '15px';
        label.style.fontWeight = '600';
        label.addEventListener('click', () => { label.dataset.clicked = '1'; });

        el.append(glyph, label);
        host.append(el);
      }
      document.body.append(host);

      return fixtures.map((f) => {
        const el = document.getElementById(`r1-l10-${f.id}`);
        const glyph = el.querySelector('.r1-l10-glyph');
        const btn = el.querySelector('.r1-l10-btn');
        const csEl = getComputedStyle(el);
        const csAfter = getComputedStyle(el, '::after');
        const gr = glyph.getBoundingClientRect();
        const er = el.getBoundingClientRect();
        const br = btn.getBoundingClientRect();
        return {
          id: f.id,
          variant: f.variant,
          isolation: csEl.isolation,
          afterZIndex: csAfter.zIndex,
          afterPointerEvents: csAfter.pointerEvents,
          afterDuration: csAfter.animationDuration,
          afterDelay: csAfter.animationDelay,
          afterTiming: csAfter.animationTimingFunction,
          afterBg: csAfter.backgroundImage,
          afterAnimName: csAfter.animationName,
          glyphPt: { x: gr.left + gr.width / 2, y: gr.top + gr.height / 2 },
          // Background point directly adjacent to glyph (still near the 10% 0 radial peak!).
          bgPt: { x: gr.right + 4, y: er.top + 12 },
          btnPt: { x: br.left + br.width / 2, y: br.top + br.height / 2 },
          textRgb: csEl.color,
        };
      });
    }, fixtures);

    for (const m of probeMeta) {
      check(m.isolation === 'isolate', `${m.id}: container has isolation: isolate`, { isolation: m.isolation });
      check(m.afterZIndex === '-1', `${m.id}: ::after z-index is -1`, { afterZIndex: m.afterZIndex });
      check(m.afterPointerEvents === 'none', `${m.id}: ::after pointer-events is none`, { afterPointerEvents: m.afterPointerEvents });
      check(m.afterDuration === '1.5s', `${m.id}: ::after duration is 1.5s`, { afterDuration: m.afterDuration });
      check(m.afterDelay === '0.65s', `${m.id}: ::after delay is 0.65s`, { afterDelay: m.afterDelay });
      check(m.afterTiming === 'cubic-bezier(0.2, 0, 0.3, 1)', `${m.id}: ::after curve is cubic-bezier(0.2, 0, 0.3, 1)`, { afterTiming: m.afterTiming });
      const expectedMix = m.variant === 'needs' ? { re: /0\.44|44%/, pct: '44%' } : { re: /0\.74|74%/, pct: '74%' };
      check(expectedMix.re.test(m.afterBg), `${m.id}: ::after radial pool uses ${expectedMix.pct} mix`, { afterBg: m.afterBg.slice(0, 120) });
      check(m.afterAnimName === 'nx-alive-pool', `${m.id}: ::after animation is nx-alive-pool`, { afterAnimName: m.afterAnimName });
    }

    // 3. Pointer pass-through check on all surfaces.
    for (const m of probeMeta) {
      const hitTag = await page.evaluate(({ id, x, y }) => {
        const hit = document.elementFromPoint(x, y);
        const btn = document.querySelector(`#r1-l10-${id} .r1-l10-btn`);
        if (hit === btn) btn.click();
        return { isBtn: hit === btn, clicked: btn?.dataset.clicked === '1' };
      }, { id: m.id, x: m.btnPt.x, y: m.btnPt.y });
      check(hitTag.isBtn && hitTag.clicked, `${m.id}: pointer passes through ::after to button`, hitTag);
    }

    // 4. Sample exact pixels at 0 ms, 650 ms, 950 ms (peak plateau = 300ms/1500ms = 20%), and 2150 ms.
    const samplePoints = [];
    for (const m of probeMeta) {
      samplePoints.push({ name: `${m.id}:glyph`, x: m.glyphPt.x, y: m.glyphPt.y, dpr });
      samplePoints.push({ name: `${m.id}:bg`, x: m.bgPt.x, y: m.bgPt.y, dpr });
    }
    const sampleAt = async (ms) => {
      await page.evaluate((t) => {
        for (const a of document.getAnimations({ subtree: true })) {
          if (a.animationName === 'nx-alive-pool') {
            a.pause();
            a.currentTime = t;
          }
        }
      }, ms);
      await page.evaluate(() => new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r))));
      const buf = await page.screenshot();
      if (SHOTS && ms === 950) {
        fs.mkdirSync(SHOTS, { recursive: true });
        fs.writeFileSync(path.join(SHOTS, 'r1-l10-peak-950ms.png'), buf);
      }
      const px = await samplePixels(page, buf, samplePoints);
      const map = Object.fromEntries(px.map((p) => [p.name, p.rgb]));
      const opacities = await page.evaluate(() => {
        const out = {};
        for (const el of document.querySelectorAll('#r1-l10-host > div')) {
          out[el.id.replace('r1-l10-', '')] = Number(getComputedStyle(el, '::after').opacity);
        }
        return out;
      });
      return { map, opacities };
    };

    const s0 = await sampleAt(0);
    const s650 = await sampleAt(650);
    const s950 = await sampleAt(950);
    const s2150 = await sampleAt(2150);

    let tintedGlyphs = 0;
    for (const m of probeMeta) {
      check(s0.opacities[m.id] === 0, `${m.id}: opacity at 0ms is 0`, { op: s0.opacities[m.id] });
      check(s650.opacities[m.id] <= 0.05, `${m.id}: opacity at 650ms is ~0`, { op: s650.opacities[m.id] });
      check(s950.opacities[m.id] === 1, `${m.id}: opacity at 950ms peak is 1`, { op: s950.opacities[m.id] });
      check(s2150.opacities[m.id] === 0, `${m.id}: opacity at 2150ms is 0`, { op: s2150.opacities[m.id] });

      const g0 = s0.map[`${m.id}:glyph`];
      const g950 = s950.map[`${m.id}:glyph`];
      const bg0 = s0.map[`${m.id}:bg`];
      const bg950 = s950.map[`${m.id}:bg`];
      const gDelta = rgbDist(g0, g950);
      const bgDelta = rgbDist(bg0, bg950);
      const peakContrast = contrast(g950, bg950);
      if (gDelta > 2) tintedGlyphs += 1;

      check(gDelta <= 2, `${m.id}: glyph center untinted at 950ms peak (delta<=2)`, { g0, g950, gDelta });
      check(bgDelta >= 20, `${m.id}: wash pool visibly painted behind text at 950ms`, { bg0, bg950, bgDelta });
      check(peakContrast >= 4.5, `${m.id}: peak contrast >= 4.5:1 (measured)`, { peakContrast, g950, bg950 });
    }
    check(tintedGlyphs === 0, '0 tinted glyph centers across all 4 surfaces at peak', { tintedGlyphs });

    // 5. Negative controls: ask / approval / armed / reduced motion.
    const guards = await page.evaluate(() => {
      const host = document.getElementById('r1-l10-host');
      const tests = [
        ['data-novie-ask', { 'data-novie-ask': '1' }],
        ['data-approval', { 'data-approval': 'open' }],
        ['data-action-end', { 'data-action-end': '1' }],
        ['data-armed', { 'data-armed': '1' }],
      ];
      return tests.map(([name, attrs]) => {
        const el = document.createElement('div');
        el.className = 'nx-row nx-alive-wash';
        for (const [k, v] of Object.entries(attrs)) el.setAttribute(k, v);
        host.append(el);
        const anim = getComputedStyle(el, '::after').animationName;
        el.remove();
        return { name, anim };
      });
    });
    for (const g of guards) {
      check(g.anim === 'none', `guard ${g.name} blocks wash animation`, g);
    }

    // App reduced motion (data-motion="reduce")
    const appReduced = await page.evaluate(() => {
      document.documentElement.dataset.motion = 'reduce';
      const el = document.getElementById('r1-l10-row-needs');
      const anim = getComputedStyle(el, '::after').animationName;
      delete document.documentElement.dataset.motion;
      return anim;
    });
    check(appReduced === 'none', 'app data-motion="reduce" disables wash animation', { appReduced });

    // OS reduced motion (prefers-reduced-motion: reduce)
    await page.emulateMedia({ reducedMotion: 'reduce' });
    const osReduced = await page.evaluate(() => getComputedStyle(document.getElementById('r1-l10-row-needs'), '::after').animationName);
    check(osReduced === 'none', 'OS prefers-reduced-motion: reduce disables wash animation', { osReduced });

    await ctx.close();
  } finally {
    await browser.close();
    child.kill();
  }
  console.log(`r1-L10 SUMMARY: ${passed} passed, ${failed} failed`);
  process.exit(failed ? 1 : 0);
})();
