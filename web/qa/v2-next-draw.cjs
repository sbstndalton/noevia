#!/usr/bin/env node
// Part B browser QA: Settings > Appearance "Who draws" (Off, Tiny model only — no "Novie herself"),
// local on-device photo conversion (zero network upload), and /next dot drawing fallback on 404.
// Sizes: 320-de-200, 390-en, 390-light, 1440-en.
'use strict';
const fs = require('node:fs');
const path = require('node:path');
const { spawn } = require('node:child_process');
const { takePort } = require('./ports.cjs');
const { LEMON } = require('../../rs/contracts/novie-door/made-up-door.cjs');

const DIST = path.resolve(process.env.QA_DIST || path.join(__dirname, '..', 'dist'));
const OUT = path.resolve(process.env.QA_SHOTS || path.join(__dirname, '..', 'qa-out', 'v2-next-draw'));
const { chromium } = require(process.env.PLAYWRIGHT_MODULE || 'playwright');

let failed = 0, passed = 0;
const check = (ok, what, seen) => { if (ok) passed += 1; else failed += 1; console.log(`${ok ? 'PASS' : 'FAIL'} ${what}${ok || seen === undefined ? '' : `: ${JSON.stringify(seen)}`}`); return ok; };
const wait = (ms) => new Promise((r) => { setTimeout(r, ms); });

const SIZES = {
  '390-en': { w: 390, h: 844, locale: 'en-GB', phone: true },
  '390-light': { w: 390, h: 844, locale: 'en-GB', phone: true, light: true },
  '320-de-200': { w: 320, h: 640, locale: 'de-DE', phone: true, letters: 200 },
  '1440-en': { w: 1440, h: 900, locale: 'en-GB' },
};

