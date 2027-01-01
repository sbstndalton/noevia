#!/usr/bin/env node
// Browser QA check for /next in-app bar hiding across 390, 820, and 1440 with and without the mark.
// Uses built web/dist + local stub server (zero network).
'use strict';

const fs = require('node:fs');
const path = require('node:path');
const { spawn } = require('node:child_process');
const { takePort } = require('./ports.cjs');

const DIST = path.resolve(process.env.QA_DIST || path.join(__dirname, '..', 'dist'));
const OUT = path.resolve(process.env.QA_SHOTS || path.join(__dirname, '..', '..', 'reports', 'next-in-app'));
const { chromium } = require(process.env.PLAYWRIGHT_MODULE || 'playwright-core');

fs.mkdirSync(OUT, { recursive: true });

let passed = 0;
let failed = 0;
const check = (ok, what, seen) => {
  if (ok) passed += 1;
  else failed += 1;
  console.log(`${ok ? 'PASS' : 'FAIL'}: ${what}${ok || seen === undefined ? '' : ` ${JSON.stringify(seen)}`}`);
  return ok;
};

function startStub() {
  const port = takePort();
  const base = `http://localhost:${port}`;
  const child = spawn(process.execPath, [path.join(__dirname, 'v2-stub-server.cjs'), String(port)], {
    env: {
      ...process.env,
      QA_DIST: DIST,
      AGENTS_BACKEND: '1',
      QA_AGENT_STATES: '1',
      QA_CODE: '1',
      QA_TRY_NEW: '1',
      QA_NEXT: '1',
      QA_NOVIE_TAB: '1',
      QA_NOVIE_SCREEN: 'live',
      QA_WORKSPACES: 'novies-place',
      QA_FRAMING: '1',
    },
    stdio: 'ignore',
  });
  return { port, base, child };
}

async function waitUp(base) {
  for (let i = 0; i < 100; i += 1) {
    try { if ((await fetch(`${base}/api/ready`)).status < 500) return; } catch { /* wait */ }
    await new Promise((r) => setTimeout(r, 100));
  }
  throw new Error('stub did not start');
}

async function loginStub(ctx, base) {
  const res = await ctx.request.post(`${base}/api/auth/login/password`, {
    data: { username: 'qa-v2', password: 'qa-v2-password' },
  });
  if (!res.ok()) throw new Error(`stub login failed: ${res.status()}`);
}

async function waitReady(page, selector) {
  await page.waitForSelector(selector, { state: 'attached', timeout: 20000 });
  await page.waitForTimeout(300);
}

async function inspect(page) {
  return page.evaluate(() => {
    const bar = document.querySelector('.nx-bar[data-next-bar]');
    const side = document.querySelector('.nx-bar.nx-side[data-next-side]');
    const places = side?.querySelector('.vrail');
    const brand = side?.querySelector('.nx-side-brand-row');
    const search = side?.querySelector('.nx-side-search');
    const run = document.querySelector('.phone-page main .run');
    const phonePage = document.querySelector('.phone-page');
    const foot = document.querySelector('.run-foot');
    const isVisible = (el) => {
      if (!el) return false;
      const cs = getComputedStyle(el);
      if (cs.display === 'none' || cs.visibility === 'hidden' || cs.opacity === '0') return false;
      const r = el.getBoundingClientRect();
      return r.width > 0 && r.height > 0;
    };
    return {
      attr: document.documentElement.getAttribute('data-noevia-app-bar'),
      front: document.documentElement.getAttribute('data-front'),
      barExists: !!bar,
      barIsHers: !!bar?.hasAttribute('data-hers'),
      barVisible: isVisible(bar),
      barDisplay: bar ? getComputedStyle(bar).display : null,
      barBottomVar: run ? getComputedStyle(run).getPropertyValue('--bar-bottom').trim() : null,
      runMarginBottom: run ? getComputedStyle(run).marginBottom : null,
      nxBarVar: phonePage ? getComputedStyle(phonePage).getPropertyValue('--nx-bar').trim() : null,
      footBottomGap: foot ? Math.round(window.innerHeight - foot.getBoundingClientRect().bottom) : null,
      footInsideViewport: foot ? foot.getBoundingClientRect().bottom <= window.innerHeight + 1 : null,
      sideExists: !!side,
      sidePaddingTop: side ? getComputedStyle(side).paddingTop : null,
      placesVisible: isVisible(places),
      brandVisible: isVisible(brand),
      searchTop: search ? Math.round(search.getBoundingClientRect().top) : null,
    };
  });
}

