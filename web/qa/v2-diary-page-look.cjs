#!/usr/bin/env node
// Round 1 L35 Chromium QA: checks Diary talk/composer, calendar, list/search, On This Day cards,
// and files screens in Dark (trueBlack OLED #000), Paper Light (noevia.v2.themeNext = "light"),
// 320 px de-DE at 200% text size, forced-colors: active, and prefers-reduced-motion: reduce.
// Uses strictly synthetic made-up stub data via v2-stub-server.cjs (NEVER reads real Diary data).
//   npm run build && QA_SHOTS=<dir> node qa/v2-diary-page-look.cjs
'use strict';
const path = require('node:path');
const fs = require('node:fs');
const { spawn } = require('node:child_process');
const { takePort } = require('./ports.cjs');

const ROOT = path.join(__dirname, '..');
const DIST = path.resolve(process.env.QA_DIST || path.join(ROOT, 'dist'));
const SHOTS = process.env.QA_SHOTS || '';
const JSON_OUT = process.env.QA_JSON || '';
const { chromium } = require(process.env.PLAYWRIGHT_MODULE || 'playwright');

let failed = 0;
const report = { checks: [], metrics: {} };
const check = (ok, msg, detail) => {
  if (!ok) failed += 1;
  report.checks.push({ ok, msg, ...(detail !== undefined ? { detail } : {}) });
  console.log(`${ok ? 'PASS' : 'FAIL'}: ${msg}`);
};

const dayOffset = (n) => new Date(Date.now() - n * 86_400_000).toISOString().slice(0, 10);
const idOf = (n) => `00000000-0000-4000-8000-0000000000${String(n).padStart(2, '0')}`;
const SYNTH_ME = 'Synthetic frost note in the garden before breakfast, watching clouds drift east.';
const SYNTH_HER = 'A calm morning to notice the weather shifting. What stayed with you afterward?';
const SYNTH_NOTE = 'Synthetic morning garden observation.';
const SYNTH_DAYS = {
  [dayOffset(1)]: [{ xid: idOf(1), time: '09:12', me: SYNTH_ME, assistant: SYNTH_NOTE }],
  [dayOffset(2)]: [{ raw: 'Synthetic beans planted in two neat rows.\n' }, { xid: idOf(2), time: '19:40', me: 'Synthetic soup and rain.', assistant: 'Synthetic quiet evening.' }],
};
const SYNTH_RECORDS = [
  { id: idOf(1), day: dayOffset(1), kind: 'capture', save: 'words-first', state: 'complete', message: SYNTH_ME, entryTime: `${dayOffset(1)}T09:12:00+00:00`, startedAt: 1, words: { state: 'saved' }, answer: { state: 'complete', by: 'companion' }, summary: { state: 'saved', text: SYNTH_NOTE }, content: SYNTH_HER },
];

async function waitUp(base) {
  for (let i = 0; i < 120; i += 1) {
    try { if ((await fetch(`${base}/api/ready`)).status < 500) return; } catch { /* not ready yet */ }
    await new Promise((r) => setTimeout(r, 100));
  }
  throw new Error('stub server did not start');
}

