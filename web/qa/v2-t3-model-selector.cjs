#!/usr/bin/env node
// Chromium QA verification + screenshots for Screen 4: H15 stateless ProviderModelPicker on Chat & Projects.
// Verifies 390x844 (mobile touch) and 1440x900 (desktop) in Dark and Paper/Matcha light themes:
//   - Chat (?t3ModelSelector=1): verifies active theme/preset, opens native popover, Home listed #1 before Auto/Cloud,
//     selects model, Escape closes.
//   - Diary (#/diary): verifies ZERO cloud model picker / ZERO [data-model-selector-scope] controls and ZERO /api/providers* fetches.
//   - Zero page errors, zero horizontal overflow, >=44px touch targets at 390x844.
// Usage: npm run build && QA_SHOTS=<dir> node qa/v2-t3-model-selector.cjs
'use strict';
const path = require('node:path');
const fs = require('node:fs');
const { spawn } = require('node:child_process');
const { takePort } = require('./ports.cjs');

const ROOT = path.join(__dirname, '..');
const DIST = path.resolve(process.env.QA_DIST || path.join(ROOT, 'dist'));
const SHOTS = process.env.QA_SHOTS || '';
const { chromium } = require(process.env.PLAYWRIGHT_MODULE || 'playwright');

let failed = 0;
const check = (ok, msg) => {
  if (!ok) failed += 1;
  console.log(`${ok ? 'PASS' : 'FAIL'}: ${msg}`);
};

async function startStub() {
  const port = takePort();
  const base = `http://127.0.0.1:${port}`;
  const child = spawn(process.execPath, [path.join(__dirname, 'v2-stub-server.cjs'), String(port)], {
    env: {
      ...process.env,
      QA_DIST: DIST,
      QA_PER_CHAT_MODEL: '1',
      QA_AI_PANE: '1',
      QA_DIARY_TALK: '1',
    },
    stdio: 'ignore',
  });
  for (let i = 0; i < 100; i += 1) {
    try {
      if ((await fetch(`${base}/api/ready`)).status < 500) return { child, base };
    } catch { /* wait */ }
    await new Promise((r) => setTimeout(r, 100));
  }
  child.kill();
  throw new Error('stub server did not start');
}

const stopStub = (child) => new Promise((r) => { child.once('exit', r); child.kill(); });

async function shot(page, name) {
  if (!SHOTS) return;
  fs.mkdirSync(SHOTS, { recursive: true });
  const file = path.join(SHOTS, `${name}.png`);
  await page.screenshot({ path: file, fullPage: false });
  console.log(`SHOT: ${file}`);
}

async function signIn(page) {
  await page.locator('textarea, input[autocomplete^="username"], button:has-text("Use a password instead")').first().waitFor({ state: 'visible', timeout: 30000 });
  if (await page.locator('textarea').count()) return;
  const use = page.getByRole('button', { name: 'Use a password instead' });
  if (await use.count()) await use.click();
  await page.locator('input[autocomplete^="username"]').fill('qa-v2');
  await page.locator('input[autocomplete="current-password"]').fill('qa-v2-password');
  await page.locator('button[type=submit]').click();
  await page.waitForTimeout(1000);
  const later = page.getByRole('button', { name: 'Set up later' });
  if (await later.count()) {
    await later.click();
    await page.waitForTimeout(500);
  }
}

const VIEWPORTS = [
  { name: '390x844', width: 390, height: 844, phone: true },
  { name: '1440x900', width: 1440, height: 900, phone: false },
];

const THEMES = [
  { name: 'dark', colorScheme: 'dark', themeValue: 'dark', preset: 'burgundy', appearance: { preset: 'burgundy', trueBlack: true } },
  { name: 'paper', colorScheme: 'light', themeValue: 'light', preset: 'matcha', appearance: { preset: 'matcha', trueBlack: false } },
];

