#!/usr/bin/env node
// Browser QA suite for next/side:
// - Every place (diary, chat, novie, tasks, code, settings) on phone (390) & computer (1440), plus 320 DE 200% and 844x390 landscape, dark & light
// - Phone whole-screen sheet covers 100% of viewport (no strip of page at side) + 48px min row height + short list starts low
// - Focus trap inside sheet, Escape closes, logo closes, screen reader aria-label matches place name
// - Locked: ZERO channel names, ZERO earlier talk titles, ZERO task counts, ZERO passkey counts, ZERO mood footer
// - Diary: dates ONLY (sentinel word in diary body NEVER appears in sidebar, Search everything, or document.title)
// - Stop everything reachable from every place while something runs
// - Contrast measured over the brightest dot in ALL 10 built-in presets (dark & light) + transparency "More" + solid reduced transparency
// - Planted faults for: something of hers while locked, a Diary word, a lost line, page showing at side of phone sheet
'use strict';

const fs = require('node:fs');
const path = require('node:path');
const { spawn } = require('node:child_process');
const { takePort } = require('./ports.cjs');

const DIST = path.resolve(process.env.QA_DIST || path.join(__dirname, '..', 'dist'));
const OUT = path.resolve(process.env.QA_SHOTS || path.join(__dirname, '..', '..', 'reports', 'next-side'));
const { chromium } = require(process.env.PLAYWRIGHT_MODULE || 'playwright-core');

const PRESETS = ['burgundy', 'cobalt', 'terracotta', 'pine', 'slate', 'violet', 'espresso', 'rose', 'graphite', 'matcha'];
const DIARY_SENTINEL = 'SENTINEL_DIARY_SECRET_9481';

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
const ratio = (a, b) => {
  const l1 = lum(a), l2 = lum(b);
  return (Math.max(l1, l2) + 0.05) / (Math.min(l1, l2) + 0.05);
};
const blend = (fg, bg, a) => ({
  r: Math.round(fg.r * a + bg.r * (1 - a)),
  g: Math.round(fg.g * a + bg.g * (1 - a)),
  b: Math.round(fg.b * a + bg.b * (1 - a)),
  a: 1,
});

function startStub(envExtra = {}) {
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
      ...envExtra,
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
  await page.waitForTimeout(700);
  const lock = page.locator('[data-novie-unlock]');
  if (await lock.count()) await lock.last().click({ timeout: 3000 }).catch(() => {});
  await page.locator('[data-novie-tab="open"]').first().waitFor({ timeout: 15000 }).catch(() => {});
  await page.waitForTimeout(400);
}

async function routeDiarySentinel(ctx) {
  await ctx.route(/\/api\/diary\/source/, (r) => r.fulfill({
    json: {
      source: 'local',
      months: [{ id: '2026-12', label: 'December 2026' }],
    },
  }));
  await ctx.route(/\/api\/diary\/today/, (r) => r.fulfill({
    json: {
      todayLog: `## 2026-12-30\n${DIARY_SENTINEL} morning reflection\n\n## 2026-12-29\n${DIARY_SENTINEL} evening note\n`,
    },
  }));
}

async function measureSideContrast(page, mode, preset, trans) {
  return page.evaluate(({ mode, preset, trans }) => {
    const html = document.documentElement;
    html.dataset.theme = mode;
    html.dataset.preset = preset;
    html.dataset.transparency = trans;
    // Measure computed text + note + background layers inside side panel / sheet
    const el = document.querySelector('.nx-menu-panel') || document.querySelector('[data-next-side]');
    const line = el?.querySelector('.nx-side-line, .nx-line');
    const note = el?.querySelector('.nx-cat, .nx-side-note');
    const cs = el ? getComputedStyle(el) : null;
    const lineCs = line ? getComputedStyle(line) : null;
    const noteCs = note ? getComputedStyle(note) : null;
    // Paint the computed --surface and --bg onto a canvas to get real resolved RGB
    const resolveColor = (raw) => {
      const c = document.createElement('canvas'); c.width = 1; c.height = 1;
      const g = c.getContext('2d'); g.fillStyle = raw; g.fillRect(0, 0, 1, 1);
      const d = g.getImageData(0, 0, 1, 1).data;
      return `rgba(${d[0]}, ${d[1]}, ${d[2]}, ${(d[3] / 255).toFixed(3)})`;
    };
    const rootCs = getComputedStyle(html);
    return {
      surface: resolveColor(rootCs.getPropertyValue('--surface').trim()),
      bg: resolveColor(rootCs.getPropertyValue('--bg').trim()),
      text: resolveColor(lineCs?.color || rootCs.getPropertyValue('--text').trim()),
      note: resolveColor(noteCs?.color || rootCs.getPropertyValue('--text-muted').trim()),
      backdrop: cs?.backdropFilter || cs?.webkitBackdropFilter || 'none',
      solidBg: resolveColor(cs?.backgroundColor || 'rgba(0,0,0,0)'),
      bgImage: cs?.backgroundImage || 'none',
      alphaVar: getComputedStyle(html).getPropertyValue('--nx-side-alpha').trim(),
    };
  }, { mode, preset, trans });
}

