#!/usr/bin/env node
// Serial Chromium QA for Working-Before-Pretty UI-B16, UI-B18, UI-B11, and UI-B12:
// - UI-B16: Locked-Novie sidebar hides "Stop earlier tasks" and Novie actions across desktop & phone
// - UI-B18: Slim vertical rail buttons expose title/aria-label + styled hover/focus tooltip (>= 7:1 contrast in dark & Paper light), fold flips Collapse <-> Expand
// - UI-B11: /next Novie Main Thread header renders real split-brain pill (data-novie-context-meter) outside Tasks list when unlocked+awake, hidden with 0 /api/engine/* calls when locked/sleeping
// - UI-B12: Make (#/agents/more/made) shows calm Her shelf (data-her-shelf) inside Hers with zero counts/badges/reminders/ranking/seeded items, hidden when sleeping
// Covers Desktop 1440x900 & Phone 390x844 in Dark & Paper light, 0 horizontal overflow, 0 empty alerts, 0 pageerrors.
'use strict';

const fs = require('node:fs');
const path = require('node:path');
const { spawn } = require('node:child_process');
const { takePort } = require('./ports.cjs');

const DIST = path.resolve(process.env.QA_DIST || path.join(__dirname, '..', 'dist'));
const OUT = path.resolve(process.env.QA_SHOTS || path.join(__dirname, '..', '..', 'reports', 'wbp-sidebar-context-shelf'));
const { chromium } = require(process.env.PLAYWRIGHT_MODULE || 'playwright-core');

let passed = 0;
let failed = 0;
const check = (ok, what, seen) => {
  if (ok) passed += 1;
  else failed += 1;
  console.log(`${ok ? 'PASS' : 'FAIL'}: ${what}${ok || seen === undefined ? '' : ` ${JSON.stringify(seen)}`}`);
  return ok;
};

const parseRgb = (s) => {
  const m = String(s).match(/rgba?\((\d+),\s*(\d+),\s*(\d+)(?:,\s*([\d.]+))?\)/);
  if (!m) return null;
  return { r: +m[1], g: +m[2], b: +m[3], a: m[4] === undefined ? 1 : +m[4] };
};
const lum = ({ r, g, b }) => {
  const c = (v) => { const n = v / 255; return n <= 0.03928 ? n / 12.92 : ((n + 0.055) / 1.055) ** 2.4; };
  return 0.2126 * c(r) + 0.7152 * c(g) + 0.0722 * c(b);
};
const contrast = (fg, bg) => {
  const l1 = lum(fg);
  const l2 = lum(bg);
  return (Math.max(l1, l2) + 0.05) / (Math.min(l1, l2) + 0.05);
};

function startStub() {
  const port = takePort();
  const base = `http://localhost:${port}`;
  const child = spawn(process.execPath, [path.join(__dirname, 'v2-stub-server.cjs'), String(port)], {
    env: {
      ...process.env,
      QA_DIST: DIST,
      AGENTS_BACKEND: '1',
      QA_RUNNING_AGENTS: '1',
      QA_AGENT_STATES: '1',
      QA_CODE: '1',
      QA_TRY_NEW: '1',
      QA_NEXT: '1',
      QA_NOVIE_TAB: '1',
      QA_NOVIE_SCREEN: 'live',
      QA_WORKSPACES: 'novies-place',
      QA_ENGINE_VIEW: '1',
      QA_FRAMING: '1',
    },
    stdio: 'ignore',
  });
  return { base, child };
}

async function waitUp(base) {
  for (let i = 0; i < 100; i += 1) {
    try { if ((await fetch(`${base}/api/ready`)).status < 500) return; } catch { /* wait */ }
    await new Promise((r) => setTimeout(r, 100));
  }
  throw new Error('stub did not start');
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
  await page.locator('[data-novie-unlock], [data-novie-tab="open"]').first().waitFor({ timeout: 20000 }).catch(() => {});
  const lock = page.locator('[data-novie-unlock]');
  if (await lock.count()) {
    const btn = lock.last();
    await btn.waitFor({ state: 'visible', timeout: 10000 }).catch(() => {});
    for (let i = 0; i < 20; i += 1) {
      if (!(await lock.count())) break;
      if (await btn.isEnabled({ timeout: 500 }).catch(() => false)) break;
      await page.waitForTimeout(100);
    }
    if (await lock.count()) await btn.click({ timeout: 5000 }).catch(() => {});
  }
  await page.locator('[data-novie-tab="open"]').first().waitFor({ timeout: 15000 });
  await page.waitForTimeout(500);
}

