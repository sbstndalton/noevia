#!/usr/bin/env node
// Browser suite for next/ours-2 (Projects, Spaces, Assistants, Settings sections, Account colours-only, Search with memory).
// Uses made-up stub data only; never touches the Diary or any real account/data.
'use strict';
const fs = require('node:fs');
const path = require('node:path');
const { spawn } = require('node:child_process');
const { takePort } = require('./ports.cjs');

const DIST = path.resolve(process.env.QA_DIST || path.join(__dirname, '..', 'dist'));
const OUT = path.resolve(process.env.QA_SHOTS || path.join(__dirname, '..', '..', 'reports', 'next-ours'));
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
      QA_SKILLS: '1',
      QA_TRY_NEW: '1',
      QA_NEXT: '1',
      QA_NOVIE_TAB: '1',
      QA_FRAMING: '1',
    },
    stdio: ['ignore', 'ignore', 'pipe'],
  });
  let stderr = '';
  child.stderr.on('data', (chunk) => {
    stderr = (stderr + chunk.toString('utf8')).slice(-4096);
  });
  let exitInfo = null;
  child.once('exit', (code, signal) => { exitInfo = { code, signal }; });
  let ready = false;
  for (let i = 0; i < 100; i += 1) {
    if (exitInfo) break;
    try {
      if ((await fetch(`${base}/api/ready`)).status < 500) { ready = true; break; }
    } catch { /* not up yet */ }
    await new Promise((r) => setTimeout(r, 100));
  }
  if (!ready) {
    child.kill();
    const why = exitInfo ? `exited (${exitInfo.code ?? exitInfo.signal})` : 'timed out waiting for /api/ready';
    const detail = stderr.trim() ? `: ${stderr.trim()}` : '';
    throw new Error(`v2-stub-server ${why} on port ${port}${detail}`);
  }
  return { child, base };
}

async function contrastOf(locator) {
  return locator.evaluate((el) => {
    const parse = (s) => {
      const m = s.match(/rgba?\(([^)]+)\)/);
      if (!m) return null;
      const p = m[1].split(/[\s,/]+/).filter(Boolean).map(Number);
      return [p[0], p[1], p[2], p.length > 3 ? p[3] : 1];
    };
    const over = (fg, bg) => {
      const a = fg[3] + bg[3] * (1 - fg[3]);
      if (a <= 0) return [0, 0, 0, 1];
      return [
        (fg[0] * fg[3] + bg[0] * bg[3] * (1 - fg[3])) / a,
        (fg[1] * fg[3] + bg[1] * bg[3] * (1 - fg[3])) / a,
        (fg[2] * fg[3] + bg[2] * bg[3] * (1 - fg[3])) / a,
        a,
      ];
    };
    const lin = (c) => { const v = c / 255; return v <= 0.04045 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4; };
    const lum = (c) => 0.2126 * lin(c[0]) + 0.7152 * lin(c[1]) + 0.0722 * lin(c[2]);
    let bg = [0, 0, 0, 0];
    let node = el;
    while (node && node.nodeType === 1) {
      const cs = getComputedStyle(node);
      const c = parse(cs.backgroundColor);
      if (c && c[3] > 0) bg = over(bg, c);
      node = node.parentElement;
    }
    const base = getComputedStyle(document.documentElement).getPropertyValue('--bg').trim();
    if (base.startsWith('#') && base.length === 7) {
      bg = over(bg, [parseInt(base.slice(1, 3), 16), parseInt(base.slice(3, 5), 16), parseInt(base.slice(5, 7), 16), 1]);
    }
    const fg = over(parse(getComputedStyle(el).color) || [255, 255, 255, 1], bg);
    const l1 = lum(fg), l2 = lum(bg);
    return { ratio: (Math.max(l1, l2) + 0.05) / (Math.min(l1, l2) + 0.05), opacity: Number(getComputedStyle(el).opacity) };
  });
}

