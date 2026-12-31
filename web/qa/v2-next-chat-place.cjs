#!/usr/bin/env node
// Browser verification & screenshots for Chat with a model in /next (next/chat-place + next/quiet-alive).
// Made-up stub data only; captures new chat, open chat, and writing an answer at 320, 390, and 1440 in dark & light.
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
    const controls = [...box.querySelectorAll('.nxr-main-row button, .suggest button')].filter(seen);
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
    const ground = document.querySelector('[data-next-chat-ground]');
    const skyScene = ground?.getAttribute('data-chat-sky') ?? null;
    const hasSky = !!document.querySelector('canvas');
    const suggestCount = document.querySelectorAll('[data-next-chat] .suggest button').length;
    const compRect = document.querySelector('[data-next-chat] .nxr-composer > .composer')?.getBoundingClientRect();
    const barRect = document.querySelector('.nx-bar[data-next-bar]')?.getBoundingClientRect();
    const edgeDiff = compRect && barRect
      ? { left: Math.round(Math.abs(compRect.left - barRect.left)), right: Math.round(Math.abs(compRect.right - barRect.right)) }
      : null;
    const quietOverlap = (() => {
      const tools = document.querySelector('[data-next-chat] .nxr-quiet-row [data-control="tools"]')?.getBoundingClientRect();
      const model = document.querySelector('[data-next-chat] .nxr-quiet-row [data-control="model"] > button')?.getBoundingClientRect();
      return !!(tools && model && tools.right > model.left + 1);
    })();
    const sameRow = (() => {
      const attach = document.querySelector('[data-next-chat] .nxr-main-row [data-control="attach"]')?.getBoundingClientRect();
      const ta = document.querySelector('[data-next-chat] .nxr-main-row textarea')?.getBoundingClientRect();
      const send = document.querySelector('[data-next-chat] .nxr-main-row [data-control="send"], [data-next-chat] .nxr-main-row .send.stop')?.getBoundingClientRect();
      if (!attach || !ta || !send) return false;
      const cy = (r) => r.top + r.height / 2;
      return Math.abs(cy(attach) - cy(ta)) <= 6 && Math.abs(cy(ta) - cy(send)) <= 6;
    })();
    const headerTitleH = document.querySelector('.top .nx-word')?.getBoundingClientRect().height ?? 0;
    const moreBtn = !!document.querySelector('.top [data-next-chat-more]');
    const contextMeterShown = !!document.querySelector('[data-next-chat] [data-context-meter]');
    const actsBox = document.querySelector('[data-next-chat] [data-role="user"] > [data-user-acts]')?.getBoundingClientRect();
    return {
      over, small, logoShown, hasGround: !!ground, skyScene, hasSky, suggestCount,
      composerW: compRect ? Math.round(compRect.width) : 0, edgeDiff, sameRow, quietOverlap,
      headerTitleH: Math.round(headerTitleH), moreBtn, contextMeterShown,
      actsW: actsBox ? Math.round(actsBox.width) : -1,
      theme: document.documentElement.dataset.theme,
    };
  }, phone);
}

async function applyLight(page) {
  await page.emulateMedia({ colorScheme: 'light' });
  await page.evaluate(() => {
    try { localStorage.setItem('noevia.v2.themeNext', JSON.stringify('light')); } catch { /* none */ }
  });
  await page.reload({ waitUntil: 'domcontentloaded' });
  await page.locator('[data-next-chat]').waitFor({ timeout: 15000 });
}

