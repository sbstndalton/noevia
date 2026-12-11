#!/usr/bin/env node
// Browser check: on a phone (390x844, touch) the new-chat screen collapses while the message box has focus (#3565). A tap on a button
// there blurred the box first, the screen jumped back before the tap ended and the click landed on empty space: Send did nothing the first
// time. Every button on that screen must answer its FIRST tap with the box focused: Send, a suggestion, the Web chip and attach.
'use strict';
const path = require('node:path');
const fs = require('node:fs');
const { spawn } = require('node:child_process');

const ROOT = path.join(__dirname, '..');
const DIST = path.resolve(process.env.QA_DIST || path.join(ROOT, 'dist'));
const PORT = Number(process.env.QA_PORT || 31887);
const SHOTS = process.env.QA_SHOTS || process.env.QA_SCREENSHOTS || '';
const { chromium } = require(process.env.PLAYWRIGHT_MODULE || 'playwright');
const BASE = `http://127.0.0.1:${PORT}`;

let failed = 0;
const check = (ok, m) => { if (!ok) failed++; console.log(`${ok ? 'PASS' : 'FAIL'}: ${m}`); };
const shot = async (p, name) => {
  if (!SHOTS) return;
  fs.mkdirSync(SHOTS, { recursive: true });
  await p.screenshot({ path: path.join(SHOTS, `${name}.png`), fullPage: false });
};

async function waitUp() {
  for (let i = 0; i < 100; i++) {
    try { if ((await fetch(`${BASE}/api/ready`)).status < 500) return; } catch { /* not yet */ }
    await new Promise((r) => setTimeout(r, 100));
  }
  throw new Error('stub server did not start');
}

async function signIn(p) {
  // The stub may already know this browser: only sign in when the sign-in screen is what came up.
  await p.locator('textarea, input[autocomplete^="username"], button:has-text("Use a password instead")').first().waitFor({ state: 'visible', timeout: 15000 });
  if (await p.locator('textarea').count()) return;
  const use = p.getByRole('button', { name: 'Use a password instead' });
  if (await use.count()) await use.click();
  await p.locator('input[autocomplete^="username"]').fill('qa-v2');
  await p.locator('input[autocomplete="current-password"]').fill('qa-v2-password');
  await p.locator('button[type=submit]').click();
  await p.waitForTimeout(1500);
  const later = p.getByRole('button', { name: 'Set up later' });
  if (await later.count()) { await later.click(); await p.waitForTimeout(1000); }
}

/** A fresh phone on the new-chat screen with the message box tapped and (optionally) a message typed. */
async function phone(browser, scheme, typed) {
  const ctx = await browser.newContext({ viewport: { width: 390, height: 844 }, isMobile: true, hasTouch: true, colorScheme: scheme });
  const p = await ctx.newPage();
  const seen = { errors: [], sends: [] };
  p.on('pageerror', (e) => seen.errors.push(e.message));
  p.on('request', (r) => { if (r.method() === 'POST' && new URL(r.url()).pathname === '/api/chat') seen.sends.push(r.postDataJSON()); });
  await p.goto(BASE + '/');
  await p.waitForTimeout(600);
  await signIn(p);
  const box = p.locator('textarea');
  await box.waitFor({ state: 'visible', timeout: 10000 });
  await p.waitForTimeout(400);
  await box.tap();
  if (typed) await p.keyboard.type(typed);
  await p.waitForTimeout(250);
  return { ctx, p, seen };
}

/** Taps the element once and reports whether the click reached it and whether it moved under the finger. */
async function tapOnce(p, locator) {
  const handle = await locator.elementHandle();
  await handle.evaluate((el) => {
    window.__tap = { down: null, click: null, onTarget: false };
    document.addEventListener('pointerdown', () => { window.__tap.down = Math.round(el.getBoundingClientRect().top); }, { capture: true, once: true });
    document.addEventListener('click', (e) => { window.__tap.click = Math.round(el.getBoundingClientRect().top); window.__tap.onTarget = el.contains(e.target); }, { capture: true, once: true });
  });
  const b = await handle.boundingBox();
  await p.touchscreen.tap(b.x + b.width / 2, b.y + b.height / 2);
  await p.waitForTimeout(600);
  return p.evaluate(() => window.__tap);
}

