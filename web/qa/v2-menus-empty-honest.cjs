#!/usr/bin/env node
// Chromium QA check for Round 1 L21 (160 ms drop menus) & L37 (EmptyHonest across Made, Place, Channels, Earlier).
// Runs against QA_DIST (default: web/dist) using v2-stub-server.cjs.
'use strict';
const fs = require('node:fs');
const path = require('node:path');
const { spawn } = require('node:child_process');
const { takePort } = require('./ports.cjs');

const DIST = path.resolve(process.env.QA_DIST || path.join(__dirname, '..', 'dist'));
const { chromium } = require(process.env.PLAYWRIGHT_MODULE || 'playwright-core');

let passed = 0;
let failed = 0;
const check = (ok, label, detail) => {
  if (ok) {
    passed += 1;
    console.log(`PASS: ${label}${detail === undefined ? '' : ` ${JSON.stringify(detail)}`}`);
  } else {
    failed += 1;
    console.log(`FAIL: ${label}${detail === undefined ? '' : ` ${JSON.stringify(detail)}`}`);
  }
  return ok;
};

async function startStub(extraEnv = {}) {
  const port = takePort();
  const base = `http://localhost:${port}`;
  const child = spawn(process.execPath, [path.join(__dirname, 'v2-stub-server.cjs'), String(port)], {
    env: {
      ...process.env,
      QA_DIST: DIST,
      AGENTS_BACKEND: '1',
      QA_AGENT_STATES: '1',
      QA_TRY_NEW: '1',
      QA_NEXT: '1',
      QA_NOVIE_TAB: '1',
      QA_WORKSPACES: 'novies-place',
      QA_FRAMING: '1',
      ...extraEnv,
    },
    stdio: 'ignore',
  });
  for (let i = 0; i < 120; i += 1) {
    try {
      if ((await fetch(`${base}/api/ready`)).status < 500) return { child, base };
    } catch { /* wait */ }
    await new Promise((r) => setTimeout(r, 100));
  }
  child.kill();
  throw new Error('stub server did not start');
}

async function loginAndUnlock(ctx, page, base, startHash = '#/agents') {
  await ctx.request.post(`${base}/api/auth/login/password`, { data: { username: 'qa-v2', password: 'qa-v2-password' } });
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
  await page.goto(`${base}/next${startHash}`);
  await page.locator('[data-nav="next"]').waitFor({ timeout: 20000 });
  await page.waitForTimeout(700);
  const lock = page.locator('[data-novie-unlock]');
  if (await lock.count()) await lock.last().click({ timeout: 3000 }).catch(() => {});
  await page.locator('[data-novie-tab="open"]').first().waitFor({ timeout: 15000 }).catch(() => {});
  await page.waitForTimeout(400);
}

