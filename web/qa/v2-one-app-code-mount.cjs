#!/usr/bin/env node
// Live Chromium QA for Step 1B: H40 same-origin /t3/* T3 Code mount, back-to-task round-trip,
// cross-origin postMessage rejection, and honest fallback + Retry when bridge is OFF or failing.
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

async function runBridgeOn(browser, label, phone) {
  const { base, child } = await startStub({ QA_T3_BRIDGE: '1' });
  let ctx;
  try {
    ctx = await browser.newContext({
      viewport: phone ? { width: 390, height: 844 } : { width: 1440, height: 900 },
      isMobile: phone,
      hasTouch: phone,
      deviceScaleFactor: phone ? 2 : 1,
      colorScheme: 'dark',
      reducedMotion: 'reduce',
      locale: 'en-GB',
    });
    await ctx.request.post(`${base}/api/auth/login/password`, { data: { username: 'qa-v2', password: 'qa-v2-password' } });
    const page = await ctx.newPage();
    page.on('pageerror', (e) => check(false, `${label}: pageerror ${String(e).slice(0, 140)}`));

    await page.goto(`${base}/next#/agents/more/code`);
    const frame = page.locator('[data-t3-code-frame]');
    if (!check(await frame.waitFor({ timeout: 15000 }).then(() => true, () => false), `${label}: mounts T3 iframe`, { url: page.url(), text: await page.evaluate(() => document.body.innerText.slice(0, 200)) })) return;
    const src = await frame.getAttribute('src');
    check(src === '/t3/?embed=noevia', `${label}: default iframe src is /t3/?embed=noevia`, src);

    const f = page.frameLocator('[data-t3-code-frame]');
    await f.locator('[data-synthetic-t3="1"]').waitFor({ timeout: 10000 });
    const shownUrl = await f.locator('#t3-url').textContent();
    check(shownUrl === '/t3/?embed=noevia', `${label}: synthetic T3 loaded with embed query`, shownUrl);

    const layout = await page.evaluate(() => {
      const iframe = document.querySelector('[data-t3-code-frame]');
      const rect = iframe.getBoundingClientRect();
      const acts = [...document.querySelectorAll('.nx-t3-act')].map((el) => Math.round(el.getBoundingClientRect().height));
      return {
        over: document.documentElement.scrollWidth - innerWidth,
        w: Math.round(rect.width),
        h: Math.round(rect.height),
        acts,
      };
    });
    check(layout.over <= 0 && layout.w > 200 && layout.h > 200, `${label}: full-bleed iframe without horizontal overflow`, layout);
    check(layout.acts.every((h) => h >= 43.5), `${label}: utility controls meet tap target`, layout.acts);
    check(await page.locator('[data-next-code-today]').count() === 0, `${label}: 0 Code as today buttons in live T3 host bar`);
    if (SHOTS) await page.screenshot({ path: path.join(SHOTS, `${label}-ready.png`) });

    // Cross-origin postMessage MUST be ignored.
    await page.evaluate(() => {
      window.dispatchEvent(new MessageEvent('message', {
        origin: 'https://evil.example',
        data: { type: 'noevia:back-to-task', taskId: 'evil-task' },
      }));
    });
    await page.waitForTimeout(200);
    const hashAfterEvil = await page.evaluate(() => location.hash);
    check(hashAfterEvil === '#/agents/more/code', `${label}: cross-origin postMessage ignored`, hashAfterEvil);

    // Deep link + same-origin Back to task round-trip from inside iframe.
    await page.evaluate(() => { location.hash = '#/agents/more/code/thr-qa?fromTask=task-qa-9'; });
    await page.waitForFunction(() => document.querySelector('[data-t3-code-frame]')?.getAttribute('src') === '/t3/threads/thr-qa?embed=noevia&fromTask=task-qa-9', { timeout: 10000 });
    await f.locator('[data-t3-stub-back]').waitFor({ timeout: 10000 });
    await f.locator('[data-t3-stub-back]').click();
    await page.waitForFunction(() => location.hash === '#/agents/our-tasks/task-qa-9', { timeout: 10000 });
    check(true, `${label}: iframe same-origin Back to task round-trip`);
  } finally {
    child.kill();
    await ctx?.close().catch(() => {});
  }
}

async function runBridgeOffAndRetry(browser) {
  const { base, child } = await startStub({ QA_T3_BRIDGE: '0' });
  let ctx;
  try {
    ctx = await browser.newContext({ viewport: { width: 1440, height: 900 }, colorScheme: 'dark', reducedMotion: 'reduce', locale: 'en-GB' });
    await ctx.request.post(`${base}/api/auth/login/password`, { data: { username: 'qa-v2', password: 'qa-v2-password' } });
    const page = await ctx.newPage();
    page.on('pageerror', (e) => check(false, `off: pageerror ${String(e).slice(0, 140)}`));

    await page.goto(`${base}/next#/agents/more/code`);
    await page.locator('[data-next-code-door="off"]').waitFor({ timeout: 15000 });
    check(await page.locator('[data-t3-code-frame]').count() === 0, 'off: no iframe mounts when QA_T3_BRIDGE=0');
    if (SHOTS) await page.screenshot({ path: path.join(SHOTS, 'desktop-off.png') });

    // Simulate status endpoint error, verify honest error state + Retry recovers cleanly.
    let statusMode = '500';
    await ctx.route(/\/api\/t3\/status$/, (r) => {
      if (statusMode === '500') return r.fulfill({ status: 500, contentType: 'application/json', body: '{"error":"down"}' });
      return r.fulfill({ status: 200, contentType: 'application/json', body: JSON.stringify({ enabled: true, ready: true, basePath: '/t3', authMode: 'noevia-session', modes: ['code'] }) });
    });
    await page.reload();
    await page.locator('[data-next-code-t3="error"]').waitFor({ timeout: 10000 });
    check(await page.locator('[data-next-code-t3-retry]').isVisible(), 'off: 500 shows honest error with Retry button');
    check(await page.locator('[data-next-code-today]').count() === 0, 'off: 500 has 0 Code as today buttons');

    statusMode = 'ready';
    await page.locator('[data-next-code-t3-retry]').click();
    await page.locator('[data-t3-code-frame]').waitFor({ timeout: 10000 });
    check(await page.locator('[data-t3-code-frame]').getAttribute('src') === '/t3/?embed=noevia', 'off: Retry recovers to live iframe');
  } finally {
    child.kill();
    await ctx?.close().catch(() => {});
  }
}

(async () => {
  if (SHOTS) fs.mkdirSync(SHOTS, { recursive: true });
  const browser = await chromium.launch(process.env.QA_CHROME_PATH ? { executablePath: process.env.QA_CHROME_PATH } : {});
  try {
    await runBridgeOn(browser, 'desktop', false);
    await runBridgeOn(browser, 'phone', true);
    await runBridgeOffAndRetry(browser);
  } finally {
    await browser.close();
  }
  console.log(`${failed ? 'FAIL' : 'PASS'}: v2-one-app-code-mount ${passed} passed, ${failed} failed`);
  process.exit(failed ? 1 : 0);
})();
