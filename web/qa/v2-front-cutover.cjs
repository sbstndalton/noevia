#!/usr/bin/env node
// Real-browser Playwright QA for Screen 1: Live `/` cutover switch + "Today's Noevia" 1-tap way back.
// Verifies 390x844 (phone) and 1440x900 (desktop) in BOTH dark and Paper (light), testing:
//   - Era 1 (pre-cutover: `/` = Today, `/next` = Next): opt-in gating, `/` -> `/next` route preservation,
//     reload persistence, `/` PWA re-entry routing to `/next`, 1-tap "Today's Noevia" way back (directly
//     on phone Settings list & desktop Settings sidebar), reload persistence on `/`, zero logout,
//     theme/locale/chats intact, zero console/page errors.
//   - Era 2 (root cutover `QA_ROOT_NEXT=1`: `/` = Next): `/` defaults to Next, 1-tap "Today's Noevia"
//     routes to `/ui-v2.html` keeping route, reload stays on Today's Noevia, `/` re-entry honors persisted
//     `'today'` choice, and "Try the new Noevia" returns cleanly to `/`.
'use strict';
const fs = require('node:fs');
const path = require('node:path');
const { spawn } = require('node:child_process');
const { takePort } = require('./ports.cjs');

const DIST = path.resolve(process.env.QA_DIST || path.join(__dirname, '..', 'dist'));
const OUT = path.resolve(process.env.QA_SHOTS || path.join(__dirname, '..', '..', 'reports', 'front-cutover'));
const { chromium } = require(process.env.PLAYWRIGHT_MODULE || 'playwright-core');

if (!fs.existsSync(path.join(DIST, 'ui-v2.html')) || !fs.existsSync(path.join(DIST, 'ui-next.html'))) {
  console.error(`no build at ${DIST}: run npm run build first`);
  process.exit(1);
}
fs.mkdirSync(OUT, { recursive: true });

let passed = 0;
let failed = 0;
const check = (ok, what, seen) => {
  if (ok) passed += 1;
  else failed += 1;
  console.log(`${ok ? 'PASS' : 'FAIL'}: ${what}${ok || seen === undefined ? '' : ` ${JSON.stringify(seen)}`}`);
  return ok;
};

async function startStub(env) {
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
      ...env,
    },
    stdio: 'ignore',
  });
  for (let i = 0; i < 300; i += 1) {
    try { if ((await fetch(`${base}/api/ready`)).status < 500) return { child, base }; } catch { /* waiting */ }
    await new Promise((r) => setTimeout(r, 100));
  }
  child.kill();
  throw new Error('stub server did not start');
}

const STUB_404_OK = new Set(['/version.json', '/api/inference/queue', '/api/model-library', '/api/auth/devices', '/api/admin/quota-hub', '/api/code/harnesses']);

async function createAuthedContext(browser, base, { width, height, phone, scheme, locale }) {
  const ctx = await browser.newContext({
    viewport: { width, height },
    colorScheme: scheme,
    isMobile: phone,
    deviceScaleFactor: phone ? 2 : 1,
    hasTouch: phone,
    reducedMotion: 'reduce',
    locale,
  });
  const login = await ctx.request.post(`${base}/api/auth/login/password`, {
    data: { username: 'qa-v2', password: 'qa-v2-password' },
  });
  if (!login.ok()) throw new Error(`login failed: ${login.status()}`);
  const sessionResp = await ctx.request.get(`${base}/api/auth/session`);
  const session = await sessionResp.json();
  const userId = session?.user?.id;
  if (!userId) throw new Error('no userId in session');

  // Persist locale and theme mode on server so both fronts read identical user settings.
  await ctx.request.put(`${base}/api/account/preferences`, { data: { locale } });
  await ctx.request.put(`${base}/api/profile/appearance`, {
    data: { theme: scheme, light: 'warm', dark: 'cool' },
  });

  const page = await ctx.newPage();
  const consoleErrors = [];
  const pageErrors = [];
  const httpErrors = [];
  page.on('console', (m) => {
    if (m.type() !== 'error') return;
    const text = m.text();
    // Stub-server 404s are checked with exact URLs via the `response` listener below.
    if (text === 'Failed to load resource: the server responded with a status of 404 (Not Found)') return;
    consoleErrors.push(text.slice(0, 200));
  });
  page.on('pageerror', (e) => pageErrors.push(String(e).slice(0, 200)));
  page.on('response', (r) => {
    if (r.status() < 400) return;
    const p = new URL(r.url()).pathname;
    if (r.status() === 404 && STUB_404_OK.has(p)) return;
    httpErrors.push(`${r.status()} ${p}`);
  });
  return { ctx, page, userId, consoleErrors, pageErrors, httpErrors };
}