// Compute WCAG 2.1 contrast ratio in the browser for .nx-eh-line against its effective background.
const measureEmptyHonest = () => {
  const parseRgba = (str) => {
    const m = str && str.match(/rgba?\(\s*([\d.]+)[,\s]+([\d.]+)[,\s]+([\d.]+)(?:[,\s/]+([\d.]+))?\s*\)/);
    if (!m) return null;
    return [Number(m[1]), Number(m[2]), Number(m[3]), m[4] === undefined ? 1 : Number(m[4])];
  };
  const lin = (c) => {
    const s = c / 255;
    return s <= 0.03928 ? s / 12.92 : ((s + 0.055) / 1.055) ** 2.4;
  };
  const lum = ([r, g, b]) => 0.2126 * lin(r) + 0.7152 * lin(g) + 0.0722 * lin(b);
  const root = document.querySelector('[data-empty-honest]');
  if (!root) return null;
  const line = root.querySelector('.nx-eh-line');
  const svg = root.querySelector('svg');
  const cs = getComputedStyle(line);
  const fg = parseRgba(cs.color) || [255, 255, 255, 1];
  let bg = null;
  let el = line;
  while (el && el !== document.documentElement.parentElement) {
    const c = parseRgba(getComputedStyle(el).backgroundColor);
    if (c && c[3] > 0.9) { bg = c; break; }
    el = el.parentElement;
  }
  if (!bg) {
    const dark = document.documentElement.getAttribute('data-theme') !== 'light';
    bg = dark ? [0, 0, 0, 1] : [255, 248, 249, 1];
  }
  const l1 = Math.max(lum(fg), lum(bg));
  const l2 = Math.min(lum(fg), lum(bg));
  const rect = line.getBoundingClientRect();
  return {
    kind: root.getAttribute('data-empty-honest'),
    surface: root.getAttribute('data-empty-surface'),
    glyph: svg?.getAttribute('data-eh-glyph'),
    angle: svg?.getAttribute('data-ring-angle'),
    ratio: svg?.getAttribute('data-ring-ratio'),
    dots: svg?.querySelectorAll('circle').length ?? 0,
    sentences: root.querySelectorAll('.nx-eh-line').length,
    text: line.textContent?.trim(),
    contrast: Number(((l1 + 0.05) / (l2 + 0.05)).toFixed(2)),
    fg: cs.color,
    bg: `rgb(${bg[0]}, ${bg[1]}, ${bg[2]})`,
    textShadow: cs.textShadow,
    boxShadow: cs.boxShadow,
    filter: cs.filter,
    glyphFilter: svg ? getComputedStyle(svg).filter : 'none',
    overflowX: document.documentElement.scrollWidth - window.innerWidth,
    lineRight: Math.round(rect.right),
    innerWidth: window.innerWidth,
  };
};