async function runCase(browser, base, vp, theme) {
  const tag = `${vp.name}-${theme.name}`;
  const ctx = await browser.newContext({
    viewport: { width: vp.width, height: vp.height },
    colorScheme: theme.colorScheme,
    isMobile: vp.phone,
    hasTouch: vp.phone,
    deviceScaleFactor: vp.phone ? 2 : 1,
    reducedMotion: 'reduce',
    locale: 'en-US',
  });
  await ctx.addInitScript(({ themeValue, appearance }) => {
    try {
      localStorage.setItem('noevia.v2.theme', JSON.stringify(themeValue));
      localStorage.setItem('noevia.v2.themeNext', JSON.stringify(themeValue));
      localStorage.setItem('noevia.v2.appearance', JSON.stringify(appearance));
      localStorage.setItem('noevia.v2.appearanceNext', JSON.stringify(appearance));
      localStorage.setItem('noevia.v2.t3ModelSelector', '1');
    } catch { /* ignore */ }
  }, theme);

  const page = await ctx.newPage();
  const pageErrors = [];
  let diaryProviderHits = [];
  let watchingDiary = false;
  page.on('pageerror', (e) => pageErrors.push(String(e)));
  page.on('request', (req) => {
    if (!watchingDiary) return;
    try {
      const p = new URL(req.url()).pathname;
      if (p.startsWith('/api/providers') || p.startsWith('/api/cli-providers')) {
        diaryProviderHits.push(p);
      }
    } catch { /* ignore */ }
  });

  try {
    await page.goto(`${base}/ui-v2.html?t3ModelSelector=1#/chat`);
    await signIn(page);
    await page.goto(`${base}/ui-v2.html?t3ModelSelector=1#/chat`);

    const trigger = page.locator('[data-model-selector-scope="chat"] [data-chat-provider-model-picker="true"]').first();
    await trigger.waitFor({ state: 'visible', timeout: 15000 });
    await page.waitForTimeout(300);

    // Verify theme & preset genuinely applied (no ignored noevia.v2.family key).
    const appliedTheme = await page.evaluate(() => ({
      theme: document.documentElement.dataset.theme || '',
      preset: document.documentElement.dataset.preset || '',
    }));
    check(appliedTheme.theme === theme.themeValue, `${tag} theme applied (${appliedTheme.theme})`);
    check((appliedTheme.preset || 'burgundy') === theme.preset, `${tag} preset applied (${appliedTheme.preset || 'burgundy'})`);

    // Touch target & overflow check on closed Chat screen.
    const preMetrics = await page.evaluate(() => {
      const btn = document.querySelector('[data-model-selector-scope="chat"] [data-chat-provider-model-picker="true"]');
      const rect = btn ? btn.getBoundingClientRect() : { height: 0 };
      return { overflow: document.documentElement.scrollWidth - window.innerWidth, btnHeight: rect.height };
    });
    check(preMetrics.overflow <= 0, `${tag} chat: zero horizontal overflow (${preMetrics.overflow})`);
    if (vp.phone) {
      check(preMetrics.btnHeight >= 44, `${tag} chat: mobile trigger height >= 44px (${preMetrics.btnHeight})`);
    }

    // Open H15 native popover and verify Home #1 ordering.
    await trigger.click();
    const content = page.locator('[data-model-selector-scope="chat"] [data-model-picker-content]').first();
    await content.waitFor({ state: 'visible', timeout: 8000 });
    await page.waitForTimeout(250);

    const ordering = await page.evaluate(() => {
      const c = document.querySelector('[data-model-selector-scope="chat"] [data-model-picker-content]');
      if (!c) return { groups: [], buttons: [] };
      const groups = [...c.querySelectorAll(':scope > [role="group"]')].map((g) => g.getAttribute('aria-label'));
      const buttons = [...c.querySelectorAll('button')].map((b) => ({
        text: (b.textContent || '').trim(),
        disabled: b.disabled,
        rectH: b.getBoundingClientRect().height,
      }));
      return { groups, buttons };
    });
    check(ordering.groups[0] === 'Home', `${tag} chat: Home group is #1 (${JSON.stringify(ordering.groups)})`);
    check(ordering.buttons.length >= 2, `${tag} chat: model options rendered (${ordering.buttons.length})`);
    if (vp.phone) {
      const minH = Math.min(...ordering.buttons.map((b) => b.rectH));
      check(minH >= 44, `${tag} chat: mobile option buttons >= 44px (${minH})`);
    }
    await shot(page, `s4-chat-open-${tag}`);

    // Select first enabled Home model, verify popover stays cleanly styled (TraitsPicker if reasoning), then Escape closes.
    const firstHome = page.locator('[data-model-selector-scope="chat"] [role="group"][aria-label="Home"] button:not([disabled])').first();
    await firstHome.click();
    await page.waitForTimeout(250);
    await shot(page, `s4-chat-selected-${tag}`);

    // Press Escape to close popover.
    await page.keyboard.press('Escape');
    await page.waitForTimeout(200);
    const closedAfterEsc = await page.evaluate(() => {
      const pop = document.querySelector('[data-model-selector-scope="chat"] [popover]');
      return pop ? !pop.matches(':popover-open') : true;
    });
    check(closedAfterEsc, `${tag} chat: Escape closes popover cleanly`);

    // Check Diary screen (#/diary) has ZERO cloud model picker / ZERO unwired picker and ZERO /api/providers* fetches.
    diaryProviderHits = [];
    watchingDiary = true;
    await page.goto(`${base}/ui-v2.html?t3ModelSelector=1#/diary`);
    await page.waitForTimeout(800);
    watchingDiary = false;

    const diaryState = await page.evaluate(() => ({
      pickerCount: document.querySelectorAll('[data-chat-provider-model-picker="true"], [data-model-selector-scope]').length,
      overflow: document.documentElement.scrollWidth - window.innerWidth,
    }));
    check(diaryState.pickerCount === 0, `${tag} diary: zero unwired/cloud model pickers (${diaryState.pickerCount})`);
    check(diaryProviderHits.length === 0, `${tag} diary: zero /api/providers* fetches (${JSON.stringify(diaryProviderHits)})`);
    check(diaryState.overflow <= 0, `${tag} diary: zero horizontal overflow (${diaryState.overflow})`);
    await shot(page, `s4-diary-${tag}`);

    check(pageErrors.length === 0, `${tag}: zero page errors (${pageErrors.join('; ')})`);
  } finally {
    watchingDiary = false;
    await ctx.close();
  }
}

async function main() {
  const { child, base } = await startStub();
  const executablePath = process.env.QA_CHROME_PATH || undefined;
  const browser = await chromium.launch({ headless: true, ...(executablePath ? { executablePath } : {}) });
  try {
    for (const vp of VIEWPORTS) {
      for (const theme of THEMES) {
        await runCase(browser, base, vp, theme);
      }
    }
  } finally {
    await browser.close();
    await stopStub(child);
  }
  console.log(failed ? `FAILED (${failed} check(s))` : 'PASS: all Screen 4 QA checks passed');
  process.exit(failed ? 1 : 0);
}

main().catch((err) => {
  console.error(err);
  process.exit(1);
});
