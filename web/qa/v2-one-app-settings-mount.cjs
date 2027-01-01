#!/usr/bin/env node
// Live Chromium QA for ONE-APP Step 3: H40 same-origin /t3/settings mount inside /next Settings,
// strict Noevia-exclusive zero-fetch wall, fallback toggle, honest error/Retry recovery,
// Paper-light 0 glow, >= 44px touch targets, and 0 horizontal overflow at 320px/393px/1440px.
'use strict';
const fs = require('node:fs');
const path = require('node:path');
const { spawn } = require('node:child_process');
const { takePort } = require('./ports.cjs');

const DIST = path.resolve(process.env.QA_DIST || path.join(__dirname, '..', 'dist'));
const SHOTS = process.env.QA_SHOTS ? path.resolve(process.env.QA_SHOTS) : '';
const { chromium } = require(process.env.PLAYWRIGHT_MODULE || 'playwright-core');

let passed = 0;
let failed = 0;
const check = (ok, what, seen) => {
  if (ok) passed += 1;
  else failed += 1;
  console.log(`${ok ? 'PASS' : 'FAIL'}: ${what}${ok || seen === undefined ? '' : ` ${JSON.stringify(seen)}`}`);
  return ok;
};

async function startStub(extraEnv) {
  const port = takePort();
  const base = `http://localhost:${port}`;
  const child = spawn(process.execPath, [path.join(__dirname, 'v2-stub-server.cjs'), String(port)], {
    env: {
      ...process.env,
      QA_DIST: DIST,
      AGENTS_BACKEND: '1',
      QA_AGENT_STATES: '1',
      QA_NOVIE_TAB: '1',
      QA_NEXT: '1',
      QA_TRY_NEW: '1',
      QA_CODE: '1',
      ...extraEnv,
    },
    stdio: 'ignore',
  });
  for (let i = 0; i < 100; i += 1) {
    try {
      if ((await fetch(`${base}/api/ready`)).status < 500) break;
    } catch {
      // Waiting for stub startup.
    }
    await new Promise((r) => setTimeout(r, 100));
  }
  return { base, child };
}

