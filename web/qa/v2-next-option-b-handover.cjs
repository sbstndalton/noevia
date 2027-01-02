#!/usr/bin/env node
// Option B /next 1-hop top-level handover Chromium QA suite (pure web/, OFF by default).
// Verifies:
//   1. topLevel omitted -> normal /next renders with 0 handover POST and 0 redirect.
//   2. topLevel: true on /next#/tasks -> real POST /api/t3/handover { targetPath: "/t3/tasks" }
//      and real 1-hop window.location.replace to https://next.example/t3/_handover#<ticket>.
//   3. topLevel: true on /next#/diary -> 0 /api/t3/status, 0 /api/t3/handover, 0 redirect.
//   4. topLevel: true on classic / -> 0 redirect, 0 handover overlay.
//   5. Handover 503 -> honest "Couldn't open Noevia right now." + Retry >= 44px -> recovers on click.
'use strict';
const path = require('node:path');
const { spawn } = require('node:child_process');
const { takePort } = require('./ports.cjs');

const DIST = path.resolve(process.env.QA_DIST || path.join(__dirname, '..', 'dist'));
const { chromium } = require(process.env.PLAYWRIGHT_MODULE || 'playwright-core');

const TARGET_ORIGIN = 'https://next.example';
const HANDOVER_PATH = '/api/t3/handover';
const WAIT_MS = 1200;

let passed = 0;
let failed = 0;
function check(ok, what, seen) {
  if (ok) passed += 1;
  else failed += 1;
  console.log(`${ok ? 'PASS' : 'FAIL'}: ${what}${ok || seen === undefined ? '' : ` ${JSON.stringify(seen)}`}`);
  return ok;
}

const wait = (ms) => new Promise((r) => setTimeout(r, ms));

async function startStub(extraEnv = {}) {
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
  for (let i = 0; i < 300; i += 1) {
    try {
      if ((await fetch(`${base}/api/ready`)).status < 500) return { child, base };
    } catch {
      // Waiting for stub server.
    }
    await wait(100);
  }
  child.kill();
  throw new Error('stub server did not start');
}

async function login(ctx, base) {
  await ctx.request.post(`${base}/api/auth/login/password`, {
    data: { username: 'qa-v2', password: 'qa-v2-password' },
  });
}

