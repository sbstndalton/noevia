#!/usr/bin/env node
// Browser check: Engine > Live "Right now" on desktop and phone, light and dark, against the stub's synthetic readings.
// A working model moves (a real CSS animation), an idle or unreported one does not; reduced motion is still; a hidden tab asks nothing.
'use strict';
const path = require('node:path');
const fs = require('node:fs');
const { spawn } = require('node:child_process');

const ROOT = path.join(__dirname, '..');
const DIST = path.resolve(process.env.QA_DIST || path.join(ROOT, 'dist'));
const PORT = Number(process.env.QA_PORT || 31893);
const SHOTS = process.env.QA_SHOTS || process.env.QA_SCREENSHOTS || '';
const { chromium } = require(process.env.PLAYWRIGHT_MODULE || 'playwright');
const BASE = `http://127.0.0.1:${PORT}`;
const SIZES = { desktop: { viewport: { width: 1280, height: 800 } }, phone: { viewport: { width: 390, height: 844 }, isMobile: true, hasTouch: true } };

let failed = 0;
const check = (ok, m) => { if (!ok) failed++; console.log(`${ok ? 'PASS' : 'FAIL'}: ${m}`); };
const shot = async (p, name) => {
  if (!SHOTS) return;
  fs.mkdirSync(SHOTS, { recursive: true });
  await p.screenshot({ path: path.join(SHOTS, `${name}.png`), fullPage: false });
};

async function startStub(env) {
  const child = spawn(process.execPath, [path.join(__dirname, 'v2-stub-server.cjs'), String(PORT)], { env: { ...process.env, QA_DIST: DIST, QA_ENGINE_VIEW: '1', QA_ENGINE_PLACEMENT: 'measured', ...env }, stdio: 'ignore' });
  for (let i = 0; i < 100; i++) {
    try { if ((await fetch(`${BASE}/api/ready`)).status < 500) return child; } catch { /* not yet */ }
    await new Promise((r) => setTimeout(r, 100));
  }
  child.kill();
  throw new Error('stub server did not start');
}
const stopStub = (child) => new Promise((r) => { child.once('exit', r); child.kill(); });

async function signIn(p) {
  await p.locator('[data-engine-live], input[autocomplete^="username"], button:has-text("Use a password instead")').first().waitFor({ state: 'visible', timeout: 15000 });
  if (await p.locator('[data-engine-live]').count()) return;
  const use = p.getByRole('button', { name: 'Use a password instead' });
  if (await use.count()) await use.click();
  await p.locator('input[autocomplete^="username"]').fill('qa-v2');
  await p.locator('input[autocomplete="current-password"]').fill('qa-v2-password');
  await p.locator('button[type=submit]').click();
  await p.waitForTimeout(1500);
  const later = p.getByRole('button', { name: 'Set up later' });
  if (await later.count()) { await later.click(); await p.waitForTimeout(1000); }
}

async function openLive(browser, size, scheme, extra = {}) {
  const ctx = await browser.newContext({ ...SIZES[size], colorScheme: scheme, ...extra });
  const p = await ctx.newPage();
  const seen = { errors: [], reads: 0 };
  p.on('pageerror', (e) => seen.errors.push(e.message));
  p.on('request', (r) => { if (new URL(r.url()).pathname === '/api/engine/devices') seen.reads++; });
  await p.goto(BASE + '/#/engine/live');
  await p.waitForTimeout(600);
  await signIn(p);
  if (!(await p.locator('[data-engine-live]').count())) await p.goto(BASE + '/#/engine/live');
  await p.locator('[data-engine-now]').waitFor({ state: 'visible', timeout: 15000 });
  await p.waitForTimeout(1200);
  return { ctx, p, seen };
}

/** Where the first running dot is, and what animates it. */
const dot = (p) => p.evaluate(() => {
  const el = document.querySelector('[data-engine-flow="moving"] > span');
  return el ? { name: getComputedStyle(el).animationName, x: Math.round(el.firstElementChild.getBoundingClientRect().x) } : null;
});
const overflow = (p) => p.evaluate(() => document.documentElement.scrollWidth - document.documentElement.clientWidth);