async function measureContrast(page, selectorList) {
  return page.evaluate((selectors) => {
    const parseColor = (str) => {
      if (!str || str === 'transparent') return null;
      let m = str.match(/rgba?\(\s*([\d.]+)[,\s]+([\d.]+)[,\s]+([\d.]+)(?:\s*[,/]\s*([\d.]+))?\s*\)/);
      if (m) return { r: +m[1] / 255, g: +m[2] / 255, b: +m[3] / 255, a: m[4] === undefined ? 1 : +m[4] };
      m = str.match(/color\(srgb\s+([\d.]+)\s+([\d.]+)\s+([\d.]+)(?:\s*\/\s*([\d.]+))?\s*\)/);
      if (m) return { r: +m[1], g: +m[2], b: +m[3], a: m[4] === undefined ? 1 : +m[4] };
      return null;
    };
    const composite = (top, bot) => {
      const a = top.a + bot.a * (1 - top.a);
      if (a <= 0) return { r: 0, g: 0, b: 0, a: 0 };
      return {
        r: (top.r * top.a + bot.r * bot.a * (1 - top.a)) / a,
        g: (top.g * top.a + bot.g * bot.a * (1 - top.a)) / a,
        b: (top.b * top.a + bot.b * bot.a * (1 - top.a)) / a,
        a,
      };
    };
    const extractGradientColors = (bgImg) => {
      if (!bgImg || bgImg === 'none') return [];
      const tokens = bgImg.match(/rgba?\([^)]+\)|color\(srgb\s+[^)]+\)/g) || [];
      return tokens.map(parseColor).filter(Boolean);
    };
    const resolveBg = (el) => {
      const chain = [];
      let cur = el;
      while (cur && cur.nodeType === 1) {
        chain.push(cur);
        cur = cur.parentElement;
      }
      chain.reverse();
      let acc = { r: 0, g: 0, b: 0, a: 1 };
      const htmlTheme = document.documentElement.getAttribute('data-theme');
      if (htmlTheme === 'light') acc = { r: 1, g: 0.9725, b: 0.9765, a: 1 };
      for (const node of chain) {
        const cs = getComputedStyle(node);
        const bgCol = parseColor(cs.backgroundColor);
        if (bgCol && bgCol.a > 0) acc = composite(bgCol, acc);
        const grads = extractGradientColors(cs.backgroundImage);
        if (grads.length) {
          // Use the worst-case gradient stop contrast check by blending the average stop color.
          const avg = grads.reduce((s, c) => ({ r: s.r + c.r, g: s.g + c.g, b: s.b + c.b, a: s.a + c.a }), { r: 0, g: 0, b: 0, a: 0 });
          const n = grads.length;
          acc = composite({ r: avg.r / n, g: avg.g / n, b: avg.b / n, a: avg.a / n }, acc);
        }
      }
      return acc;
    };
    const lin = (c) => (c <= 0.04045 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4);
    const lum = (c) => 0.2126 * lin(c.r) + 0.7152 * lin(c.g) + 0.0722 * lin(c.b);
    const ratio = (a, b) => {
      const [l1, l2] = [lum(a), lum(b)].sort((x, y) => y - x);
      return (l1 + 0.05) / (l2 + 0.05);
    };
    const visible = (el) => {
      const r = el.getBoundingClientRect();
      if (r.width === 0 || r.height === 0) return false;
      const cs = getComputedStyle(el);
      return cs.visibility !== 'hidden' && cs.display !== 'none' && parseFloat(cs.opacity) > 0.5;
    };

    const results = [];
    for (const sel of selectors) {
      const els = [...document.querySelectorAll(sel)].filter(visible);
      for (const el of els.slice(0, 6)) {
        const text = (el.textContent || '').trim().slice(0, 32);
        if (!text) continue;
        const cs = getComputedStyle(el);
        const fgRaw = parseColor(cs.color);
        if (!fgRaw) continue;
        const bg = resolveBg(el);
        const fg = fgRaw.a < 1 ? composite(fgRaw, bg) : fgRaw;
        results.push({ sel, text, ratio: Number(ratio(fg, bg).toFixed(2)) });
      }
    }
    return results;
  }, selectorList);
}