async function runDesktopBridgeOn(browser, themeMode) {
  const label = `desktop-${themeMode}`;
  const { base, child } = await startStub({ QA_T3_SETTINGS_BRIDGE: '1' });
  let ctx;
  try {
    ctx = await browser.newContext({
      viewport: { width: 1440, height: 900 },
      colorScheme: themeMode === 'paper' ? 'light' : 'dark',
      reducedMotion: 'reduce',
      locale: 'en-GB',
    });
    await ctx.request.post(`${base}/api/auth/login/password`, { data: { username: 'qa-v2', password: 'qa-v2-password' } });
    const page = await ctx.newPage();
    page.on('pageerror', (e) => check(false, `${label}: pageerror ${String(e).slice(0, 140)}`));
    if (themeMode === 'paper') {
      await page.addInitScript(() => {
        try {
          localStorage.setItem('noevia.v2.theme', JSON.stringify('light'));
          localStorage.setItem('noevia.v2.appearanceNext', JSON.stringify({ preset: 'burgundy', trueBlack: false, ambient: 'off', glass: 'off' }));
        } catch {
          // Ignore storage error.
        }
      });
    }

    await page.goto(`${base}/next#/settings/providers`);
    if (themeMode === 'paper') {
      await page.waitForSelector('[data-settings-page]', { timeout: 15000 });
      await page.evaluate(() => {
        document.documentElement.dataset.theme = 'light';
        delete document.documentElement.dataset.preset;
      });
    }
    const frame = page.locator('[data-t3-settings-frame]');
    if (!check(await frame.waitFor({ timeout: 15000 }).then(() => true, () => false), `${label}: mounts providers iframe`)) return;
    check(await frame.getAttribute('src') === '/t3/settings?embed=noevia&section=providers', `${label}: providers src matches`);

    const f = page.frameLocator('[data-t3-settings-frame]');
    await f.locator('[data-synthetic-t3="1"]').waitFor({ timeout: 10000 });
    const layout = await page.evaluate(() => {
      const iframe = document.querySelector('[data-t3-settings-frame]');
      const host = document.querySelector('[data-t3-settings-host]');
      const rect = iframe.getBoundingClientRect();
      const acts = [...document.querySelectorAll('.nx-t3-settings-act, .nx-t3-settings-btn')].map((el) => Math.round(el.getBoundingClientRect().height));
      const hostShadow = host ? getComputedStyle(host).boxShadow : 'missing';
      const barShadow = document.querySelector('[data-t3-settings-bar]') ? getComputedStyle(document.querySelector('[data-t3-settings-bar]')).boxShadow : 'missing';
      return {
        over: document.documentElement.scrollWidth - innerWidth,
        w: Math.round(rect.width),
        h: Math.round(rect.height),
        acts,
        hostShadow,
        barShadow,
      };
    });
    check(layout.over <= 0 && layout.w > 300 && layout.h > 250, `${label}: iframe sized cleanly with 0 horizontal overflow`, layout);
    check(layout.acts.length >= 1 && layout.acts.every((h) => h >= 44), `${label}: controls >= 44px`, layout.acts);
    if (themeMode === 'paper') {
      check(layout.hostShadow === 'none' && layout.barShadow === 'none', `${label}: zero glow/box-shadow on Paper-light`, layout);
    }
    if (SHOTS) await page.screenshot({ path: path.join(SHOTS, `${label}-providers.png`) });

    // Schedules route mounts schedules section.
    await page.evaluate(() => { window.location.hash = '#/settings/schedules'; });
    await page.waitForFunction(() => document.querySelector('[data-t3-settings-frame]')?.getAttribute('src') === '/t3/settings?embed=noevia&section=schedules', null, { timeout: 10000 });
    check(true, `${label}: #/settings/schedules mounts section=schedules`);
    if (SHOTS) await page.screenshot({ path: path.join(SHOTS, `${label}-schedules.png`) });

    // Models & Notices aliases.
    await page.evaluate(() => { window.location.hash = '#/settings/models'; });
    await page.waitForFunction(() => document.querySelector('[data-t3-settings-frame]')?.getAttribute('src') === '/t3/settings?embed=noevia&section=models', null, { timeout: 10000 });
    check(true, `${label}: #/settings/models mounts section=models`);

    await page.evaluate(() => { window.location.hash = '#/settings/notices'; });
    await page.waitForFunction(() => document.querySelector('[data-t3-settings-frame]')?.getAttribute('src') === '/t3/settings?embed=noevia&section=notices', null, { timeout: 10000 });
    check(true, `${label}: #/settings/notices mounts section=notices`);

    // Toggle "Settings as today" and switch back.
    await page.locator('[data-t3-settings-fallback-btn]').click();
    await page.locator('[data-t3-settings-fallback]').waitFor({ timeout: 10000 });
    await page.waitForFunction(() => !document.querySelector('[data-lazy-loading]'), null, { timeout: 10000 }).catch(() => {});
    await page.waitForTimeout(200);
    check(await page.locator('[data-t3-settings-frame]').count() === 0, `${label}: fallback hides iframe`);
    check(await page.locator('[data-t3-settings-use-unified]').isVisible(), `${label}: Use unified settings button visible`);
    if (SHOTS && themeMode === 'dark') await page.screenshot({ path: path.join(SHOTS, `${label}-fallback-banner.png`) });

    await page.locator('[data-t3-settings-use-unified]').click();
    await page.locator('[data-t3-settings-frame]').waitFor({ timeout: 10000 });
    check(await page.locator('[data-t3-settings-frame]').count() === 1, `${label}: Use unified settings restores iframe`);

    // Zero /api/t3/status calls on Noevia-exclusive panes.
    for (const [name, hash] of [['privacy', '#/settings/privacy'], ['appearance', '#/settings/appearance'], ['about', '#/settings/about'], ['account', '#/settings/account']]) {
      const p = await ctx.newPage();
      let calls = 0;
      p.on('request', (req) => { if (/\/api\/t3\/status(\?|$)/.test(req.url())) calls += 1; });
      await p.goto(`${base}/next${hash}`);
      await p.locator('[data-settings-page]').waitFor({ timeout: 15000 });
      await p.waitForTimeout(400);
      check(calls === 0, `${label}: ${name} makes 0 /api/t3/status calls`, calls);
      check(await p.locator('[data-t3-settings-frame]').count() === 0, `${label}: ${name} mounts 0 iframe`);
      await p.close().catch(() => {});
    }
  } finally {
    child.kill();
    await ctx?.close().catch(() => {});
  }
}