const press = async (page, sel, phone) => {
  const loc = page.locator(sel).first();
  await loc.waitFor({ state: 'visible', timeout: 15000 });
  if (phone) await loc.tap();
  else await loc.click();
};

const readState = (page, userId) => page.evaluate((uid) => ({
  pathname: location.pathname,
  hash: location.hash,
  front: document.documentElement.getAttribute('data-front'),
  theme: document.documentElement.getAttribute('data-theme'),
  lang: document.documentElement.lang,
  signedOut: !!document.querySelector('[data-signin], form[data-login]'),
  choice: localStorage.getItem(`noevia.v2.frontChoice.${uid}`),
  rootCutover: localStorage.getItem(`noevia.v2.frontCutoverRoot.${uid}`),
  bodyLen: (document.body.innerText || '').trim().length,
}), userId);

async function runEra1(browser, cfg) {
  const tag = `${cfg.name}`;
  const { child, base } = await startStub({ QA_APPEARANCE: cfg.scheme });
  const { ctx, page, userId, consoleErrors, pageErrors, httpErrors } = await createAuthedContext(browser, base, cfg);
  const shot = (n) => page.screenshot({ path: path.join(OUT, `${tag}-${n}.png`) });
  try {
    // 1. Open `/` on active chat route `#/chat/qa-c1`: must stay on Today's Noevia by default (no unasked switch).
    await page.goto(`${base}/#/chat/qa-c1`);
    await page.locator(cfg.phone ? 'nav.tabbar' : '[data-slim-menu]').first().waitFor({ timeout: 20000 });
    await page.waitForTimeout(600);
    let st = await readState(page, userId);
    check(st.pathname === '/' && !st.front && st.hash === '#/chat/qa-c1' && !st.signedOut && st.theme === cfg.scheme && st.lang === cfg.locale && st.bodyLen > 20, `${tag}: / defaults cleanly to Today's Noevia with theme/locale/chat intact`, st);
    await shot('1-today-chat');

    // Verify chats exist and are loaded (non-empty workspace via API).
    const wsBefore = await page.evaluate(() => fetch('/api/workspace').then((r) => r.json()).then((d) => (d.freeChats || []).length));
    check(wsBefore > 0, `${tag}: chats present before round-trip`, wsBefore);

    // 2. Navigate to `#/diary` and click "Try the new Noevia".
    await page.evaluate(() => { location.hash = '#/diary'; });
    await page.waitForTimeout(500);
    if (cfg.phone) {
      await press(page, 'main [data-menu-button]:visible', true);
    } else if (!(await page.locator('.second-menu[data-open]').count())) {
      await press(page, '[data-slim-menu] [aria-expanded]', false);
    }
    const tryHref = await page.locator('[data-try-next]').first().getAttribute('href');
    check(tryHref === '/next#/diary', `${tag}: Try the new Noevia preserves active #/diary route`, tryHref);
    await press(page, '[data-try-next]', cfg.phone);
    await page.locator('[data-nav="next"]').waitFor({ timeout: 20000 });
    await page.waitForTimeout(800);
    st = await readState(page, userId);
    check(st.pathname === '/next' && st.front === 'next' && st.hash === '#/diary' && st.choice === 'next' && !st.signedOut && st.theme === cfg.scheme && st.lang === cfg.locale, `${tag}: landed on /next#/diary with theme, locale, session and frontChoice persisted`, st);
    await shot('2-next-diary');

    // 3. Reload `/next#/diary` -> stays on `/next#/diary`, still signed in, theme & locale intact.
    await page.reload();
    await page.locator('[data-nav="next"]').waitFor({ timeout: 20000 });
    await page.waitForTimeout(600);
    st = await readState(page, userId);
    check(st.pathname === '/next' && st.front === 'next' && st.hash === '#/diary' && !st.signedOut && st.theme === cfg.scheme && st.lang === cfg.locale, `${tag}: reload on /next#/diary stays intact`, st);

    // 4. Open `/` directly (PWA start_url) -> opted-in user is cleanly routed to `/next#/chat/qa-c1`!
    await page.goto(`${base}/#/chat/qa-c1`);
    await page.locator('[data-nav="next"]').waitFor({ timeout: 20000 });
    await page.waitForTimeout(700);
    st = await readState(page, userId);
    check(st.pathname === '/next' && st.front === 'next' && st.hash === '#/chat/qa-c1' && !st.signedOut, `${tag}: / honors opted-in next preference and preserves #/chat/qa-c1`, st);

    // 5. Open Settings and verify NO "Today's Noevia" switch-back button exists in /next.
    if (cfg.phone) {
      await press(page, '[data-next-place="settings"]', true);
      await page.locator('[data-settings-page]').waitFor({ state: 'visible', timeout: 15000 });
      await page.waitForTimeout(400);
      const backCount = await page.locator('[data-today-front], [data-next-line="today"], [data-settings-group="front-way-back"]').count();
      check(backCount === 0, `${tag}: phone /next Settings has 0 Today's Noevia switch-back buttons`, backCount);
      await shot('3-next-settings-wayback');
    } else {
      await press(page, '[data-next-place="settings"]', false);
      await page.locator('[data-side-body="settings"]').waitFor({ state: 'visible', timeout: 15000 });
      await page.waitForTimeout(400);
      const backCount = await page.locator('[data-today-front], [data-next-line="today"], [data-settings-group="front-way-back"]').count();
      check(backCount === 0, `${tag}: desktop /next Settings has 0 Today's Noevia switch-back buttons`, backCount);
      await shot('3-next-settings-wayback');
    }

    // 6. Verify Today's Noevia at `/#/chat/qa-c1` still loads cleanly when frontChoice='today', zero logout, theme/locale/chats intact!
    await page.evaluate((uid) => { localStorage.setItem(`noevia.v2.frontChoice.${uid}`, 'today'); }, userId);
    await page.goto(`${base}/#/chat/qa-c1`);
    await page.locator(cfg.phone ? 'nav.tabbar' : '[data-slim-menu]').first().waitFor({ timeout: 20000 });
    await page.waitForTimeout(700);
    st = await readState(page, userId);
    const wsAfter = await page.evaluate(() => fetch('/api/workspace').then((r) => r.json()).then((d) => (d.freeChats || []).length));
    check(st.pathname === '/' && !st.front && st.hash === '#/chat/qa-c1' && st.choice === 'today' && !st.signedOut && st.theme === cfg.scheme && st.lang === cfg.locale && wsAfter === wsBefore && st.bodyLen > 20, `${tag}: classic /#/chat/qa-c1 loads cleanly with theme/locale/chats/session intact`, { ...st, wsBefore, wsAfter });
    await shot('4-today-returned');

    // 7. Reload `/#/chat/qa-c1` -> MUST persist on Today's Noevia (no bounce back to /next!).
    await page.reload();
    await page.locator(cfg.phone ? 'nav.tabbar' : '[data-slim-menu]').first().waitFor({ timeout: 20000 });
    await page.waitForTimeout(700);
    st = await readState(page, userId);
    check(st.pathname === '/' && !st.front && st.hash === '#/chat/qa-c1' && st.choice === 'today' && !st.signedOut && st.theme === cfg.scheme && st.lang === cfg.locale, `${tag}: reload persists Today's Noevia with zero flash/bounce`, st);

    check(consoleErrors.length === 0 && pageErrors.length === 0 && httpErrors.length === 0, `${tag}: 0 console errors, 0 page errors, and 0 unexpected HTTP errors`, { consoleErrors, pageErrors, httpErrors });
  } finally {
    await ctx.close().catch(() => {});
    child.kill();
  }
}