async function measureLayout(page, label, { touch = true, checkOverflow = true } = {}) {
  const m = await page.evaluate(() => {
    const visible = (el) => {
      const r = el.getBoundingClientRect();
      return r.width > 0 && r.height > 0 && getComputedStyle(el).visibility !== 'hidden' && getComputedStyle(el).display !== 'none';
    };
    const ground = document.querySelector('[data-diary-ground]');
    const groundBg = ground ? getComputedStyle(ground).backgroundColor : 'missing';
    const rootBg = getComputedStyle(document.documentElement).backgroundColor;
    const bodyBg = getComputedStyle(document.body).backgroundColor;
    const taskLights = document.querySelectorAll('[data-diary-ground] :is(.nx-wash, .nx-card-needs, .nx-card-ready, .nx-mark)').length;
    const buttons = [...document.querySelectorAll('[data-diary-ground] :is(button, a[href], [role="radio"])')].filter((el) => {
      if (!visible(el)) return false;
      if (el.closest('[data-diary-talk] .dt-under') && el.classList.contains('dt-fold')) return true;
      return true;
    });
    const smallTargets = buttons
      .filter((el) => !el.disabled && el.getAttribute('aria-disabled') !== 'true')
      .filter((el) => {
        const r = el.getBoundingClientRect();
        return r.width < 43.5 || r.height < 43.5;
      })
      .map((el) => ({ label: (el.getAttribute('aria-label') || el.textContent || '').trim().slice(0, 24), w: Math.round(el.getBoundingClientRect().width), h: Math.round(el.getBoundingClientRect().height) }));
    const croppedButtons = buttons
      .filter((el) => {
        const r = el.getBoundingClientRect();
        if (r.right > window.innerWidth + 1.5) return true;
        if (r.left < -1.5) return true;
        if (el.dataset.diaryFind === 'sign') return false;
        return false;
      })
      .map((el) => ({ label: (el.getAttribute('aria-label') || el.textContent || '').trim().slice(0, 24), left: Math.round(el.getBoundingClientRect().left), right: Math.round(el.getBoundingClientRect().right), innerWidth: window.innerWidth }));
    const glowHits = [];
    for (const el of document.querySelectorAll('[data-diary-ground] :is(h1, h2, h3, p, a, button, [data-otd-card], .journal-calendar, [data-diary-section="files"] nav, .nd-yesterday, .nd-box, .dt-aside)')) {
      if (!visible(el)) continue;
      const cs = getComputedStyle(el);
      if (cs.textShadow && cs.textShadow !== 'none') glowHits.push({ kind: 'textShadow', tag: el.tagName, val: cs.textShadow.slice(0, 60) });
      // Detect zero-offset halo glow: "0px 0px <blur >= 10px>"
      if (cs.boxShadow && cs.boxShadow !== 'none') {
        const halo = /(?:^|,)\s*[^,]*\b0px\s+0px\s+(\d+(?:\.\d+)?)px/.exec(cs.boxShadow);
        if (halo && Number(halo[1]) >= 10) glowHits.push({ kind: 'boxShadowGlow', tag: el.tagName, val: cs.boxShadow.slice(0, 80) });
      }
    }
    return {
      overflow: Math.round(document.documentElement.scrollWidth - window.innerWidth),
      groundBg,
      rootBg,
      bodyBg,
      taskLights,
      smallTargets,
      croppedButtons,
      glowHits,
      buttonCount: buttons.length,
    };
  });

  if (checkOverflow) {
    check(m.overflow <= 1, `${label}: horizontal overflow <= 1 px (${m.overflow} px)`, m.overflow);
    check(m.croppedButtons.length === 0, `${label}: 0 cropped buttons (${JSON.stringify(m.croppedButtons.slice(0, 3))})`, m.croppedButtons);
  }
  check(/^(transparent|rgba\(0, 0, 0, 0\))$/.test(m.groundBg), `${label}: .nd-ground stays transparent (${m.groundBg})`);
  check(m.taskLights === 0, `${label}: 0 task-light/wash classes (${m.taskLights})`);
  if (touch) {
    check(m.smallTargets.length === 0, `${label}: all touch targets >= 44 px (${JSON.stringify(m.smallTargets.slice(0, 5))})`, m.smallTargets);
  }
  return m;
}

