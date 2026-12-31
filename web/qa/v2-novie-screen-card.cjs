#!/usr/bin/env node
// Browser suite for her view-only screen card and memory percent (`hub/lanes/novie/SCREEN-CARD.md`).
// Uses the stub server's made-up door and drawn picture only; never touches anything real or any VNC port.
'use strict';
const path = require('node:path');
const fs = require('node:fs');
const zlib = require('node:zlib');
const { spawn } = require('node:child_process');
const { takePort } = require('./ports.cjs');

const DIST = path.resolve(process.env.QA_DIST || path.join(__dirname, '..', 'dist'));
const SHOT_DIR = process.env.QA_SHOT_DIR ? path.resolve(process.env.QA_SHOT_DIR) : '';
if (SHOT_DIR) fs.mkdirSync(SHOT_DIR, { recursive: true });
const { chromium } = require(process.env.PLAYWRIGHT_MODULE || 'playwright-core');
let passed = 0, failed = 0;
const check = (ok, what, seen) => { if (ok) passed += 1; else failed += 1; console.log(`${ok ? 'PASS' : 'FAIL'} ${what}${ok || seen === undefined ? '' : ` ${JSON.stringify(seen)}`}`); };

function parseCssRgb(str) {
  const m = /^rgba?\(\s*([\d.]+)[,\s]+([\d.]+)[,\s]+([\d.]+)(?:[,\s/]+([\d.]+))?\s*\)$/.exec(str || '');
  if (!m) return null;
  return { r: Number(m[1]), g: Number(m[2]), b: Number(m[3]), a: m[4] === undefined ? 1 : Number(m[4]) };
}
function relLum({ r, g, b }) {
  const f = (c) => { const v = c / 255; return v <= 0.03928 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4; };
  return 0.2126 * f(r) + 0.7152 * f(g) + 0.0722 * f(b);
}
function contrastRatio(c1, c2) {
  const l1 = relLum(c1), l2 = relLum(c2);
  return (Math.max(l1, l2) + 0.05) / (Math.min(l1, l2) + 0.05);
}
function decodePngCenterRgb(buf) {
  let off = 8, width = 0, height = 0, bitDepth = 0, colorType = 0;
  const idats = [];
  while (off + 8 <= buf.length) {
    const len = buf.readUInt32BE(off);
    const type = buf.toString('ascii', off + 4, off + 8);
    const data = buf.subarray(off + 8, off + 8 + len);
    off += 12 + len;
    if (type === 'IHDR') {
      width = data.readUInt32BE(0);
      height = data.readUInt32BE(4);
      bitDepth = data[8];
      colorType = data[9];
    } else if (type === 'IDAT') idats.push(data);
    else if (type === 'IEND') break;
  }
  const bpp = colorType === 6 ? 4 : colorType === 2 ? 3 : 0;
  if (bitDepth !== 8 || !bpp || !width || !height) throw new Error(`unsupported PNG format depth=${bitDepth} type=${colorType}`);
  const raw = zlib.inflateSync(Buffer.concat(idats));
  const stride = width * bpp;
  const pixels = Buffer.alloc(height * stride);
  const paeth = (a, b, c) => {
    const p = a + b - c;
    const pa = Math.abs(p - a), pb = Math.abs(p - b), pc = Math.abs(p - c);
    return pa <= pb && pa <= pc ? a : pb <= pc ? b : c;
  };
  for (let y = 0; y < height; y += 1) {
    const f = raw[y * (stride + 1)];
    const src = raw.subarray(y * (stride + 1) + 1, (y + 1) * (stride + 1));
    const dst = pixels.subarray(y * stride, (y + 1) * stride);
    const prev = y > 0 ? pixels.subarray((y - 1) * stride, y * stride) : null;
    for (let x = 0; x < stride; x += 1) {
      const a = x >= bpp ? dst[x - bpp] : 0;
      const b = prev ? prev[x] : 0;
      const c = prev && x >= bpp ? prev[x - bpp] : 0;
      const v = src[x];
      dst[x] = (f === 0 ? v : f === 1 ? v + a : f === 2 ? v + b : f === 3 ? v + ((a + b) >> 1) : v + paeth(a, b, c)) & 255;
    }
  }
  const cy = Math.floor(height / 2);
  const cx = Math.floor(width / 2);
  const idx = cy * stride + cx * bpp;
  return { r: pixels[idx], g: pixels[idx + 1], b: pixels[idx + 2], a: 1 };
}

