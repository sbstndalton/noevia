#!/usr/bin/env node
// Phone notice ("Novie wrote") browser check & pictures against the made-up stub server.
// Sizes: 393, 320 German, 1280; themes: light and true black. Uses takePort().
'use strict';
const fs = require('node:fs');
const path = require('node:path');
const { spawn } = require('node:child_process');
const { takePort } = require('./ports.cjs');

const DIST = path.resolve(process.env.QA_DIST || path.join(__dirname, '..', 'dist'));
const OUT = path.resolve(process.env.QA_SHOTS || path.join(__dirname, '..', '..', 'reports', 'ui-phone-notice'));
const { chromium } = require(process.env.PLAYWRIGHT_MODULE || 'playwright-core');

const SIZES = [
  { name: '393', width: 393, height: 852, phone: true, locale: 'en-GB' },
  { name: '320-de', width: 320, height: 640, phone: true, locale: 'de-DE' },
  { name: '1280', width: 1280, height: 800, phone: false, locale: 'en-GB' },
];
const THEMES = [
  { name: 'light', scheme: 'light', pref: 'light' },
  { name: 'true-black', scheme: 'dark', pref: { mode: 'dark', trueBlack: true } },
];

let passed = 0;
let failed = 0;
const check = (ok, what, detail) => {
  if (ok) passed += 1;
  else failed += 1;
  console.log(`${ok ? 'PASS' : 'FAIL'} ${what}${ok || detail === undefined ? '' : ` ${JSON.stringify(detail)}`}`);
};

async function startStub(mode = '1') {
  const port = takePort();
  const child = spawn(process.execPath, [path.join(__dirname, 'v2-stub-server.cjs'), String(port)], {
    env: { ...process.env, QA_DIST: DIST, QA_PHONE_NOTICE: mode },
    stdio: 'ignore',
  });
  const base = `http://localhost:${port}`;
  for (let i = 0; i < 100; i += 1) {
    try {
      if ((await fetch(`${base}/api/ready`)).status < 500) return { child, base };
    } catch { /* wait */ }
    await new Promise((r) => setTimeout(r, 100));
  }
  child.kill();
  throw new Error('stub server did not start');
}

async function setStub(base, body) {
  const r = await fetch(`${base}/api/qa-notices`, {
    method: 'POST',
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify(body),
  });
  return r.json();
}

async function openContext(browser, size, theme, initExtra = {}) {
  const ctx = await browser.newContext({
    viewport: { width: size.width, height: size.height },
    colorScheme: theme.scheme,
    isMobile: size.phone,
    hasTouch: size.phone,
    deviceScaleFactor: size.phone ? 2 : 1,
    reducedMotion: 'reduce',
    locale: size.locale,
  });
  await ctx.addInitScript(({ pref, extra }) => {
    try { localStorage.setItem('noevia.v2.theme', JSON.stringify(pref)); } catch { /* ignore */ }
    if (extra.ua) Object.defineProperty(navigator, 'userAgent', { get: () => extra.ua, configurable: true });
    if (extra.platform) Object.defineProperty(navigator, 'platform', { get: () => extra.platform, configurable: true });
    if (typeof extra.maxTouchPoints === 'number') Object.defineProperty(navigator, 'maxTouchPoints', { get: () => extra.maxTouchPoints, configurable: true });
    if (typeof extra.standalone === 'boolean') Object.defineProperty(navigator, 'standalone', { get: () => extra.standalone, configurable: true });
    if (extra.fakePush) {
      const keyBytes = new Uint8Array(65);
      keyBytes[0] = 0x04;
      keyBytes.fill(0x42, 1);
      const state = { sub: extra.initialSub ? {
        endpoint: 'https://fcm.googleapis.com/fcm/send/made-up-qa-token',
        options: { applicationServerKey: keyBytes.buffer.slice(0) },
        getKey: () => new Uint8Array(16).fill(0x11).buffer,
        unsubscribe: async () => { state.sub = null; return true; },
      } : null, registered: extra.initialSub ? '/sw.js?lang=en-GB' : null, permission: extra.permission || 'default' };
      const reg = {
        active: state.registered ? { scriptURL: `${location.origin}${state.registered}` } : null,
        pushManager: {
          getSubscription: async () => state.sub,
          subscribe: async (opts) => {
            state.sub = {
              endpoint: 'https://fcm.googleapis.com/fcm/send/made-up-qa-token',
              options: { applicationServerKey: opts.applicationServerKey },
              getKey: () => new Uint8Array(16).fill(0x11).buffer,
              unsubscribe: async () => { state.sub = null; return true; },
            };
            return state.sub;
          },
        },
        unregister: async () => { state.registered = null; reg.active = null; return true; },
      };
      Object.defineProperty(window, 'PushManager', { value: function PushManager() {}, configurable: true });
      Object.defineProperty(window, 'Notification', {
        value: {
          get permission() { return state.permission; },
          requestPermission: async () => { state.permission = extra.grantOnAsk === false ? 'denied' : 'granted'; return state.permission; },
        },
        configurable: true,
      });
      Object.defineProperty(navigator, 'serviceWorker', {
        value: {
          register: async (url) => { state.registered = url; reg.active = { scriptURL: `${location.origin}${url}` }; return reg; },
          getRegistrations: async () => (state.registered ? [reg] : []),
          getRegistration: async () => (state.registered ? reg : null),
          get ready() { return Promise.resolve(reg); },
          addEventListener() {},
          removeEventListener() {},
        },
        configurable: true,
      });
    }
  }, { pref: theme.pref, extra: initExtra });
  if (size.locale === 'de-DE') {
    await ctx.route('**/api/auth/session', async (r) => {
      const res = await r.fetch();
      const body = await res.json();
      if (body.user) body.user.locale = 'de-DE';
      await r.fulfill({ response: res, json: body });
    });
  }
  const page = await ctx.newPage();
  page.on('pageerror', (e) => check(false, `pageerror ${size.name}/${theme.name}: ${String(e).slice(0, 140)}`));
  return { ctx, page };
}

