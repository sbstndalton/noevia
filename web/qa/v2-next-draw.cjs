#!/usr/bin/env node
// Part B browser QA: Settings > Appearance "Who draws" (Off, Tiny model only — no "Novie herself"),
// local on-device photo conversion (zero network upload), and /next dot drawing fallback on 404.
// Sizes: 320-de-200, 390-en, 390-light, 1440-en.
'use strict';
const fs = require('node:fs');
const http = require('node:http');
const os = require('node:os');
const path = require('node:path');
const { spawn } = require('node:child_process');
const { takePort } = require('./ports.cjs');
const { LEMON } = require('../../rs/contracts/novie-door/made-up-door.cjs');

const ROOT = path.resolve(__dirname, '..');
const DIST = path.resolve(process.env.QA_DIST || path.join(ROOT, 'dist'));
const OUT = path.resolve(process.env.QA_SHOTS || path.join(ROOT, 'qa-out', 'v2-next-draw'));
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

    if (name === '390-en') {
      const door = async () => (await fetch(`${base}/api/qa-novie-tab`, { method: 'POST', headers: { 'content-type': 'application/json' }, body: '{}' })).json();
      const cdp = await ctx.newCDPSession(page);
      const { key } = await door();
      await cdp.send('WebAuthn.enable');
      const { authenticatorId } = await cdp.send('WebAuthn.addVirtualAuthenticator', { options: { protocol: 'ctap2', transport: 'internal', hasResidentKey: true, hasUserVerification: true, isUserVerified: true, automaticPresenceSimulation: true } });
      await cdp.send('WebAuthn.addCredential', { authenticatorId, credential: { credentialId: Buffer.from(key.id, 'base64url').toString('base64'), isResidentCredential: false, rpId: 'localhost', privateKey: key.privateKey, signCount: 0 } });
      await page.goto(`${base}/ui-next.html#/agents`);
      const unlock = page.locator('[data-novie-unlock]'), box = page.locator('[data-novie-box]');
      await unlock.or(box).first().waitFor({ timeout: 15000 });
      if (await unlock.count()) await unlock.first().click({ timeout: 4000 }).catch(() => {});
      await box.waitFor({ timeout: 15000 });
      await page.evaluate(() => { location.hash = '#/settings/appearance'; });
    } else {
      await page.goto(`${base}/ui-next.html#/settings/appearance`);
    }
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
      await page.locator('[data-novie-box]').waitFor({ timeout: 10000 });
      await wait(700);
      await shot('talk-photo');
      check(await page.locator('[data-novie-box]').count() === 1, '390-en: talk-photo captured while unlocked');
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
  const cacheDir = path.join(os.tmpdir(), `noevia-qa-draw-bench-${process.pid}`);
  const viteMod = await import('vite');
  const vite = await viteMod.createServer({
    configFile: false,
    root: ROOT,
    cacheDir,
    server: { middlewareMode: true, hmr: false, ws: false, watch: null },
    optimizeDeps: { noDiscovery: true, include: [] },
    appType: 'custom',
  });
  const srv = http.createServer((req, res) => {
    if (req.url === '/') {
      res.writeHead(200, { 'content-type': 'text/html; charset=utf-8' });
      res.end('<!doctype html><html><body></body></html>');
      return;
    }
    vite.middlewares(req, res, () => { res.writeHead(404); res.end('not found'); });
  });
  const port = takePort();
  await new Promise((resolve) => srv.listen(port, '127.0.0.1', resolve));
  const ctx = await browser.newContext({ viewport: { width: 390, height: 844 }, deviceScaleFactor: 2 });
  try {
    const page = await ctx.newPage();
    page.on('pageerror', (e) => { if (!/WebSocket closed without opened/i.test(String(e.message))) check(false, `bench pageerror: ${e.message}`); });
    await page.goto(`http://127.0.0.1:${port}/`, { waitUntil: 'domcontentloaded' });
    const cdp = await ctx.newCDPSession(page);
    await cdp.send('Emulation.setCPUThrottlingRate', { rate: 4 });
    // REVIEW-782 #5b: measure the real 24-block computeBlocksData + pictureFromBlocksData + move() at 4x CPU slowdown.
    const res = await page.evaluate(async () => {
      const mod = await import('/src/v2/lib/dots/draw-scene.ts');
      const parts = Array.from({ length: 24 }, (_, i) => {
        const s = i % 4 === 0 ? 'ball' : i % 4 === 1 ? 'box' : i % 4 === 2 ? 'tube' : 'ring';
        const x = (i % 6) - 2.5;
        const y = Math.floor(i / 6) - 1.5;
        if (s === 'tube') return { s, from: [x, y - 0.8, 0], to: [x + 0.6, y + 0.8, 0.5], r: [0.6, 0.4] };
        if (s === 'ring') return { s, at: [x, y, 0], r: [0.9, 0.25], face: 'front' };
        return { s, at: [x, y, 0], size: [1.1, 1.2, 1.0] };
      });
      const raw = { name: 'bench-24', turn: 'spin', parts };
      const t0 = performance.now();
      const data = mod.computeBlocksData(raw);
      const createMs = performance.now() - t0;
      if (!data) return { ok: false, createMs: Math.round(createMs), maxMoveMs: -1, points: 0 };
      const pic = mod.pictureFromBlocksData(data);
      const o = { u: 0, v: 0, a: 0, s: 0 };
      const frameTimes = [];
      for (let f = 0; f < 65; f += 1) {
        const tf = performance.now();
        if (pic.move) {
          for (let i = 0; i < data.pl.length; i += 1) pic.move(i, f * 0.05, o);
        }
        const dt = performance.now() - tf;
        if (f >= 5) frameTimes.push(dt);
      }
      frameTimes.sort((a, b) => a - b);
      const medianMoveMs = Math.round(frameTimes[Math.floor(frameTimes.length / 2)] * 100) / 100;
      const maxMoveMs = Math.round(frameTimes[frameTimes.length - 1] * 100) / 100;
      return { ok: true, createMs: Math.round(createMs), medianMoveMs, maxMoveMs, frames: frameTimes.length, points: data.pl.length };
    });
    console.log(`BENCH 4x-cpu real-24-blocks: create=${res.createMs}ms medianMove=${res.medianMoveMs}ms maxMove=${res.maxMoveMs}ms frames=${res.frames} points=${res.points}`);
    check(res.ok && res.points > 0, '4x CPU real 24-block picture computed', res);
    check(res.medianMoveMs < 8 && res.maxMoveMs < 25, '4x CPU real 24-block move median < 8ms and max < 25ms', res);
  } finally {
    await ctx.close().catch(() => {});
    await new Promise((resolve) => srv.close(resolve));
    await vite.close();
    try { fs.rmSync(cacheDir, { recursive: true, force: true }); } catch { /* ignore */ }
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