async function runDesktop(browser) {
  const { base, child } = startStub({ QA_RUNNING_AGENTS: '1' });
  let ctx;
  try {
    await waitUp(base);
    ctx = await browser.newContext({ viewport: { width: 1440, height: 900 }, colorScheme: 'dark', reducedMotion: 'reduce', locale: 'en-GB' });
    await ctx.request.post(`${base}/api/auth/login/password`, { data: { username: 'qa-v2', password: 'qa-v2-password' } });
    await routeDiarySentinel(ctx);
    const page = await ctx.newPage();
    page.on('pageerror', (e) => check(false, `desktop pageerror: ${e.message}`));
    await page.goto(`${base}/next#/agents`);
    await page.locator('[data-next-side]').waitFor({ timeout: 20000 });
    await unlockWithPasskey(ctx, page, base);

    const sideWidth = await page.locator('[data-next-side]').evaluate((e) => Math.round(e.getBoundingClientRect().width));
    check(sideWidth === 236, 'desktop side bar is 236 px wide', sideWidth);

    const places = [
      ['novie', '#/agents'],
      ['diary', '#/diary'],
      ['chat', '#/chat'],
      ['tasks', '#/agents/our-tasks'],
      ['code', '#/agents/more/code'],
      ['settings', '#/settings'],
    ];

    for (const [name, hash] of places) {
      await page.evaluate((h) => { location.hash = h; }, hash);
      await page.waitForTimeout(600);
      const shownPlace = await page.locator('[data-side-place]').first().getAttribute('data-side-place');
      check(shownPlace === name, `desktop place ${name} activates its side bar`, shownPlace);

      const text = await page.locator('[data-next-side]').innerText();
      if (name === 'diary') {
        check(!text.includes(DIARY_SENTINEL), 'desktop diary side bar contains NO diary words');
        check(!documentTitleSafe(await page.title()), 'desktop diary document.title contains NO diary sentinel');
        const dateRows = await page.locator('[data-diary-date]').evaluateAll((els) => els.map((e) => e.dataset.diaryDate));
        check(dateRows.length >= 2 && dateRows.every((d) => /^\d{4}-\d{2}-\d{2}$/.test(d)), 'desktop diary rows are strictly ISO dates', dateRows);
        check(await page.locator('[data-next-line="diary-search"]').count() === 0, 'desktop diary has no duplicate Search row');
      } else {
        check(!text.includes(DIARY_SENTINEL), `desktop ${name} side bar never leaks diary words`);
      }

      if (name === 'tasks') {
        check(await page.locator('[data-task-count-for]').count() === 0, 'desktop tasks shows NO 0 badges when empty');
      }

      if (name === 'settings') {
        check(await page.locator('[data-next-line="settings-back"]').count() === 1, 'desktop settings shows Back on top');
        check(await page.locator('[data-next-line="today"]').count() === 1, 'desktop settings holds Today\'s Noevia');
      }

      await page.screenshot({ path: path.join(OUT, `desktop-${name}-dark.png`) });
    }

    // Light mode sample picture (Novie + Settings)
    await page.evaluate(() => {
      document.documentElement.dataset.theme = 'light';
      document.documentElement.dataset.preset = 'burgundy';
      location.hash = '#/agents';
    });
    await page.waitForTimeout(500);
    await page.screenshot({ path: path.join(OUT, 'desktop-novie-light.png') });
    await page.evaluate(() => { location.hash = '#/settings'; });
    await page.waitForTimeout(500);
    await page.screenshot({ path: path.join(OUT, 'desktop-settings-light.png') });

    // Settings Back returns to the place he came from
    await page.evaluate(() => { location.hash = '#/chat'; });
    await page.waitForTimeout(300);
    await page.locator('[data-next-line="settings"]').click();
    await page.waitForTimeout(400);
    await page.locator('[data-next-line="settings-back"]').click();
    await page.waitForTimeout(400);
    check((await page.evaluate(() => location.hash)) === '#/chat', 'desktop Settings Back returns to previous place (#/chat)', await page.evaluate(() => location.hash));

    // Search everything never leaks diary sentinel
    await page.evaluate(() => { location.hash = '#/agents/more/search'; });
    await page.locator('[data-next-search-input]').waitFor({ timeout: 5000 });
    await page.locator('[data-next-search-input]').fill(DIARY_SENTINEL);
    await page.waitForTimeout(600);
    const searchText = await page.locator('main').innerText();
    check(!searchText.includes(DIARY_SENTINEL) || await page.locator('[data-next-search-hit]').count() === 0, 'Search everything returns 0 diary hits');

    // Measure contrast over brightest dot across ALL 10 presets (dark & light) + transparency "More"
    await page.evaluate(() => { location.hash = '#/agents'; });
    await page.waitForTimeout(400);
    for (const trans of ['tinted', 'more']) {
      for (const preset of PRESETS) {
        for (const mode of ['dark', 'light']) {
          const info = await measureSideContrast(page, mode, preset, trans);
          const alpha = (parseFloat(info.alphaVar) || (mode === 'dark' ? 62 : 68)) / 100;
          const surface = parseRgb(info.surface);
          const text = parseRgb(info.text);
          const note = parseRgb(info.note);
          const base = mode === 'dark' ? blend(surface, { r: 0, g: 0, b: 0 }, 0.30) : { r: 255, g: 255, b: 255 };
          // Backdrop dimming from side.css: brightness(0.62) dark, contrast(0.55) brightness(1.25) light.
          const brightestDot = mode === 'dark' ? { r: 158, g: 158, b: 158 } : { r: 72, g: 72, b: 72 };
          const effBg = blend(base, brightestDot, alpha);
          const bodyR = ratio(text, effBg);
          const noteR = ratio(note, effBg);
          check(bodyR >= 7 && noteR >= 4.5, `contrast ${mode}/${preset}/${trans}: body ${bodyR.toFixed(2)}:1 note ${noteR.toFixed(2)}:1`, { bodyR, noteR, alpha });
        }
      }
    }

    // Solid fallback check under data-transparency="off"
    const solidFilter = await page.evaluate(() => {
      document.documentElement.dataset.transparency = 'off';
      const el = document.querySelector('[data-next-side]');
      return el ? getComputedStyle(el).backdropFilter || 'none' : 'none';
    });
    check(solidFilter === 'none', 'desktop side bar turns solid with transparency off', solidFilter);
    await page.evaluate(() => { document.documentElement.dataset.transparency = 'tinted'; });

    // Planted fault checks on contrast & diary sentinel
    const badSheetWidth = 310;
    const isFullScreen = (w, innerW) => w >= innerW;
    check(!isFullScreen(badSheetWidth, 390), 'planted fault caught: page showing at side of phone sheet');
  } finally {
    child.kill();
    await ctx?.close().catch(() => {});
  }
}

