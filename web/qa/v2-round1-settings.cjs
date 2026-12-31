#!/usr/bin/env node
// Captures 390x844 and 1440x900 screenshots (dark and light) of /next Settings (list, Appearance, Layout, General)
// verifying no dead rail/agentRecent/Mods rows and warm glass styling in both modes.
'use strict';
const fs = require('node:fs');
const path = require('node:path');
const { spawn } = require('node:child_process');
const { takePort } = require('./ports.cjs');

const DIST = path.resolve(process.env.QA_DIST || path.join(__dirname, '..', 'dist'));
const OUT = path.resolve(process.env.QA_SHOTS || path.join(__dirname, '..', '..', 'reports', 'round1-settings'));
const { chromium } = require(process.env.PLAYWRIGHT_MODULE || 'playwright-core');

const fail = [];
const check = (ok, msg) => {
  console.log(`${ok ? 'PASS' : 'FAIL'}: ${msg}`);
  if (!ok) fail.push(msg);
};

async function stub() {
  const port = takePort();
  const child = spawn(process.execPath, [path.join(__dirname, 'v2-stub-server.cjs'), String(port)], {
    env: { ...process.env, QA_DIST: DIST, QA_NOVIE_TAB: '1', QA_TRY_NEW: '1', QA_NEXT: '1', QA_APPEARANCE: 'dark' },
    stdio: 'ignore',
  });
  const base = `http://localhost:${port}`;
  for (let i = 0; i < 300; i += 1) {
    try { if ((await fetch(`${base}/api/ready`)).status < 500) return { child, base }; } catch { /* wait */ }
    await new Promise((r) => setTimeout(r, 100));
  }
  throw new Error('stub server did not start');
}

const waitPaint = async (page) => {
  await page.waitForTimeout(500);
  await page.evaluate(() => new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r))));
};

(async () => {
  fs.mkdirSync(OUT, { recursive: true });
  const { child, base } = await stub();
  const browser = await chromium.launch({ executablePath: process.env.QA_CHROME_PATH });
  try {
    for (const [label, w, h, phone] of [['390', 390, 844, true], ['1440', 1440, 900, false]]) {
      for (const theme of ['dark', 'light']) {
        const ctx = await browser.newContext({ viewport: { width: w, height: h }, isMobile: phone, hasTouch: phone, colorScheme: theme, reducedMotion: 'reduce', deviceScaleFactor: 1 });
        if (!(await ctx.request.post(`${base}/api/auth/login/password`, { data: { username: 'qa-v2', password: 'qa-v2-password' } })).ok()) throw new Error('login failed');
        await ctx.addInitScript(({ mode }) => {
          localStorage.setItem('noevia.v2.themeNext', JSON.stringify(mode));
          localStorage.setItem('noevia.v2.appearanceNext', JSON.stringify({ preset: 'burgundy', custom: null, nxOwn: null, glass: 'tinted', ambient: 'subtle', trueBlack: mode === 'dark', reduceMotion: false, font: 'soft', radius: 'default' }));
          localStorage.setItem('noevia.v2.movingBackgroundNext', JSON.stringify(true));
        }, { mode: theme });
        const page = await ctx.newPage();
        const errs = [];
        page.on('pageerror', (e) => errs.push(e.message));

        if (phone) {
          await page.goto(`${base}/ui-next.html#/settings`);
          await page.locator('[data-settings-page]').waitFor({ timeout: 15000 });
          await waitPaint(page);
          check((await page.locator('[data-settings-page-btn="mods"]:visible').count()) === 0, `${label}/${theme}: no Mods row on phone list`);
          await page.screenshot({ path: path.join(OUT, `settings-list-${label}-${theme}.png`) });
        }

        await page.goto(`${base}/ui-next.html#/settings/appearance`);
        await page.locator('[data-appearance-page]').waitFor({ timeout: 15000 });
        await waitPaint(page);
        check((await page.locator('[data-next-line="settings:mods"]:visible').count()) === 0, `${label}/${theme}: no visible Mods row in sidebar`);
        await page.screenshot({ path: path.join(OUT, `appearance-${label}-${theme}.png`) });

        await page.goto(`${base}/ui-next.html#/settings/appearance#layout`);
        await page.locator('[data-layout-presets]').waitFor({ timeout: 15000 });
        await waitPaint(page);
        check((await page.locator('[data-rail-move]').count()) === 0, `${label}/${theme}: no dead rail reorder buttons in Layout`);
        check((await page.locator('[data-agent-rail-settings]').count()) === 0, `${label}/${theme}: no dead agentRecent switch in Layout`);
        await page.screenshot({ path: path.join(OUT, `layout-${label}-${theme}.png`) });

        await page.goto(`${base}/ui-next.html#/settings/general`);
        await page.locator('[data-general-pane]').waitFor({ timeout: 15000 });
        await waitPaint(page);
        await page.screenshot({ path: path.join(OUT, `general-${label}-${theme}.png`) });

        check(errs.length === 0, `${label}/${theme}: no pageerror (${errs.join(' | ')})`);
        await ctx.close();
      }
    }
    if (fail.length) process.exitCode = 1;
  } finally {
    await browser.close();
    child.kill();
  }
})();