async function applyDark(page) {
  await page.emulateMedia({ colorScheme: 'dark' });
  await page.evaluate(() => {
    try { localStorage.setItem('noevia.v2.themeNext', JSON.stringify('dark')); } catch { /* none */ }
  });
  await page.reload({ waitUntil: 'domcontentloaded' });
  await page.locator('[data-next-chat]').waitFor({ timeout: 15000 });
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

    // Hold a slow SSE stream when sending so we genuinely capture the live writing picture & Stop button.
    await page.route('**/api/chat/stream*', async (route) => {
      const body = [
        'event: status\ndata: {"phase":"generating"}\n\n',
        'event: delta\ndata: {"content":"Checking the planting calendar for spring — basil starts indoors first, "}\n\n',
      ].join('');
      await route.fulfill({
        status: 200,
        headers: { 'content-type': 'text/event-stream', 'cache-control': 'no-store' },
        body,
      });
    });

    // 1. Empty new chat (dark)
    await page.goto(`${base}/next#/chat`);
    await page.locator('[data-next-chat]').waitFor({ timeout: 20000 });
    await page.waitForTimeout(1000);
    await page.screenshot({ path: path.join(OUT, `chat-new-${at}-dark.png`) });
    const newInfo = await inspect(page, phone);
    check(newInfo.hasGround && newInfo.hasSky, `${at}: living sky canvas renders behind chat`);
    check(newInfo.skyScene === 'planet', `${at}: quiet picture is living Saturn (planet)`, newInfo.skyScene);
    check(!newInfo.logoShown, `${at}: old small logo is hidden`);
    check(newInfo.suggestCount === 3, `${at}: three starter glass chips shown`, newInfo.suggestCount);
    check(newInfo.sameRow, `${at}: +, words, Send stand on ONE row`);
    check(!newInfo.quietOverlap, `${at}: Tools and model chips do not overlap`);
    check(newInfo.over <= 0, `${at}: new chat fits window`, newInfo.over);
    if (!phone) check(newInfo.composerW >= 620, `${at}: desktop new chat box is wide (>=620px)`, newInfo.composerW);
    if (phone) {
      check(newInfo.small.length === 0, `${at}: new chat tap targets >= 44px`, newInfo.small);
      check(newInfo.edgeDiff && newInfo.edgeDiff.left <= 1 && newInfo.edgeDiff.right <= 1, `${at}: new chat box matches bar edges`, newInfo.edgeDiff);
    }

    // 2. Open existing chat (dark)
    await page.evaluate(() => { location.hash = '#/chat/qa-c2'; });
    await page.locator('[data-next-chat] .msg-u').first().waitFor({ timeout: 10000 });
    await page.waitForTimeout(800);
    await page.screenshot({ path: path.join(OUT, `chat-open-${at}-dark.png`) });
    const openInfo = await inspect(page, phone);
    check(openInfo.over <= 0, `${at}: open chat fits window`, openInfo.over);
    check(Math.abs(newInfo.composerW - openInfo.composerW) <= 1, `${at}: new & open chat box share exact width`, [newInfo.composerW, openInfo.composerW]);
    check(!openInfo.contextMeterShown, `${at}: chat memory 38% hidden below 70%`);
    check(openInfo.headerTitleH <= 30, `${at}: header title fits one line`, openInfo.headerTitleH);
    if (phone) {
      check(openInfo.moreBtn, `${at}: phone header collapses actions behind one button`);
      check(openInfo.actsW <= 1, `${at}: bubble icons hidden at rest on phone`, openInfo.actsW);
      await page.locator('[data-next-chat] .msg-u').first().click();
      await page.waitForTimeout(200);
      const afterTap = await inspect(page, phone);
      check(afterTap.actsW > 20, `${at}: bubble icons show on press`, afterTap.actsW);
      await page.screenshot({ path: path.join(OUT, `chat-open-${at}-bubble-open.png`) });
    }

    // 3. Light mode (new chat & open chat)
    await applyLight(page);
    await page.evaluate(() => { location.hash = '#/chat'; });
    await page.locator('[data-next-chat] .greet h1').waitFor({ timeout: 10000 });
    await page.waitForTimeout(700);
    await page.screenshot({ path: path.join(OUT, `chat-new-${at}-light.png`) });
    check((await inspect(page, phone)).theme === 'light', `${at}: light theme painted on new chat`);

    await page.evaluate(() => { location.hash = '#/chat/qa-c2'; });
    await page.locator('[data-next-chat] .msg-u').first().waitFor({ timeout: 10000 });
    await page.waitForTimeout(700);
    await page.screenshot({ path: path.join(OUT, `chat-open-${at}-light.png`) });

    // 4. Writing an answer (dark & light) via stub streaming reply
    await applyDark(page);
    await page.evaluate(() => { location.hash = '#/chat'; });
    await page.locator('[data-next-chat] .nxr-main-row textarea').waitFor({ timeout: 10000 });
    await page.locator('[data-next-chat] .nxr-main-row textarea').fill('Plan my spring balcony pots');
    await page.locator('[data-next-chat] [data-control="send"]').click();
    await page.waitForTimeout(600);
    await page.screenshot({ path: path.join(OUT, `chat-writing-${at}-dark.png`) });
    const writeSky = await page.locator('[data-next-chat-ground]').getAttribute('data-chat-sky');
    check(writeSky === 'write' || writeSky === 'weigh' || writeSky === 'planet', `${at}: writing sky set cleanly`, writeSky);

    await applyLight(page);
    await page.waitForTimeout(400);
    await page.screenshot({ path: path.join(OUT, `chat-writing-${at}-light.png`) });

    // 5. 320px narrow phone check (dark & light)
    if (phone) {
      await applyDark(page);
      await page.setViewportSize({ width: 320, height: 700 });
      await page.evaluate(() => { location.hash = '#/chat'; });
      await page.waitForTimeout(600);
      const n320 = await inspect(page, phone);
      check(n320.over <= 0, '320px: new chat has no horizontal overflow', n320.over);
      check(n320.edgeDiff && n320.edgeDiff.left <= 1 && n320.edgeDiff.right <= 1, '320px: box matches bar edges', n320.edgeDiff);
      await page.screenshot({ path: path.join(OUT, 'chat-new-320-dark.png') });

      await applyLight(page);
      await page.waitForTimeout(400);
      await page.screenshot({ path: path.join(OUT, 'chat-new-320-light.png') });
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