(async () => {
  if (!fs.existsSync(path.join(DIST, 'index.html'))) { console.log(`FAIL: ${DIST} has no index.html: run npm run build first`); process.exit(1); }
  let server; let browser;
  try {
    browser = await chromium.launch(process.env.QA_CHROME_PATH ? { executablePath: process.env.QA_CHROME_PATH } : { channel: 'chrome' });

    server = await startStub({});
    for (const size of ['desktop', 'phone']) {
      for (const scheme of ['light', 'dark']) {
        const at = `${size} ${scheme}`;
        const { ctx, p, seen } = await openLive(browser, size, scheme);
        const words = await p.locator('[data-engine-now]').innerText();
        check(/Writing a reply · \d+[.,]\d tok\/s/.test(words), `${at}: the model reads "Writing a reply" with its speed`);
        const a = await dot(p); await p.waitForTimeout(330); const b = await dot(p);
        check(!!a && a.name === 'engine-flow' && !!b && a.x !== b.x, `${at}: the flow really moves (${a && a.name}, x ${a && a.x} -> ${b && b.x})`);
        check(await p.locator('[data-device][data-working] [data-held="Synthetic-27B"]').count() > 0, `${at}: the devices holding the model are marked working and name it`);
        check(await p.locator('[data-busy-bar]').count() > 0, `${at}: a measured busy figure has its bar`);
        check(await overflow(p) <= 0, `${at}: no sideways scroll`);
        await shot(p, `engine-now-${size}-${scheme}`);
        if (SHOTS) {
          await p.locator('[data-working]').first().scrollIntoViewIfNeeded();
          await shot(p, `engine-now-devices-${size}-${scheme}`);
        }
        check(seen.errors.length === 0, `${at}: no page errors (${seen.errors.join(' | ') || 'none'})`);
        await ctx.close();
      }
    }

    {
      const { ctx, p, seen } = await openLive(browser, 'desktop', 'light');
      let before = seen.reads;
      await p.waitForTimeout(6000);
      const rate = seen.reads - before;
      check(rate >= 2 && rate <= 4, `a visible tab reads the devices about every 2 s (${rate} reads in 6 s)`);
      await p.evaluate(() => { Object.defineProperty(document, 'visibilityState', { configurable: true, get: () => 'hidden' }); document.dispatchEvent(new Event('visibilitychange')); });
      await p.waitForTimeout(500);
      before = seen.reads;
      await p.waitForTimeout(6000);
      check(seen.reads === before, `a hidden tab reads nothing (${seen.reads - before} reads in 6 s)`);
      await p.evaluate(() => { Object.defineProperty(document, 'visibilityState', { configurable: true, get: () => 'visible' }); document.dispatchEvent(new Event('visibilitychange')); });
      await p.waitForTimeout(1000);
      check(seen.reads > before, 'coming back reads at once');
      await ctx.close();
    }

    {
      const { ctx, p } = await openLive(browser, 'phone', 'light', { reducedMotion: 'reduce' });
      check(await p.locator('[data-engine-flow="moving"]').count() === 0 && await p.locator('[data-engine-flow="still"]').count() > 0, 'reduced motion: still bars, nothing moving');
      check(/Writing a reply/.test(await p.locator('[data-engine-now]').innerText()), 'reduced motion: the same words');
      await shot(p, 'engine-now-reduced-motion-phone-light');
      await ctx.close();
    }
    await stopStub(server);

    for (const [name, env, note] of [
      ['idle', { QA_ENGINE_ACTIVITY: 'idle' }, null],
      ['no activity list', { QA_ENGINE_ACTIVITY: 'none' }, 'no-activity'],
      ['no readings route', { QA_ENGINE_NODEVICES: '1' }, 'unavailable'],
    ]) {
      server = await startStub(env);
      const { ctx, p, seen } = await openLive(browser, 'phone', 'dark');
      check(await p.locator('[data-engine-flow]').count() === 0, `${name}: nothing moves`);
      if (note) check(await p.locator(`[data-now-note="${note}"]`).count() === 1, `${name}: it says so ("${(await p.locator(`[data-now-note="${note}"]`).innerText().catch(() => ''))}")`);
      check(seen.errors.length === 0, `${name}: no page errors (${seen.errors.join(' | ') || 'none'})`);
      await shot(p, `engine-now-${name.replace(/ /g, '-')}-phone-dark`);
      await ctx.close();
      await stopStub(server);
    }
    server = null;
  } catch (e) {
    check(false, `playwright run threw: ${e && e.message}`);
  } finally {
    if (browser) await browser.close();
    if (server) server.kill();
  }
  console.log(failed ? `${failed} check(s) failed` : 'v2 engine now: all checks passed');
  process.exit(failed ? 1 : 0);
})();