const landed = (t) => `down=${t.down} click=${t.click} onTarget=${t.onTarget}`;

(async () => {
  if (!fs.existsSync(path.join(DIST, 'index.html'))) { console.log(`FAIL: ${DIST} has no index.html: run npm run build first`); process.exit(1); }
  const server = spawn(process.execPath, [path.join(__dirname, 'v2-stub-server.cjs'), String(PORT)], { env: { ...process.env, QA_DIST: DIST, QA_CODE: '1' }, stdio: 'ignore' });
  let browser;
  try {
    await waitUp();
    browser = await chromium.launch(process.env.QA_CHROME_PATH ? { executablePath: process.env.QA_CHROME_PATH } : { channel: 'chrome' });

    for (const scheme of ['light', 'dark']) {
      const { ctx, p, seen } = await phone(browser, scheme, 'QA first tap');
      const collapsed = await p.evaluate(() => getComputedStyle(document.querySelector('h1')).display === 'none');
      check(collapsed, `${scheme}: the greeting is collapsed while the message box has focus (#3565)`);
      await shot(p, `send-1-typed-390-${scheme}`);
      const t = await tapOnce(p, p.getByRole('button', { name: 'Send', exact: true }));
      check(t.onTarget && t.down === t.click, `${scheme}: Send stays under the finger (${landed(t)})`);
      check(seen.sends.length === 1 && seen.sends[0].message === 'QA first tap', `${scheme}: ONE tap on Send sends the message once (sends=${seen.sends.length})`);
      await shot(p, `send-2-after-one-tap-390-${scheme}`);
      check(seen.errors.length === 0, `${scheme}: no page errors (${seen.errors.join(' | ') || 'none'})`);
      await ctx.close();
    }

    {
      const { ctx, p, seen } = await phone(browser, 'light', '');
      const suggestion = p.locator('ul li button').first();
      const t = await tapOnce(p, suggestion);
      check(t.onTarget && seen.sends.length === 1, `a suggestion answers its first tap with the box focused (${landed(t)}, sends=${seen.sends.length})`);
      await ctx.close();
    }

    {
      const { ctx, p } = await phone(browser, 'light', '');
      const web = p.locator('button[aria-pressed][aria-label*="eb"]').first();
      const before = await web.getAttribute('aria-pressed');
      const t = await tapOnce(p, web);
      const after = await web.getAttribute('aria-pressed');
      check(t.onTarget && before !== after, `the Web chip answers its first tap (${landed(t)}, pressed ${before} -> ${after})`);
      await ctx.close();
    }

    {
      const { ctx, p } = await phone(browser, 'light', '');
      const chooser = p.waitForEvent('filechooser', { timeout: 4000 }).then(() => true, () => false);
      const t = await tapOnce(p, p.locator('button[aria-label^="Attach"]'));
      check(t.onTarget && await chooser, `attach opens the file chooser on the first tap (${landed(t)})`);
      await ctx.close();
    }

    {
      // Tapping the empty background still dismisses the keyboard: the box loses focus and the greeting comes back.
      const { ctx, p } = await phone(browser, 'light', '');
      const empty = { x: 195, y: 700 };
      const clear = await p.evaluate(({ x, y }) => !document.elementFromPoint(x, y)?.closest('button, a, nav, textarea'), empty);
      check(clear, 'the empty-space tap point has no control under it');
      await p.touchscreen.tap(empty.x, empty.y);
      await p.waitForTimeout(400);
      const state = await p.evaluate(() => ({ focused: document.activeElement?.tagName, greeting: getComputedStyle(document.querySelector('h1')).display }));
      check(state.focused !== 'TEXTAREA' && state.greeting !== 'none', `a tap on empty space still leaves the box (focus=${state.focused}, greeting=${state.greeting})`);
      await ctx.close();
    }
  } catch (e) {
    check(false, `playwright run threw: ${e && e.message}`);
  } finally {
    if (browser) await browser.close();
    server.kill();
  }
  console.log(failed ? `${failed} check(s) failed` : 'v2 phone send tap: all checks passed');
  process.exit(failed ? 1 : 0);
})();