async function main() {
  const { child, base } = startStub();
  await waitUp(base);

  const launchOpts = { headless: true };
  if (process.env.QA_CHROME_PATH) launchOpts.executablePath = process.env.QA_CHROME_PATH;
  const browser = await chromium.launch(launchOpts);
  const STUB_404_OK = new Set(['/version.json', '/api/inference/queue', '/api/model-library']);
  const errors = [];
  const httpErrors = [];

  try {
    const attach = (page) => {
      page.on('console', (m) => {
        if (m.type() !== 'error') return;
        const text = m.text();
        if (text === 'Failed to load resource: the server responded with a status of 404 (Not Found)') return;
        errors.push(`console: ${text}`);
      });
      page.on('pageerror', (e) => errors.push(`pageerror: ${e.message}`));
      page.on('response', (r) => {
        if (r.status() < 400) return;
        const p = new URL(r.url()).pathname;
        if (r.status() === 404 && STUB_404_OK.has(p)) return;
        httpErrors.push(`${r.status()} ${p}`);
      });
    };

    // --- 1. Phone 390 x 844: everyday (#/chat) ---
    {
      const ctx = await browser.newContext({
        viewport: { width: 390, height: 844 },
        isMobile: true,
        hasTouch: true,
        deviceScaleFactor: 2,
        userAgent: 'Mozilla/5.0 (iPhone) NoeviaApp/1',
      });
      await loginStub(ctx, base);
      const page = await ctx.newPage();
      attach(page);
      await page.goto(`${base}/next#/chat`);
      await waitReady(page, '.nx-bar[data-next-bar]');

      const noAttr = await inspect(page);
      check(noAttr.front === 'next', '390 #/chat is on /next front', noAttr.front);
      check(noAttr.barExists && !noAttr.barIsHers && noAttr.barVisible, '390 #/chat with NoeviaApp/1 UA only keeps everyday bar', noAttr);
      await page.screenshot({ path: path.join(OUT, '390-chat-without-mark.png') });

      await page.evaluate(() => document.documentElement.setAttribute('data-noevia-app-bar', 'bogus'));
      await page.waitForTimeout(80);
      const bogus = await inspect(page);
      check(bogus.barVisible, '390 #/chat invalid attribute value keeps everyday bar', bogus);

      await page.evaluate(() => document.documentElement.setAttribute('data-noevia-app-bar', 'strip'));
      await page.waitForTimeout(120);
      const stripped = await inspect(page);
      check(stripped.barExists && !stripped.barVisible && stripped.barDisplay === 'none', '390 #/chat strip hides everyday bar', stripped);
      check(stripped.nxBarVar === '0px', '390 #/chat strip sets --nx-bar to 0px', stripped.nxBarVar);
      check(stripped.barBottomVar === '0px', '390 #/chat strip sets --bar-bottom to 0px', stripped.barBottomVar);
      check(stripped.runMarginBottom === '0px', '390 #/chat strip clears run margin-bottom', stripped.runMarginBottom);
      check(stripped.footInsideViewport !== false, '390 #/chat message box stays inside viewport above strip', stripped.footBottomGap);
      await page.screenshot({ path: path.join(OUT, '390-chat-with-strip.png') });

      check(noAttr.barVisible !== stripped.barVisible, 'planted fault sanity: detector sees bar transition visible->hidden');

      await page.evaluate(() => document.documentElement.removeAttribute('data-noevia-app-bar'));
      await page.waitForTimeout(120);
      const recovered = await inspect(page);
      check(recovered.barVisible, '390 #/chat removing attribute restores everyday bar immediately', recovered);
      await ctx.close();
    }

    // --- 2. Phone 390 x 844: Hers (#/agents) ---
    {
      const ctx = await browser.newContext({ viewport: { width: 390, height: 844 }, isMobile: true, hasTouch: true, deviceScaleFactor: 2 });
      await loginStub(ctx, base);
      const page = await ctx.newPage();
      attach(page);
      await page.goto(`${base}/next#/agents`);
      await waitReady(page, '.nx-bar[data-next-bar][data-hers]');

      await page.evaluate(() => document.documentElement.setAttribute('data-noevia-app-bar', 'strip'));
      await page.waitForTimeout(120);
      const hersKept = await inspect(page);
      check(hersKept.barIsHers && hersKept.barVisible, '390 #/agents strip alone keeps Hers bar visible', hersKept);
      await page.screenshot({ path: path.join(OUT, '390-hers-with-strip.png') });

      await page.evaluate(() => document.documentElement.setAttribute('data-noevia-app-bar-hers', ''));
      await page.waitForTimeout(120);
      const hersHidden = await inspect(page);
      check(!hersHidden.barVisible && hersHidden.barBottomVar === '0px' && hersHidden.runMarginBottom === '0px', '390 #/agents strip + data-noevia-app-bar-hers hides Hers bar and returns space', hersHidden);
      await page.screenshot({ path: path.join(OUT, '390-hers-with-strip-and-hers.png') });
      await ctx.close();
    }

    // --- 3. Compact tablet 820 x 1180: v67 uses bottom bar below 900px ---
    {
      const ctx = await browser.newContext({ viewport: { width: 820, height: 1180 }, deviceScaleFactor: 2 });
      await loginStub(ctx, base);
      const page = await ctx.newPage();
      attach(page);
      await page.goto(`${base}/next#/chat`);
      await waitReady(page, '.nx-bar[data-next-bar]');

      const browser820 = await inspect(page);
      check(browser820.barExists && !browser820.barIsHers && browser820.barVisible, '820 #/chat without mark shows compact bottom bar', browser820);
      await page.screenshot({ path: path.join(OUT, '820-chat-without-mark.png') });

      await page.evaluate(() => document.documentElement.setAttribute('data-noevia-app-bar', 'strip'));
      await page.waitForTimeout(120);
      const strip820 = await inspect(page);
      check(!strip820.barVisible && strip820.nxBarVar === '0px' && strip820.barBottomVar === '0px', '820 #/chat strip hides compact bar and returns bottom space', strip820);
      await page.screenshot({ path: path.join(OUT, '820-chat-with-strip.png') });
      await ctx.close();
    }

    // --- 4. Desktop 1440 x 900: Side bar under strip & side ---
    {
      const ctx = await browser.newContext({ viewport: { width: 1440, height: 900 }, deviceScaleFactor: 2 });
      await loginStub(ctx, base);
      const page = await ctx.newPage();
      attach(page);
      await page.goto(`${base}/next#/chat`);
      await waitReady(page, '.nx-bar.nx-side[data-next-side]');

      const browser1440 = await inspect(page);
      check(browser1440.sideExists && browser1440.placesVisible && browser1440.brandVisible && browser1440.sidePaddingTop === '0px', '1440 #/chat without mark shows side brand and vertical rail with normal padding', browser1440);
      await page.screenshot({ path: path.join(OUT, '1440-chat-without-mark.png') });

      await page.evaluate(() => document.documentElement.setAttribute('data-noevia-app-bar', 'strip'));
      await page.waitForTimeout(120);
      const strip1440 = await inspect(page);
      check(!strip1440.placesVisible && strip1440.brandVisible && strip1440.sidePaddingTop === browser1440.sidePaddingTop, '1440 #/chat strip hides vertical rail while keeping brand row and normal padding', strip1440);

      await page.evaluate(() => document.documentElement.setAttribute('data-noevia-app-bar', 'side'));
      await page.waitForTimeout(120);
      const side1440 = await inspect(page);
      check(!side1440.placesVisible && !side1440.brandVisible, '1440 #/chat side hides both brand row and vertical rail', side1440);
      check(side1440.sidePaddingTop === '116px', '1440 #/chat side leaves 116px free at top', side1440);
      check(side1440.searchTop >= 116, '1440 #/chat side starts search field at or below y=116px', side1440.searchTop);
      await page.screenshot({ path: path.join(OUT, '1440-chat-with-side.png') });

      await page.evaluate(() => document.documentElement.removeAttribute('data-noevia-app-bar'));
      await page.waitForTimeout(120);
      const rec1440 = await inspect(page);
      check(rec1440.placesVisible && rec1440.brandVisible && rec1440.sidePaddingTop === browser1440.sidePaddingTop, '1440 #/chat removing attribute restores side bar immediately', rec1440);
      await ctx.close();
    }

    check(httpErrors.length === 0, 'zero unexpected HTTP>=400 responses', [...new Set(httpErrors)]);
    check(errors.length === 0, 'zero console/page errors', errors);
    console.log(`SUMMARY: pass=${passed} fail=${failed}`);
  } finally {
    await browser.close();
    child.kill('SIGTERM');
  }
  if (failed > 0) process.exit(1);
}

main().catch((err) => {
  console.error(err);
  process.exit(1);
});