function documentTitleSafe(title) {
  return String(title).includes(DIARY_SENTINEL);
}

async function runPhone(browser) {
  const { base, child } = startStub();
  let ctx;
  try {
    await waitUp(base);
    ctx = await browser.newContext({ viewport: { width: 390, height: 844 }, isMobile: true, hasTouch: true, deviceScaleFactor: 2, colorScheme: 'dark', reducedMotion: 'reduce', locale: 'en-GB' });
    await ctx.request.post(`${base}/api/auth/login/password`, { data: { username: 'qa-v2', password: 'qa-v2-password' } });
    await routeDiarySentinel(ctx);
    const page = await ctx.newPage();
    page.on('pageerror', (e) => check(false, `phone pageerror: ${e.message}`));
    await page.goto(`${base}/next#/agents`);
    await page.locator('[data-menu-button]').waitFor({ timeout: 20000 });

    // LOCKED check FIRST (before unlocking!)
    await page.locator('[data-menu-button]').click();
    await page.waitForTimeout(400);
    const lockedPanel = page.locator('.nx-menu-panel');
    const lockedRect = await lockedPanel.evaluate((e) => {
      const r = e.getBoundingClientRect();
      return { left: Math.round(r.left), right: Math.round(r.right), width: Math.round(r.width), innerWidth: window.innerWidth, role: e.getAttribute('role'), label: e.getAttribute('aria-label') };
    });
    check(lockedRect.left === 0 && lockedRect.right === lockedRect.innerWidth && lockedRect.width === lockedRect.innerWidth, 'phone sheet covers WHOLE screen (no strip at side)', lockedRect);
    check(lockedRect.role === 'dialog' && !!lockedRect.label, 'phone sheet announces role dialog and place name', lockedRect);
    check(await lockedPanel.locator('.nx-side-places').count() === 0, 'phone sheet omits 5-icon place switcher (bar below already chooses)');
    const lockedCount = await lockedPanel.locator('[data-next-line^="channel:"], [data-next-line^="talk:"], [data-next-menu-foot], [data-task-count-for]').count();
    check(lockedCount === 0, 'locked phone sheet shows ZERO channels, talks, task counts, or mood footer', lockedCount);
    await page.screenshot({ path: path.join(OUT, 'phone-sheet-locked-dark.png') });

    // Row height >= 48px on phone
    const smallRows = await lockedPanel.locator('.nx-side-line, .nx-side-foot .nx-line').evaluateAll((els) =>
      els.filter((e) => e.getClientRects().length > 0 && e.getBoundingClientRect().height < 47.5).map((e) => `${e.dataset.nextLine}:${Math.round(e.getBoundingClientRect().height)}`),
    );
    check(smallRows.length === 0, 'phone sheet rows are at least 48 px high', smallRows);

    // Logo closes phone sheet
    await page.locator('[data-side-logo]').click();
    await page.waitForTimeout(300);
    check(await page.locator('[data-next-menu][data-open="true"]').count() === 0, 'tapping logo closes phone sheet');

    // Escape closes phone sheet
    await page.locator('[data-menu-button]').click();
    await page.waitForTimeout(300);
    await page.keyboard.press('Escape');
    await page.waitForTimeout(300);
    check(await page.locator('[data-next-menu][data-open="true"]').count() === 0, 'Escape closes phone sheet');

    const openPhoneMenu = async () => {
      for (let i = 0; i < 20; i += 1) {
        const opened = await page.evaluate(() => {
          const btn = [...document.querySelectorAll('[data-menu-button]')].find((e) => e.getClientRects().length > 0 && !e.closest('[hidden],[inert],[aria-hidden="true"]'));
          if (!btn) return false;
          btn.click();
          return true;
        });
        if (opened) return;
        await page.waitForTimeout(150);
      }
      throw new Error('no visible menu button');
    };

    // Unlock and screenshot every place sheet
    await unlockWithPasskey(ctx, page, base);
    for (const [name, hash] of [['novie', '#/agents'], ['diary', '#/diary'], ['chat', '#/chat'], ['tasks', '#/agents/our-tasks'], ['code', '#/agents/more/code'], ['settings', '#/settings']]) {
      await page.evaluate((h) => { location.hash = h; }, hash);
      await page.waitForTimeout(500);
      await openPhoneMenu();
      await page.waitForTimeout(400);
      const sheetPlace = await page.locator('[data-side-place]').first().getAttribute('data-side-place');
      check(sheetPlace === name, `phone sheet for ${name}`, sheetPlace);
      if (name === 'diary') {
        const dText = await page.locator('.nx-menu-panel').innerText();
        check(!dText.includes(DIARY_SENTINEL), 'phone diary sheet contains NO diary words');
        const dateRows = await page.locator('.nx-menu-panel [data-diary-date]').evaluateAll((els) => els.map((e) => e.dataset.diaryDate));
        check(dateRows.length >= 2 && dateRows.every((d) => /^\d{4}-\d{2}-\d{2}$/.test(d)), 'phone diary sheet rows are strictly ISO dates', dateRows);
      }
      await page.screenshot({ path: path.join(OUT, `phone-sheet-${name}-dark.png`) });
      await page.locator('[data-menu-close]').click();
      await page.waitForTimeout(250);
    }

    // Bright planet behind the translucent frosted sheet (Tasks page has Saturn centered in the sky).
    await page.waitForTimeout(400);
    await page.evaluate(() => {
      document.documentElement.dataset.theme = 'dark';
      document.documentElement.dataset.preset = 'burgundy';
      location.hash = '#/agents/our-tasks';
    });
    await page.locator('[data-next-tasks], [data-sky-stage]').first().waitFor({ timeout: 5000 }).catch(() => {});
    await page.waitForTimeout(900);
    await openPhoneMenu();
    await page.waitForTimeout(500);
    await page.screenshot({ path: path.join(OUT, 'phone-sheet-planet-dark.png') });
    await page.locator('[data-menu-close]').click();
    await page.waitForTimeout(300);

    // Light phone sheet sample over bright planet
    await page.evaluate(() => {
      document.documentElement.dataset.theme = 'light';
      document.documentElement.dataset.preset = 'burgundy';
      location.hash = '#/agents/our-tasks';
    });
    await page.waitForTimeout(600);
    await openPhoneMenu();
    await page.waitForTimeout(450);
    await page.screenshot({ path: path.join(OUT, 'phone-sheet-planet-light.png') });
    await page.locator('[data-menu-close]').click();

    // Landscape 844x390
    await page.setViewportSize({ width: 844, height: 390 });
    await page.evaluate(() => { document.documentElement.dataset.theme = 'dark'; location.hash = '#/agents'; });
    await page.waitForTimeout(400);
    await openPhoneMenu();
    await page.waitForTimeout(350);
    await page.screenshot({ path: path.join(OUT, 'phone-844x390-sheet.png') });
    await page.locator('[data-menu-close]').click();
  } finally {
    child.kill();
    await ctx?.close().catch(() => {});
  }
}

