#!/usr/bin/env node
// Live Chromium QA for ONE-APP Step 4A: H46 same-origin /t3/tasks mount inside /next#/agents/our-tasks,
// strict locked-Novie zero-fetch wall, fallback toggle, honest error/Retry recovery,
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

async function clickUnlockIfNeeded(page) {
  const ready = page.locator('[data-t3-tasks-frame], [data-next-tasks], [data-t3-tasks-state]');
  const lock = page.locator('[data-novie-unlock]');
  const deadline = Date.now() + 15000;
  let clicked = false;
  while (Date.now() < deadline) {
    if (await ready.first().isVisible().catch(() => false)) return;
    if (!clicked && (await lock.count()) > 0) {
      const btn = lock.last();
      if (await btn.isVisible().catch(() => false) && await btn.isEnabled().catch(() => false)) {
        clicked = true;
        await btn.click({ timeout: 5000 }).catch(() => { clicked = false; });
      }
    }
    await page.waitForTimeout(200);
  }
  await ready.first().waitFor({ timeout: 5000 });
}

async function unlockWithPasskey(ctx, page, base) {
  const { key } = await (await fetch(`${base}/api/qa-novie-tab`, {
    method: 'POST',
    headers: { 'content-type': 'application/json' },
    body: '{}',
  })).json();
  const cdp = await ctx.newCDPSession(page);
  await cdp.send('WebAuthn.enable');
  const { authenticatorId } = await cdp.send('WebAuthn.addVirtualAuthenticator', {
    options: { protocol: 'ctap2', transport: 'internal', hasResidentKey: true, hasUserVerification: true, isUserVerified: true, automaticPresenceSimulation: true },
  });
  await cdp.send('WebAuthn.addCredential', {
    authenticatorId,
    credential: {
      credentialId: Buffer.from(key.id, 'base64url').toString('base64'),
      isResidentCredential: false,
      rpId: 'localhost',
      privateKey: key.privateKey,
      signCount: 0,
    },
  });
  await page.reload({ waitUntil: 'domcontentloaded' });
  await clickUnlockIfNeeded(page);
  await page.waitForTimeout(300);
}

async function runDesktopBridgeOn(browser, themeMode) {
  const label = `desktop-${themeMode}`;
  const { base, child } = await startStub({ QA_T3_TASKS_BRIDGE: '1' });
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

    // Strict locked-Novie zero-fetch wall BEFORE unlocking!
    let lockedStatusCalls = 0;
    page.on('request', (req) => { if (/\/api\/t3\/status(\?|$)/.test(req.url())) lockedStatusCalls += 1; });
    await page.goto(`${base}/next#/agents/our-tasks`);
    await page.waitForTimeout(700);
    check(lockedStatusCalls === 0, `${label}: locked Novie makes 0 /api/t3/status requests`, lockedStatusCalls);
    check(await page.locator('[data-t3-tasks-frame]').count() === 0, `${label}: locked Novie mounts 0 iframe`);
    if (SHOTS && themeMode === 'dark') await page.screenshot({ path: path.join(SHOTS, `${label}-locked.png`) });

    // Now unlock Novie with the stub passkey.
    await unlockWithPasskey(ctx, page, base);
    if (themeMode === 'paper') {
      await page.evaluate(() => {
        document.documentElement.dataset.theme = 'light';
        delete document.documentElement.dataset.preset;
      });
      await page.waitForTimeout(200);
    }

    const frame = page.locator('[data-t3-tasks-frame]');
    if (!check(await frame.waitFor({ timeout: 15000 }).then(() => true, () => false), `${label}: mounts /t3/tasks iframe`)) return;
    check(await frame.getAttribute('src') === '/t3/tasks?embed=noevia', `${label}: iframe src matches /t3/tasks?embed=noevia`);

    const f = page.frameLocator('[data-t3-tasks-frame]');
    await f.locator('[data-synthetic-t3="1"]').waitFor({ timeout: 10000 });
    const layout = await page.evaluate(() => {
      const iframe = document.querySelector('[data-t3-tasks-frame]');
      const host = document.querySelector('[data-t3-tasks-host]');
      const bar = document.querySelector('[data-t3-tasks-bar]');
      const rect = iframe.getBoundingClientRect();
      const acts = [...document.querySelectorAll('.nx-t3-tasks-act, .nx-t3-tasks-btn')].map((el) => Math.round(el.getBoundingClientRect().height));
      return {
        over: document.documentElement.scrollWidth - innerWidth,
        w: Math.round(rect.width),
        h: Math.round(rect.height),
        acts,
        hostShadow: host ? getComputedStyle(host).boxShadow : 'missing',
        barShadow: bar ? getComputedStyle(bar).boxShadow : 'missing',
      };
    });
    check(layout.over <= 0 && layout.w > 300 && layout.h > 250, `${label}: iframe sized cleanly with 0 horizontal overflow`, layout);
    check(layout.acts.length >= 1 && layout.acts.every((h) => h >= 44), `${label}: controls >= 44px`, layout.acts);
    if (themeMode === 'paper') {
      check(layout.hostShadow === 'none' && layout.barShadow === 'none', `${label}: zero glow/box-shadow on Paper-light`, layout);
    }
    if (SHOTS) await page.screenshot({ path: path.join(SHOTS, `${label}-tasks-iframe.png`) });

    // Toggle "Tasks as today" and switch back.
    await page.locator('[data-t3-tasks-fallback-btn]').click();
    await page.locator('[data-t3-tasks-fallback]').waitFor({ timeout: 10000 });
    await page.locator('[data-next-tasks]').waitFor({ timeout: 10000 });
    await page.waitForTimeout(250);
    check(await page.locator('[data-t3-tasks-frame]').count() === 0, `${label}: fallback hides iframe`);
    check(await page.locator('[data-t3-tasks-use-unified]').isVisible(), `${label}: Use unified tasks button visible`);
    if (SHOTS && themeMode === 'dark') await page.screenshot({ path: path.join(SHOTS, `${label}-fallback-banner.png`) });

    await page.locator('[data-t3-tasks-use-unified]').click();
    await page.locator('[data-t3-tasks-frame]').waitFor({ timeout: 10000 });
    check(await page.locator('[data-t3-tasks-frame]').count() === 1, `${label}: Use unified tasks restores iframe`);
  } finally {
    child.kill();
    await ctx?.close().catch(() => {});
  }
}

