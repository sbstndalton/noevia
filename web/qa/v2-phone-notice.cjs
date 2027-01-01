#!/usr/bin/env node
// Phone notice ("Novie wrote") browser check & pictures against the made-up stub server.
// Sizes: 393, 320 German, 1280; themes: light and true black. Uses takePort().
// Also verifies the real service worker at /sw.js using CDP ServiceWorker.deliverPushMessage.
'use strict';
const fs = require('node:fs');
const path = require('node:path');
const { spawn } = require('node:child_process');
const { takePort } = require('./ports.cjs');

const DIST = path.resolve(process.env.QA_DIST || path.join(__dirname, '..', 'dist'));
const OUT = path.resolve(process.env.QA_SHOTS || path.join(__dirname, '..', '..', 'reports', 'ui-phone-notice'));
const { chromium } = require(process.env.PLAYWRIGHT_MODULE || 'playwright-core');
const CHROME_PATH = process.env.QA_CHROME_PATH || undefined;

const SIZES = [
  { name: '393', width: 393, height: 852, phone: true, locale: 'en-GB' },
  { name: '320-de', width: 320, height: 640, phone: true, locale: 'de-DE' },
  { name: '1280', width: 1280, height: 800, phone: false, locale: 'en-GB' },
];
const THEMES = [
  { name: 'light', scheme: 'light', pref: 'light' },
  { name: 'true-black', scheme: 'dark', pref: { mode: 'dark', trueBlack: true } },
];