async function runL21(browser, base) {
  // Normal motion: 160 ms drop-out-of-trigger.
  const ctx = await browser.newContext({ viewport: { width: 1280, height: 800 }, colorScheme: 'dark', reducedMotion: 'no-preference', locale: 'en-GB' });
  const page = await ctx.newPage();
  const errors = [];
  page.on('pageerror', (e) => errors.push(String(e)));
  try {
    await loginAndUnlock(ctx, page, base, '#/agents/more/earlier');

    // Row menu in Earlier.
    const rowMenuBtn = page.locator('[data-row-menu]').first();
    await rowMenuBtn.waitFor({ timeout: 10000 });
    await rowMenuBtn.click();
    const drop = page.locator('[data-slot="dropdown-menu-content"]').first();
    await drop.waitFor({ timeout: 5000 });
    const rowStyle = await drop.evaluate((el) => {
      const cs = getComputedStyle(el);
      return {
        name: cs.animationName,
        dur: cs.animationDuration,
        origin: cs.transformOrigin,
        timing: cs.animationTimingFunction,
        state: el.getAttribute('data-state'),
        side: el.getAttribute('data-side'),
        dropVar: getComputedStyle(document.documentElement).getPropertyValue('--nx-dur-drop').trim(),
      };
    });
    check(rowStyle.dur === '0.16s' && /^nx-drop-/.test(rowStyle.name), 'L21 row menu opens with 160 ms nx-drop animation', rowStyle);
    check(rowStyle.origin && rowStyle.origin !== '50% 50%', 'L21 row menu anchors transform-origin to trigger edge', rowStyle.origin);
    await page.keyboard.press('Escape');
    await page.waitForTimeout(200);

    // Composer '+' menu popover in Chat.
    await page.evaluate(() => { location.hash = '#/chat'; });
    const plusBtn = page.locator('[data-control="attach"], .nxr-composer button[aria-haspopup="dialog"], .nxr-composer button[aria-label*="Add"], .nxr-composer button[aria-label*="Attach"]').first();
    if (await plusBtn.waitFor({ timeout: 8000 }).then(() => true, () => false)) {
      await plusBtn.click();
      const pop = page.locator('[data-next-plus-pop]').first();
      if (await pop.waitFor({ timeout: 5000 }).then(() => true, () => false)) {
        const popStyle = await pop.evaluate((el) => {
          const cs = getComputedStyle(el);
          return {
            name: cs.animationName,
            dur: cs.animationDuration,
            origin: cs.transformOrigin,
            side: el.getAttribute('data-side'),
          };
        });
        check(popStyle.dur === '0.16s' && /^nx-drop-/.test(popStyle.name), 'L21 + menu opens with 160 ms nx-drop animation', popStyle);
        check(popStyle.origin && popStyle.origin !== '50% 50%', 'L21 + menu anchors transform-origin to trigger edge', popStyle.origin);
        await page.keyboard.press('Escape');
        await page.waitForTimeout(200);
      } else {
        check(false, 'L21 + menu popover opened');
      }
    }

    // Verify approval-guard exclusion & ModelPicker exclusion directly in live CSSOM.
    const guardCheck = await page.evaluate(() => {
      const mk = (attrs, cls) => {
        const el = document.createElement('div');
        el.className = cls || '';
        for (const [k, v] of Object.entries(attrs)) el.setAttribute(k, v);
        el.style.position = 'absolute';
        el.style.left = '-9999px';
        document.body.appendChild(el);
        const cs = getComputedStyle(el);
        const out = { name: cs.animationName, dur: cs.animationDuration, transform: cs.transform };
        el.remove();
        return out;
      };
      return {
        normal: mk({ 'data-slot': 'dropdown-menu-content', 'data-state': 'open', 'data-side': 'bottom' }, 'nv-dropdown'),
        approval: mk({ 'data-slot': 'dropdown-menu-content', 'data-state': 'open', 'data-approval': 'open' }, 'nv-dropdown'),
        novieAsk: mk({ 'data-slot': 'dropdown-menu-content', 'data-state': 'open', 'data-novie-ask': '' }, 'nv-dropdown'),
        armed: mk({ 'data-slot': 'dropdown-menu-content', 'data-state': 'open', 'data-armed': '' }, 'nv-dropdown'),
        modelPicker: mk({ 'data-model-picker': '', 'data-state': 'open' }),
      };
    });
    check(guardCheck.normal.dur === '0.16s' && guardCheck.normal.name === 'nx-drop-down', 'L21 normal dropdown uses 160 ms nx-drop-down', guardCheck.normal);
    check(guardCheck.approval.name === 'none' && guardCheck.novieAsk.name === 'none' && guardCheck.armed.name === 'none', 'L21 excludes approval/novie-ask/armed', guardCheck);
    check(!/^nx-drop-/.test(guardCheck.modelPicker.name), 'L21 does not animate ModelPicker', guardCheck.modelPicker);

    // App-level data-motion="reduce": 0 ms & none.
    const appReduce = await page.evaluate(() => {
      document.documentElement.setAttribute('data-motion', 'reduce');
      const el = document.createElement('div');
      el.className = 'nv-dropdown';
      el.setAttribute('data-slot', 'dropdown-menu-content');
      el.setAttribute('data-state', 'open');
      el.setAttribute('data-side', 'bottom');
      document.body.appendChild(el);
      const cs = getComputedStyle(el);
      const out = { name: cs.animationName, dur: cs.animationDuration, transform: cs.transform, dropVar: getComputedStyle(document.documentElement).getPropertyValue('--nx-dur-drop').trim() };
      el.remove();
      document.documentElement.removeAttribute('data-motion');
      return out;
    });
    check(appReduce.name === 'none' && appReduce.dur === '0s' && appReduce.transform === 'none', 'L21 app data-motion="reduce" yields 0 movement', appReduce);
    check(errors.length === 0, 'L21 no page errors', errors);
  } finally {
    await ctx.close();
  }

  // OS prefers-reduced-motion: reduce: 0 ms & none.
  const rmCtx = await browser.newContext({ viewport: { width: 1280, height: 800 }, colorScheme: 'dark', reducedMotion: 'reduce', locale: 'en-GB' });
  const rmPage = await rmCtx.newPage();
  try {
    await loginAndUnlock(rmCtx, rmPage, base, '#/agents/more/earlier');
    await rmPage.locator('[data-row-menu]').first().click();
    const drop = rmPage.locator('[data-slot="dropdown-menu-content"]').first();
    await drop.waitFor({ timeout: 5000 });
    const osReduce = await drop.evaluate((el) => {
      const cs = getComputedStyle(el);
      return { name: cs.animationName, dur: cs.animationDuration, transform: cs.transform, dropVar: getComputedStyle(document.documentElement).getPropertyValue('--nx-dur-drop').trim() };
    });
    check(osReduce.name === 'none' && osReduce.dur === '0s' && osReduce.transform === 'none', 'L21 OS prefers-reduced-motion yields 0 movement', osReduce);
  } finally {
    await rmCtx.close();
  }
}