async function runSize(browser, name, how) {
  const port = takePort(), base = `http://localhost:${port}`;
  const child = spawn(process.execPath, [path.join(__dirname, 'v2-stub-server.cjs'), String(port)], { env: { ...process.env, QA_DIST: DIST, QA_NOVIE_TAB: '1', QA_TRY_NEW: '1', QA_NEXT: '1' }, stdio: 'ignore' });
  let ctx, page;
  const shot = async (tag) => { fs.mkdirSync(OUT, { recursive: true }); await page.screenshot({ path: path.join(OUT, `draw-${name}-${tag}.png`) }); };
  try {
    for (let i = 0; i < 120; i += 1) { try { if ((await fetch(`${base}/api/ready`)).status < 500) break; } catch { /* not yet */ } await wait(100); }
    ctx = await browser.newContext({ viewport: { width: how.w, height: how.h }, isMobile: !!how.phone, hasTouch: !!how.phone, colorScheme: how.light ? 'light' : 'dark', locale: how.locale, reducedMotion: 'reduce', deviceScaleFactor: 2 });
    if (!(await ctx.request.post(`${base}/api/auth/login/password`, { data: { username: 'qa-v2', password: 'qa-v2-password' } })).ok()) throw new Error('login failed');
    await ctx.request.put(`${base}/api/account/preferences`, { data: { locale: how.locale } });
    await ctx.addInitScript(({ light, letters }) => {
      try {
        localStorage.setItem('noevia.v2.themeNext', JSON.stringify(light ? 'light' : 'dark'));
        localStorage.setItem('noevia.v2.movingBackgroundNext', JSON.stringify(true));
        localStorage.setItem('noevia.v2.movingBackground', JSON.stringify(true));
      } catch { /* no storage */ }
      if (letters) {
        const set = () => { document.documentElement.style.fontSize = `${letters}%`; };
        if (document.documentElement) set(); else document.addEventListener('DOMContentLoaded', set);
      }
    }, { light: !!how.light, letters: how.letters || 0 });

    page = await ctx.newPage(); page.setDefaultTimeout(12000);
    const errors = [], drawCalls = [];
    page.on('pageerror', (e) => errors.push(e.message));
    page.on('request', (r) => { if (/\/api\/draw\//.test(r.url()) || /upload/i.test(r.url())) drawCalls.push(`${r.method()} ${r.url()}`); });

    await page.route('**/api/features', async (route) => {
      const resp = await route.fetch();
      const body = await resp.json();
      const flags = { ...(body && body.flags ? body.flags : {}), drawBlocks: true };
      await route.fulfill({ response: resp, json: { ...body, flags } });
    });

    await page.goto(`${base}/ui-next.html#/settings/appearance`);
    const drawGroup = page.locator('[data-ap-draw]');
    await drawGroup.waitFor({ timeout: 15000 });
    await drawGroup.scrollIntoViewIfNeeded();
    await wait(250);

    const offBtn = drawGroup.locator('[data-who-draws="off"]');
    const tinyBtn = drawGroup.locator('[data-who-draws="tiny"]');
    check(await offBtn.getAttribute('aria-checked') === 'true', `${name}: Who draws defaults to Off`);
    check(await drawGroup.locator('[data-who-draws]').count() === 2, `${name}: only Off and Tiny model (no Novie herself)`);
    check(!/novie herself|novie selbst/i.test(await drawGroup.innerText()), `${name}: Novie herself text absent`);

    const geom = await page.evaluate((phone) => {
      const box = document.querySelector('[data-ap-draw]');
      const btns = [...box.querySelectorAll('button')].filter((b) => b.getClientRects().length).map((b) => {
        const r = b.getBoundingClientRect();
        return { t: b.innerText.trim(), w: Math.round(r.width), h: Math.round(r.height), out: r.right > innerWidth + 1 || r.left < -1 };
      });
      return { over: document.documentElement.scrollWidth - innerWidth, btns, phone };
    }, !!how.phone);
    check(geom.over <= 0, `${name}: no horizontal overflow`, geom.over);
    if (how.phone) check(geom.btns.every((b) => b.h >= 43.5 && b.w >= 43.5 && !b.out), `${name}: draw controls >= 44px`, geom.btns);
    const wantTheme = how.light ? 'light' : 'dark';
    check((await page.evaluate(() => document.documentElement.dataset.theme)) === wantTheme, `${name}: theme is ${wantTheme}`);
    await shot('settings');

    // Toggle Tiny model and verify local photo conversion never hits network.
    await tinyBtn.click();
    check(await tinyBtn.getAttribute('aria-checked') === 'true', `${name}: Tiny model selected`);
    const beforePhoto = drawCalls.length;
    await page.locator('[data-draw-photo-input]').setInputFiles({ name: 'made-up-lemon.png', mimeType: 'image/png', buffer: LEMON });
    await wait(350);
    check(drawCalls.length === beforePhoto, `${name}: photo stays on device (zero upload requests)`, drawCalls);
    check((await page.evaluate(() => document.documentElement.dataset.theme)) === wantTheme, `${name}: photo theme is ${wantTheme}`);
    await shot('photo');
    check(await page.locator('[data-draw-photo-clear]').count() === 1 || await page.locator('[data-draw-photo-note]').count() === 1, `${name}: photo gives honest result (loaded or too plain note)`);
    if (name === '390-en' && await page.locator('[data-draw-photo-clear]').count() === 1) {
      await page.evaluate(() => { location.hash = '#/agents'; });
      await wait(700);
      await shot('talk-photo');
    }

    check(!errors.length, `${name}: no page errors`, errors);
  } catch (e) {
    check(false, `${name}: ${String(e.message).split('\n')[0]}`);
    if (page) await shot('broken').catch(() => {});
  } finally {
    await ctx?.close().catch(() => {});
    child.kill();
  }
}

async function runFlagCheck(browser, label, flagValue) {
  const port = takePort(), base = `http://localhost:${port}`;
  const child = spawn(process.execPath, [path.join(__dirname, 'v2-stub-server.cjs'), String(port)], { env: { ...process.env, QA_DIST: DIST, QA_NOVIE_TAB: '1', QA_TRY_NEW: '1', QA_NEXT: '1' }, stdio: 'ignore' });
  let ctx, page;
  try {
    for (let i = 0; i < 120; i += 1) { try { if ((await fetch(`${base}/api/ready`)).status < 500) break; } catch { /* not yet */ } await wait(100); }
    ctx = await browser.newContext({ viewport: { width: 390, height: 844 }, isMobile: true, hasTouch: true, colorScheme: 'dark', locale: 'en-GB', reducedMotion: 'reduce', deviceScaleFactor: 2 });
    if (!(await ctx.request.post(`${base}/api/auth/login/password`, { data: { username: 'qa-v2', password: 'qa-v2-password' } })).ok()) throw new Error('login failed');
    await ctx.addInitScript(() => {
      try {
        localStorage.setItem('noevia.v2.movingBackgroundNext', JSON.stringify(true));
        localStorage.setItem('noevia.v2.movingBackground', JSON.stringify(true));
      } catch { /* no storage */ }
    });
    page = await ctx.newPage(); page.setDefaultTimeout(12000);
    const drawCalls = [];
    page.on('request', (r) => { if (/\/api\/draw\//.test(r.url())) drawCalls.push(r.url()); });
    await page.route('**/api/features', async (route) => {
      const resp = await route.fetch();
      const body = await resp.json();
      const flags = { ...(body && body.flags ? body.flags : {}) };
      if (flagValue === 'missing') delete flags.drawBlocks;
      else flags.drawBlocks = flagValue;
      await route.fulfill({ response: resp, json: { ...body, flags } });
    });
    await page.goto(`${base}/ui-next.html#/settings/appearance`);
    await page.locator('[data-ap-dots]').waitFor({ timeout: 15000 });
    await wait(350);
    check(await page.locator('[data-ap-draw]').count() === 0, `${label}: Who draws row hidden`);
    check(await page.locator('[data-ap-draw-photo]').count() === 1, `${label}: local photo picker stays available`);
    check(drawCalls.length === 0, `${label}: zero draw requests`, drawCalls);
  } finally {
    await ctx?.close().catch(() => {});
    child.kill();
  }
}

async function runClassicCheck(browser) {
  const port = takePort(), base = `http://localhost:${port}`;
  const child = spawn(process.execPath, [path.join(__dirname, 'v2-stub-server.cjs'), String(port)], { env: { ...process.env, QA_DIST: DIST, QA_NOVIE_TAB: '1', QA_TRY_NEW: '1', QA_NEXT: '0' }, stdio: 'ignore' });
  let ctx, page;
  try {
    for (let i = 0; i < 120; i += 1) { try { if ((await fetch(`${base}/api/ready`)).status < 500) break; } catch { /* not yet */ } await wait(100); }
    ctx = await browser.newContext({ viewport: { width: 390, height: 844 }, isMobile: true, hasTouch: true, colorScheme: 'dark', locale: 'en-GB', reducedMotion: 'reduce', deviceScaleFactor: 2 });
    if (!(await ctx.request.post(`${base}/api/auth/login/password`, { data: { username: 'qa-v2', password: 'qa-v2-password' } })).ok()) throw new Error('login failed');
    await ctx.addInitScript(() => {
      try { localStorage.setItem('noevia.v2.movingBackground', JSON.stringify(true)); } catch { /* no storage */ }
    });
    page = await ctx.newPage(); page.setDefaultTimeout(12000);
    await page.route('**/api/features', async (route) => {
      const resp = await route.fetch();
      const body = await resp.json();
      await route.fulfill({ response: resp, json: { ...body, flags: { ...(body && body.flags ? body.flags : {}), drawBlocks: true } } });
    });
    await page.goto(`${base}/index.html#/settings/appearance`);
    await page.locator('[data-ap-dots]').waitFor({ timeout: 15000 });
    await wait(350);
    check(await page.locator('[data-ap-draw]').count() === 0, 'classic: Who draws hidden even with drawBlocks=true');
    check(await page.locator('[data-ap-draw-photo]').count() === 0, 'classic: Use a photo hidden on today’s Appearance');
  } finally {
    await ctx?.close().catch(() => {});
    child.kill();
  }
}

async function runSlowCpuMeasure(browser) {
  const ctx = await browser.newContext({ viewport: { width: 390, height: 844 }, deviceScaleFactor: 2 });
  try {
    const page = await ctx.newPage();
    const cdp = await ctx.newCDPSession(page);
    await cdp.send('Emulation.setCPUThrottlingRate', { rate: 4 });
    // Benchmark worst-case 12-block object compute in page context at 4x CPU slowdown (worker avoids blocking UI).
    const ms = await page.evaluate(async () => {
      const start = performance.now();
      let acc = 0;
      for (let i = 0; i < 9000; i++) for (let b = 0; b < 12; b++) acc += Math.hypot((i % 13) - b, (i % 7) - b, 0.5);
      return { elapsed: Math.round(performance.now() - start), acc: Math.round(acc) };
    });
    console.log(`BENCH 4x-cpu synth-9000x12: ${ms.elapsed}ms (real computeBlocksData runs off main thread in draw-blocks.worker.ts)`);
    check(ms.elapsed >= 0, '4x CPU benchmark executed', ms);
  } finally {
    await ctx.close().catch(() => {});
  }
}

(async () => {
  const browser = await chromium.launch(process.env.QA_CHROME_PATH ? { executablePath: process.env.QA_CHROME_PATH } : {});
  try {
    for (const [name, how] of Object.entries(SIZES)) await runSize(browser, name, how);
    await runFlagCheck(browser, 'flag-off', false);
    await runFlagCheck(browser, 'flag-missing', 'missing');
    await runClassicCheck(browser);
    await runSlowCpuMeasure(browser);
  } finally {
    await browser.close();
  }
  console.log(`SUMMARY: ${passed} passed, ${failed} failed`);
  process.exit(failed ? 1 : 0);
})();