async function routeEngineSplit(ctx) {
  await ctx.route(/\/api\/engine\/brain-mode(?:\?|$)/, (r) => r.fulfill({
    json: { state: 'ready', running: 'split', model: { id: 'qa-model' } },
  }));
  await ctx.route(/\/api\/engine\/devices(?:\?|$)/, (r) => r.fulfill({
    json: {
      measuredAt: new Date().toISOString(),
      machines: [],
      activity: [{
        model: 'qa-model',
        machineId: 'local',
        state: 'busy',
        tokensPerSecond: 18,
        slots: [
          { id: 0, contextUsed: 32, contextSize: 100 },
          { id: 1, contextUsed: 64, contextSize: 100 },
        ],
      }],
    },
  }));
}

async function checkHygiene(page, label) {
  const res = await page.evaluate(() => ({
    overflowX: document.documentElement.scrollWidth - window.innerWidth,
    emptyAlerts: [...document.querySelectorAll('[role="alert"]')].filter((e) => !(e.textContent || '').trim()).length,
  }));
  check(res.overflowX <= 0, `${label}: zero horizontal overflow`, res.overflowX);
  check(res.emptyAlerts === 0, `${label}: zero empty alerts`, res.emptyAlerts);
}

async function runDesktop(browser) {
  const { base, child } = startStub();
  let ctx;
  try {
    await waitUp(base);
    ctx = await browser.newContext({ viewport: { width: 1440, height: 900 }, colorScheme: 'dark', reducedMotion: 'reduce', locale: 'en-GB' });
    await ctx.request.post(`${base}/api/auth/login/password`, { data: { username: 'qa-v2', password: 'qa-v2-password' } });
    await routeEngineSplit(ctx);

    const page = await ctx.newPage();
    page.on('pageerror', (e) => check(false, `desktop pageerror: ${e.message}`));

    // 1. UI-B16 + UI-B11 locked: zero Stop earlier tasks, zero context meter, zero /api/engine/* calls.
    const lockedEngineHits = [];
    const onReq = (req) => {
      if (/\/api\/engine\/(brain-mode|devices)/.test(req.url())) lockedEngineHits.push(req.url());
    };
    page.on('request', onReq);
    await page.goto(`${base}/next#/agents`);
    await page.locator('[data-next-side]').waitFor({ timeout: 20000 });
    await page.waitForTimeout(400);

    const lockedCheck = await page.evaluate(() => ({
      stopCount: document.querySelectorAll('[data-next-side] [data-agent-stop]').length,
      stopText: /Stop earlier tasks/i.test(document.querySelector('[data-next-side]')?.innerText || ''),
      meterCount: document.querySelectorAll('[data-novie-context-meter]').length,
      shelfCount: document.querySelectorAll('[data-her-shelf]').length,
    }));
    check(lockedCheck.stopCount === 0 && !lockedCheck.stopText, 'desktop locked Novie sidebar hides Stop earlier tasks', lockedCheck);
    check(lockedCheck.meterCount === 0 && lockedEngineHits.length === 0, 'desktop locked Novie hides context meter with 0 engine fetches', { lockedCheck, lockedEngineHits });
    check(lockedCheck.shelfCount === 0, 'desktop locked Novie hides Her shelf', lockedCheck);
    await checkHygiene(page, 'desktop-locked-dark');
    await page.screenshot({ path: path.join(OUT, 'desktop-locked-dark.png') });
    page.off('request', onReq);

    // 2. Unlock: verify UI-B18 rail tooltips & fold toggle + UI-B11 split-brain pill in Dark & Paper Light.
    await unlockWithPasskey(ctx, page, base);
    await page.evaluate(() => { location.hash = '#/agents'; });
    await page.locator('[data-novie-context-meter]').waitFor({ timeout: 15000 });
    await page.waitForTimeout(300);

    const meterInfo = await page.evaluate(() => {
      const m = document.querySelector('[data-novie-context-meter]');
      return {
        mode: m?.getAttribute('data-context-mode'),
        text: m?.textContent?.trim(),
        slots: [...(m?.querySelectorAll('[role="meter"]') || [])].map((s) => s.getAttribute('aria-valuenow')),
        insideTasks: Boolean(m?.closest('[data-next-tasks]')),
      };
    });
    check(meterInfo.mode === 'split' && meterInfo.slots.join(',') === '32,64' && !meterInfo.insideTasks, 'desktop Novie Main Thread shows split-brain pill outside Tasks list', meterInfo);

    // UI-B18 fold toggle & rail button tooltips
    const fold = page.locator('[data-side-fold]');
    const initFold = await fold.evaluate((el) => ({ expanded: el.getAttribute('aria-expanded'), label: el.getAttribute('aria-label'), title: el.getAttribute('title') }));
    check(initFold.expanded === 'true' && initFold.label === 'Collapse' && initFold.title === 'Collapse', 'fold button starts expanded with Collapse label/title', initFold);
    await fold.click();
    await page.waitForTimeout(250);
    const slimFold = await fold.evaluate((el) => ({ expanded: el.getAttribute('aria-expanded'), label: el.getAttribute('aria-label'), title: el.getAttribute('title') }));
    check(slimFold.expanded === 'false' && slimFold.label === 'Expand' && slimFold.title === 'Expand', 'fold button flips to collapsed Expand label/title', slimFold);

    const railAttrs = await page.locator('.vrail-btn').evaluateAll((els) => els.map((e) => ({
      id: e.dataset.nextPlace,
      title: e.getAttribute('title'),
      aria: e.getAttribute('aria-label'),
    })));
    check(railAttrs.length >= 4 && railAttrs.every((r) => r.title && r.aria === r.title), 'every slim rail button exposes matching title & aria-label', railAttrs);

    // Hover a rail button to verify styled tooltip renders cleanly with >= 7:1 contrast in dark & light.
    await page.locator('.vrail-btn[data-next-place="tasks"]').hover();
    await page.waitForTimeout(300);
    const tipDark = await page.evaluate(() => {
      const tip = document.querySelector('.nx-vrail-tooltip');
      if (!tip) return null;
      const cs = getComputedStyle(tip);
      return { text: tip.textContent?.trim(), color: cs.color, bg: cs.backgroundColor, overflowX: document.documentElement.scrollWidth - window.innerWidth };
    });
    const darkRatio = tipDark ? contrast(parseRgb(tipDark.color), parseRgb(tipDark.bg)) : 0;
    check(Boolean(tipDark && tipDark.text === 'Tasks' && darkRatio >= 7 && tipDark.overflowX <= 0), 'dark slim rail tooltip renders with >= 7:1 contrast and 0 overflow', { tipDark, darkRatio });
    await checkHygiene(page, 'desktop-novie-dark');
    await page.screenshot({ path: path.join(OUT, 'desktop-novie-dark.png') });

    // Paper light mode check (keyboard focus also verifies a11y tooltip deterministically)
    await page.mouse.move(700, 450);
    await page.locator('.nx-vrail-tooltip').waitFor({ state: 'detached', timeout: 5000 }).catch(() => {});
    await page.evaluate(() => {
      document.documentElement.dataset.theme = 'light';
      document.documentElement.dataset.preset = 'matcha';
    });
    await page.waitForTimeout(250);
    await page.locator('.vrail-btn[data-next-place="made"]').focus();
    await page.locator('[data-slot="tooltip-content"]', { hasText: 'Make' }).waitFor({ state: 'visible', timeout: 5000 }).catch(() => {});
    const tipLight = await page.evaluate(() => {
      const tip = document.querySelector('[data-slot="tooltip-content"]');
      if (!tip) return null;
      const cs = getComputedStyle(tip);
      return { text: tip.textContent?.trim(), color: cs.color, bg: cs.backgroundColor };
    });
    const lightRatio = tipLight ? contrast(parseRgb(tipLight.color), parseRgb(tipLight.bg)) : 0;
    check(Boolean(tipLight && tipLight.text === 'Make' && lightRatio >= 7), 'Paper light slim rail tooltip renders with >= 7:1 contrast', { tipLight, lightRatio });
    await checkHygiene(page, 'desktop-novie-light');
    await page.screenshot({ path: path.join(OUT, 'desktop-novie-light.png') });

    // Restore expanded rail
    await fold.click();
    await page.waitForTimeout(200);

    // 3. UI-B12: Make (#/agents/more/made) shows calm Her shelf inside Hers with zero counts/badges/items.
    await page.evaluate(() => { location.hash = '#/agents/more/made'; });
    await page.locator('[data-make-owner="hers"] [data-her-shelf]').waitFor({ timeout: 15000 });
    await page.waitForTimeout(300);
    const shelfInfo = await page.evaluate(() => {
      const s = document.querySelector('[data-make-owner="hers"] [data-her-shelf]');
      return {
        text: s?.textContent?.trim() || '',
        hasMakeShelfAttr: s?.hasAttribute('data-make-shelf') || false,
        badCount: s?.querySelectorAll('li, article, em, .badge, [data-badge]').length ?? -1,
        inHis: Boolean(document.querySelector('[data-make-owner="his"] [data-her-shelf]')),
      };
    });
    check(shelfInfo.hasMakeShelfAttr && shelfInfo.badCount === 0 && !shelfInfo.inHis && /Nothing on her shelf yet/i.test(shelfInfo.text), 'desktop Make shows calm Her shelf inside Hers with zero badges/items', shelfInfo);
    await checkHygiene(page, 'desktop-made-light');
    await page.screenshot({ path: path.join(OUT, 'desktop-made-light.png') });
  } finally {
    child.kill();
    await ctx?.close().catch(() => {});
  }
}