async function signInAndOpenGeneral(page, base) {
  await page.goto(`${base}/ui-v2.html#/settings/general`, { waitUntil: 'domcontentloaded' });
  const userBox = page.locator('input[name="username"], input[autocomplete="username"]').first();
  if (await userBox.isVisible({ timeout: 3000 }).catch(() => false)) {
    await userBox.fill('qa-v2');
    await page.locator('input[type="password"]').first().fill('qa-v2-password');
    await page.locator('button[type="submit"]').first().click();
  }
  await page.waitForSelector('[data-general-pane]', { timeout: 15000 });
  await page.waitForTimeout(300);
}

async function checkLayout(page, label) {
  const layout = await page.evaluate(() => {
    const over = document.documentElement.scrollWidth - window.innerWidth;
    const small = [...document.querySelectorAll('[data-phone-notice-section] button')]
      .filter((el) => el.getClientRects().length > 0)
      .map((el) => {
        const r = el.getBoundingClientRect();
        return { text: (el.textContent || '').trim(), w: Math.round(r.width), h: Math.round(r.height) };
      })
      .filter((r) => r.h < 44);
    return { over, small };
  });
  check(layout.over <= 1, `${label}: no horizontal overflow`, layout.over);
  if (label.startsWith('393') || label.startsWith('320')) {
    check(layout.small.length === 0, `${label}: touch buttons >= 44px`, layout.small);
  }
}