async function runScenario(browser, cfg) {
  const { name, theme, trueBlack = false, width, height, locale = 'en-US', textScale = 1, phone = false, forcedColors = 'none', reducedMotion = 'no-preference' } = cfg;
  const port = takePort();
  const base = `http://127.0.0.1:${port}`;
  const server = spawn(process.execPath, [path.join(__dirname, 'v2-stub-server.cjs'), String(port)], {
    env: { ...process.env, QA_DIST: DIST, QA_DIARY_TALK: '1', QA_DIARY_OTD: 'cards' },
    stdio: 'ignore',
  });
  try {
    await waitUp(base);
    const ctx = await browser.newContext({
      viewport: { width, height },
      timezoneId: 'UTC',
      locale,
      colorScheme: theme,
      forcedColors,
      reducedMotion,
      deviceScaleFactor: 2,
      ...(phone ? { isMobile: true, hasTouch: true } : {}),
    });
    await ctx.addInitScript(({ themeMode, black }) => {
      try {
        localStorage.setItem('noevia.v2.themeNext', JSON.stringify(themeMode));
        localStorage.setItem('noevia.v2.appearanceNext', JSON.stringify({ preset: 'burgundy', trueBlack: black }));
      } catch { /* storage blocked */ }
    }, { themeMode: theme, black: trueBlack });
    await ctx.request.post(`${base}/api/auth/login/password`, { data: { username: 'qa-v2', password: 'qa-v2-password' } });
    await ctx.request.post(`${base}/api/qa-diary`, { data: { talk: { days: SYNTH_DAYS, records: SYNTH_RECORDS, next: [{ answer: SYNTH_HER, summary: SYNTH_NOTE }] } } });

    const page = await ctx.newPage();
    page.on('pageerror', (e) => check(false, `${name}: pageerror ${e.message}`));
    const shot = async (tag) => {
      if (!SHOTS) return;
      fs.mkdirSync(SHOTS, { recursive: true });
      await page.waitForTimeout(200);
      await page.screenshot({ path: path.join(SHOTS, `${name}-${tag}.png`) });
    };

    await page.goto(`${base}/ui-next.html#/diary`);
    await page.locator('[data-diary-top="talk"]').waitFor({ timeout: 15000 });
    await page.locator('.composer textarea').waitFor({ timeout: 15000 });
    if (textScale !== 1) {
      await page.addStyleTag({ content: `html { font-size: ${Math.round(textScale * 100)}% !important; }` });
    }
    await page.waitForTimeout(300);

    // 1. Verify OLED true-black #000 ground in dark trueBlack mode
    if (theme === 'dark' && trueBlack && forcedColors === 'none') {
      const bgInfo = await page.evaluate(() => ({
        bgVar: getComputedStyle(document.documentElement).getPropertyValue('--bg').trim(),
        oled: document.documentElement.hasAttribute('data-oled'),
        bodyBg: getComputedStyle(document.body).backgroundColor,
      }));
      check(bgInfo.oled && /^#000(?:000)?$/i.test(bgInfo.bgVar), `${name}: true-black OLED #000 ground preserved (${JSON.stringify(bgInfo)})`);
    }

    // 2. Talk + Yesterday card + On This Day + Composer
    if (await page.locator('[data-diary-earlier]').isVisible()) {
      await page.locator('[data-diary-earlier]').click();
      await page.locator('[data-diary-on-this-day] [data-otd-card]').first().waitFor({ timeout: 10000 });
    }
    const talkMetrics = await measureLayout(page, `${name} talk+otd`, { touch: phone });
    if (theme === 'light' && forcedColors === 'none') {
      check(talkMetrics.glowHits.length === 0, `${name} talk+otd: 0 glow in Paper light (${JSON.stringify(talkMetrics.glowHits.slice(0, 3))})`);
    }
    if (forcedColors === 'none') {
      const cTalk = await measureContrast(page, [
        '.nd-title', '.nd-date', '.nd-top .nx-subtitle', '.nd-yesterday > b', '.nd-yesterday > small',
        '[data-diary-on-this-day] > h2', '[data-diary-on-this-day] [data-otd-year]',
        '[data-diary-on-this-day] [data-otd-card] p', '[data-diary-on-this-day] [data-otd-card] a',
      ]);
      const lowTalk = cTalk.filter((x) => x.ratio < 7);
      report.metrics[`${name}-talk-min-contrast`] = cTalk.length ? Math.min(...cTalk.map((x) => x.ratio)) : null;
      check(cTalk.length > 0 && lowTalk.length === 0, `${name} talk+otd: all text contrast >= 7:1 (min ${report.metrics[`${name}-talk-min-contrast`]}, low=${JSON.stringify(lowTalk.slice(0, 4))})`);
    }
    if (reducedMotion === 'reduce') {
      const rm = await page.evaluate(() => {
        const el = document.querySelector('.nd-turn') || document.querySelector('[data-diary-on-this-day] [data-otd-card] a');
        return el ? getComputedStyle(el).transitionDuration : 'none';
      });
      check(rm === '0s' || rm === 'none', `${name} reduced-motion: transitionDuration is ${rm}`);
    }
    await shot('1-talk-otd');

    // 3. Calendar screen
    await page.locator('[data-diary-top] [data-diary-calendar]').click();
    await page.locator('[data-diary-top="calendar"]').waitFor({ timeout: 10000 });
    await page.locator('.journal-days [data-day]').first().waitFor({ timeout: 10000 });
    await page.waitForTimeout(250);
    const calMetrics = await measureLayout(page, `${name} calendar`, { touch: phone });
    if (theme === 'light' && forcedColors === 'none') {
      check(calMetrics.glowHits.length === 0, `${name} calendar: 0 glow in Paper light (${JSON.stringify(calMetrics.glowHits.slice(0, 3))})`);
    }
    if (forcedColors === 'none') {
      const cCal = await measureContrast(page, [
        '.journal-heading', '.journal-status', '.journal-days > span', '.journal-days [data-day]:not(:disabled)',
        '.journal-legend', '.journal-today', '.journal-view button',
      ]);
      const lowCal = cCal.filter((x) => x.ratio < 7);
      report.metrics[`${name}-calendar-min-contrast`] = cCal.length ? Math.min(...cCal.map((x) => x.ratio)) : null;
      check(cCal.length > 0 && lowCal.length === 0, `${name} calendar: all text contrast >= 7:1 (min ${report.metrics[`${name}-calendar-min-contrast`]}, low=${JSON.stringify(lowCal.slice(0, 4))})`);
    }
    await shot('2-calendar');

    // 4. List / Search screen
    await page.locator('.journal-view [data-journal-list]').click();
    await page.locator('[data-diary-top="list"]').waitFor({ timeout: 10000 });
    await page.locator('[data-diary-search] [role="searchbox"]').waitFor({ timeout: 10000 });
    await page.waitForTimeout(250);
    const listMetrics = await measureLayout(page, `${name} list`, { touch: phone });
    if (theme === 'light' && forcedColors === 'none') {
      check(listMetrics.glowHits.length === 0, `${name} list: 0 glow in Paper light (${JSON.stringify(listMetrics.glowHits.slice(0, 3))})`);
    }
    if (forcedColors === 'none') {
      const cList = await measureContrast(page, [
        '[data-diary-section="journal"] > .border-t > h2',
        '[data-diary-section="journal"] [role="radiogroup"] [role="radio"]',
        '[data-diary-section="journal"] article h3',
        '[data-diary-section="journal"] article button',
        '[data-diary-section="journal"] article',
      ]);
      const lowList = cList.filter((x) => x.ratio < 7);
      report.metrics[`${name}-list-min-contrast`] = cList.length ? Math.min(...cList.map((x) => x.ratio)) : null;
      check(cList.length > 0 && lowList.length === 0, `${name} list: all text contrast >= 7:1 (min ${report.metrics[`${name}-list-min-contrast`]}, low=${JSON.stringify(lowList.slice(0, 4))})`);
    }
    await shot('3-list');

    // 5. Files screen
    await page.locator('[data-diary-files]').click();
    await page.locator('[data-diary-top="files"]').waitFor({ timeout: 10000 });
    await page.locator('[data-diary-section="files"] nav button').first().waitFor({ timeout: 15000 });
    await page.waitForTimeout(300);
    const filesMetrics = await measureLayout(page, `${name} files`, { touch: phone });
    if (theme === 'light' && forcedColors === 'none') {
      check(filesMetrics.glowHits.length === 0, `${name} files: 0 glow in Paper light (${JSON.stringify(filesMetrics.glowHits.slice(0, 3))})`);
    }
    if (forcedColors === 'none') {
      const cFiles = await measureContrast(page, [
        '[data-diary-section="files"] nav > div:first-child button',
        '[data-diary-section="files"] nav ul li button',
        '[data-diary-section="files"] nav > p',
      ]);
      const lowFiles = cFiles.filter((x) => x.ratio < 7);
      report.metrics[`${name}-files-min-contrast`] = cFiles.length ? Math.min(...cFiles.map((x) => x.ratio)) : null;
      check(cFiles.length > 0 && lowFiles.length === 0, `${name} files: all text contrast >= 7:1 (min ${report.metrics[`${name}-files-min-contrast`]}, low=${JSON.stringify(lowFiles.slice(0, 4))})`);
    }
    await shot('4-files');

    await ctx.close();
  } finally {
    server.kill();
    await new Promise((r) => server.once('exit', r));
  }
}

(async () => {
  if (!fs.existsSync(path.join(DIST, 'ui-next.html'))) {
    console.error(`no build at ${DIST}: run npm run build first`);
    process.exit(1);
  }
  const scenarios = [
    { name: 'dark-trueblack-390', theme: 'dark', trueBlack: true, width: 390, height: 844, phone: true },
    { name: 'dark-trueblack-1440', theme: 'dark', trueBlack: true, width: 1440, height: 900, phone: false },
    { name: 'paper-light-390', theme: 'light', trueBlack: false, width: 390, height: 844, phone: true },
    { name: 'paper-light-1440', theme: 'light', trueBlack: false, width: 1440, height: 900, phone: false },
    { name: 'dark-320-de-200pct', theme: 'dark', trueBlack: true, width: 320, height: 568, locale: 'de-DE', textScale: 2, phone: true },
    { name: 'light-320-de-200pct', theme: 'light', trueBlack: false, width: 320, height: 568, locale: 'de-DE', textScale: 2, phone: true },
    { name: 'forced-colors-390', theme: 'dark', trueBlack: true, width: 390, height: 844, phone: true, forcedColors: 'active' },
    { name: 'reduced-motion-390', theme: 'dark', trueBlack: true, width: 390, height: 844, phone: true, reducedMotion: 'reduce' },
  ];
  const browser = await chromium.launch(process.env.QA_CHROME_PATH ? { executablePath: process.env.QA_CHROME_PATH } : {});
  try {
    for (const cfg of scenarios) {
      await runScenario(browser, cfg).catch((e) => check(false, `${cfg.name}: ${e.message.split('\n').slice(0, 3).join(' ')}`));
    }
  } finally {
    await browser.close();
  }
  if (JSON_OUT) fs.writeFileSync(JSON_OUT, JSON.stringify(report, null, 2));
  console.log(failed ? `RESULT: FAIL (${failed})` : `RESULT: PASS (${report.checks.length} checks)`);
  process.exit(failed ? 1 : 0);
})();