async function runMobileAndOffError(browser) {
  const { base, child } = await startStub({ QA_T3_TASKS_BRIDGE: '1' });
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

    await page.goto(`${base}/next#/agents/our-tasks`);
    await unlockWithPasskey(ctx, page, base);
    const frame = page.locator('[data-t3-tasks-frame]');
    if (check(await frame.waitFor({ timeout: 15000 }).then(() => true, () => false), 'mobile-393: mounts tasks iframe')) {
      const m = await page.evaluate(() => ({
        over: document.documentElement.scrollWidth - innerWidth,
        acts: [...document.querySelectorAll('.nx-t3-tasks-act')].map((el) => Math.round(el.getBoundingClientRect().height)),
      }));
      check(m.over <= 0, 'mobile-393: 0 horizontal overflow', m);
      check(m.acts.every((h) => h >= 44), 'mobile-393: controls >= 44px', m.acts);
      if (SHOTS) await page.screenshot({ path: path.join(SHOTS, 'mobile-393-tasks-iframe.png') });

      await page.setViewportSize({ width: 320, height: 700 });
      await page.waitForTimeout(250);
      const over320 = await page.evaluate(() => document.documentElement.scrollWidth - innerWidth);
      check(over320 <= 0, 'mobile-320: 0 horizontal overflow', over320);
      if (SHOTS) await page.screenshot({ path: path.join(SHOTS, 'mobile-320-tasks-iframe.png') });
    }
  } finally {
    child.kill();
    await ctx?.close().catch(() => {});
  }

  // OFF default & 503 error + Retry recovery.
  const off = await startStub({ QA_T3_TASKS_BRIDGE: '0' });
  let offCtx;
  try {
    offCtx = await browser.newContext({ viewport: { width: 1440, height: 900 }, colorScheme: 'dark', reducedMotion: 'reduce', locale: 'en-GB' });
    await offCtx.request.post(`${off.base}/api/auth/login/password`, { data: { username: 'qa-v2', password: 'qa-v2-password' } });
    const page = await offCtx.newPage();
    page.on('pageerror', (e) => check(false, `off: pageerror ${String(e).slice(0, 140)}`));

    await page.goto(`${off.base}/next#/agents/our-tasks`);
    await unlockWithPasskey(offCtx, page, off.base);
    await page.locator('[data-next-tasks]').waitFor({ timeout: 15000 });
    await page.waitForTimeout(300);
    check(await page.locator('[data-t3-tasks-frame]').count() === 0, 'off: native v67 Tasks intact with 0 iframe');
    if (SHOTS) await page.screenshot({ path: path.join(SHOTS, 'desktop-off-tasks.png') });

    let mode = '503';
    await offCtx.route(/\/api\/t3\/status$/, (r) => {
      if (mode === '503') return r.fulfill({ status: 503, contentType: 'application/json', body: '{"error":"paused"}' });
      return r.fulfill({ status: 200, contentType: 'application/json', body: JSON.stringify({ enabled: true, ready: true, basePath: '/t3', authMode: 'noevia-session', modes: ['code', 'chat', 'settings', 'tasks'] }) });
    });
    await page.reload({ waitUntil: 'domcontentloaded' });
    await clickUnlockIfNeeded(page);
    await page.locator('[data-t3-tasks-state="error"]').waitFor({ timeout: 15000 });
    check(await page.locator('[data-t3-tasks-retry]').isVisible(), 'error: Retry button visible');
    check(await page.locator('[data-t3-tasks-fallback-btn]').isVisible(), 'error: Tasks as today button visible');
    if (SHOTS) await page.screenshot({ path: path.join(SHOTS, 'desktop-error.png') });

    mode = 'ready';
    await page.locator('[data-t3-tasks-retry]').click();
    await page.locator('[data-t3-tasks-frame]').waitFor({ timeout: 10000 });
    check(await page.locator('[data-t3-tasks-frame]').getAttribute('src') === '/t3/tasks?embed=noevia', 'error: Retry recovers iframe');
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
  console.log(`${failed ? 'FAIL' : 'PASS'}: v2-one-app-tasks-mount ${passed} passed, ${failed} failed`);
  process.exit(failed ? 1 : 0);
})();