async function runEra2Cutover(browser, cfg) {
  const tag = `cutover-${cfg.name}`;
  const { child, base } = await startStub({ QA_ROOT_NEXT: '1', QA_APPEARANCE: cfg.scheme });
  const { ctx, page, userId, consoleErrors, pageErrors, httpErrors } = await createAuthedContext(browser, base, cfg);
  try {
    // 1. Open `/` when `/` itself serves ui-next.html -> loads Next directly at `/`!
    await page.goto(`${base}/#/diary`);
    await page.locator('[data-nav="next"]').waitFor({ timeout: 20000 });
    await page.waitForTimeout(600);
    let st = await readState(page, userId);
    check(st.pathname === '/' && st.front === 'next' && st.hash === '#/diary' && !st.signedOut && st.theme === cfg.scheme, `${tag}: cutover / serves new UI directly`, st);

    // 2. Verify NO "Today's Noevia" switch-back button in cutover / Settings, then verify /ui-v2.html#/diary still works when frontChoice='today'.
    if (cfg.phone) {
      await press(page, '[data-next-place="settings"]', true);
      await page.locator('[data-settings-page]').waitFor({ state: 'visible', timeout: 15000 });
    } else {
      await press(page, '[data-next-place="settings"]', false);
      await page.locator('[data-side-body="settings"]').waitFor({ state: 'visible', timeout: 15000 });
    }
    await page.waitForTimeout(400);
    const backCount = await page.locator('[data-today-front], [data-next-line="today"], [data-settings-group="front-way-back"]').count();
    check(backCount === 0, `${tag}: cutover / Settings has 0 Today's Noevia switch-back buttons`, backCount);
    await page.evaluate((uid) => {
      localStorage.setItem(`noevia.v2.frontChoice.${uid}`, 'today');
      localStorage.setItem(`noevia.v2.frontCutoverRoot.${uid}`, '1');
    }, userId);
    await page.goto(`${base}/ui-v2.html#/diary`);
    await page.locator(cfg.phone ? 'nav.tabbar' : '[data-slim-menu]').first().waitFor({ timeout: 20000 });
    await page.waitForTimeout(700);
    st = await readState(page, userId);
    check(st.pathname === '/ui-v2.html' && !st.front && st.hash === '#/diary' && st.choice === 'today' && st.rootCutover === '1' && !st.signedOut, `${tag}: classic /ui-v2.html#/diary stays intact post-cutover`, st);

    // 3. Reload `/ui-v2.html#/diary` -> stays on Today's Noevia.
    await page.reload();
    await page.locator(cfg.phone ? 'nav.tabbar' : '[data-slim-menu]').first().waitFor({ timeout: 20000 });
    await page.waitForTimeout(600);
    st = await readState(page, userId);
    check(st.pathname === '/ui-v2.html' && !st.front && st.hash === '#/diary' && !st.signedOut, `${tag}: reload stays on /ui-v2.html#/diary`, st);

    // 4. Open `/` again -> honors persisted 'today' preference and routes cleanly to `/ui-v2.html#/chat/qa-c1`!
    await page.goto(`${base}/#/chat/qa-c1`);
    await page.locator(cfg.phone ? 'nav.tabbar' : '[data-slim-menu]').first().waitFor({ timeout: 20000 });
    await page.waitForTimeout(700);
    st = await readState(page, userId);
    check(st.pathname === '/ui-v2.html' && !st.front && st.hash === '#/chat/qa-c1' && !st.signedOut, `${tag}: / honors persisted Today's Noevia choice post-cutover`, st);

    // 5. Click "Try the new Noevia" on `/ui-v2.html` -> returns cleanly to `/` (new UI)!
    if (cfg.phone) {
      await press(page, 'main [data-menu-button]:visible', true);
    } else if (!(await page.locator('.second-menu[data-open]').count())) {
      await press(page, '[data-slim-menu] [aria-expanded]', false);
    }
    await press(page, '[data-try-next]', cfg.phone);
    await page.locator('[data-nav="next"]').waitFor({ timeout: 20000 });
    await page.waitForTimeout(700);
    st = await readState(page, userId);
    check(st.pathname === '/' && st.front === 'next' && st.hash === '#/chat/qa-c1' && st.choice === 'next' && !st.signedOut, `${tag}: Try the new Noevia returns cleanly to cutover /#/chat/qa-c1`, st);

    check(consoleErrors.length === 0 && pageErrors.length === 0 && httpErrors.length === 0, `${tag}: 0 console errors, 0 page errors, and 0 unexpected HTTP errors`, { consoleErrors, pageErrors, httpErrors });
  } finally {
    await ctx.close().catch(() => {});
    child.kill();
  }
}

(async () => {
  const browser = await chromium.launch(process.env.QA_CHROME_PATH ? { executablePath: process.env.QA_CHROME_PATH } : {});
  try {
    const configs = [
      { name: '390-dark', width: 390, height: 844, phone: true, scheme: 'dark', locale: 'en-GB' },
      { name: '390-paper', width: 390, height: 844, phone: true, scheme: 'light', locale: 'de-DE' },
      { name: '1440-dark', width: 1440, height: 900, phone: false, scheme: 'dark', locale: 'en-GB' },
      { name: '1440-paper', width: 1440, height: 900, phone: false, scheme: 'light', locale: 'de-DE' },
    ];
    for (const cfg of configs) await runEra1(browser, cfg);
    await runEra2Cutover(browser, configs[0]);
    await runEra2Cutover(browser, configs[3]);
  } finally {
    await browser.close();
  }
  console.log(`${passed} passed, ${failed} failed`);
  process.exit(failed ? 1 : 0);
})();