async function inspectLayout(page, phone) {
  return page.evaluate((isPhone) => {
    const over = document.documentElement.scrollWidth - innerWidth;
    const seen = (e) => e.getClientRects().length > 0 && !e.closest('[inert],[aria-hidden="true"]');
    const box = document.querySelector('[data-settings-modal]') ?? document.querySelector('main') ?? document.body;
    const controls = [...box.querySelectorAll('button, a[href], [role="tab"], input:not([type="checkbox"],[type="radio"],[type="hidden"]), select')].filter(seen);
    const small = isPhone
      ? controls
        .filter((e) => e.getAttribute('role') !== 'switch')
        .filter((e) => {
          const r = e.getBoundingClientRect();
          return r.height < 43.5 || r.width < 43.5;
        })
        .map((e) => `${(e.getAttribute('aria-label') || e.innerText || e.tagName).trim().slice(0, 24)} ${Math.round(e.getBoundingClientRect().width)}x${Math.round(e.getBoundingClientRect().height)}`)
      : [];
    return { over, small, text: box.innerText || '' };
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
      reducedMotion: 'reduce',
      locale: 'en-GB',
    });
    await ctx.request.post(`${base}/api/auth/login/password`, { data: { username: 'qa-v2', password: 'qa-v2-password' } });
    const page = await ctx.newPage();
    page.on('pageerror', (e) => check(false, `${at}: pageerror ${String(e).slice(0, 160)}`));

    // Unlock Novie's made-up door so Search can read in-memory tasks/made files.
    const { key } = await (await fetch(`${base}/api/qa-novie-tab`, { method: 'POST', headers: { 'content-type': 'application/json' }, body: '{}' })).json();
    const cdp = await ctx.newCDPSession(page);
    await cdp.send('WebAuthn.enable');
    const { authenticatorId } = await cdp.send('WebAuthn.addVirtualAuthenticator', {
      options: { protocol: 'ctap2', transport: 'internal', hasResidentKey: true, hasUserVerification: true, isUserVerified: true, automaticPresenceSimulation: true },
    });
    await cdp.send('WebAuthn.addCredential', {
      authenticatorId,
      credential: { credentialId: Buffer.from(key.id, 'base64url').toString('base64'), isResidentCredential: false, rpId: 'localhost', privateKey: key.privateKey, signCount: 0 },
    });

    await page.goto(`${base}/next#/projects`);
    await page.locator('[data-projects-new]').waitFor({ timeout: 20000 });
    await page.waitForTimeout(700);
    await page.screenshot({ path: path.join(OUT, `projects-${at}-dark.png`) });
    let l = await inspectLayout(page, phone);
    check(l.over <= 0, `${at}: projects library fits window`, l.over);
    if (phone) check(l.small.length === 0, `${at}: projects library tap targets >= 44px`, l.small.slice(0, 6));

    // Project detail + disabled "Save instructions" contrast check
    await page.goto(`${base}/next#/projects/proj-qa1`);
    await page.locator('[data-project-title]').waitFor({ timeout: 10000 });
    await page.waitForTimeout(700);
    await page.screenshot({ path: path.join(OUT, `project-detail-${at}-dark.png`) });
    l = await inspectLayout(page, phone);
    check(l.over <= 0, `${at}: project detail fits window`, l.over);
    const instrCard = page.locator('[data-project-instructions]');
    if (await instrCard.count()) {
      const toggle = instrCard.locator('button[aria-expanded="false"]').first();
      if (await toggle.count()) {
        await toggle.click();
        await page.waitForTimeout(200);
      }
      const saveBtn = instrCard.locator('button:disabled').last();
      if (await saveBtn.count()) {
        const c = await contrastOf(saveBtn);
        check(c.opacity === 1 && c.ratio >= 4.5, `${at}: disabled Save instructions meets AA contrast`, c);
      }
    }

    // Spaces library -> first Space -> first page editor (write & preview)
    await page.goto(`${base}/next#/spaces`);
    await page.locator('[data-spaces-new]').waitFor({ timeout: 10000 });
    await page.waitForTimeout(600);
    await page.screenshot({ path: path.join(OUT, `spaces-${at}-dark.png`) });
    l = await inspectLayout(page, phone);
    check(l.over <= 0, `${at}: spaces library fits window`, l.over);
    if (phone) check(l.small.length === 0, `${at}: spaces library tap targets >= 44px`, l.small.slice(0, 6));

    const firstSpaceBtn = page.locator('ul button[aria-label^="Open "]').first();
    if (await firstSpaceBtn.count()) {
      await firstSpaceBtn.click();
      await page.locator('[data-column="page"] input[type="search"]').waitFor({ timeout: 10000 });
      await page.waitForTimeout(600);
      await page.screenshot({ path: path.join(OUT, `space-pages-${at}-dark.png`) });
      const firstPage = page.locator('ul > li > button').first();
      if (await firstPage.count()) {
        await firstPage.click();
        await page.locator('#space-page-title').waitFor({ timeout: 10000 });
        await page.waitForTimeout(500);
        await page.screenshot({ path: path.join(OUT, `space-editor-${at}-dark.png`) });
        l = await inspectLayout(page, phone);
        check(l.over <= 0, `${at}: space page editor fits window`, l.over);
        const previewBtn = page.locator('[role="group"] button', { hasText: /Preview/i }).first();
        if (await previewBtn.count()) {
          await previewBtn.click();
          await page.waitForTimeout(250);
          check((await previewBtn.getAttribute('aria-pressed')) === 'true', `${at}: space editor switches to preview`);
        }
      }
    }

    // Assistants list & detail
    await page.goto(`${base}/next#/assistants`);
    await page.locator('[data-assistants-new]').waitFor({ timeout: 10000 });
    await page.waitForTimeout(600);
    await page.screenshot({ path: path.join(OUT, `assistants-${at}-dark.png`) });
    l = await inspectLayout(page, phone);
    check(l.over <= 0, `${at}: assistants list fits window`, l.over);

    const firstAsstBtn = page.locator('ul button[aria-label^="Open "]').first();
    if (await firstAsstBtn.count()) {
      await firstAsstBtn.click();
      await page.locator('header h1').waitFor({ timeout: 10000 });
      await page.waitForTimeout(600);
      await page.screenshot({ path: path.join(OUT, `assistant-detail-${at}-dark.png`) });
      l = await inspectLayout(page, phone);
      check(l.over <= 0, `${at}: assistant detail fits window`, l.over);
    }

    // Settings sections (non-account dressed + account colours-only structure intact)
    if (phone) {
      await page.mouse.move(0, 0);
      await page.evaluate(() => { location.hash = '#/settings'; });
      await page.locator('[data-settings-page] .snav-list .snav-group > button').first().waitFor({ timeout: 10000 });
      await page.waitForTimeout(400);
      const row = await page.locator('[data-settings-page] .snav-list .snav-group > button').first().evaluate((el) => ({
        bg: getComputedStyle(el).backgroundColor,
        hover: el.matches(':hover'),
        active: el.matches(':active'),
      }));
      check(row.bg === 'rgba(0, 0, 0, 0)' || row.bg === 'transparent', 'phone: Settings group rows stay transparent over glass card', row);
    }
    const sections = phone
      ? [['settings-appearance', 'appearance'], ['settings-assistant', 'chat-assistant'], ['settings-privacy', 'privacy-data'], ['settings-account', 'accounts-ai']]
      : [['settings-appearance', 'appearance'], ['settings-assistant', 'assistant'], ['settings-memory', 'memory'], ['settings-privacy', 'privacy'], ['settings-about', 'about'], ['settings-account', 'account']];
    for (const [shot, slug] of sections) {
      await page.evaluate((s) => { location.hash = `#/settings/${s}`; }, slug);
      await page.locator('[data-settings-page]').waitFor({ timeout: 10000 });
      await page.waitForTimeout(600);
      await page.screenshot({ path: path.join(OUT, `${shot}-${at}-dark.png`) });
      l = await inspectLayout(page, phone);
      check(l.over <= 0, `${at}: ${shot} fits window`, l.over);
      if (phone && shot === 'settings-appearance') {
        const dupH1 = await page.locator('[data-settings-page] .sbody-only .sbody-head h1').evaluate((el) => {
          const r = el.getBoundingClientRect();
          return { w: Math.round(r.width), h: Math.round(r.height), text: el.textContent?.trim() || '' };
        });
        check(dupH1.w <= 1 && dupH1.h <= 1 && dupH1.text.length > 0, 'phone: duplicate Appearance h1 is visually hidden yet accessible', dupH1);
      }
      if (!phone && shot === 'settings-appearance') {
        const pad = await page.locator('[data-settings-page]').evaluate((el) => {
          const cs = getComputedStyle(el);
          return { left: parseFloat(cs.paddingLeft), right: parseFloat(cs.paddingRight) };
        });
        check(pad.left >= 24 && pad.right >= 24, 'computer: settings page keeps >= 24px side padding', pad);
      }
      if (shot === 'settings-account') {
        const acct = page.locator('[data-settings-section="account"]');
        check((await acct.count()) > 0, `${at}: account section present`);
        if (phone) {
          const toggle = acct.locator('button[aria-expanded="false"]').first();
          if (await toggle.count()) {
            await toggle.click();
            await page.waitForTimeout(300);
          }
        }
        const rad = await acct.locator('.bg-surface, [data-slot="card"]').first().evaluate((el) => getComputedStyle(el).borderRadius).catch(() => null);
        const cardRadius = await page.evaluate(() => getComputedStyle(document.documentElement).getPropertyValue('--nx-radius-card').trim());
        check(!rad || rad !== cardRadius, `${at}: account card radius stays untouched`, { rad, cardRadius });
      }
    }

    // Light / Paper mode spot check (Projects + Settings appearance & assistant)
    await page.emulateMedia({ colorScheme: 'light' });
    await page.evaluate(() => { location.hash = '#/projects'; });
    await page.locator('[data-projects-new]').waitFor({ timeout: 10000 });
    await page.waitForTimeout(500);
    await page.screenshot({ path: path.join(OUT, `projects-${at}-light.png`) });

    await page.evaluate((s) => { location.hash = `#/settings/${s}`; }, phone ? 'chat-assistant' : 'assistant');
    await page.locator('[data-settings-page]').waitFor({ timeout: 10000 });
    await page.waitForTimeout(500);
    await page.screenshot({ path: path.join(OUT, `settings-assistant-${at}-light.png`) });

    // True black (OLED) spot check: ensure contrast & glass stay legible on #000.
    await page.emulateMedia({ colorScheme: 'dark' });
    await page.evaluate(() => { document.documentElement.setAttribute('data-oled', ''); location.hash = '#/projects'; });
    await page.locator('[data-projects-new]').waitFor({ timeout: 10000 });
    await page.waitForTimeout(400);
    await page.screenshot({ path: path.join(OUT, `projects-${at}-oled.png`) });
    await page.evaluate((s) => { location.hash = `#/settings/${s}`; }, phone ? 'chat-assistant' : 'assistant');
    await page.locator('[data-settings-page]').waitFor({ timeout: 10000 });
    await page.waitForTimeout(400);
    await page.screenshot({ path: path.join(OUT, `settings-assistant-${at}-oled.png`) });
    await page.evaluate(() => { document.documentElement.removeAttribute('data-oled'); });

    // Search: Diary word finds nothing; page renders cleanly
    await page.evaluate(() => { location.hash = '#/agents/more/search'; });
    const searchInput = page.locator('[data-next-search-input]');
    await searchInput.waitFor({ timeout: 10000 });
    await searchInput.fill('diary-only-secret-word');
    await page.locator('[data-next-search-empty]').waitFor({ timeout: 5000 });
    check(await page.locator('[data-next-search-hit]').count() === 0, `${at}: search finds nothing for Diary-only word`);
    await page.screenshot({ path: path.join(OUT, `search-${at}-dark.png`) });

    // 320 px narrow phone overflow check on Projects, Spaces & Settings
    if (phone) {
      await page.setViewportSize({ width: 320, height: 700 });
      for (const h of ['#/projects', '#/projects/proj-qa1', '#/spaces', '#/settings/appearance', '#/settings/chat-assistant']) {
        await page.evaluate((x) => { location.hash = x; }, h);
        await page.waitForTimeout(500);
        const over320 = await page.evaluate(() => document.documentElement.scrollWidth - innerWidth);
        check(over320 <= 0, `320px: ${h} has no horizontal overflow`, over320);
      }
      await page.screenshot({ path: path.join(OUT, 'settings-320px-dark.png') });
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
    await Promise.all([walk(browser, 'phone', true), walk(browser, 'computer', false)]);
  } finally {
    await browser.close();
  }
  console.log(`${passed} passed, ${failed} failed`);
  process.exit(failed ? 1 : 0);
})();