const CHROME_UA = 'Mozilla/5.0 (Linux; Android 14; Pixel 8) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Mobile Safari/537.36';
const IOS_UA = 'Mozilla/5.0 (iPhone; CPU iPhone OS 18_2 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/18.2 Mobile/15E148 Safari/604.1';
const FIREFOX_UA = 'Mozilla/5.0 (X11; Linux x86_64; rv:133.0) Gecko/20100101 Firefox/133.0';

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
      if ((await fetch(`${base}/api/ready`)).status < 500) return { child, base, port };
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
    permissions: initExtra.permissions || [],
  });
  await ctx.addInitScript(({ pref, extra }) => {
    try { localStorage.setItem('noevia.v2.theme', JSON.stringify(pref)); } catch { /* ignore */ }
    if (extra.ua) Object.defineProperty(navigator, 'userAgent', { get: () => extra.ua, configurable: true });
    if (extra.platform) Object.defineProperty(navigator, 'platform', { get: () => extra.platform, configurable: true });
    if (typeof extra.maxTouchPoints === 'number') Object.defineProperty(navigator, 'maxTouchPoints', { get: () => extra.maxTouchPoints, configurable: true });
    if (typeof extra.standalone === 'boolean') Object.defineProperty(navigator, 'standalone', { get: () => extra.standalone, configurable: true });
    if (extra.ownerUserId) {
      try { localStorage.setItem('noevia:phone-notice', JSON.stringify({ for: extra.ownerUserId })); } catch { /* ignore */ }
    }
    if (extra.fakePush) {
      const keyBytes = new Uint8Array(65);
      keyBytes[0] = 0x04;
      keyBytes.fill(0x42, 1);
      const state = {
        sub: extra.initialSub ? {
          endpoint: extra.endpoint || 'https://fcm.googleapis.com/fcm/send/made-up-qa-token',
          options: { applicationServerKey: keyBytes.buffer.slice(0) },
          getKey: () => new Uint8Array(16).fill(0x11).buffer,
          unsubscribe: async () => { state.sub = null; return true; },
        } : null,
        registered: extra.initialSub ? '/sw.js?lang=en-GB' : null,
        permission: extra.permission || 'default',
      };
      const reg = {
        active: state.registered ? { scriptURL: `${location.origin}${state.registered}` } : null,
        pushManager: {
          getSubscription: async () => state.sub,
          subscribe: async (opts) => {
            state.sub = {
              endpoint: extra.endpoint || 'https://fcm.googleapis.com/fcm/send/made-up-qa-token',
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
          requestPermission: async () => {
            state.permission = extra.grantOnAsk === false ? 'denied' : 'granted';
            return state.permission;
          },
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
    await ctx.route('**/api/account/preferences', async (r) => {
      const res = await r.fetch();
      const body = await res.json().catch(() => ({}));
      if (r.request().method() === 'GET') {
        await r.fulfill({ response: res, json: { ...body, locale: 'de-DE' } });
      } else {
        await r.fulfill({ response: res, json: body });
      }
    });
  }
  const page = await ctx.newPage();
  page.on('pageerror', (e) => check(false, `pageerror ${size.name}/${theme.name}: ${String(e).slice(0, 140)}`));
  return { ctx, page };
}

async function signInAndOpenGeneral(page, base) {
  await page.goto(`${base}/ui-v2.html#/settings/general`, { waitUntil: 'domcontentloaded' });
  const userBox = page.locator('input[autocomplete^="username"], input[name="username"]').first();
  const needLogin = await userBox.waitFor({ state: 'visible', timeout: 5000 }).then(() => true, () => false);
  if (needLogin) {
    await userBox.fill('qa-v2');
    const pwBox = page.locator('input[autocomplete="current-password"], input[type="password"]').first();
    if (!(await pwBox.isVisible().catch(() => false))) {
      const usePw = page.locator('button:has-text("Use a password instead"), button:has-text("Passwort")').first();
      if (await usePw.waitFor({ state: 'visible', timeout: 2000 }).then(() => true, () => false)) await usePw.click();
    }
    await pwBox.waitFor({ state: 'visible', timeout: 5000 });
    await pwBox.fill('qa-v2-password');
    await page.locator('button[type="submit"]').first().click();
    await pwBox.waitFor({ state: 'hidden', timeout: 10000 }).catch(() => {});
    const later = page.locator('button:has-text("Set up later"), button:has-text("Später einrichten")').first();
    if (await later.waitFor({ state: 'visible', timeout: 2000 }).then(() => true, () => false)) {
      await later.click();
      await later.waitFor({ state: 'hidden', timeout: 5000 }).catch(() => {});
    }
    await page.evaluate(() => { location.hash = '#/settings/general'; });
  }
  await page.waitForSelector('[data-general-pane]', { timeout: 15000 });
  await page.waitForTimeout(350);
}

async function scrollToNotice(page) {
  await page.evaluate(() => {
    const el = document.querySelector('[data-phone-notice-section]');
    if (el) el.scrollIntoView({ block: 'start', behavior: 'instant' });
  });
  await page.waitForTimeout(150);
}

async function checkLayout(page, label) {
  const layout = await page.evaluate(() => {
    const over = document.documentElement.scrollWidth - window.innerWidth;
    const small = [...document.querySelectorAll('[data-phone-notice-section] button')]
      .filter((el) => el.getClientRects().length > 0)
      .map((el) => {
        const r = el.getBoundingClientRect();
        let w = r.width;
        let h = r.height;
        if (el.getAttribute('data-slot') === 'switch') {
          const after = getComputedStyle(el, '::after');
          const aw = parseFloat(after.width) || 0;
          const ah = parseFloat(after.height) || 0;
          if (aw > w) w = aw;
          if (ah > h) h = ah;
        }
        return { text: (el.getAttribute('aria-label') || el.textContent || '').trim(), w: Math.round(w), h: Math.round(h) };
      })
      .filter((r) => r.w < 44 || r.h < 44);
    return { over, small };
  });
  check(layout.over <= 1, `${label}: no horizontal overflow`, layout.over);
  if (label.startsWith('393') || label.startsWith('320')) {
    check(layout.small.length === 0, `${label}: touch targets >= 44px`, layout.small);
  }
}

async function verifyRealServiceWorker(browser, base) {
  const ctx = await browser.newContext({
    viewport: { width: 393, height: 852 },
    colorScheme: 'dark',
    permissions: ['notifications'],
    locale: 'en-GB',
  });
  const page = await ctx.newPage();
  const cdp = await ctx.newCDPSession(page);
  try {
    // Nothing was ever switched on here: loading, signing in and the settings card leave no worker and no word behind.
    await signInAndOpenGeneral(page, base);
    const untouched = await page.evaluate(async () => ({ regs: (await navigator.serviceWorker.getRegistrations()).length, mark: localStorage.getItem('noevia:phone-notice') }));
    check(untouched.regs === 0 && untouched.mark === null, 'real-sw: never switched on, nothing here', untouched);
    // This Chrome has no push service, so no subscription: the settings card would rightly end a worker without one. The chat page leaves it alone.
    await page.evaluate(() => { location.hash = '#/chat'; });
    const mark = () => page.evaluate(async () => { const { user } = await (await fetch('/api/auth/session')).json(); localStorage.setItem('noevia:phone-notice', JSON.stringify({ for: user.id })); return user.id; });
    await mark();
    const registrations = (p) => p.evaluate(() => new Promise((resolve) => {
      const deadline = Date.now() + 8000;
      const poll = async () => { const count = (await navigator.serviceWorker.getRegistrations()).length; if (count === 0 || Date.now() >= deadline) return resolve(count); return setTimeout(poll, 100); };
      void poll();
    }));

    // Enable ServiceWorker domain and capture registration versions.
    const versions = [];
    cdp.on('ServiceWorker.workerVersionUpdated', (ev) => {
      for (const v of ev.versions || []) versions.push(v);
    });
    await cdp.send('ServiceWorker.enable');

    // Attach to any real SW target using a raw flattened CDP message bridge.
    const browserCdp = await browser.newBrowserCDPSession();
    let msgId = 1;
    const pending = new Map();
    browserCdp.on('Target.receivedMessageFromTarget', (ev) => {
      try {
        const msg = JSON.parse(ev.message);
        const handler = pending.get(msg.id);
        if (handler) {
          pending.delete(msg.id);
          handler(msg);
        }
      } catch { /* ignore */ }
    });
    const sendToTarget = (sessionId, method, params = {}) => new Promise((resolve, reject) => {
      const id = msgId++;
      const timer = setTimeout(() => { pending.delete(id); reject(new Error(`CDP timeout: ${method}`)); }, 5000);
      pending.set(id, (msg) => {
        clearTimeout(timer);
        if (msg.error) reject(new Error(msg.error.message));
        else resolve(msg.result);
      });
      browserCdp.send('Target.sendMessageToTarget', { sessionId, message: JSON.stringify({ id, method, params }) }).catch((err) => {
        clearTimeout(timer);
        pending.delete(id);
        reject(err);
      });
    });

    const attachSw = async (scriptMatch) => {
      for (let i = 0; i < 40; i += 1) {
        const { targetInfos } = await browserCdp.send('Target.getTargets');
        const sw = targetInfos.find((t) => t.type === 'service_worker' && t.url.includes(scriptMatch));
        if (sw) {
          const { sessionId } = await browserCdp.send('Target.attachToTarget', { targetId: sw.targetId, flatten: false });
          await sendToTarget(sessionId, 'Runtime.evaluate', {
            expression: `
              if (!self.__qaSpyInstalled) {
                self.__qaSpyInstalled = true;
                self.__qaShown = [];
                self.__qaOpened = [];
                self.registration.showNotification = async (title, options) => {
                  self.__qaShown.push({ title, options });
                };
                self.clients.openWindow = async (url) => {
                  self.__qaOpened.push(url);
                  return null;
                };
                self.__qaMatchAll = self.clients.matchAll.bind(self.clients);
                self.clients.matchAll = async () => [];
              }
            `,
          });
          return { sw, sessionId };
        }
        await new Promise((r) => setTimeout(r, 100));
      }
      throw new Error(`service worker target not found for ${scriptMatch}`);
    };

    const waitForVersion = async (scriptMatch, timeoutMs = 10000) => {
      const deadline = Date.now() + timeoutMs;
      while (Date.now() < deadline) {
        const hit = [...versions].reverse().find((v) => v.scriptURL.includes(scriptMatch) && v.status === 'activated');
        if (hit) return hit;
        await new Promise((r) => setTimeout(r, 100));
      }
      throw new Error(`activated service worker version not found for ${scriptMatch}`);
    };

    // 1. Register /sw.js?lang=en-GB at root scope '/' for real.
    const regInfo = await page.evaluate(async () => {
      const reg = await navigator.serviceWorker.register('/sw.js?lang=en-GB', { scope: '/' });
      const active = await navigator.serviceWorker.ready;
      return { scope: reg.scope, scriptURL: active.active ? active.active.scriptURL : '' };
    });
    check(regInfo.scope === `${base}/`, 'real-sw: registered at root scope /', regInfo.scope);
    check(regInfo.scriptURL === `${base}/sw.js?lang=en-GB`, 'real-sw: active script URL matches en-GB', regInfo.scriptURL);

    const enVersion = await waitForVersion('lang=en-GB');
    const enTarget = await attachSw('lang=en-GB');

    const waitForShown = async (sessionId, expectedCount, timeoutMs = 5000) => {
      const deadline = Date.now() + timeoutMs;
      let latest = [];
      while (Date.now() < deadline) {
        const res = await sendToTarget(sessionId, 'Runtime.evaluate', { expression: 'JSON.stringify(self.__qaShown || [])', returnByValue: true });
        latest = JSON.parse(res.result.value || '[]');
        if (latest.length >= expectedCount) return latest;
        await new Promise((r) => setTimeout(r, 100));
      }
      return latest;
    };

    // Deliver real push messages via CDP ServiceWorker.deliverPushMessage.
    const origin = base;
    await cdp.send('ServiceWorker.deliverPushMessage', { origin, registrationId: enVersion.registrationId, data: JSON.stringify({ v: 1, kind: 'novie-wrote', title: 'INJECTED', body: 'SECRET' }) });
    await cdp.send('ServiceWorker.deliverPushMessage', { origin, registrationId: enVersion.registrationId, data: JSON.stringify({ v: 1, kind: 'test' }) });
    await cdp.send('ServiceWorker.deliverPushMessage', { origin, registrationId: enVersion.registrationId, data: '{damaged-json' });
    await cdp.send('ServiceWorker.deliverPushMessage', { origin, registrationId: enVersion.registrationId, data: JSON.stringify({ v: 2, kind: 'novie-wrote' }) });

    const shown = await waitForShown(enTarget.sessionId, 4, 5000);
    check(shown.length === 4, 'real-sw: received 4 CDP push messages', shown.length);
    check(shown[0]?.options?.body === 'Novie wrote to you.' && shown[0]?.options?.tag === 'noevia-notice' && !JSON.stringify(shown[0]).includes('SECRET'), 'real-sw: novie-wrote shows fixed English words and ignores push text', shown[0]);
    check(shown[1]?.options?.body === 'Test notice from Noevia.' && shown[1]?.options?.tag === 'noevia-notice', 'real-sw: test shows fixed test words', shown[1]);
    check(shown[2]?.title === 'Noevia: something new' && shown[2]?.options?.tag === 'noevia-notice', 'real-sw: damaged push shows neutral notice', shown[2]);
    check(shown[3]?.title === 'Noevia: something new' && shown[3]?.options?.tag === 'noevia-notice', 'real-sw: unknown v:2 shows neutral notice', shown[3]);
    // An alarm has a place of its own on the phone: what she writes after it doesn't take that.
    await cdp.send('ServiceWorker.deliverPushMessage', { origin, registrationId: enVersion.registrationId, data: JSON.stringify({ v: 1, kind: 'new-device', name: 'SECRET' }) });
    const alarm = (await waitForShown(enTarget.sessionId, 5, 5000))[4];
    check(alarm?.options?.body === 'A new device opened Novie.' && alarm?.options?.tag === 'noevia-notice-new-device' && !JSON.stringify(alarm).includes('SECRET'), 'real-sw: a new device is an alarm in fixed words', alarm);

    // Trigger real notificationclick handler -> opens Novie's page (/#/agents).
    const clickRes = await sendToTarget(enTarget.sessionId, 'Runtime.evaluate', {
      expression: `
        (async () => {
          let closed = false;
          const ev = new ExtendableEvent('notificationclick');
          ev.notification = { close() { closed = true; }, data: { url: 'https://evil.example/phish' } };
          self.dispatchEvent(ev);
          await new Promise((r) => setTimeout(r, 150));
          return JSON.stringify({ closed, opened: self.__qaOpened });
        })()
      `,
      awaitPromise: true,
      returnByValue: true,
    });
    const click = JSON.parse(clickRes.result.value || '{}');
    check(click.closed === true, 'real-sw: notificationclick closes notice', click);
    check(click.opened?.length === 1 && click.opened[0] === `${base}/#/agents`, 'real-sw: notificationclick opens Novie page (/#/agents)', click);

    // The signed-in app answers the worker's question; its list of windows is the browser's own here.
    const asked = await sendToTarget(enTarget.sessionId, 'Runtime.evaluate', { expression: `(async () => JSON.stringify(await Promise.all((await self.__qaMatchAll({ type: 'window', includeUncontrolled: true })).map(isSignedIn))))()`, awaitPromise: true, returnByValue: true });
    check(asked.result.value === '[true]', 'real-sw: the signed-in window answers the worker', asked.result.value);

    // Confirm real fetch still reaches server (no fetch handler in sw.js).
    const readyStatus = await page.evaluate(async () => (await fetch('/api/ready')).status);
    check(readyStatus < 500, 'real-sw: network fetch bypasses worker cleanly', readyStatus);

    // 2. Switch to German ?lang=de-DE while the tab IS controlled (after reload) — wait for controllerchange (no fixed sleep).
    await page.reload({ waitUntil: 'domcontentloaded' });
    await page.waitForFunction(() => navigator.serviceWorker.controller, null, { timeout: 15000 });
    await page.waitForTimeout(1000);
    const controlledBefore = await page.evaluate(() => Boolean(navigator.serviceWorker.controller && navigator.serviceWorker.controller.scriptURL.includes('lang=en-GB')));
    check(controlledBefore, 'real-sw: tab is controlled by en-GB after reload');
    const switchedNow = await page.evaluate(() => new Promise((resolve) => {
      const timer = setTimeout(() => resolve({ ok: false, ctrl: navigator.serviceWorker.controller?.scriptURL || null }), 10000);
      const checkCtrl = () => {
        const ctrl = navigator.serviceWorker.controller?.scriptURL || '';
        if (ctrl.includes('lang=de-DE')) {
          clearTimeout(timer);
          navigator.serviceWorker.removeEventListener('controllerchange', checkCtrl);
          resolve({ ok: true, ctrl });
        }
      };
      navigator.serviceWorker.addEventListener('controllerchange', checkCtrl);
      navigator.serviceWorker.register('/sw.js?lang=de-DE', { scope: '/' }).then(() => checkCtrl()).catch((err) => {
        clearTimeout(timer);
        navigator.serviceWorker.removeEventListener('controllerchange', checkCtrl);
        resolve({ ok: false, error: String(err) });
      });
    }));
    check(switchedNow.ok === true, 'real-sw: de-DE activates and claims controlled tab immediately (skipWaiting + clients.claim)', switchedNow);
    const deVersion = await waitForVersion('lang=de-DE');
    const deTarget = await attachSw('lang=de-DE');
    await cdp.send('ServiceWorker.deliverPushMessage', { origin, registrationId: deVersion.registrationId, data: JSON.stringify({ v: 1, kind: 'novie-wrote' }) });
    const deShown = await waitForShown(deTarget.sessionId, 1, 5000);
    check(deShown[0]?.options?.body === 'Novie hat dir geschrieben.', 'real-sw: German push shows German words', deShown[0]);

    // 3. Real logout + reload clears the worker automatically (wait with upper limit).
    await page.evaluate(async () => {
      const csrf = document.cookie.match(/(?:^|;\s*)csrf=([^;]+)/)?.[1] || '';
      await fetch('/api/auth/logout', { method: 'POST', headers: { 'content-type': 'application/json', ...(csrf ? { 'x-csrf-token': csrf } : {}) }, body: '{}' });
    });
    await page.reload({ waitUntil: 'domcontentloaded' });
    const regsAfter = await registrations(page);
    check(regsAfter === 0, 'real-sw: registration removed automatically after logout/reload', regsAfter);
    check((await page.evaluate(() => localStorage.getItem('noevia:phone-notice'))) === null, 'real-sw: and the mark with it');

    // 4. Closed in the middle of switching on, then another account signs in on this browser.
    await signInAndOpenGeneral(page, base);
    await page.evaluate(() => { location.hash = '#/chat'; });
    await mark();
    await page.evaluate(() => navigator.serviceWorker.register('/sw.js?lang=en-GB', { scope: '/' }).then(() => navigator.serviceWorker.ready).then(() => true));
    await page.close();
    await ctx.request.post(`${base}/api/auth/logout`, { data: {} });
    await ctx.request.post(`${base}/api/auth/login/password`, { data: { username: 'qa-member', password: 'qa-v2-password' } });
    const other = await ctx.newPage();
    await other.goto(`${base}/ui-v2.html#/chat`, { waitUntil: 'domcontentloaded' });
    check((await registrations(other)) === 0, 'real-sw: closed in the middle, another account: the worker is gone');
    await other.waitForFunction(() => localStorage.getItem('noevia:phone-notice') === null, null, { timeout: 5000 }).catch(() => {});
    check((await other.evaluate(() => localStorage.getItem('noevia:phone-notice'))) === null, 'real-sw: and nothing of the first account is kept');
    await browserCdp.detach().catch(() => {});
  } finally {
    await ctx.close();
  }
}

(async () => {
  fs.mkdirSync(OUT, { recursive: true });
  const browser = await chromium.launch({ headless: true, ...(CHROME_PATH ? { executablePath: CHROME_PATH } : {}) });
  const { child, base } = await startStub('1');
  try {
    // 1. Visual matrix across 393, 320 German, 1280 × light & true black (off + on + test sent).
    for (const size of SIZES) {
      for (const theme of THEMES) {
        const label = `${size.name}-${theme.name}`;
        await setStub(base, {
          mode: '1',
          resetCounts: true,
          devices: [{ id: 'nd_other_1', name: 'Tablet', added: '2026-12-20T14:30:00.000Z', this: false, kinds: ['novie-wrote'], state: 'ok' }],
        });
        const { ctx, page } = await openContext(browser, size, theme, { fakePush: true, ua: CHROME_UA });
        await signInAndOpenGeneral(page, base);
        await page.waitForSelector('[data-phone-notice-section]', { timeout: 10000 });
        const state = await page.getAttribute('[data-phone-notice-section]', 'data-phone-notice-state');
        check(state === 'off', `${label}: initial honest state is off`, state);
        await scrollToNotice(page);
        await page.screenshot({ path: path.join(OUT, `${label}-off.png`) });
        await checkLayout(page, `${label}-off`);

        // Tap switch -> turns on and shows "This device" + "Send a test" + "Remove".
        await page.locator('[data-phone-notice-switch]').click();
        await page.waitForSelector('[data-phone-notice-state="on"]', { timeout: 10000 });
        check(true, `${label}: turned on after tap`);
        await page.locator('[data-phone-notice-test]').click();
        await page.waitForSelector('[data-phone-notice-feedback="settings.phoneNotice.testSent"]', { timeout: 10000 });
        const fbText = await page.locator('[data-phone-notice-feedback]').textContent();
        check(!/arrived|angekommen/i.test(fbText || ''), `${label}: test says sent, never arrived`, fbText);
        await scrollToNotice(page);
        await page.screenshot({ path: path.join(OUT, `${label}-on.png`) });
        await checkLayout(page, `${label}-on`);
        await ctx.close();
      }
    }

    // 2. Switching state (delayed POST /api/notices/devices).
    await setStub(base, { mode: '1', devices: [] });
    {
      const { ctx, page } = await openContext(browser, SIZES[0], THEMES[0], { fakePush: true, ua: CHROME_UA });
      let release;
      const held = new Promise((r) => { release = r; });
      await page.route('**/api/notices/devices', async (r) => {
        if (r.request().method() === 'POST') {
          await held;
          await r.continue();
        } else {
          await r.continue();
        }
      });
      await signInAndOpenGeneral(page, base);
      await page.waitForSelector('[data-phone-notice-state="off"]', { timeout: 10000 });
      await page.locator('[data-phone-notice-switch]').click();
      await page.waitForSelector('[data-phone-notice-state="switching"]', { timeout: 5000 });
      check(true, 'switching: shows switching state while POST in flight');
      await page.locator('[data-phone-notice-section]').scrollIntoViewIfNeeded();
      await page.screenshot({ path: path.join(OUT, '393-light-switching.png') });
      release();
      await page.waitForSelector('[data-phone-notice-state="on"]', { timeout: 10000 });
      await ctx.close();
    }

    // Fetch stub session user id so the failing-state fixture matches the real owner key.
    let qaUserId = 'qa-v2';
    {
      const tmpCtx = await browser.newContext();
      const tmpPage = await tmpCtx.newPage();
      await signInAndOpenGeneral(tmpPage, base);
      qaUserId = await tmpPage.evaluate(async () => {
        const r = await fetch('/api/auth/session');
        const b = await r.json().catch(() => ({}));
        return b?.user?.id || 'qa-v2';
      });
      await tmpCtx.close();
    }

    // 3. Failing state across 393, 320-de, 1280 light + true-black.
    await setStub(base, { mode: 'failing' });
    for (const size of SIZES) {
      for (const theme of THEMES) {
        const { ctx, page } = await openContext(browser, size, theme, {
          fakePush: true,
          initialSub: true,
          ownerUserId: qaUserId,
          permission: 'granted',
          ua: CHROME_UA,
        });
        await signInAndOpenGeneral(page, base);
        await page.waitForSelector('[data-phone-notice-state="failing"]', { timeout: 10000 });
        check(true, `${size.name}-${theme.name}: shows failing state`);
        await scrollToNotice(page);
        await page.screenshot({ path: path.join(OUT, `${size.name}-${theme.name}-failing.png`) });
        await checkLayout(page, `${size.name}-${theme.name}-failing`);
        await ctx.close();
      }
    }

    // 4. iOS browser tab (not standalone): no switch, shows Home Screen steps.
    const cleanTablet = [{ id: 'nd_other_1', name: 'Tablet', added: '2026-12-20T14:30:00.000Z', this: false, kinds: ['novie-wrote'], state: 'ok' }];
    await setStub(base, { mode: '1', devices: cleanTablet });
    for (const size of [SIZES[0], SIZES[1]]) {
      for (const theme of THEMES) {
        const { ctx, page } = await openContext(browser, size, theme, {
          ua: IOS_UA,
          platform: 'iPhone',
          maxTouchPoints: 5,
          standalone: false,
        });
        await signInAndOpenGeneral(page, base);
        await page.waitForSelector('[data-phone-notice-state="ios-tab"]', { timeout: 10000 });
        check((await page.locator('[data-phone-notice-switch]').count()) === 0, `${size.name}-${theme.name} ios-tab: no switch shown`);
        await scrollToNotice(page);
        await page.screenshot({ path: path.join(OUT, `${size.name}-${theme.name}-ios-tab.png`) });
        await ctx.close();
      }
    }

    // 5. Unsupported browser (Firefox): plain sentence, no switch.
    await setStub(base, { mode: '1', devices: cleanTablet });
    {
      const { ctx, page } = await openContext(browser, SIZES[0], THEMES[0], { fakePush: true, ua: FIREFOX_UA });
      await signInAndOpenGeneral(page, base);
      await page.waitForSelector('[data-phone-notice-state="unsupported"]', { timeout: 10000 });
      check((await page.locator('[data-phone-notice-switch]').count()) === 0, 'unsupported: no switch shown');
      await scrollToNotice(page);
      await page.screenshot({ path: path.join(OUT, '393-light-unsupported.png') });
      await ctx.close();
    }

    // 6. Server refuses push host (not_a_push_service): plain sentence, no switch.
    await setStub(base, { mode: 'refuse', devices: [] });
    {
      const { ctx, page } = await openContext(browser, SIZES[0], THEMES[1], { fakePush: true, ua: CHROME_UA });
      await signInAndOpenGeneral(page, base);
      await page.waitForSelector('[data-phone-notice-state="off"]', { timeout: 10000 });
      await page.locator('[data-phone-notice-switch]').click();
      await page.waitForSelector('[data-phone-notice-note="server-refused"]', { timeout: 10000 });
      check((await page.locator('[data-phone-notice-switch]').count()) === 0, 'server-refused: no switch shown');
      await scrollToNotice(page);
      await page.screenshot({ path: path.join(OUT, '393-true-black-refused.png') });
      await ctx.close();
    }

    // 7. Blocked permission: plain message, no switch.
    await setStub(base, { mode: '1', devices: cleanTablet });
    {
      const { ctx, page } = await openContext(browser, SIZES[0], THEMES[0], { fakePush: true, permission: 'denied', ua: CHROME_UA });
      await signInAndOpenGeneral(page, base);
      await page.waitForSelector('[data-phone-notice-state="denied"]', { timeout: 10000 });
      check((await page.locator('[data-phone-notice-switch]').count()) === 0, 'denied: no switch shown');
      await scrollToNotice(page);
      await page.screenshot({ path: path.join(OUT, '393-light-denied.png') });
      await ctx.close();
    }

    // 8. Couldn't be checked (500): error message + Try again, no switch.
    await setStub(base, { mode: 'error' });
    {
      const { ctx, page } = await openContext(browser, SIZES[0], THEMES[0], { fakePush: true, ua: CHROME_UA });
      await signInAndOpenGeneral(page, base);
      await page.waitForSelector('[data-phone-notice-state="error"]', { timeout: 10000 });
      check((await page.locator('[data-phone-notice-switch]').count()) === 0, 'error: no switch shown');
      check((await page.locator('[data-phone-notice-retry]').count()) === 1, 'error: retry button shown');
      await page.locator('[data-phone-notice-section]').scrollIntoViewIfNeeded();
      await page.screenshot({ path: path.join(OUT, '393-light-error.png') });
      await ctx.close();
    }

    // 9. too_many (409): stays off and shows sentence.
    await setStub(base, { mode: 'toomany' });
    {
      const { ctx, page } = await openContext(browser, SIZES[0], THEMES[0], { fakePush: true, ua: CHROME_UA });
      await signInAndOpenGeneral(page, base);
      await page.waitForSelector('[data-phone-notice-state="off"]', { timeout: 10000 });
      await page.locator('[data-phone-notice-switch]').click();
      await page.waitForSelector('[data-phone-notice-feedback="settings.phoneNotice.tooMany"]', { timeout: 10000 });
      check((await page.getAttribute('[data-phone-notice-section]', 'data-phone-notice-state')) === 'off', 'too_many: stays honestly off');
      await page.locator('[data-phone-notice-section]').scrollIntoViewIfNeeded();
      await page.screenshot({ path: path.join(OUT, '393-light-too-many.png') });
      await ctx.close();
    }

    // 10. Remove device works and updates list.
    await setStub(base, { mode: '1', devices: [{ id: 'nd_rm_1', name: 'Old Phone', added: '2026-12-10T10:00:00.000Z', this: false, kinds: ['novie-wrote'], state: 'ok' }] });
    {
      const { ctx, page } = await openContext(browser, SIZES[2], THEMES[0], { fakePush: true, ua: CHROME_UA });
      await signInAndOpenGeneral(page, base);
      await page.waitForSelector('[data-phone-notice-remove="nd_rm_1"]', { timeout: 10000 });
      await page.locator('[data-phone-notice-remove="nd_rm_1"]').click();
      await page.waitForSelector('[data-phone-notice-feedback="settings.phoneNotice.removed"]', { timeout: 10000 });
      check((await page.locator('[data-phone-notice-remove="nd_rm_1"]').count()) === 0, 'remove: device removed from list');
      await ctx.close();
    }

    // 11. Server 404 and missing novie-wrote: nothing rendered at all, and no Settings search hit.
    for (const hiddenMode of ['off', 'nokind']) {
      await setStub(base, { mode: hiddenMode });
      const { ctx, page } = await openContext(browser, SIZES[2], THEMES[0], { fakePush: true, ua: CHROME_UA });
      await signInAndOpenGeneral(page, base);
      await page.waitForTimeout(350);
      check((await page.locator('[data-phone-notice-section]').count()) === 0, `${hiddenMode}: nothing rendered`);
      await page.locator('[data-settings-search]').fill('novie wrote');
      await page.waitForTimeout(200);
      check((await page.locator('[data-settings-page-btn="general"]').count()) === 0, `${hiddenMode}: Settings search hides General`);
      await ctx.close();
    }

    // 12. Settings search finds General for "phone notice" and "device".
    await setStub(base, { mode: '1' });
    {
      const { ctx, page } = await openContext(browser, SIZES[2], THEMES[0], { fakePush: true, ua: CHROME_UA });
      await signInAndOpenGeneral(page, base);
      await page.locator('[data-settings-search]').fill('phone notice');
      await page.waitForTimeout(200);
      check((await page.locator('[data-settings-page-btn="general"]').count()) > 0, 'search: "phone notice" finds General when offered');
      await page.locator('[data-settings-search]').fill('device');
      await page.waitForTimeout(200);
      check((await page.locator('[data-settings-page-btn="general"]').count()) > 0, 'search: "device" finds General when offered');
      await ctx.close();
    }

    // 13. Real service worker in Chrome via CDP ServiceWorker.deliverPushMessage.
    await verifyRealServiceWorker(browser, base);
  } finally {
    child.kill();
    await browser.close();
  }
  console.log(`phone-notice QA: ${passed} passed, ${failed} failed`);
  process.exit(failed ? 1 : 0);
})();