async function runL37Theme(browser, base, themeName, opts) {
  const ctx = await browser.newContext({ ...opts, reducedMotion: 'reduce' });
  const page = await ctx.newPage();
  const imgRequests = [];
  let mode = 'empty';
  try {
    await ctx.route(/\/api\/novie-tab\/made-all/, (r) => {
      if (mode === 'unreachable') return r.fulfill({ status: 503, json: { code: 'away' } });
      if (mode === 'privacy') {
        return r.fulfill({
          json: {
            list: [{ made: 'img_qa_1', name: 'sample.png', type: 'image/png', size: 128, at: new Date().toISOString(), gone: false, task: null }],
            older: null,
            complete: true,
          },
        });
      }
      return r.fulfill({ json: { list: [], older: null, complete: true } });
    });
    await ctx.route(/\/api\/novie-tab\/made\?/, (r) => {
      imgRequests.push(r.request().url());
      return r.fulfill({ status: 200, contentType: 'image/png', body: Buffer.from('abcd') });
    });
    await ctx.route(/\/app\/novies-place\/meta/, (r) => {
      if (mode === 'unreachable') return r.fulfill({ status: 500, json: { error: 'down' } });
      return r.fulfill({ json: { state: 'missing', caption: null, generatedAt: null, objectCount: null, cap: null, ageSeconds: null } });
    });
    await ctx.route(/\/api\/channels$/, (r) => {
      if (mode === 'unreachable') return r.fulfill({ status: 500, json: { error: 'down' } });
      return r.fulfill({ json: { channels: [] } });
    });
    await ctx.route(/\/api\/workspace$/, (r) => {
      if (mode === 'unreachable') return r.fulfill({ status: 500, json: { error: 'down' } });
      return r.fulfill({ json: { projects: [], freeChats: [] } });
    });

    await loginAndUnlock(ctx, page, base, '#/agents/more/made');
    if (themeName === 'dark-trueBlack') {
      await page.evaluate(() => { document.documentElement.setAttribute('data-theme', 'dark'); document.documentElement.setAttribute('data-oled', ''); });
    } else if (themeName === 'paper-light') {
      await page.evaluate(() => { document.documentElement.setAttribute('data-theme', 'light'); document.documentElement.removeAttribute('data-oled'); });
    }
    if (opts.font200) {
      await page.evaluate(() => { document.documentElement.style.fontSize = '200%'; });
    }

    const surfaces = [
      ['made', 'agents/more/made'],
      ['place', 'workspace/novies-place'],
      ['channels', 'agents/more/channels'],
      ['earlier', 'agents/more/earlier'],
    ];

    for (const st of ['empty', 'unreachable']) {
      mode = st;
      for (const [name, hash] of surfaces) {
        await page.goto(`${base}/next#/${hash}`);
        await page.reload();
        await page.locator('[data-nav="next"]').waitFor({ timeout: 20000 });
        if (themeName === 'dark-trueBlack') {
          await page.evaluate(() => { document.documentElement.setAttribute('data-theme', 'dark'); document.documentElement.setAttribute('data-oled', ''); });
        } else if (themeName === 'paper-light') {
          await page.evaluate(() => { document.documentElement.setAttribute('data-theme', 'light'); document.documentElement.removeAttribute('data-oled'); });
        }
        if (opts.font200) {
          await page.evaluate(() => { document.documentElement.style.fontSize = '200%'; });
        }
        if (name === 'made' || name === 'place') {
          const lock = page.locator('[data-novie-unlock]');
          if (await lock.count()) await lock.last().click({ timeout: 3000 }).catch(() => {});
        }
        const ok = await page.locator(`[data-empty-honest="${st}"][data-empty-surface="${name}"]`).first().waitFor({ timeout: 10000 }).then(() => true, () => false);
        if (!check(ok, `L37 ${themeName} ${name} ${st}: EmptyHonest rendered`)) continue;
        const m = await page.evaluate(measureEmptyHonest);
        check(m.angle === '-20' && m.ratio === '0.27' && m.dots >= 40, `L37 ${themeName} ${name} ${st}: Saturn -20/0.27 dotted glyph`, { glyph: m.glyph, angle: m.angle, ratio: m.ratio, dots: m.dots });
        check(m.sentences === 1 && m.text.length > 0, `L37 ${themeName} ${name} ${st}: single honest sentence`, m.text);
        check(m.contrast >= 7, `L37 ${themeName} ${name} ${st}: contrast >= 7:1`, { contrast: m.contrast, fg: m.fg, bg: m.bg });
        check(m.textShadow === 'none' && m.boxShadow === 'none' && m.filter === 'none', `L37 ${themeName} ${name} ${st}: 0 glow`, { textShadow: m.textShadow, boxShadow: m.boxShadow, filter: m.filter });
        if (opts.font200) {
          check(m.overflowX <= 1 && m.lineRight <= m.innerWidth + 1, `L37 ${themeName} ${name} ${st}: 320px de-DE 200% no overflow`, { overflowX: m.overflowX, lineRight: m.lineRight, innerWidth: m.innerWidth });
        }
      }
    }

    // Privacy guard: Made with an image tile must default Show pictures to off (0 unasked image requests).
    if (themeName === 'dark-trueBlack') {
      mode = 'privacy';
      imgRequests.length = 0;
      await page.goto(`${base}/next#/agents/more/made`);
      await page.reload();
      await page.locator('[data-next-made-pictures="off"]').waitFor({ timeout: 10000 });
      await page.waitForTimeout(400);
      const imgs = await page.locator('img').count();
      check(imgRequests.length === 0 && imgs === 0, 'L37 Made Show pictures default false (0 unasked image loads)', { imgRequests: imgRequests.length, imgs });
    }
  } finally {
    await ctx.close();
  }
}

(async () => {
  const { child, base } = await startStub();
  const browser = await chromium.launch(process.env.QA_CHROME_PATH ? { executablePath: process.env.QA_CHROME_PATH } : {});
  try {
    await runL21(browser, base);
    await runL37Theme(browser, base, 'dark-trueBlack', { viewport: { width: 390, height: 844 }, colorScheme: 'dark', locale: 'en-GB' });
    await runL37Theme(browser, base, 'paper-light', { viewport: { width: 390, height: 844 }, colorScheme: 'light', locale: 'en-GB' });
    await runL37Theme(browser, base, 'de-DE-320-200pct', { viewport: { width: 320, height: 640 }, colorScheme: 'dark', locale: 'de-DE', font200: true });
  } finally {
    await browser.close();
    child.kill();
  }
  console.log(`\nSummary: ${passed} passed, ${failed} failed`);
  process.exit(failed ? 1 : 0);
})();