async function stub() {
  const port = takePort();
  const child = spawn(process.execPath, [path.join(__dirname, 'v2-stub-server.cjs'), String(port)], {
    env: { ...process.env, QA_DIST: DIST, AGENTS_BACKEND: '1', QA_AGENT_STATES: '1', QA_WORKSPACES: 'novies-place', QA_NOVIE_TAB: '1', QA_TRY_NEW: '1', QA_NEXT: '1' },
    stdio: 'ignore',
  });
  const base = `http://localhost:${port}`;
  for (let i = 0; i < 100; i += 1) {
    try { if ((await fetch(`${base}/api/ready`)).status < 500) return { child, base }; } catch { /* wait */ }
    await new Promise((r) => setTimeout(r, 100));
  }
  throw new Error('stub server did not start');
}
const door = async (base, set) => (await fetch(`${base}/api/qa-novie-tab`, { method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify({ set }) })).json();

async function signIn(page) {
  await page.locator('.slim-menu, textarea, input[autocomplete^="username"], [data-novie-tab], button:has-text("Use a password instead")').first().waitFor({ timeout: 30000 });
  if (await page.locator('.slim-menu, textarea, [data-novie-tab]').count()) return;
  const use = page.getByRole('button', { name: 'Use a password instead' });
  if (await use.count()) await use.click();
  await page.locator('input[autocomplete^="username"]').fill('qa-v2');
  await page.locator('input[autocomplete="current-password"]').fill('qa-v2-password');
  await page.locator('button[type=submit]').click();
  await page.waitForTimeout(800);
  const later = page.getByRole('button', { name: 'Set up later' });
  if (await later.count()) await later.click();
}

async function addPasskey(ctx, page, base) {
  const { key } = await door(base);
  const cdp = await ctx.newCDPSession(page);
  await cdp.send('WebAuthn.enable');
  const { authenticatorId } = await cdp.send('WebAuthn.addVirtualAuthenticator', {
    options: { protocol: 'ctap2', transport: 'internal', hasResidentKey: true, hasUserVerification: true, isUserVerified: true, automaticPresenceSimulation: true },
  });
  await cdp.send('WebAuthn.addCredential', {
    authenticatorId,
    credential: { credentialId: Buffer.from(key.id, 'base64url').toString('base64'), isResidentCredential: false, rpId: 'localhost', privateKey: key.privateKey, signCount: 0 },
  });
}

async function unlockIfLocked(page) {
  const btn = page.locator('[data-novie-unlock]');
  if (await btn.count()) {
    await btn.first().click();
    await page.locator('[data-novie-tab="open"]').waitFor({ timeout: 15000 });
  }
}

