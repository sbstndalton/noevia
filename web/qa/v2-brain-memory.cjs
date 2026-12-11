#!/usr/bin/env node
// Browser check: Settings > Memory > Brain memory (QA_MEMORY_SETTINGS=1), as the QA administrator and the QA member: seven switches, all off, the cloud line,
// a switch persists across a reload, and nothing shows while the server flag is off. Desktop and phone, light and dark.
'use strict';
const path = require('node:path');
const fs = require('node:fs');
const net = require('node:net');
const { spawn } = require('node:child_process');

const ROOT = path.join(__dirname, '..');
const DIST = path.resolve(process.env.QA_DIST || path.join(ROOT, 'dist'));
let PORT = Number(process.env.QA_PORT || 31897);
const SHOTS = process.env.QA_SHOTS || process.env.QA_SCREENSHOTS || '';
const { chromium } = require(process.env.PLAYWRIGHT_MODULE || 'playwright');
let BASE = `http://127.0.0.1:${PORT}`;
const freePort = () => new Promise((res, rej) => { const s = net.createServer(); s.once('error', rej); s.listen(0, '127.0.0.1', () => { const { port } = s.address(); s.close(() => res(port)); }); });
const SIZES = { desktop: { viewport: { width: 1280, height: 800 } }, phone: { viewport: { width: 390, height: 844 }, isMobile: true, hasTouch: true } };

let failed = 0;
const check = (ok, m) => { if (!ok) failed++; console.log(`${ok ? 'PASS' : 'FAIL'}: ${m}`); };
const shot = async (p, name) => {
  // QA_SHOTS_STDOUT=1 prints the main shots as base64 lines ("SHOT <name> <base64 png>") for a run whose files cannot be fetched afterwards.
  if (process.env.QA_SHOTS_STDOUT === '1' && /^brain-/.test(name)) {
    const buf = await p.screenshot({ fullPage: false });
    console.log(`SHOT ${name} ${buf.toString('base64')}`);
  }
  if (!SHOTS) return;
  fs.mkdirSync(SHOTS, { recursive: true });
  await p.screenshot({ path: path.join(SHOTS, `${name}.png`), fullPage: false });
};

async function startStub(env) {
  PORT = await freePort();
  BASE = `http://127.0.0.1:${PORT}`;
  const child = spawn(process.execPath, [path.join(__dirname, 'v2-stub-server.cjs'), String(PORT)], { env: { ...process.env, QA_DIST: DIST, ...env }, stdio: 'ignore' });
  for (let i = 0; i < 100; i++) {
    try { if ((await fetch(`${BASE}/api/ready`)).status < 500) return child; } catch { /* not yet */ }
    await new Promise((r) => setTimeout(r, 100));
  }
  child.kill();
  throw new Error('stub server did not start');
}
const stopStub = (child) => new Promise((r) => { child.once('exit', r); child.kill(); });

async function signIn(p, user = 'qa-v2') {
  await p.locator('textarea, input[autocomplete^="username"], button:has-text("Use a password instead")').first().waitFor({ state: 'visible', timeout: 30000 });
  if (await p.locator('textarea').count()) return;
  const use = p.getByRole('button', { name: 'Use a password instead' });
  if (await use.count()) await use.click();
  await p.locator('input[autocomplete^="username"]').fill(user);
  await p.locator('input[autocomplete="current-password"]').fill('qa-v2-password');
  await p.locator('button[type=submit]').click();
  await p.waitForTimeout(1500);
  const later = p.getByRole('button', { name: 'Set up later' });
  if (await later.count()) { await later.click(); await p.waitForTimeout(1000); }
}

async function open(browser, size, scheme, hash, user = 'qa-v2', extra = {}) {
  const ctx = await browser.newContext({ ...SIZES[size], colorScheme: scheme, ...extra });
  const p = await ctx.newPage();
  const seen = { errors: [] };
  p.on('pageerror', (e) => seen.errors.push(e.message));
  await p.goto(BASE + '/#/chat');
  await p.waitForTimeout(600);
  await signIn(p, user);
  if (hash !== '#/chat') await p.goto(BASE + '/' + hash);
  await p.waitForTimeout(800);
  return { ctx, p, seen };
}
const overflow = (p) => p.evaluate(() => document.documentElement.scrollWidth - document.documentElement.clientWidth);




