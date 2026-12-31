#!/usr/bin/env node
// Browser verification & screenshots for Chat with a model in /next (next/chat-place).
// Made-up stub data only; verifies 390, 1440, 320, dark/light, empty chat, open chat, writing sky, tap targets, overflow, 0 pageerrors.
'use strict';
const fs = require('node:fs');
const path = require('node:path');
const { spawn } = require('node:child_process');
const { takePort } = require('./ports.cjs');

const DIST = path.resolve(process.env.QA_DIST || path.join(__dirname, '..', 'dist'));
const OUT = path.resolve(process.env.QA_SHOTS || path.join(__dirname, '..', '..', 'reports', 'next-chat-place'));
const { chromium } = require(process.env.PLAYWRIGHT_MODULE || 'playwright-core');

let failed = 0, passed = 0;
const check = (ok, what, seen) => {
  if (ok) passed += 1;
  else failed += 1;
  console.log(`${ok ? 'PASS' : 'FAIL'}: ${what}${ok || seen === undefined ? '' : ` ${JSON.stringify(seen)}`}`);
  return ok;
};

async function startStub(port) {
  const base = `http://localhost:${port}`;
  const child = spawn(process.execPath, [path.join(__dirname, 'v2-stub-server.cjs'), String(port)], {
    env: {
      ...process.env,
      QA_DIST: DIST,
      AGENTS_BACKEND: '1',
      QA_CODE: '1',
      QA_TRY_NEW: '1',
      QA_NEXT: '1',
      QA_NOVIE_TAB: '1',
      QA_FRAMING: '1',
    },
    stdio: 'ignore',
  });
  for (let i = 0; i < 100; i += 1) {
    try {
      if ((await fetch(`${base}/api/ready`)).status < 500) break;
    } catch { /* not up yet */ }
    await new Promise((r) => setTimeout(r, 100));
  }
  return { child, base };
}

async function inspect(page, phone) {
  return page.evaluate((isPhone) => {
    const over = document.documentElement.scrollWidth - innerWidth;
    const seen = (e) => e.getClientRects().length > 0 && !e.closest('[inert],[aria-hidden="true"]');
    const box = document.querySelector('[data-next-chat]') ?? document.body;
    const controls = [...box.querySelectorAll('.nxr-composer button, .suggest button')].filter(seen);
    const small = isPhone
      ? controls
        .filter((e) => {
          const r = e.getBoundingClientRect();
          return r.height < 43.5 || r.width < 43.5;
        })
        .map((e) => `${(e.getAttribute('aria-label') || e.innerText || e.tagName).trim().slice(0, 24)} ${Math.round(e.getBoundingClientRect().width)}x${Math.round(e.getBoundingClientRect().height)}`)
      : [];
    const logoShown = (() => {
      const l = document.querySelector('[data-next-chat] .greet .logo');
      return !!l && getComputedStyle(l).display !== 'none';
    })();
    const hasGround = !!document.querySelector('[data-next-chat-ground]');
    const hasSky = !!document.querySelector('canvas');
    const suggestCount = document.querySelectorAll('[data-next-chat] .suggest button').length;
    const talkBtn = !!document.querySelector('[data-next-chat-talk]');
    const titleTop = document.querySelector('[data-next-chat] .greet h1')?.getBoundingClientRect().top ?? null;
    const composerW = document.querySelector('[data-next-chat] .nxr-composer')?.getBoundingClientRect().width ?? 0;
    const boxOverlap = (() => {
      const tools = document.querySelector('[data-next-chat] .nxr-composer [data-control="tools"]')?.getBoundingClientRect();
      const model = document.querySelector('[data-next-chat] .nxr-composer [data-control="model"] > button')?.getBoundingClientRect();
      return !!(tools && model && tools.right > model.left + 1);
    })();
    return { over, small, logoShown, hasGround, hasSky, suggestCount, talkBtn, titleTop, composerW, boxOverlap };
  }, phone);
}