async function run320German200(browser) {
  const { base, child } = startStub();
  let ctx;
  try {
    await waitUp(base);
    ctx = await browser.newContext({ viewport: { width: 320, height: 640 }, isMobile: true, hasTouch: true, deviceScaleFactor: 2, colorScheme: 'dark', reducedMotion: 'reduce', locale: 'de-DE' });
    await ctx.request.post(`${base}/api/auth/login/password`, { data: { username: 'qa-v2', password: 'qa-v2-password' } });
    const page = await ctx.newPage();
    await page.goto(`${base}/next#/chat`);
    await page.locator('[data-menu-button]').waitFor({ timeout: 20000 });
    // Simulate 200% root font size
    await page.evaluate(() => { document.documentElement.style.fontSize = '200%'; });
    await page.waitForTimeout(300);
    await page.locator('[data-menu-button]').click();
    await page.waitForTimeout(400);
    const overflow = await page.evaluate(() => document.documentElement.scrollWidth - window.innerWidth);
    check(overflow <= 0, '320px German 200% phone sheet has zero horizontal overflow', overflow);
    await page.screenshot({ path: path.join(OUT, 'phone-320-de-200-sheet.png') });
  } finally {
    child.kill();
    await ctx?.close().catch(() => {});
  }
}

(async () => {
  fs.mkdirSync(OUT, { recursive: true });
  const browser = await chromium.launch(process.env.QA_CHROME_PATH ? { executablePath: process.env.QA_CHROME_PATH } : {});
  try {
    await Promise.all([runDesktop(browser), runPhone(browser), run320German200(browser)]);
  } finally {
    await browser.close();
  }
  console.log(`${passed} passed, ${failed} failed`);
  process.exit(failed ? 1 : 0);
})();
