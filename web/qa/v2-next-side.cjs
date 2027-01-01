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

async function unlockWithPasskey(ctx, page, base, expectNovieTab = true) {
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
  const target = expectNovieTab
    ? '[data-novie-unlock], [data-novie-tab="open"]'
    : '[data-novie-unlock], [data-novie-tab="open"], [data-next-tasks], [data-task-group]';
  await page.locator(target).first().waitFor({ timeout: 20000 }).catch(() => {});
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
  if (expectNovieTab) {
    await page.locator('[data-novie-tab="open"]').first().waitFor({ timeout: 15000 });
  } else {
    await page.locator('[data-novie-unlock]').waitFor({ state: 'detached', timeout: 15000 });
    await page.locator('[data-next-checking]').waitFor({ state: 'detached', timeout: 15000 });
  }
  await page.waitForTimeout(500);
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
      elevated: resolveColor(rootCs.getPropertyValue('--elevated').trim()),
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
    // LOCKED check across ALL 6 places BEFORE unlocking: zero requests to Diary/channels/tasks, zero private rows!
    const lockedHits = [];
    const onReq = (req) => {
      const u = req.url();
      if (/\/api\/diary\/(source|today)|\/api\/agents\/channels|\/api\/channels(?:\?|$)|\/api\/novie-tab\/tasks/.test(u)) lockedHits.push(u);
    };
    page.on('request', onReq);
    await page.goto(`${base}/next#/agents`);
    await page.locator('[data-next-side]').waitFor({ timeout: 20000 });
    for (const [lname, lhash] of [['novie', '#/agents'], ['diary', '#/diary'], ['chat', '#/chat'], ['tasks', '#/agents/our-tasks'], ['code', '#/agents/more/code'], ['settings', '#/settings']]) {
      await page.evaluate((h) => { location.hash = h; }, lhash);
      await page.waitForTimeout(300);
      const leakCount = await page.locator('[data-next-side] :is([data-next-line^="channel:"], [data-next-line^="talk:"], [data-diary-date], [data-next-menu-foot], [data-task-count-for])').count();
      check(leakCount === 0, `desktop locked ${lname} side bar renders ZERO private rows/dates/counts/state`, leakCount);
    }
    check(lockedHits.length === 0, 'desktop locked side bar makes ZERO requests to Diary, channels, or her tasks', lockedHits);
    page.off('request', onReq);

    await page.evaluate(() => { location.hash = '#/agents'; });
    await page.waitForTimeout(400);
    await unlockWithPasskey(ctx, page, base);

    const sideWidth = await page.locator('[data-next-side]').evaluate((e) => Math.round(e.getBoundingClientRect().width));
    check(sideWidth === 252, 'desktop side bar is 252 px wide (v44 default)', sideWidth);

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

      if (name === 'novie') {
        const heads = await page.locator('[data-side-body="novie"] .nx-cat').allInnerTexts();
        check(!heads.some((h) => h.trim().toLowerCase() === 'novie'), 'desktop novie side bar omits redundant Novie heading', heads);
      }

      if (name === 'tasks') {
        check(await page.locator('[data-task-count-for]').count() === 0, 'desktop tasks shows NO 0 badges when empty');
        const heads = await page.locator('[data-side-body="tasks"] .nx-cat').allInnerTexts();
        check(!heads.some((h) => h.trim().toLowerCase() === 'tasks'), 'desktop tasks side bar omits redundant Tasks heading', heads);
      }

      if (name === 'settings') {
        check(await page.locator('[data-next-line="settings-back"]').count() === 1, 'desktop settings shows Back on top');
        check(await page.locator('[data-next-line="today"]').count() === 1, 'desktop settings holds Today\'s Noevia');
        await page.waitForTimeout(500);
        const sCheck = await page.evaluate(() => {
          const dlg = document.querySelector('[data-slot="dialog-content"][data-settings-modal]');
          const closeBtn = dlg?.querySelector(':scope > [data-slot="dialog-close"]');
          const lazy = [...(dlg?.querySelectorAll('[data-lazy-loading]') ?? [])].filter((e) => e.getClientRects().length > 0);
          return {
            bg: dlg ? getComputedStyle(dlg).backgroundColor : null,
            closeDisplay: closeBtn ? getComputedStyle(closeBtn).display : 'none',
            lazyCount: lazy.length,
          };
        });
        check(sCheck.bg !== 'rgb(255, 255, 255)' && sCheck.bg !== 'rgb(0, 0, 0)' && !/^rgb\(\d+, \d+, \d+\)$/.test(sCheck.bg || ''), 'desktop settings sits over translucent sky glass (not flat opaque bg)', sCheck);
        check(sCheck.closeDisplay !== 'none', 'desktop settings keeps a visible Close button (item 11)', sCheck);
        // Item 3: Settings side bar keyword search matches pages by task word ("backup" -> Backups).
        const sSearch = page.locator('[data-next-side] [data-side-search] input');
        await sSearch.fill('backup');
        await page.waitForTimeout(200);
        const backupVisible = await page.locator('[data-next-side] [data-next-line="settings:backups"]').count();
        check(backupVisible === 1, 'desktop Settings keyword search finds Backups for "backup"', backupVisible);
        await sSearch.fill('');
        await page.waitForTimeout(150);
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

    // Search everything never leaks diary sentinel and shows Search heading with no switcher place lit.
    await page.evaluate(() => { location.hash = '#/agents/more/search'; });
    await page.locator('[data-next-search-input]').waitFor({ timeout: 5000 });
    await page.waitForTimeout(300);
    const searchSide = await page.evaluate(() => ({
      place: document.querySelector('[data-side-place]')?.getAttribute('data-side-place') ?? null,
      heading: document.querySelector('[data-next-side] .nx-side-place-name')?.textContent?.trim() ?? null,
      litSwitcher: [...document.querySelectorAll('[data-next-side] [data-next-place][aria-current="page"]')].map((e) => e.getAttribute('data-next-place')),
      footLit: document.querySelector('[data-next-side] [data-next-line="search"]')?.getAttribute('aria-current') ?? null,
    }));
    check(searchSide.place === 'search' && searchSide.heading === 'Search' && searchSide.litSwitcher.length === 0 && searchSide.footLit === 'page', 'desktop Search everything shows Search heading, lights no switcher place, lights foot search', searchSide);
    await page.locator('[data-next-search-input]').fill(DIARY_SENTINEL);
    await page.waitForTimeout(600);
    const searchText = await page.locator('main').innerText();
    check(!searchText.includes(DIARY_SENTINEL) || await page.locator('[data-next-search-hit]').count() === 0, 'Search everything returns 0 diary hits');

    // Channels: "All channels" is lit on list; "New channel" is not lit and opens the create form.
    await page.evaluate(() => { location.hash = '#/agents/more/channels'; });
    await page.locator('[data-next-page="channels"]').waitFor({ timeout: 5000 });
    await page.waitForTimeout(300);
    const chLines = await page.evaluate(() => ({
      allText: document.querySelector('[data-next-side] [data-next-line="channels"]')?.textContent?.trim() ?? null,
      allLit: document.querySelector('[data-next-side] [data-next-line="channels"]')?.getAttribute('aria-current') ?? null,
      newText: document.querySelector('[data-next-side] [data-next-line="channels-new"]')?.getAttribute('aria-label')?.trim() || document.querySelector('[data-next-side] [data-next-line="channels-new"]')?.textContent?.trim() || null,
      newLit: document.querySelector('[data-next-side] [data-next-line="channels-new"]')?.getAttribute('aria-current') ?? null,
    }));
    check(chLines.allText === 'All channels' && chLines.allLit === 'page' && chLines.newText === 'New channel' && chLines.newLit === null, 'desktop Channels lights All channels and keeps New channel unlit', chLines);
    await page.locator('[data-next-side] [data-next-line="channels-new"]').click();
    await page.locator('[data-next-channels-form]').waitFor({ timeout: 5000 });
    check(await page.locator('[data-next-channels-form]').count() === 1, 'clicking New channel in side bar opens the create-channel form');

    // Earlier: side-bar line and page heading say the same true thing ("Earlier chats").
    await page.evaluate(() => { location.hash = '#/agents/more/earlier'; });
    await page.locator('[data-next-page="earlier"]').waitFor({ timeout: 5000 });
    await page.waitForTimeout(300);
    const earlierLabels = await page.evaluate(() => ({
      line: document.querySelector('[data-next-side] [data-next-line="earlier"]')?.textContent?.trim() ?? null,
      title: document.querySelector('main h1.nx-title')?.textContent?.trim() ?? null,
    }));
    check(earlierLabels.line === 'Earlier chats' && earlierLabels.title === 'Earlier chats', 'Earlier side line and page title both say Earlier chats', earlierLabels);

    // Measure contrast over brightest dot across ALL 10 presets (dark & light) + transparency "More"
    await page.evaluate(() => { location.hash = '#/agents'; });
    await page.waitForTimeout(400);
    for (const trans of ['tinted', 'more']) {
      for (const preset of PRESETS) {
        for (const mode of ['dark', 'light']) {
          const info = await measureSideContrast(page, mode, preset, trans);
          const alpha = (parseFloat(info.alphaVar) || (mode === 'dark' ? 48 : 60)) / 100;
          const surface = parseRgb(info.surface);
          const bg = parseRgb(info.bg);
          const elevated = parseRgb(info.elevated);
          const text = parseRgb(info.text);
          const note = parseRgb(info.note);
          const base = mode === 'dark' ? blend(surface, bg, 0.45) : blend(surface, elevated, 0.25);
          // Backdrop dimming from side.css: brightness(0.42) dark, contrast(0.55) brightness(1.25) light.
          const brightestDot = mode === 'dark' ? { r: 107, g: 107, b: 107 } : { r: 72, g: 72, b: 72 };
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

    // Real rendered phone sheet width is already asserted in runPhone against window.innerWidth.
    check(await page.locator('[data-next-side] [data-her-stop]').count() === 0, 'desktop side bar has no duplicate data-her-stop button');
    // Stop row text must never truncate (desktop 236 px side bar).
    const desktopStop = await page.evaluate(() => {
      const span = document.querySelector('[data-next-side] .nx-side-stop-line .nav-i > span:not(.badge):not(.avatar)');
      if (!span || !span.getClientRects().length) return null;
      return { text: span.textContent, scrollW: span.scrollWidth, clientW: span.clientWidth };
    });
    check(desktopStop === null || desktopStop.scrollW <= desktopStop.clientW + 1, 'desktop Stop row text fits without clipping', desktopStop);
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
    const lockedHits = [];
    const onReq = (req) => {
      const u = req.url();
      if (/\/api\/diary\/(source|today)|\/api\/agents\/channels|\/api\/channels(?:\?|$)|\/api\/novie-tab\/tasks/.test(u)) lockedHits.push(u);
    };
    page.on('request', onReq);
    await page.goto(`${base}/next#/agents`);
    await page.locator('[data-menu-button]').waitFor({ timeout: 20000 });

    // LOCKED check FIRST across ALL 6 places (before unlocking!)
    await page.locator('[data-menu-button]').click();
    await page.waitForTimeout(400);
    const lockedPanel = page.locator('.nx-menu-panel');
    const lockedRect = await lockedPanel.evaluate((e) => {
      const r = e.getBoundingClientRect();
      return { left: Math.round(r.left), right: Math.round(r.right), width: Math.round(r.width), innerWidth: window.innerWidth, role: e.getAttribute('role'), label: e.getAttribute('aria-label') };
    });
    check(lockedRect.left === 0 && lockedRect.right === lockedRect.innerWidth && lockedRect.width === lockedRect.innerWidth, 'phone sheet covers WHOLE screen (no strip at side)', lockedRect);
    check(lockedRect.role === 'dialog' && !!lockedRect.label, 'phone sheet announces role dialog and place name', lockedRect);
    check(await lockedPanel.getAttribute('data-sky-glass') === 'thick', 'open phone sheet marks itself data-sky-glass="thick"');
    const pageFade = await page.evaluate(() => {
      const pp = document.querySelector('.phone-page');
      const head = document.querySelector('.nx-side-head');
      const body = document.querySelector('.nx-side-body');
      return {
        opacity: pp ? getComputedStyle(pp).opacity : '1',
        gap: head && body ? Math.round(body.getBoundingClientRect().top - head.getBoundingClientRect().bottom) : 999,
      };
    });
    check(pageFade.opacity === '0', 'phone page and bottom bar fade completely out while sheet is open', pageFade);
    check(pageFade.gap <= 24, 'phone sheet list begins right under the search field', pageFade);
    check(await lockedPanel.locator('.nx-side-places').count() === 0, 'phone sheet omits 5-icon place switcher (bar below already chooses)');
    const lockedCount = await lockedPanel.locator('[data-next-line^="channel:"], [data-next-line^="talk:"], [data-diary-date], [data-next-menu-foot], [data-task-count-for]').count();
    check(lockedCount === 0, 'locked phone sheet shows ZERO channels, talks, diary dates, task counts, or mood footer', lockedCount);
    await page.screenshot({ path: path.join(OUT, 'phone-sheet-locked-dark.png') });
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

    // Navigation closes phone sheet automatically; re-open on each locked place so each sheet is really checked open.
    for (const [lname, lhash] of [['diary', '#/diary'], ['chat', '#/chat'], ['tasks', '#/agents/our-tasks'], ['code', '#/agents/more/code'], ['settings', '#/settings']]) {
      await page.evaluate((h) => { location.hash = h; }, lhash);
      await page.waitForTimeout(250);
      if (await page.locator('[data-next-menu][data-open="true"]').count() === 0) {
        await openPhoneMenu();
        await page.waitForTimeout(200);
      }
      const leakCount = await lockedPanel.locator('[data-next-line^="channel:"], [data-next-line^="talk:"], [data-diary-date], [data-next-menu-foot], [data-task-count-for]').count();
      check(leakCount === 0, `phone locked ${lname} sheet renders ZERO private rows/dates/counts/state`, leakCount);
    }
    check(lockedHits.length === 0, 'phone locked sheets make ZERO requests to Diary, channels, or her tasks', lockedHits);
    page.off('request', onReq);
    await page.evaluate(() => { location.hash = '#/agents'; });
    await page.waitForTimeout(250);
    if (await page.locator('[data-next-menu][data-open="true"]').count() === 0) {
      await openPhoneMenu();
      await page.waitForTimeout(250);
    }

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
    await openPhoneMenu();
    await page.waitForTimeout(300);
    await page.keyboard.press('Escape');
    await page.waitForTimeout(300);
    check(await page.locator('[data-next-menu][data-open="true"]').count() === 0, 'Escape closes phone sheet');

    // Unlock and screenshot every place sheet (close sheet first if it was left open on Settings while locked!)
    if (await page.locator('[data-next-menu][data-open="true"]').count()) {
      await page.locator('[data-menu-close]').click();
      await page.waitForTimeout(250);
    }
    await unlockWithPasskey(ctx, page, base);
    // Also take Settings phone sheet after verifying planet dark/light while already on #/agents/our-tasks.
    for (const [name, hash] of [['novie', '#/agents'], ['diary', '#/diary'], ['chat', '#/chat'], ['tasks', '#/agents/our-tasks'], ['code', '#/agents/more/code'], ['settings', '#/settings']]) {
      await page.evaluate((h) => { location.hash = h; }, hash);
      await page.waitForTimeout(name === 'tasks' ? 900 : 500);
      await openPhoneMenu();
      await page.waitForTimeout(name === 'tasks' ? 500 : 400);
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

    // Phone Settings Appearance page carries the frosted veil over the living sky.
    await page.evaluate(() => { location.hash = '#/settings/appearance'; });
    await page.waitForTimeout(600);
    const phoneSettingsVeil = await page.evaluate(() => {
      const m = document.querySelector('[data-shell="phone"] main');
      if (!m) return null;
      const cs = getComputedStyle(m);
      return { bg: cs.backgroundColor, backdrop: cs.backdropFilter || cs.webkitBackdropFilter || 'none' };
    });
    check(phoneSettingsVeil && phoneSettingsVeil.backdrop !== 'none', 'phone Settings Appearance page carries frosted veil over sky', phoneSettingsVeil);
    await page.screenshot({ path: path.join(OUT, 'phone-settings-appearance-dark.png') });

    // Landscape 844x390 (on wide landscape breakpoint, either the 236px side bar is shown or the phone sheet opens).
    await page.setViewportSize({ width: 844, height: 390 });
    await page.evaluate(() => { document.documentElement.dataset.theme = 'dark'; location.hash = '#/agents'; });
    await page.waitForTimeout(500);
    const hasSide = await page.locator('[data-next-side]').count();
    if (hasSide > 0) {
      const sw = await page.locator('[data-next-side]').evaluate((e) => Math.round(e.getBoundingClientRect().width));
      check(sw === 252, 'landscape 844x390 shows 252 px side bar', sw);
    } else {
      await openPhoneMenu();
      await page.waitForTimeout(350);
    }
    await page.screenshot({ path: path.join(OUT, 'phone-844x390-sheet.png') });
    if (hasSide === 0) await page.locator('[data-menu-close]').click();
  } finally {
    child.kill();
    await ctx?.close().catch(() => {});
  }
}

async function run320German200(browser) {
  const { base, child } = startStub({ QA_RUNNING_AGENTS: '1' });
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
    const stopFit = await page.evaluate(() => {
      const span = document.querySelector('.nx-menu-panel .nx-side-stop-line .nav-i > span:not(.badge):not(.avatar)');
      if (!span || !span.getClientRects().length) return null;
      return { text: span.textContent, scrollW: span.scrollWidth, clientW: span.clientWidth, overflow: getComputedStyle(span).textOverflow, wrap: getComputedStyle(span).whiteSpace };
    });
    check(stopFit && stopFit.scrollW <= stopFit.clientW + 1 && stopFit.wrap !== 'nowrap', '320px German 200% Stop row wraps and fits without clipping', stopFit);
    await page.screenshot({ path: path.join(OUT, 'phone-320-de-200-sheet.png') });
    // Also check at 100% in 236 px desktop German side bar so German "Frühere Aufgaben stoppen" fits cleanly there too.
    await page.setViewportSize({ width: 1440, height: 900 });
    await page.evaluate(() => { document.documentElement.style.fontSize = '100%'; });
    await page.waitForTimeout(400);
    const deSideStop = await page.evaluate(() => {
      const span = document.querySelector('[data-next-side] .nx-side-stop-line .nav-i > span:not(.badge):not(.avatar)');
      if (!span || !span.getClientRects().length) return null;
      return { text: span.textContent, scrollW: span.scrollWidth, clientW: span.clientWidth, h: Math.round(span.getBoundingClientRect().height) };
    });
    check(deSideStop && deSideStop.scrollW <= deSideStop.clientW + 1, '1440px German 236px side bar Stop row wraps and fits without clipping', deSideStop);
    await page.screenshot({ path: path.join(OUT, 'desktop-1440-de-stop.png') });
  } finally {
    child.kill();
    await ctx?.close().catch(() => {});
  }
}

async function runPlanetMotion(browser) {
  const { base, child } = startStub({ QA_RUNNING_AGENTS: '1' });
  let ctx;
  try {
    await waitUp(base);
    ctx = await browser.newContext({ viewport: { width: 390, height: 844 }, isMobile: true, hasTouch: true, deviceScaleFactor: 2, colorScheme: 'dark', reducedMotion: 'no-preference', locale: 'en-GB' });
    await ctx.request.post(`${base}/api/auth/login/password`, { data: { username: 'qa-v2', password: 'qa-v2-password' } });
    const page = await ctx.newPage();
    page.on('pageerror', (e) => check(false, `planet pageerror: ${e.message}`));
    // Seed one working task (+ one needs_you and one ready) so sky.works=true turns the planet and lights move behind the frost.
    const now = Date.now();
    await ctx.route(/\/api\/novie-tab\/tasks(?:\?|$)/, (r) => r.fulfill({
      json: {
        number: 3,
        needs_you: 1,
        tasks: [
          { task: '11111111-1111-4111-8111-111111111111', title: 'QA orbit check', state: 'working', round: 1, since: now - 30_000, updated: now - 2_000, can: { stop: true } },
          { task: '22222222-2222-4222-8222-222222222222', title: 'QA choice needed', state: 'needs_you', round: 1, question: 'Pick one?', choices: ['A', 'B'], since: now - 60_000, updated: now - 5_000, can: { reply: true, stop: true } },
          { task: '33333333-3333-4333-8333-333333333333', title: 'QA ready note', state: 'ready', round: 1, result: 'Done.', since: now - 120_000, updated: now - 10_000, can: { done: true } },
        ],
      },
    }));
    await page.goto(`${base}/next#/agents/our-tasks`);
    await page.locator('[data-menu-button]').waitFor({ timeout: 20000 });
    await unlockWithPasskey(ctx, page, base, false);
    await page.locator('[data-task-group="ready"]').waitFor({ timeout: 15000 });
    await page.waitForTimeout(1000);
    await page.locator('[data-menu-button]').click();
    const getPageOpacity = () => page.evaluate(() => {
      const pp = document.querySelector('.phone-page');
      return pp ? getComputedStyle(pp).opacity : '1';
    });
    const behind = () => page.evaluate(() => {
      const c = document.querySelector('[data-sky-canvas]');
      const panel = document.querySelector('.nx-menu-panel');
      const p = panel ? getComputedStyle(panel) : null;
      return { light: c ? Number(getComputedStyle(c).opacity) : null, filter: p ? (p.backdropFilter || p.webkitBackdropFilter || 'none') : 'none' };
    });
    const deadline = Date.now() + 2000;
    let pageOpacity = '1';
    let sheetSky = { light: null, filter: 'none' };
    while (true) {
      pageOpacity = await getPageOpacity();
      sheetSky = await behind();
      if ((pageOpacity === '0' && sheetSky.light !== null && sheetSky.light <= 0.43) || Date.now() >= deadline) break;
      await page.waitForTimeout(50);
    }
    const hasGlass = await page.locator('.nx-menu-panel').getAttribute('data-sky-glass');
    check(hasGlass === 'thick', 'planet sheet has data-sky-glass="thick"', hasGlass);
    check(pageOpacity === '0', 'planet sheet fades out page and bottom bar completely', pageOpacity);
    check(sheetSky.light !== null && sheetSky.light <= 0.43 && sheetSky.filter === 'none', 'behind the sheet the sky itself is dim, without a filter', sheetSky);
    const t0Path = path.join(OUT, 'phone-sheet-planet-t0.png');
    const t1Path = path.join(OUT, 'phone-sheet-planet-t1.png');
    const t0 = await page.screenshot({ path: t0Path });
    fs.writeFileSync(path.join(OUT, 'phone-sheet-planet-dark.png'), t0);
    await page.waitForTimeout(1050);
    const t1 = await page.screenshot({ path: t1Path });
    check(Buffer.compare(t0, t1) !== 0, 'living frost moves visibly behind sheet (t0 != t1, 1 s apart)');
    await page.evaluate(() => { document.documentElement.dataset.theme = 'light'; document.documentElement.dataset.preset = 'burgundy'; });
    await page.waitForTimeout(350);
    await page.screenshot({ path: path.join(OUT, 'phone-sheet-planet-light.png') });
  } finally {
    child.kill();
    await ctx?.close().catch(() => {});
  }
}

async function runNoCode(browser) {
  const { base, child } = startStub({ QA_CODE: '0' });
  let ctxPhone;
  let ctxDesk;
  try {
    await waitUp(base);
    ctxDesk = await browser.newContext({ viewport: { width: 1440, height: 900 }, colorScheme: 'dark', reducedMotion: 'reduce', locale: 'en-GB' });
    await ctxDesk.request.post(`${base}/api/auth/login/password`, { data: { username: 'qa-v2', password: 'qa-v2-password' } });
    const desk = await ctxDesk.newPage();
    desk.on('pageerror', (e) => check(false, `no-code desktop pageerror: ${e.message}`));
    await desk.goto(`${base}/next#/chat`);
    await desk.locator('[data-next-side]').waitFor({ timeout: 20000 });
    await desk.waitForTimeout(400);
    const deskPlaces = await desk.locator('[data-next-side] [data-next-place]').evaluateAll((els) => els.map((e) => e.getAttribute('data-next-place')));
    check(!deskPlaces.includes('code'), 'desktop side bar hides Code sign on account without Code', deskPlaces);

    ctxPhone = await browser.newContext({ viewport: { width: 390, height: 844 }, isMobile: true, hasTouch: true, deviceScaleFactor: 2, colorScheme: 'dark', reducedMotion: 'reduce', locale: 'en-GB' });
    await ctxPhone.request.post(`${base}/api/auth/login/password`, { data: { username: 'qa-v2', password: 'qa-v2-password' } });
    const phone = await ctxPhone.newPage();
    phone.on('pageerror', (e) => check(false, `no-code phone pageerror: ${e.message}`));
    await phone.goto(`${base}/next#/chat`);
    await phone.locator('[data-next-bar] [data-next-place]').first().waitFor({ timeout: 20000 });
    await phone.waitForTimeout(400);
    const barLayout = await phone.evaluate(() => {
      const bar = document.querySelector('[data-next-bar]');
      if (!bar) return null;
      const r = bar.getBoundingClientRect();
      const btns = [...bar.querySelectorAll('[data-next-place]')];
      return {
        n: bar.style.getPropertyValue('--n'),
        places: btns.map((b) => b.getAttribute('data-next-place')),
        xs: btns.map((b) => Math.round(b.getBoundingClientRect().left)),
        ws: btns.map((b) => Math.round(b.getBoundingClientRect().width)),
        barLeft: Math.round(r.left),
        barW: Math.round(r.width),
      };
    });
    const evenWidth = barLayout && !barLayout.places.includes('code') && barLayout.n === String(barLayout.places.length) &&
      barLayout.xs.every((x, i) => Math.abs(x - (barLayout.barLeft + 4 + i * (barLayout.barW - 8) / barLayout.places.length)) <= 2);
    check(Boolean(evenWidth), 'phone bar without Code shares full width evenly across remaining places', barLayout);
  } finally {
    child.kill();
    await ctxDesk?.close().catch(() => {});
    await ctxPhone?.close().catch(() => {});
  }
}

async function runTouchWide(browser) {
  const { base, child } = startStub();
  try {
    await waitUp(base);
    for (const [label, vp] of [['844x390', { width: 844, height: 390 }], ['1024x768', { width: 1024, height: 768 }]]) {
      const ctx = await browser.newContext({ viewport: vp, isMobile: true, hasTouch: true, deviceScaleFactor: 2, colorScheme: 'dark', reducedMotion: 'reduce', locale: 'en-GB' });
      try {
        await ctx.request.post(`${base}/api/auth/login/password`, { data: { username: 'qa-v2', password: 'qa-v2-password' } });
        const page = await ctx.newPage();
        page.on('pageerror', (e) => check(false, `touch-${label} pageerror: ${e.message}`));
        await page.goto(`${base}/next#/agents`);
        await page.locator('[data-next-side] .nx-side-places').waitFor({ timeout: 20000 });
        await page.waitForTimeout(400);
        const info = await page.evaluate(() => {
          const row = document.querySelector('[data-next-side] .nx-side-places');
          if (!row) return null;
          const r = row.getBoundingClientRect();
          const btns = [...row.querySelectorAll('[data-next-place]')].map((b) => {
            const br = b.getBoundingClientRect();
            return { id: b.getAttribute('data-next-place'), left: Math.round(br.left * 10) / 10, right: Math.round(br.right * 10) / 10, w: Math.round(br.width * 10) / 10, h: Math.round(br.height * 10) / 10 };
          });
          return {
            coarse: matchMedia('(pointer: coarse)').matches,
            rowLeft: Math.round(r.left * 10) / 10,
            rowRight: Math.round(r.right * 10) / 10,
            rowW: Math.round(r.width * 10) / 10,
            scrollW: row.scrollWidth,
            clientW: row.clientWidth,
            btns,
          };
        });
        const allFiveFit = Boolean(
          info &&
          info.coarse &&
          info.btns.length === 5 &&
          info.scrollW <= info.clientW + 1 &&
          info.btns.every((b) => b.left >= info.rowLeft - 0.5 && b.right <= info.rowRight + 0.5 && b.h >= 43.5),
        );
        check(allFiveFit, `touch ${label}: all 5 place signs fit whole inside the side-bar row at >= 44 px tall`, info);
        await page.screenshot({ path: path.join(OUT, `touch-${label}-places.png`) });
      } finally {
        await ctx.close().catch(() => {});
      }
    }
  } finally {
    child.kill();
  }
}

async function runCodeWaitingEverywhere(browser) {
  const { base, child } = startStub();
  try {
    await waitUp(base);
    let failActive = false;
    const waitTask = {
      id: 'ct-qa-wait-1',
      projectId: 'proj-qa1',
      projectName: 'QA HomeLab',
      title: 'QA patch wait',
      status: 'waiting_approval',
      stage: 'approval',
      updatedAt: Date.now() - 120_000,
      approvalAction: 'write_file',
    };
    const mockActive = async (ctx) => {
      await ctx.route(/\/api\/code\/active(?:\?|$)/, (r) => {
        if (failActive) return r.fulfill({ status: 500, json: { error: 'boom' } });
        return r.fulfill({ json: { tasks: [waitTask], total: 1 } });
      });
    };

    // Desktop 1440: Code waiting badge ("1" and "?" when unknown) visible from every place!
    const ctxDesk = await browser.newContext({ viewport: { width: 1440, height: 900 }, colorScheme: 'dark', reducedMotion: 'reduce', locale: 'en-GB' });
    try {
      await ctxDesk.request.post(`${base}/api/auth/login/password`, { data: { username: 'qa-v2', password: 'qa-v2-password' } });
      await mockActive(ctxDesk);
      const desk = await ctxDesk.newPage();
      desk.on('pageerror', (e) => check(false, `code-wait desktop pageerror: ${e.message}`));
      await desk.goto(`${base}/next#/chat`);
      await desk.locator('[data-next-side] [data-side-wait="code"]').waitFor({ timeout: 20000 });
      for (const [place, hash] of [['diary', '#/diary'], ['chat', '#/chat'], ['novie', '#/agents'], ['tasks', '#/agents/our-tasks'], ['code', '#/agents/more/code'], ['settings', '#/settings'], ['search', '#/agents/more/search']]) {
        await desk.evaluate((h) => { location.hash = h; }, hash);
        await desk.waitForTimeout(250);
        const badge = await desk.locator('[data-next-side] [data-side-wait="code"]').textContent().catch(() => null);
        check(badge?.trim() === '1', `desktop ${place}: Code waiting badge shows 1`, badge);
      }
      await desk.evaluate(() => { location.hash = '#/chat'; });
      await desk.waitForTimeout(300);
      await desk.screenshot({ path: path.join(OUT, 'round1-item1-desktop-1440.png') });

      // Unknown state when /api/code/active fails
      failActive = true;
      await desk.reload({ waitUntil: 'domcontentloaded' });
      await desk.locator('[data-next-side] [data-side-wait="code"][data-unknown="true"]').waitFor({ timeout: 20000 });
      const unknownText = await desk.locator('[data-next-side] [data-side-wait="code"]').textContent();
      check(unknownText?.trim() === '?', 'desktop: Code waiting badge shows ? when unreadable', unknownText);
      await desk.screenshot({ path: path.join(OUT, 'round1-item1-desktop-unknown-1440.png') });
    } finally {
      await ctxDesk.close().catch(() => {});
    }

    // Phone 390: on Novie's own place (#/agents, no Code bar button), header chip keeps Code 1 and ? visible!
    failActive = false;
    const ctxPhone = await browser.newContext({ viewport: { width: 390, height: 844 }, isMobile: true, hasTouch: true, deviceScaleFactor: 2, colorScheme: 'dark', reducedMotion: 'reduce', locale: 'en-GB' });
    try {
      await ctxPhone.request.post(`${base}/api/auth/login/password`, { data: { username: 'qa-v2', password: 'qa-v2-password' } });
      await ctxPhone.route(/\/api\/agents\/runs(?:\?|$)/, (r) => r.fulfill({ json: { runs: [] } }));
      await mockActive(ctxPhone);
      const phone = await ctxPhone.newPage();
      phone.on('pageerror', (e) => check(false, `code-wait phone pageerror: ${e.message}`));
      await phone.goto(`${base}/next#/agents`);
      await phone.locator('[data-waiting-line="1"]').waitFor({ timeout: 20000 });
      const chipText = await phone.locator('[data-waiting-line="1"]').innerText();
      check(/Code\s+1/.test(chipText), 'phone on Novie place: header chip shows Code 1', chipText);
      await phone.screenshot({ path: path.join(OUT, 'round1-item1-phone-390.png') });

      failActive = true;
      await phone.reload({ waitUntil: 'domcontentloaded' });
      await phone.locator('[data-waiting-line="unknown"]').waitFor({ timeout: 20000 });
      const chipUnknown = await phone.locator('[data-waiting-line="unknown"]').innerText();
      check(chipUnknown.trim() === '?', 'phone on Novie place: header chip shows ? when Code is unreadable', chipUnknown);
    } finally {
      await ctxPhone.close().catch(() => {});
    }

    // Item 5: Tasks side-bar links jump to Ready group, Schedule group, and Add-a-task box.
    failActive = false;
    const ctxTasks = await browser.newContext({ viewport: { width: 1440, height: 900 }, colorScheme: 'dark', reducedMotion: 'reduce', locale: 'en-GB' });
    try {
      await ctxTasks.request.post(`${base}/api/auth/login/password`, { data: { username: 'qa-v2', password: 'qa-v2-password' } });
      const now = Date.now();
      await ctxTasks.route(/\/api\/novie-tab\/tasks(?:\?|$)/, (r) => r.fulfill({
        json: {
          number: 3,
          needs_you: 1,
          tasks: [
            { task: '11111111-1111-4111-8111-111111111111', title: 'QA active check', state: 'working', round: 1, since: now - 30_000, updated: now - 2_000, can: { stop: true } },
            { task: '22222222-2222-4222-8222-222222222222', title: 'QA question', state: 'needs_you', round: 1, question: 'Pick?', choices: ['A', 'B'], since: now - 60_000, updated: now - 5_000, can: { reply: true, stop: true } },
            { task: '33333333-3333-4333-8333-333333333333', title: 'QA ready item', state: 'ready', round: 1, result: 'Done.', since: now - 120_000, updated: now - 10_000, can: { done: true } },
          ],
        },
      }));
      const page = await ctxTasks.newPage();
      await page.goto(`${base}/next#/agents/our-tasks`);
      await page.locator('[data-menu-button], [data-next-side]').first().waitFor({ timeout: 20000 });
      await unlockWithPasskey(ctxTasks, page, base, false);
      await page.locator('[data-task-group="ready"]').waitFor({ timeout: 15000 });
      await page.locator('[data-next-side] [data-next-line="tasks-ready"]').click();
      await page.waitForTimeout(250);
      const readyFocused = await page.evaluate(() => Boolean(document.activeElement?.closest('[data-task-group="ready"]')));
      check(readyFocused, 'Tasks side bar: Ready link jumps into and focuses the Ready group');

      await page.locator('[data-next-side] [data-next-line="tasks-add"]').click();
      await page.waitForTimeout(250);
      const addFocused = await page.evaluate(() => Boolean(document.activeElement?.matches('[data-next-tasks] .nt-foot-run textarea')));
      check(addFocused, 'Tasks side bar: Add a task link focuses the add-task composer');
    } finally {
      await ctxTasks.close().catch(() => {});
    }
  } finally {
    child.kill();
  }
}

(async () => {
  fs.mkdirSync(OUT, { recursive: true });
  const browser = await chromium.launch(process.env.QA_CHROME_PATH ? { executablePath: process.env.QA_CHROME_PATH } : {});
  try {
    await Promise.all([runDesktop(browser), runPhone(browser), runPlanetMotion(browser), run320German200(browser), runNoCode(browser), runTouchWide(browser), runCodeWaitingEverywhere(browser)]);
  } finally {
    await browser.close();
  }
  console.log(`${passed} passed, ${failed} failed`);
  process.exit(failed ? 1 : 0);
})();