const flagEl = (p, n) => p.locator(`[data-brain-flag="${n}"]`);
async function walk(browser, size, scheme, user) {
  const at = `${user} ${size} ${scheme}`;
  const { ctx, p, seen } = await open(browser, size, scheme, '#/settings/memory', user);
  await p.locator('[data-brain-memory]').waitFor({ state: 'visible', timeout: 20000 });
  const names = await p.locator('[data-brain-flag]').evaluateAll((els) => els.map((e) => e.getAttribute('data-brain-flag')));
  check(names.join(',') === 'master,paused,chats,projects,agents,diary,cloudOk', `${at}: the seven switches (${names.join(',')})`);
  const states = await p.locator('[data-brain-flag]').evaluateAll((els) => els.map((e) => e.getAttribute('aria-checked')));
  check(states.every((x) => x === 'false'), `${at}: all start off`);
  check(/cloud models never get your brain or Diary notes\./i.test(await p.locator('[data-brain-memory]').innerText()), `${at}: the cloud line is shown`);
  check((await p.locator('[data-brain-locked]').count()) === 2 && (await flagEl(p, 'diary').isDisabled()) && (await flagEl(p, 'cloudOk').isDisabled()), `${at}: Diary and Cloud models are locked off`);
  check(await overflow(p) <= 0, `${at}: no sideways scroll`);
  await flagEl(p, 'cloudOk').scrollIntoViewIfNeeded();
  await shot(p, `brain-${user}-${size}-${scheme}-off`);
  await flagEl(p, 'master').click();
  await p.locator('text=Saved.').first().waitFor({ state: 'visible', timeout: 10000 }).catch(() => undefined);
  check((await flagEl(p, 'master').getAttribute('aria-checked')) === 'true', `${at}: master turns on`);
  await shot(p, `brain-${user}-${size}-${scheme}-on`);
  await p.goto(BASE + '/#/chat'); await p.waitForTimeout(800); await p.goto(BASE + '/#/settings/memory'); await p.waitForTimeout(800);
  await p.locator('[data-brain-memory]').waitFor({ state: 'visible', timeout: 20000 });
  check((await flagEl(p, 'master').getAttribute('aria-checked')) === 'true' && (await flagEl(p, 'cloudOk').getAttribute('aria-checked')) === 'false', `${at}: master stays on after leaving and coming back, the rest stay off`);
  await flagEl(p, 'master').click(); await p.waitForTimeout(600);
  check(seen.errors.length === 0, `${at}: no page errors (${seen.errors.join('; ')})`);
  await ctx.close();
}

async function dormant(browser) {
  const { ctx, p } = await open(browser, 'desktop', 'light', '#/settings/memory');
  await p.locator('text=/What the assistant remembers|remembers/i').first().waitFor({ state: 'visible', timeout: 20000 }).catch(() => undefined);
  check((await p.locator('[data-brain-memory]').count()) === 0 && !/Brain memory/.test(await p.locator('body').innerText()), 'flag off: no Brain memory section');
  await ctx.close();
}

async function withStub(env, fn) {
  const server = await startStub({ ...env });
  try { await fn(); } finally { await stopStub(server); }
}

(async () => {
  if (!fs.existsSync(path.join(DIST, 'index.html'))) { console.log(`FAIL: ${DIST} has no index.html: run npm run build first`); process.exit(1); }
  let browser;
  try {
    browser = await chromium.launch(process.env.QA_CHROME_PATH ? { executablePath: process.env.QA_CHROME_PATH } : { channel: 'chrome' });
    await withStub({ QA_MEMORY_SETTINGS: '1' }, async () => {
      for (const user of ['qa-v2', 'qa-member']) for (const size of ['desktop', 'phone']) for (const scheme of ['light', 'dark']) await walk(browser, size, scheme, user);
    });
    await withStub({}, async () => { await dormant(browser); });
  } catch (e) { failed++; console.log(`FAIL: ${e.message}`); }
  finally { if (browser) await browser.close(); }
  console.log(failed ? `${failed} check(s) failed` : 'all checks passed');
  process.exit(failed ? 1 : 0);
})();