async function runMobileAndOffError(browser) {
  const { base, child } = await startStub({ QA_T3_SETTINGS_BRIDGE: '1' });
  let ctx;
  try {
    ctx = await browser.newContext({
      viewport: { width: 393, height: 852 },
      isMobile: true,
      hasTouch: true,
      deviceScaleFactor: 2,
      colorScheme: 'dark',
      reducedMotion: 'reduce',
      locale: 'en-GB',
    });
    await ctx.request.post(`${base}/api/auth/login/password`, { data: { username: 'qa-v2', password: 'qa-v2-password' } });
    const page = await ctx.newPage();
    page.on('pageerror', (e) => check(false, `mobile-393: pageerror ${String(e).slice(0, 140)}`));

    await page.goto(`${base}/next#/settings/accounts-ai#providers`);
    const frame = page.locator('[data-t3-settings-frame]');
    if (check(await frame.waitFor({ timeout: 15000 }).then(() => true, () => false), 'mobile-393: mounts providers iframe')) {
      const m = await page.evaluate(() => ({
        over: document.documentElement.scrollWidth - innerWidth,
        acts: [...document.querySelectorAll('.nx-t3-settings-act')].map((el) => Math.round(el.getBoundingClientRect().height)),
      }));
      check(m.over <= 0, 'mobile-393: 0 horizontal overflow', m);
      check(m.acts.every((h) => h >= 44), 'mobile-393: controls >= 44px', m.acts);
      if (SHOTS) await page.screenshot({ path: path.join(SHOTS, 'mobile-393-providers.png') });

      await page.setViewportSize({ width: 320, height: 700 });
      await page.waitForTimeout(250);
      const over320 = await page.evaluate(() => document.documentElement.scrollWidth - innerWidth);
      check(over320 <= 0, 'mobile-320: 0 horizontal overflow', over320);
    }
  } finally {
    child.kill();
    await ctx?.close().catch(() => {});
  }

  // OFF default & 503 error + Retry recovery.
  const off = await startStub({ QA_T3_SETTINGS_BRIDGE: '0' });
  let offCtx;
  try {
    offCtx = await browser.newContext({ viewport: { width: 1440, height: 900 }, colorScheme: 'dark', reducedMotion: 'reduce', locale: 'en-GB' });
    await offCtx.request.post(`${off.base}/api/auth/login/password`, { data: { username: 'qa-v2', password: 'qa-v2-password' } });
    const page = await offCtx.newPage();
    page.on('pageerror', (e) => check(false, `off: pageerror ${String(e).slice(0, 140)}`));

    await page.goto(`${off.base}/next#/settings/providers`);
    await page.locator('[data-settings-modal] [data-providers-models]').waitFor({ timeout: 15000 });
    await page.waitForTimeout(300);
    check(await page.locator('[data-t3-settings-frame]').count() === 0, 'off: native Providers intact with 0 iframe');
    if (SHOTS) await page.screenshot({ path: path.join(SHOTS, 'desktop-off-providers.png') });

    let mode = '503';
    await offCtx.route(/\/api\/t3\/status$/, (r) => {
      if (mode === '503') return r.fulfill({ status: 503, contentType: 'application/json', body: '{"error":"paused"}' });
      return r.fulfill({ status: 200, contentType: 'application/json', body: JSON.stringify({ enabled: true, ready: true, basePath: '/t3', authMode: 'noevia-session', modes: ['code', 'chat', 'settings'] }) });
    });
    await page.reload();
    await page.locator('[data-t3-settings-state="error"]').waitFor({ timeout: 10000 });
    check(await page.locator('[data-t3-settings-retry]').isVisible(), 'error: Retry button visible');
    check(await page.locator('[data-t3-settings-fallback-btn]').isVisible(), 'error: Settings as today button visible');
    if (SHOTS) await page.screenshot({ path: path.join(SHOTS, 'desktop-error.png') });

    mode = 'ready';
    await page.locator('[data-t3-settings-retry]').click();
    await page.locator('[data-t3-settings-frame]').waitFor({ timeout: 10000 });
    check(await page.locator('[data-t3-settings-frame]').getAttribute('src') === '/t3/settings?embed=noevia&section=providers', 'error: Retry recovers iframe');
  } finally {
    off.child.kill();
    await offCtx?.close().catch(() => {});
  }
}

(async () => {
  if (SHOTS) fs.mkdirSync(SHOTS, { recursive: true });
  const browser = await chromium.launch(process.env.QA_CHROME_PATH ? { executablePath: process.env.QA_CHROME_PATH } : {});
  try {
    await runDesktopBridgeOn(browser, 'dark');
    await runDesktopBridgeOn(browser, 'paper');
    await runMobileAndOffError(browser);
  } finally {
    await browser.close();
  }
  console.log(`${failed ? 'FAIL' : 'PASS'}: v2-one-app-settings-mount ${passed} passed, ${failed} failed`);
  process.exit(failed ? 1 : 0);
})();