async function runSize(browser, cfg) {
  const { child, base } = await stub();
  const ctx = await browser.newContext({
    viewport: { width: cfg.width, height: cfg.height },
    colorScheme: cfg.scheme,
    reducedMotion: cfg.reduced ? 'reduce' : 'no-preference',
    isMobile: !!cfg.phone,
    hasTouch: !!cfg.phone,
  });
  const errors = [];
  const external = [];
  try {
    const page = await ctx.newPage();
    page.on('console', (m) => { if (m.type() === 'error' && !/^Failed to load resource|^Failed when connecting: Connection closed \(code: 400\d\)/.test(m.text())) errors.push(m.text()); });
    page.on('request', (r) => {
      if (/^https?:/.test(r.url()) && !/^https?:\/\/(localhost|127\.0\.0\.1)(:|\/|$)/.test(r.url())) external.push(r.url());
    });
    if (cfg.locale) await ctx.addInitScript((loc) => { try { localStorage.setItem('noevia.v2.locale', loc); } catch {} }, cfg.locale);
    await ctx.addInitScript((scheme) => {
      try { localStorage.setItem('noevia.v2.themeNext', JSON.stringify(scheme === 'light' ? 'light' : 'dark')); } catch {}
    }, cfg.scheme);
    await addPasskey(ctx, page, base);
    await page.goto(`${base}/ui-next.html#/agents`, { waitUntil: 'domcontentloaded' });
    await signIn(page);
    if (cfg.fontScale) {
      await page.evaluate((s) => { document.documentElement.style.fontSize = `${s * 100}%`; }, cfg.fontScale);
      await page.waitForTimeout(150);
    }

    // Verify theme actually matches cfg.scheme on /next (catches wrong localStorage key).
    const activeTheme = await page.evaluate(() => document.documentElement.dataset.theme);
    check(activeTheme === cfg.scheme, `${cfg.name}: active theme matches ${cfg.scheme}`, { activeTheme });

    // 0. Ensure genuinely locked (virtual WebAuthn can auto-unlock on sign-in), then verify neither card nor "Live" stands
    // on the page even if door has screenCard: true.
    await page.locator('[data-novie-unlock], [data-novie-box]').first().waitFor({ timeout: 15000 });
    if (await page.locator('[data-novie-box]').count()) {
      await page.evaluate(() => fetch('/api/novie-tab/unlock', {
        method: 'POST',
        headers: { 'content-type': 'application/json' },
        body: JSON.stringify({ step: 'lock' }),
      }));
      await page.evaluate(() => document.dispatchEvent(new Event('visibilitychange')));
      await page.locator('[data-novie-unlock]').waitFor({ timeout: 15000 });
    }
    await door(base, { screenCard: true });
    await page.evaluate(() => document.dispatchEvent(new Event('visibilitychange')));
    await page.waitForTimeout(400);
    const lockedCount = await page.locator('[data-novie-screen-card], [data-novie-screen-card-open]').count();
    check(lockedCount === 0, `${cfg.name}: card and Live absent while locked`, { lockedCount });
    await door(base, { screenCard: null });
    await unlockIfLocked(page);
    await page.locator('[data-novie-box]').waitFor({ timeout: 15000 });

    // 1. Default: neither card nor memory percent shown.
    check(await page.locator('[data-novie-screen-card]').count() === 0, `${cfg.name}: card absent by default`);

    // 2. Door puts screen card up -> card appears with canvas and frosted strip ("Her screen · Live · Open"), no Take Over / paused / reason.
    await door(base, { screenCard: true });
    await page.evaluate(() => document.dispatchEvent(new Event('visibilitychange')));
    await page.locator('[data-novie-screen-card][data-ready] canvas').waitFor({ timeout: 15000 });
    await page.waitForTimeout(300);
    const cardText = await page.locator('[data-novie-screen-card]').innerText();
    check(!/take over|paused|keyboard|paste/i.test(cardText), `${cfg.name}: card has no takeover or paused words`, cardText);
    const openLink = page.locator('[data-novie-screen-card-open]');
    check(await openLink.count() === 1, `${cfg.name}: frosted strip Open link present`);
    check(/live|direkte|en direct|en vivo|ao vivo/i.test(await openLink.innerText()), `${cfg.name}: Live shown only while picture answers`);
    check(await openLink.getAttribute('href') === '#/workspace/novie-computer', `${cfg.name}: Open link targets Her screen`);
    const metrics = await page.evaluate(() => {
      const card = document.querySelector('[data-novie-screen-card]');
      const frame = card?.querySelector('.nsc-frame');
      const csCard = card ? getComputedStyle(card) : null;
      const fr = frame ? frame.getBoundingClientRect() : null;
      return {
        frameH: fr ? fr.height : 0,
        marginTop: csCard ? parseFloat(csCard.marginTop) : -1,
        marginBottom: csCard ? parseFloat(csCard.marginBottom) : -1,
        radius: csCard ? parseFloat(csCard.borderTopLeftRadius) : -1,
      };
    });
    const expectedH = Math.min(210, Math.max(118, cfg.height * 0.19));
    check(Math.abs(metrics.frameH - expectedH) <= 2, `${cfg.name}: card frame height matches v62 clamp(118px,19dvh,210px)`, { got: metrics.frameH, expectedH });
    check(metrics.marginTop === 4 && metrics.marginBottom === 16, `${cfg.name}: card margin is 4px 0 16px`, metrics);
    check(metrics.radius === 20, `${cfg.name}: card radius is 20px`, metrics);
    const cardOverflow = await page.evaluate(() => document.documentElement.scrollWidth - document.documentElement.clientWidth);
    check(cardOverflow <= 1, `${cfg.name}: no horizontal overflow with card`, { cardOverflow });
    if (SHOT_DIR && cfg.shot) await page.screenshot({ path: path.join(SHOT_DIR, `${cfg.shot}-shown.png`), fullPage: false });

    // Automated WCAG AA contrast check over a pure #ffffff frame (real Chromium backdrop-filter sample).
    if (cfg.checkContrast) {
      const colors = await page.evaluate(() => {
        const cap = document.querySelector('[data-novie-screen-card-open]');
        const frame = document.querySelector('[data-novie-screen-card] .nsc-frame');
        const label = cap?.querySelector('strong');
        const smalls = cap?.querySelectorAll('small') || [];
        const white = document.createElement('div');
        white.dataset.qaWhiteFrame = '1';
        white.style.cssText = 'position:absolute;inset:0;background:#ffffff;z-index:0;';
        frame.appendChild(white);
        const prevCapZ = cap.style.zIndex;
        cap.style.zIndex = '2';
        const out = {
          herScreen: label ? getComputedStyle(label).color : null,
          live: smalls[0] ? getComputedStyle(smalls[0]).color : null,
          open: smalls[1] ? getComputedStyle(smalls[1]).color : null,
        };
        const prev = [];
        for (const el of cap.querySelectorAll('strong, small')) {
          prev.push([el, el.style.visibility]);
          el.style.visibility = 'hidden';
        }
        window.__qaRestoreCapText = () => {
          for (const [el, v] of prev) el.style.visibility = v;
          cap.style.zIndex = prevCapZ;
          white.remove();
        };
        return out;
      });
      await page.waitForTimeout(100);
      const capPng = await page.locator('[data-novie-screen-card-open]').screenshot({ type: 'png' });
      const bg = decodePngCenterRgb(capPng);
      await page.evaluate(() => window.__qaRestoreCapText?.());
      const bgHex = `#${[bg.r, bg.g, bg.b].map((v) => v.toString(16).padStart(2, '0')).join('')}`;
      for (const [role, fgStr] of Object.entries(colors)) {
        const fg = parseCssRgb(fgStr);
        const ratio = fg ? contrastRatio(fg, bg) : 0;
        console.log(`CONTRAST ${cfg.name} ${role}: fg=${fgStr} over #fff->${bgHex} = ${ratio.toFixed(2)}:1`);
        check(ratio >= 4.5, `${cfg.name}: WCAG AA (>=4.5:1) for ${role} over #ffffff`, { fgStr, bgHex, ratio: Number(ratio.toFixed(2)) });
      }
    }

    // 3. Door takes card back -> card, canvas, frosted strip, and any still are completely gone.
    await door(base, { screenCard: null });
    await page.locator('[data-novie-screen-card]').waitFor({ state: 'detached', timeout: 8000 });
    check(await page.locator('[data-novie-screen-card] canvas, [data-novie-screen-card-open], [data-still]').count() === 0, `${cfg.name}: no canvas, strip, or still after card goes`);
    // Let NovieTab observe screenShown: false so NovieScreenCard resets closedForShow before 3b.
    await page.evaluate(() => document.dispatchEvent(new Event('visibilitychange')));
    await page.waitForTimeout(250);
    if (SHOT_DIR && cfg.shot) {
      await page.screenshot({ path: path.join(SHOT_DIR, `${cfg.shot}-gone.png`), fullPage: false });
    }

    // 3b. Card and "Live" vanish completely when she locks while card is shown.
    await door(base, { screenCard: true });
    await page.evaluate(() => document.dispatchEvent(new Event('visibilitychange')));
    await page.locator('[data-novie-screen-card][data-ready] canvas').waitFor({ timeout: 15000 });
    await page.evaluate(() => fetch('/api/novie-tab/unlock', {
      method: 'POST',
      headers: { 'content-type': 'application/json' },
      body: JSON.stringify({ step: 'lock' }),
    }));
    await page.evaluate(() => document.dispatchEvent(new Event('visibilitychange')));
    await page.locator('[data-novie-screen-card]').waitFor({ state: 'detached', timeout: 8000 });
    check(await page.locator('[data-novie-screen-card], [data-novie-screen-card-open]').count() === 0, `${cfg.name}: card and Live removed on lock`);
    await page.locator('[data-novie-unlock]').waitFor({ timeout: 10000 });
    await door(base, { screenCard: null });
    await unlockIfLocked(page);

    // 4. Her place: memory_percent absent draws nothing; present draws meter; German 200% fits.
    await page.goto(`${base}/ui-next.html#/workspace/novies-place`, { waitUntil: 'domcontentloaded' });
    await page.locator('.nx-place-head').waitFor({ timeout: 10000 });
    check(await page.locator('[data-next-memory-percent]').count() === 0, `${cfg.name}: memory percent absent when door omits it`);

    await door(base, { memoryPercent: 42 });
    await page.evaluate(() => document.dispatchEvent(new Event('visibilitychange')));
    try {
      await page.locator('[data-next-memory-percent="42"]').waitFor({ timeout: 10000 });
    } catch (e) {
      const diag = await page.evaluate(() => ({
        hash: location.hash,
        hasMem: document.querySelectorAll('[data-next-memory-percent]').length,
        memVal: document.querySelector('[data-next-memory-percent]')?.getAttribute('data-next-memory-percent'),
        text: document.body.innerText.slice(0, 200),
      }));
      console.log('DIAG', JSON.stringify(diag));
      throw e;
    }
    check(await page.locator('[data-memory-value]').innerText() === '42%', `${cfg.name}: memory percent displays 42%`);
    const overflow = await page.evaluate(() => document.documentElement.scrollWidth - document.documentElement.clientWidth);
    check(overflow <= 1, `${cfg.name}: no horizontal overflow on Her place`, { overflow });

    if (cfg.fontScale) {
      await page.evaluate((s) => { document.documentElement.style.fontSize = `${s * 100}%`; }, cfg.fontScale);
      await page.waitForTimeout(200);
      const ov2 = await page.evaluate(() => document.documentElement.scrollWidth - document.documentElement.clientWidth);
      check(ov2 <= 1, `${cfg.name}: no horizontal overflow at ${cfg.fontScale * 100}% font`, { ov2 });
    }

    // 5. Door drops memory_percent -> gone immediately on refresh.
    await door(base, { memoryPercent: null });
    await page.evaluate(() => document.dispatchEvent(new Event('visibilitychange')));
    await page.locator('[data-next-memory-percent]').waitFor({ state: 'detached', timeout: 10000 });
    check(await page.locator('[data-next-memory-percent]').count() === 0, `${cfg.name}: memory percent removed when absent`);

    check(errors.length === 0, `${cfg.name}: no console errors`, errors);
    check(external.length === 0, `${cfg.name}: no external requests`, external);
  } finally {
    await ctx.close();
    child.kill('SIGTERM');
  }
}