async function runPhone(browser) {
  const { base, child } = startStub();
  let ctx;
  try {
    await waitUp(base);
    ctx = await browser.newContext({ viewport: { width: 390, height: 844 }, isMobile: true, hasTouch: true, deviceScaleFactor: 2, colorScheme: 'dark', reducedMotion: 'reduce', locale: 'en-GB' });
    await ctx.request.post(`${base}/api/auth/login/password`, { data: { username: 'qa-v2', password: 'qa-v2-password' } });
    await routeEngineSplit(ctx);

    const page = await ctx.newPage();
    page.on('pageerror', (e) => check(false, `phone pageerror: ${e.message}`));

    await page.goto(`${base}/next#/agents`);
    await page.locator('[data-menu-button]').waitFor({ timeout: 20000 });
    await page.locator('[data-menu-button]').click();
    await page.waitForTimeout(350);
    const lockedStop = await page.locator('.nx-menu-panel [data-agent-stop]').count();
    check(lockedStop === 0, 'phone locked Novie sheet hides Stop earlier tasks', lockedStop);
    await page.locator('[data-menu-close]').click();
    await page.waitForTimeout(250);

    await unlockWithPasskey(ctx, page, base);
    await page.evaluate(() => { location.hash = '#/agents'; });
    await page.locator('[data-novie-context-meter]').waitFor({ timeout: 15000 });
    await checkHygiene(page, 'phone-novie-dark');
    await page.screenshot({ path: path.join(OUT, 'phone-novie-dark.png') });

    await page.evaluate(() => {
      document.documentElement.dataset.theme = 'light';
      document.documentElement.dataset.preset = 'matcha';
      location.hash = '#/agents/more/made';
    });
    await page.locator('[data-make-owner="hers"] [data-her-shelf]').waitFor({ timeout: 15000 });
    await checkHygiene(page, 'phone-made-light');
    await page.screenshot({ path: path.join(OUT, 'phone-made-light.png') });
  } finally {
    child.kill();
    await ctx?.close().catch(() => {});
  }
}

(async () => {
  fs.mkdirSync(OUT, { recursive: true });
  const browser = await chromium.launch(process.env.QA_CHROME_PATH ? { executablePath: process.env.QA_CHROME_PATH } : {});
  try {
    await runDesktop(browser);
    await runPhone(browser);
  } finally {
    await browser.close();
  }
  console.log(`${passed} passed, ${failed} failed`);
  process.exit(failed ? 1 : 0);
})();