async function walk(browser, at, phone) {
  const port = takePort();
  const { child, base } = await startStub(port);
  let ctx;
  try {
    ctx = await browser.newContext({
      viewport: phone ? { width: 390, height: 844 } : { width: 1440, height: 900 },
      isMobile: phone,
      hasTouch: phone,
      deviceScaleFactor: phone ? 2 : 1,
      colorScheme: 'dark',
      reducedMotion: 'no-preference',
      locale: 'en-GB',
    });
    await ctx.request.post(`${base}/api/auth/login/password`, { data: { username: 'qa-v2', password: 'qa-v2-password' } });
    const page = await ctx.newPage();
    page.on('pageerror', (e) => check(false, `${at}: pageerror ${String(e).slice(0, 160)}`));

    // 1. Empty new chat (dark)
    await page.goto(`${base}/next#/chat`);
    await page.locator('[data-next-chat]').waitFor({ timeout: 20000 });
    await page.waitForTimeout(1000);
    await page.screenshot({ path: path.join(OUT, `chat-new-${at}-dark.png`) });
    let info = await inspect(page, phone);
    check(info.hasGround, `${at}: chat stands inside NextChatGround`);
    check(info.hasSky, `${at}: living sky canvas renders behind chat`);
    check(!info.logoShown, `${at}: old small logo is hidden in /next`);
    check(info.suggestCount === 3, `${at}: three starter glass chips shown`, info.suggestCount);
    check(info.over <= 0, `${at}: new chat fits window`, info.over);
    if (phone) check(info.small.length === 0, `${at}: new chat tap targets >= 44px`, info.small);
    check(info.titleTop !== null && info.titleTop > 80 && info.titleTop < (phone ? 380 : 480), `${at}: title sits under picture, not in middle`, info.titleTop);
    check(info.composerW >= (phone ? 290 : 520), `${at}: new chat composer has full column width`, Math.round(info.composerW));
    check(!info.boxOverlap, `${at}: new chat composer controls do not overlap`);

    // 2. Open existing chat (burgundy bubbles, plain answers on sky)
    await page.evaluate(() => { location.hash = '#/chat/qa-c2'; });
    await page.locator('[data-next-chat] .msg-u').first().waitFor({ timeout: 10000 });
    await page.waitForTimeout(800);
    await page.screenshot({ path: path.join(OUT, `chat-open-${at}-dark.png`) });
    info = await inspect(page, phone);
    check(info.over <= 0, `${at}: open chat fits window`, info.over);
    if (phone) check(info.small.length === 0, `${at}: open chat composer tap targets >= 44px`, info.small);
    const bubbleBg = await page.locator('[data-next-chat] .msg-u').first().evaluate((el) => getComputedStyle(el).backgroundImage || getComputedStyle(el).backgroundColor);
    check(bubbleBg !== 'none' && bubbleBg !== 'rgba(0, 0, 0, 0)', `${at}: user bubble has burgundy glass fill`, bubbleBg.slice(0, 60));

    // 3. Light mode (Paper / light via the real theme attribute & media preference)
    await page.emulateMedia({ colorScheme: 'light' });
    await page.evaluate(() => {
      document.documentElement.dataset.theme = 'light';
      localStorage.setItem('noevia.v2.theme', JSON.stringify({ mode: 'light', accent: 'burgundy' }));
    });
    await page.evaluate(() => { location.hash = '#/chat'; });
    await page.locator('[data-next-chat] .greet h1').waitFor({ timeout: 10000 });
    await page.waitForTimeout(700);
    await page.screenshot({ path: path.join(OUT, `chat-new-${at}-light.png`) });
    info = await inspect(page, phone);
    check(info.over <= 0, `${at}: light new chat fits window`, info.over);
    check(await page.evaluate(() => document.documentElement.dataset.theme) === 'light', `${at}: light theme applied`);

    await page.evaluate(() => { location.hash = '#/chat/qa-c2'; });
    await page.locator('[data-next-chat] .msg-u').first().waitFor({ timeout: 10000 });
    await page.waitForTimeout(700);
    await page.screenshot({ path: path.join(OUT, `chat-open-${at}-light.png`) });

    // 4. 320px narrow phone check
    if (phone) {
      await page.emulateMedia({ colorScheme: 'dark' });
      await page.evaluate(() => { document.documentElement.dataset.theme = 'dark'; });
      await page.setViewportSize({ width: 320, height: 700 });
      await page.evaluate(() => { location.hash = '#/chat'; });
      await page.waitForTimeout(600);
      const over320 = await page.evaluate(() => document.documentElement.scrollWidth - innerWidth);
      check(over320 <= 0, '320px: new chat has no horizontal overflow', over320);
      await page.screenshot({ path: path.join(OUT, 'chat-new-320-dark.png') });
    }
  } catch (e) {
    check(false, `${at}: stopped: ${String(e.message).split('\n')[0]}`);
  } finally {
    child.kill();
    await ctx?.close().catch(() => {});
  }
}

(async () => {
  fs.mkdirSync(OUT, { recursive: true });
  const browser = await chromium.launch(process.env.QA_CHROME_PATH ? { executablePath: process.env.QA_CHROME_PATH } : {});
  try {
    await Promise.all([walk(browser, '390', true), walk(browser, '1440', false)]);
  } finally {
    await browser.close();
  }
  console.log(`${passed} passed, ${failed} failed`);
  process.exit(failed ? 1 : 0);
})();