(async () => {
  fs.mkdirSync(OUT, { recursive: true });
  const browser = await chromium.launch({ headless: true });
  const { child, base } = await startStub('1');
  try {
    // 1. Visual matrix across 393, 320 German, 1280 × light & true black.
    for (const size of SIZES) {
      for (const theme of THEMES) {
        const label = `${size.name}-${theme.name}`;
        await setStub(base, { mode: '1', devices: [{ id: 'nd_other_1', name: 'Tablet', added: '2026-12-20T14:30:00.000Z', this: false, kinds: ['novie-wrote'], state: 'ok' }] });
        const { ctx, page } = await openContext(browser, size, theme, {
          fakePush: true,
          ua: 'Mozilla/5.0 (Linux; Android 14; Pixel 8) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Mobile Safari/537.36',
        });
        await signInAndOpenGeneral(page, base);
        await page.waitForSelector('[data-phone-notice-section]', { timeout: 10000 });
        const state = await page.getAttribute('[data-phone-notice-section]', 'data-phone-notice-state');
        check(state === 'off', `${label}: initial honest state is off`, state);
        await page.locator('[data-phone-notice-section]').scrollIntoViewIfNeeded();
        await page.screenshot({ path: path.join(OUT, `${label}-off.png`) });
        await checkLayout(page, `${label}-off`);

        // Tap switch -> turns on and shows "This device" + "Send a test".
        await page.locator('[data-phone-notice-switch]').click();
        await page.waitForSelector('[data-phone-notice-state="on"]', { timeout: 10000 });
        check(true, `${label}: turned on after tap`);
        await page.locator('[data-phone-notice-test]').click();
        await page.waitForSelector('[data-phone-notice-feedback="settings.phoneNotice.testSent"]', { timeout: 10000 });
        await page.locator('[data-phone-notice-section]').scrollIntoViewIfNeeded();
        await page.screenshot({ path: path.join(OUT, `${label}-on.png`) });
        await checkLayout(page, `${label}-on`);
        await ctx.close();
      }
    }

    // 2. Failing state screenshot (393 light + true-black).
    await setStub(base, { mode: 'failing' });
    for (const theme of THEMES) {
      const { ctx, page } = await openContext(browser, SIZES[0], theme, {
        fakePush: true,
        initialSub: true,
        permission: 'granted',
        ua: 'Mozilla/5.0 (Linux; Android 14; Pixel 8) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Mobile Safari/537.36',
      });
      await signInAndOpenGeneral(page, base);
      await page.waitForSelector('[data-phone-notice-state="failing"]', { timeout: 10000 });
      check(true, `393-${theme.name}: shows failing state`);
      await page.locator('[data-phone-notice-section]').scrollIntoViewIfNeeded();
      await page.screenshot({ path: path.join(OUT, `393-${theme.name}-failing.png`) });
      await ctx.close();
    }

    // 3. iOS browser tab (not standalone): no switch, shows Home Screen steps.
    await setStub(base, { mode: '1' });
    {
      const { ctx, page } = await openContext(browser, SIZES[0], THEMES[0], {
        ua: 'Mozilla/5.0 (iPhone; CPU iPhone OS 18_2 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/18.2 Mobile/15E148 Safari/604.1',
        platform: 'iPhone',
        maxTouchPoints: 5,
        standalone: false,
      });
      await signInAndOpenGeneral(page, base);
      await page.waitForSelector('[data-phone-notice-state="ios-tab"]', { timeout: 10000 });
      check((await page.locator('[data-phone-notice-switch]').count()) === 0, 'ios-tab: no switch shown');
      await page.locator('[data-phone-notice-section]').scrollIntoViewIfNeeded();
      await page.screenshot({ path: path.join(OUT, '393-light-ios-tab.png`) });
      await ctx.close();
    }

    // 4. Server 404: nothing rendered at all.
    await setStub(base, { mode: 'off' });
    {
      const { ctx, page } = await openContext(browser, SIZES[0], THEMES[0], { fakePush: true });
      await signInAndOpenGeneral(page, base);
      await page.waitForTimeout(300);
      check((await page.locator('[data-phone-notice-section]').count()) === 0, '404: nothing rendered');
      await ctx.close();
    }

    // 5. Blocked permission: plain message, no switch.
    await setStub(base, { mode: '1' });
    {
      const { ctx, page } = await openContext(browser, SIZES[0], THEMES[0], {
        fakePush: true,
        permission: 'denied',
        ua: 'Mozilla/5.0 (Linux; Android 14; Pixel 8) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Mobile Safari/537.36',
      });
      await signInAndOpenGeneral(page, base);
      await page.waitForSelector('[data-phone-notice-state="denied"]', { timeout: 10000 });
      check((await page.locator('[data-phone-notice-switch]').count()) === 0, 'denied: no switch shown');
      await ctx.close();
    }

    // 6. Settings search finds General for "phone notice".
    await setStub(base, { mode: '1' });
    {
      const { ctx, page } = await openContext(browser, SIZES[2], THEMES[0], { fakePush: true });
      await signInAndOpenGeneral(page, base);
      await page.locator('[data-settings-search]').fill('phone notice');
      await page.waitForTimeout(200);
      const hit = await page.locator('[data-settings-page="General"], [data-settings-nav] button:has-text("General")').count();
      check(hit > 0, 'search: "phone notice" finds General');
      await ctx.close();
    }
  } finally {
    child.kill();
    await browser.close();
  }
  console.log(`phone-notice QA: ${passed} passed, ${failed} failed`);
  process.exit(failed ? 1 : 0);
})();
