#!/usr/bin/env node
// Live Chromium QA for ONE-APP Step 2: H40 same-origin /t3/* real T3 Chat mount inside /next #/chat,
// Chat as today fallback, honest 500 + Retry recovery, tap targets >= 44px on desktop & phone,
// and hard Diary border (0 /api/t3/status calls on #/diary).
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
  const { base, child } = await startStub({ QA_T3_CHAT_BRIDGE: '1' });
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

    await page.goto(`${base}/next#/chat`);
    const frame = page.locator('[data-t3-chat-frame]');
    if (!check(await frame.waitFor({ timeout: 15000 }).then(() => true, () => false), `${label}: mounts T3 Chat iframe`, { url: page.url(), text: await page.evaluate(() => document.body.innerText.slice(0, 200)) })) return;

    const src = await frame.getAttribute('src');
    check(src === '/t3/?embed=noevia&room=chat', `${label}: iframe src is /t3/?embed=noevia&room=chat`, src);

    const f = page.frameLocator('[data-t3-chat-frame]');
    await f.locator('[data-synthetic-t3="1"]').waitFor({ timeout: 10000 });
    const shownUrl = await f.locator('#t3-url').textContent();
    check(shownUrl === '/t3/?embed=noevia&room=chat', `${label}: synthetic T3 loaded embed=noevia&room=chat`, shownUrl);

    const layout = await page.evaluate(() => {
      const iframe = document.querySelector('[data-t3-chat-frame]');
      const rect = iframe.getBoundingClientRect();
      const acts = [...document.querySelectorAll('.nx-t3-chat-act')].map((el) => Math.round(el.getBoundingClientRect().height));
      return {
        over: document.documentElement.scrollWidth - innerWidth,
        w: Math.round(rect.width),
        h: Math.round(rect.height),
        acts,
      };
    });
    check(layout.over <= 0 && layout.w > 200 && layout.h > 200, `${label}: full-bleed iframe without horizontal overflow`, layout);
    check(layout.acts.length >= 2 && layout.acts.every((h) => h >= 43.5), `${label}: ALL utility bar controls >= 43.5px`, layout.acts);
    if (SHOTS) await page.screenshot({ path: path.join(SHOTS, `${label}-ready.png`) });

    // One-click "Chat as today" switches cleanly back to classic Chat.
    await page.locator('[data-next-chat-today]').click();
    await page.locator('[data-next-chat]').waitFor({ timeout: 10000 });
    check(await page.locator('[data-t3-chat-frame]').count() === 0, `${label}: Chat as today returns cleanly to classic Chat`);
    if (SHOTS) await page.screenshot({ path: path.join(SHOTS, `${label}-classic-toggle.png`) });
  } finally {
    child.kill();
    await ctx?.close().catch(() => {});
  }
}

async function runBridgeOffRetryAndDiary(browser) {
  const { base, child } = await startStub({ QA_T3_CHAT_BRIDGE: '0' });
  let ctx;
  try {
    ctx = await browser.newContext({ viewport: { width: 1440, height: 900 }, colorScheme: 'dark', reducedMotion: 'reduce', locale: 'en-GB' });
    await ctx.request.post(`${base}/api/auth/login/password`, { data: { username: 'qa-v2', password: 'qa-v2-password' } });
    const page = await ctx.newPage();
    page.on('pageerror', (e) => check(false, `off: pageerror ${String(e).slice(0, 140)}`));

    await page.goto(`${base}/next#/chat`);
    await page.locator('[data-next-chat]').waitFor({ timeout: 15000 });
    await page.waitForTimeout(250);
    check(await page.locator('[data-t3-chat-frame]').count() === 0, 'off: classic #/chat mounts with 0 [data-t3-chat-frame]');
    if (SHOTS) await page.screenshot({ path: path.join(SHOTS, 'desktop-off.png') });

    // Simulate status 500 error, verify honest error card + Retry recovery.
    let statusMode = '500';
    await ctx.route(/\/api\/t3\/status$/, (r) => {
      if (statusMode === '500') return r.fulfill({ status: 500, contentType: 'application/json', body: '{"error":"down"}' });
      return r.fulfill({ status: 200, contentType: 'application/json', body: JSON.stringify({ enabled: true, ready: true, basePath: '/t3', authMode: 'noevia-session', modes: ['code', 'chat'] }) });
    });
    await page.reload();
    await page.locator('[data-next-chat-t3="error"]').waitFor({ timeout: 10000 });
    check(await page.locator('[data-next-chat-t3-retry]').isVisible(), 'off: 500 shows honest error card with Retry button');
    check(await page.locator('[data-next-chat-today]').isVisible(), 'off: 500 shows Chat as today fallback button');
    if (SHOTS) await page.screenshot({ path: path.join(SHOTS, 'desktop-error.png') });

    statusMode = 'ready';
    await page.locator('[data-next-chat-t3-retry]').click();
    await page.locator('[data-t3-chat-frame]').waitFor({ timeout: 10000 });
    check(await page.locator('[data-t3-chat-frame]').getAttribute('src') === '/t3/?embed=noevia&room=chat', 'off: Retry recovers to live Chat iframe');

    // Diary hard border: navigating to #/diary makes 0 /api/t3/status requests.
    const diaryPage = await ctx.newPage();
    let diaryStatusCalls = 0;
    diaryPage.on('request', (req) => {
      if (/\/api\/t3\/status(\?|$)/.test(req.url())) diaryStatusCalls += 1;
    });
    diaryPage.on('pageerror', (e) => check(false, `diary: pageerror ${String(e).slice(0, 140)}`));
    await diaryPage.goto(`${base}/next#/diary`);
    await diaryPage.waitForTimeout(800);
    check(diaryStatusCalls === 0, 'diary: 0 /api/t3/status requests on #/diary', diaryStatusCalls);
    check(await diaryPage.locator('[data-t3-chat-frame]').count() === 0, 'diary: 0 [data-t3-chat-frame] on #/diary');
    await diaryPage.close().catch(() => {});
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
    await runBridgeOffRetryAndDiary(browser);
  } finally {
    await browser.close();
  }
  console.log(`${failed ? 'FAIL' : 'PASS'}: v2-one-app-chat-mount ${passed} passed, ${failed} failed`);
  process.exit(failed ? 1 : 0);
})();