(async () => {
  const browser = await chromium.launch({ headless: true, executablePath: process.env.QA_CHROME_PATH || undefined });
  try {
    await runSize(browser, { name: 'desktop-1440-dark', width: 1440, height: 900, scheme: 'dark', reduced: false, shot: 'screen-card-1440-dark', checkContrast: true });
    await runSize(browser, { name: 'desktop-1440-light', width: 1440, height: 900, scheme: 'light', reduced: false, shot: 'screen-card-1440-light', checkContrast: true });
    await runSize(browser, { name: 'phone-390-dark', width: 390, height: 844, scheme: 'dark', phone: true, reduced: false, shot: 'screen-card-390-dark' });
    await runSize(browser, { name: 'phone-390-light', width: 390, height: 844, scheme: 'light', phone: true, reduced: true, shot: 'screen-card-390-light' });
    await runSize(browser, { name: 'phone-320-dark', width: 320, height: 568, scheme: 'dark', phone: true, reduced: false, shot: 'screen-card-320-dark' });
    await runSize(browser, { name: 'phone-320-de-200', width: 320, height: 568, scheme: 'light', phone: true, reduced: true, locale: 'de-DE', fontScale: 2, shot: 'screen-card-320-de-200' });
  } finally {
    await browser.close();
  }
  console.log(`\n${passed} passed, ${failed} failed`);
  process.exit(failed ? 1 : 0);
})();