async function run() {
  const browser = await chromium.launch(process.env.QA_CHROME_PATH ? { executablePath: process.env.QA_CHROME_PATH } : {});
  const { child, base } = await startStub();
  try {
    // 1. Default OFF (topLevel omitted): normal /next renders with 0 handover POST and 0 redirect.
    {
      const ctx = await browser.newContext({ viewport: { width: 1280, height: 800 } });
      await login(ctx, base);
      const page = await ctx.newPage();
      const pageErrors = [];
      let statusCalls = 0;
      let handoverCalls = 0;
      const redirected = [];
      page.on('pageerror', (e) => pageErrors.push(String(e)));

      await page.route(`${TARGET_ORIGIN}/**`, async (route) => {
        redirected.push(route.request().url());
        await route.fulfill({ status: 200, contentType: 'text/html', body: '<h1>Synthetic T3</h1>' });
      });
      await page.route('**/api/t3/status', async (route) => {
        statusCalls += 1;
        await route.fulfill({
          status: 200,
          contentType: 'application/json',
          body: JSON.stringify({
            enabled: true,
            ready: true,
            basePath: '/t3',
            origin: TARGET_ORIGIN,
            handoverPath: HANDOVER_PATH,
            authMode: 'noevia-handover',
            modes: ['code', 'chat', 'settings', 'tasks'],
          }),
        });
      });
      await page.route(`**${HANDOVER_PATH}`, async (route) => {
        handoverCalls += 1;
        await route.fulfill({ status: 500, contentType: 'application/json', body: '{}' });
      });

      await page.goto(`${base}/next#/agents`, { waitUntil: 'domcontentloaded' });
      await page.locator('[data-nav="next"]').waitFor({ timeout: 20000 });
      await wait(WAIT_MS);
      check(statusCalls >= 1, 'default-off: /next queried /api/t3/status', statusCalls);
      check(handoverCalls === 0, 'default-off: 0 POST /api/t3/handover', handoverCalls);
      check(redirected.length === 0, 'default-off: 0 redirect to target origin', redirected);
      check((await page.locator('[data-next-toplevel-handover]').count()) === 0, 'default-off: 0 handover overlay');
      check(page.url().startsWith(`${base}/next`), 'default-off: stays on /next', page.url());
      check(pageErrors.length === 0, 'default-off: 0 pageerror', pageErrors);
      await ctx.close();
    }

    // 2. topLevel: true on /next#/tasks -> real POST targetPath "/t3/tasks" + real 1-hop replace to target origin.
    {
      const ctx = await browser.newContext({ viewport: { width: 1280, height: 800 } });
      await login(ctx, base);
      const page = await ctx.newPage();
      const pageErrors = [];
      const handoverBodies = [];
      const redirected = [];
      const ticket = 'QA_OPT_B_TICKET_0123456789abcdefghij';
      page.on('pageerror', (e) => pageErrors.push(String(e)));

      await page.route(`${TARGET_ORIGIN}/**`, async (route) => {
        redirected.push(route.request().url());
        await route.fulfill({ status: 200, contentType: 'text/html', body: '<h1 data-opt-b-landed="1">T3 Landed</h1>' });
      });
      await page.route('**/api/t3/status', async (route) => {
        await route.fulfill({
          status: 200,
          contentType: 'application/json',
          body: JSON.stringify({
            enabled: true,
            ready: true,
            topLevel: true,
            basePath: '/t3',
            origin: TARGET_ORIGIN,
            handoverPath: HANDOVER_PATH,
            authMode: 'noevia-handover',
            modes: ['code', 'chat', 'settings', 'tasks'],
          }),
        });
      });
      await page.route(`**${HANDOVER_PATH}`, async (route) => {
        handoverBodies.push(JSON.parse(route.request().postData() || '{}'));
        await route.fulfill({
          status: 200,
          contentType: 'application/json',
          body: JSON.stringify({
            handoverUrl: `${TARGET_ORIGIN}/t3/_handover#${ticket}`,
            frameOrigin: TARGET_ORIGIN,
            expiresInSec: 20,
          }),
        });
      });

      await page.goto(`${base}/next#/tasks`, { waitUntil: 'domcontentloaded' });
      await page.locator('[data-opt-b-landed="1"]').waitFor({ timeout: 20000 });
      check(handoverBodies.length === 1 && handoverBodies[0].targetPath === '/t3/tasks', 'top-level tasks: POST targetPath === "/t3/tasks"', handoverBodies);
      check(redirected.length === 1 && redirected[0].startsWith(`${TARGET_ORIGIN}/t3/_handover`), 'top-level tasks: 1-hop navigation to target _handover', redirected.length);
      check(page.url() === `${TARGET_ORIGIN}/t3/_handover#${ticket}`, 'top-level tasks: exact target URL + ticket hash');
      check(pageErrors.length === 0, 'top-level tasks: 0 pageerror', pageErrors);
      await ctx.close();
    }

    // 3. topLevel: true on /next#/diary -> 0 /api/t3/status, 0 /api/t3/handover, 0 redirect.
    {
      const ctx = await browser.newContext({ viewport: { width: 390, height: 844, isMobile: true, hasTouch: true } });
      await login(ctx, base);
      const page = await ctx.newPage();
      const pageErrors = [];
      let statusCalls = 0;
      let handoverCalls = 0;
      const redirected = [];
      page.on('pageerror', (e) => pageErrors.push(String(e)));

      await page.route(`${TARGET_ORIGIN}/**`, async (route) => {
        redirected.push(route.request().url());
        await route.fulfill({ status: 200, contentType: 'text/html', body: '<h1>Should never land</h1>' });
      });
      await page.route('**/api/t3/status', async (route) => {
        statusCalls += 1;
        await route.fulfill({
          status: 200,
          contentType: 'application/json',
          body: JSON.stringify({
            enabled: true,
            ready: true,
            topLevel: true,
            basePath: '/t3',
            origin: TARGET_ORIGIN,
            handoverPath: HANDOVER_PATH,
            authMode: 'noevia-handover',
            modes: ['code', 'chat', 'settings', 'tasks'],
          }),
        });
      });
      await page.route(`**${HANDOVER_PATH}`, async (route) => {
        handoverCalls += 1;
        await route.fulfill({ status: 500, contentType: 'application/json', body: '{}' });
      });

      await page.goto(`${base}/next#/diary`, { waitUntil: 'domcontentloaded' });
      await page.locator('[data-nav="next"]').waitFor({ timeout: 20000 });
      await wait(WAIT_MS);
      check(statusCalls === 0, 'diary wall: 0 /api/t3/status calls', statusCalls);
      check(handoverCalls === 0, 'diary wall: 0 /api/t3/handover calls', handoverCalls);
      check(redirected.length === 0, 'diary wall: 0 redirect', redirected);
      check(page.url().startsWith(`${base}/next#/diary`), 'diary wall: stays on /next#/diary', page.url());
      check(pageErrors.length === 0, 'diary wall: 0 pageerror', pageErrors);
      await ctx.close();
    }

    // 4. topLevel: true on classic / -> 0 redirect, 0 overlay.
    {
      const ctx = await browser.newContext({ viewport: { width: 1280, height: 800 } });
      await login(ctx, base);
      const page = await ctx.newPage();
      const pageErrors = [];
      let statusCalls = 0;
      let handoverCalls = 0;
      const redirected = [];
      page.on('pageerror', (e) => pageErrors.push(String(e)));

      await page.route(`${TARGET_ORIGIN}/**`, async (route) => {
        redirected.push(route.request().url());
        await route.fulfill({ status: 200, contentType: 'text/html', body: '<h1>Should never land</h1>' });
      });
      await page.route('**/api/t3/status', async (route) => {
        statusCalls += 1;
        await route.fulfill({
          status: 200,
          contentType: 'application/json',
          body: JSON.stringify({
            enabled: true,
            ready: true,
            topLevel: true,
            basePath: '/t3',
            origin: TARGET_ORIGIN,
            handoverPath: HANDOVER_PATH,
            authMode: 'noevia-handover',
            modes: ['code', 'chat', 'settings', 'tasks'],
          }),
        });
      });
      await page.route(`**${HANDOVER_PATH}`, async (route) => {
        handoverCalls += 1;
        await route.fulfill({ status: 500, contentType: 'application/json', body: '{}' });
      });

      await page.goto(`${base}/#/chat`, { waitUntil: 'domcontentloaded' });
      await page.locator('[data-shell]').waitFor({ timeout: 20000 });
      await wait(WAIT_MS);
      check(statusCalls === 0, 'classic root: 0 /api/t3/status calls', statusCalls);
      check(handoverCalls === 0, 'classic root: 0 /api/t3/handover calls', handoverCalls);
      check(redirected.length === 0, 'classic root: 0 redirect', redirected);
      check((await page.locator('[data-next-toplevel-handover]').count()) === 0, 'classic root: 0 handover overlay');
      check(pageErrors.length === 0, 'classic root: 0 pageerror', pageErrors);
      await ctx.close();
    }

    // 5. Handover 503 -> honest Retry >= 44px -> recovers on click.
    {
      const ctx = await browser.newContext({ viewport: { width: 390, height: 844, isMobile: true, hasTouch: true } });
      await login(ctx, base);
      const page = await ctx.newPage();
      const pageErrors = [];
      let attempts = 0;
      const ticket = 'QA_OPT_B_RETRY_TICKET_0123456789abc';
      page.on('pageerror', (e) => pageErrors.push(String(e)));

      await page.route(`${TARGET_ORIGIN}/**`, async (route) => {
        await route.fulfill({ status: 200, contentType: 'text/html', body: '<h1 data-opt-b-retry-landed="1">Recovered</h1>' });
      });
      await page.route('**/api/t3/status', async (route) => {
        await route.fulfill({
          status: 200,
          contentType: 'application/json',
          body: JSON.stringify({
            enabled: true,
            ready: true,
            topLevel: true,
            basePath: '/t3',
            origin: TARGET_ORIGIN,
            handoverPath: HANDOVER_PATH,
            authMode: 'noevia-handover',
            modes: ['code', 'chat', 'settings', 'tasks'],
          }),
        });
      });
      await page.route(`**${HANDOVER_PATH}`, async (route) => {
        attempts += 1;
        if (attempts === 1) {
          await route.fulfill({ status: 503, contentType: 'application/json', body: JSON.stringify({ error: 'unavailable' }) });
          return;
        }
        await route.fulfill({
          status: 200,
          contentType: 'application/json',
          body: JSON.stringify({
            handoverUrl: `${TARGET_ORIGIN}/t3/_handover#${ticket}`,
            frameOrigin: TARGET_ORIGIN,
            expiresInSec: 20,
          }),
        });
      });

      await page.goto(`${base}/next#/tasks`, { waitUntil: 'domcontentloaded' });
      const retryBtn = page.locator('[data-next-toplevel-handover-retry]');
      await retryBtn.waitFor({ timeout: 20000 });
      await wait(WAIT_MS);
      const errCardText = await page.locator('[data-next-toplevel-handover="error"]').innerText();
      const box = await retryBtn.boundingBox();
      const iframeCount = await page.locator('[data-t3-code-frame], [data-t3-chat-frame], [data-t3-settings-frame], [data-t3-tasks-frame]').count();
      check(/Couldn't open Noevia right now\./.test(errCardText), '503 recovery: honest fallback copy', errCardText);
      check(!!box && box.height >= 43.5 && box.width >= 43.5, '503 recovery: Retry target >= 44px', box);
      check(iframeCount === 0, '503 recovery: 0 competing legacy T3 iframes mounted', iframeCount);
      check(attempts === 1, '503 recovery: no auto-retry loop', attempts);
      await retryBtn.click();
      await page.locator('[data-opt-b-retry-landed="1"]').waitFor({ timeout: 20000 });
      check(attempts === 2, '503 recovery: Retry triggers fresh mint', attempts);
      check(page.url() === `${TARGET_ORIGIN}/t3/_handover#${ticket}`, '503 recovery: landed on target URL');
      check(pageErrors.length === 0, '503 recovery: 0 pageerror', pageErrors);
      await ctx.close();
    }

    // 6. pb250 zero-fetch wall: topLevel: true on /next#/settings/privacy -> 0 /api/t3/status, 0 handover, 0 redirect.
    {
      const ctx = await browser.newContext({ viewport: { width: 1280, height: 800 } });
      await login(ctx, base);
      const page = await ctx.newPage();
      const pageErrors = [];
      let statusCalls = 0;
      let handoverCalls = 0;
      const redirected = [];
      page.on('pageerror', (e) => pageErrors.push(String(e)));

      await page.route(`${TARGET_ORIGIN}/**`, async (route) => {
        redirected.push(route.request().url());
        await route.fulfill({ status: 200, contentType: 'text/html', body: '<h1>Should never land</h1>' });
      });
      await page.route('**/api/t3/status', async (route) => {
        statusCalls += 1;
        await route.fulfill({
          status: 200,
          contentType: 'application/json',
          body: JSON.stringify({
            enabled: true,
            ready: true,
            topLevel: true,
            basePath: '/t3',
            origin: TARGET_ORIGIN,
            handoverPath: HANDOVER_PATH,
            authMode: 'noevia-handover',
            modes: ['code', 'chat', 'settings', 'tasks'],
          }),
        });
      });
      await page.route(`**${HANDOVER_PATH}`, async (route) => {
        handoverCalls += 1;
        await route.fulfill({ status: 500, contentType: 'application/json', body: '{}' });
      });

      await page.goto(`${base}/next#/settings/privacy`, { waitUntil: 'domcontentloaded' });
      await page.locator('[data-settings-page]').waitFor({ timeout: 20000 });
      await wait(WAIT_MS);
      check(statusCalls === 0, 'privacy wall: 0 /api/t3/status calls', statusCalls);
      check(handoverCalls === 0, 'privacy wall: 0 /api/t3/handover calls', handoverCalls);
      check(redirected.length === 0, 'privacy wall: 0 redirect', redirected);
      check(page.url().startsWith(`${base}/next#/settings/privacy`), 'privacy wall: stays on /next#/settings/privacy', page.url());
      check(pageErrors.length === 0, 'privacy wall: 0 pageerror', pageErrors);
      await ctx.close();
    }

    // 7. pb250 zero-fetch wall: topLevel: true on locked /next#/agents/our-tasks -> 0 /api/t3/status, 0 handover, 0 redirect.
    {
      const ctx = await browser.newContext({ viewport: { width: 1280, height: 800 } });
      await login(ctx, base);
      const page = await ctx.newPage();
      const pageErrors = [];
      let statusCalls = 0;
      let handoverCalls = 0;
      const redirected = [];
      page.on('pageerror', (e) => pageErrors.push(String(e)));

      await page.route(`${TARGET_ORIGIN}/**`, async (route) => {
        redirected.push(route.request().url());
        await route.fulfill({ status: 200, contentType: 'text/html', body: '<h1>Should never land</h1>' });
      });
      await page.route('**/api/t3/status', async (route) => {
        statusCalls += 1;
        await route.fulfill({
          status: 200,
          contentType: 'application/json',
          body: JSON.stringify({
            enabled: true,
            ready: true,
            topLevel: true,
            basePath: '/t3',
            origin: TARGET_ORIGIN,
            handoverPath: HANDOVER_PATH,
            authMode: 'noevia-handover',
            modes: ['code', 'chat', 'settings', 'tasks'],
          }),
        });
      });
      await page.route(`**${HANDOVER_PATH}`, async (route) => {
        handoverCalls += 1;
        await route.fulfill({ status: 500, contentType: 'application/json', body: '{}' });
      });

      await page.goto(`${base}/next#/agents/our-tasks`, { waitUntil: 'domcontentloaded' });
      await page.locator('[data-nav="next"]').waitFor({ timeout: 20000 });
      await wait(WAIT_MS);
      check(statusCalls === 0, 'locked our-tasks wall: 0 /api/t3/status calls', statusCalls);
      check(handoverCalls === 0, 'locked our-tasks wall: 0 /api/t3/handover calls', handoverCalls);
      check(redirected.length === 0, 'locked our-tasks wall: 0 redirect', redirected);
      check(page.url().startsWith(`${base}/next#/agents/our-tasks`), 'locked our-tasks wall: stays on /next#/agents/our-tasks', page.url());
      check(pageErrors.length === 0, 'locked our-tasks wall: 0 pageerror', pageErrors);
      await ctx.close();
    }
  } finally {
    child.kill();
    await browser.close();
  }
  console.log(`${passed} passed, ${failed} failed`);
  process.exit(failed ? 1 : 0);
}

run().catch((err) => {
  console.error(err);
  process.exit(1);
});
