#!/usr/bin/env node
// Playwright verification + screenshots for download pause/resume:
// - 320 px German true black (de-DE, black, also 200% text): Paused, connection lost, file changed, 44 px touch targets, zero overflow, keyboard.
// - 393 px phone German (de-DE, black): clean paused download phone screenshot for report.
// - 1280 px desktop English (en-GB, dark): older manager without pause hides buttons; > 1 GB cancel confirmation.
'use strict';
const path = require('node:path');
const fs = require('node:fs');
const { spawn } = require('node:child_process');
const { takePort } = require('./ports.cjs');

const ROOT = path.join(__dirname, '..');
const DIST = path.resolve(process.env.QA_DIST || path.join(ROOT, 'dist'));
const SHOTS = process.env.QA_SHOTS || process.env.QA_SCREENSHOTS || '';
const { chromium } = require(process.env.PLAYWRIGHT_MODULE || 'playwright');

let failed = 0;
let passed = 0;
const check = (ok, m) => { if (ok) passed += 1; else failed += 1; console.log(`${ok ? 'PASS' : 'FAIL'}: ${m}`); };
const overflow = (p) => p.evaluate(() => document.documentElement.scrollWidth - document.documentElement.clientWidth);

function startStub(port) {
  return spawn(process.execPath, [path.join(__dirname, 'v2-stub-server.cjs'), String(port)], {
    env: { ...process.env, QA_DIST: DIST, QA_AI_PANE: '1', QA_ENGINE_VIEW: '1', QA_CATALOG: '1' },
    stdio: 'ignore',
  });
}

async function waitUp(base) {
  for (let i = 0; i < 100; i += 1) {
    try { if ((await fetch(`${base}/api/ready`)).status < 500) return; } catch {}
    await new Promise((r) => setTimeout(r, 100));
  }
  throw new Error('stub server did not start');
}

async function signIn(p, base, theme) {
  await p.goto(`${base}/ui-v2.html#/chat`);
  await p.evaluate((th) => {
    localStorage.setItem('noevia.v2.theme', JSON.stringify(th === 'light' ? 'light' : 'dark'));
    if (th === 'black') localStorage.setItem('noevia.v2.appearance', JSON.stringify({ trueBlack: true }));
  }, theme);
  const form = p.locator('input[autocomplete^="username"], button:has-text("Use a password instead"), button:has-text("Stattdessen Passwort verwenden")');
  try { await form.first().waitFor({ timeout: 4000 }); } catch { return; }
  const use = p.locator('button:has-text("Use a password instead"), button:has-text("Stattdessen Passwort verwenden")');
  if (await use.count()) await use.first().click();
  await p.locator('input[autocomplete^="username"]').fill('qa-v2');
  await p.locator('input[autocomplete="current-password"]').fill('qa-v2-password');
  await p.locator('button[type=submit]').click();
  await p.waitForSelector('[data-rail], nav, main', { timeout: 15000 });
  const later = p.locator('button:has-text("Set up later"), button:has-text("Später einrichten")');
  if (await later.count()) await later.first().click();
}

async function shot(p, name) {
  if (!SHOTS) return;
  fs.mkdirSync(SHOTS, { recursive: true });
  await p.screenshot({ path: path.join(SHOTS, `${name}.png`), fullPage: false });
}

const PAUSED_JOBS = [
  { id: 'jpause', repo: 'synth-org/Big-Model', filename: 'Big-Model-Q4.gguf', status: 'paused', error: null, bytes: 14.2e9, downloaded: 6.1e9, pct: 43, speedH: '—', etaH: '—' },
  { id: 'jlost', repo: 'synth-org/Other-Model', filename: 'Other-Model-Q4.gguf', status: 'error', error: 'RemoteProtocolError: peer closed connection', bytes: 12.0e9, downloaded: 3.4e9, pct: 28, speedH: '—', etaH: '—' },
];

async function runPhoneDe(browser, base, { name, width, height, largeText = false }) {
  const ctx = await browser.newContext({
    viewport: { width, height }, locale: 'de-DE', colorScheme: 'dark', deviceScaleFactor: 2, reducedMotion: 'reduce',
    isMobile: true, hasTouch: true,
  });
  const p = await ctx.newPage();
  p.on('pageerror', (e) => check(false, `${name}: page error ${e.message}`));
  let jobs = PAUSED_JOBS.map((j) => ({ ...j }));
  await p.route('**/api/model-manager/downloads', (r) => r.fulfill({ json: { jobs, capabilities: { pause: true } } }));
  await p.route('**/api/model-manager/downloads/*/resume', (r) => {
    const id = r.request().url().split('/').slice(-2)[0];
    jobs = jobs.map((j) => (j.id === id ? { ...j, status: 'downloading', speedH: '40 MB/s', etaH: '3m' } : j));
    return r.fulfill({ json: { ok: true, status: 'queued' } });
  });
  await p.route('**/api/model-manager/downloads/*/pause', (r) => {
    const id = r.request().url().split('/').slice(-2)[0];
    jobs = jobs.map((j) => (j.id === id ? { ...j, status: 'paused', speedH: '—', etaH: '—' } : j));
    return r.fulfill({ json: { ok: true, status: 'paused' } });
  });
  await p.route('**/api/model-manager/downloads/*/cancel', (r) => r.fulfill({ json: { ok: true } }));

  await signIn(p, base, 'black');
  await p.goto(`${base}/ui-v2.html#/chat`);
  await p.locator('[data-downloads-tray] [data-tray-toggle]').waitFor({ timeout: 15000 });
  const bg = await p.evaluate(() => getComputedStyle(document.body).backgroundColor);
  check(bg === 'rgb(0, 0, 0)', `${name}: true black stays black (${bg})`);
  const norm = (s) => s.replace(/\u00a0/g, ' ').trim();
  const foldedHeader = norm(await p.locator('[data-downloads-tray] [data-tray-toggle]').innerText());
  check(foldedHeader.includes('1 gestoppt') && foldedHeader.includes('1 pausiert'), `${name}: folded header names failure and paused (${foldedHeader})`);
  await shot(p, `paused-${name}-folded`);
  await p.click('[data-tray-toggle]');
  await p.locator('[data-tray-job="jlost"]').waitFor({ timeout: 5000 });

  const pausedText = norm(await p.locator('[data-tray-job="jpause"] [data-tray-bytes]').innerText());
  check(pausedText === 'Pausiert, 6,1 von 14,2 GB sind da', `${name}: German paused state (${pausedText})`);
  const lostText = norm(await p.locator('[data-tray-job="jlost"] [data-tray-bytes]').innerText());
  check(lostText.includes('Die Verbindung ist abgebrochen. 3,4 von 12,0 GB sind da und bleiben da.'), `${name}: German connection lost state (${lostText})`);

  // Check 44 px touch targets & aria labels.
  const smallBtns = await p.evaluate(() => {
    const tray = document.querySelector('[data-downloads-tray]');
    return [...tray.querySelectorAll('button')].filter((b) => {
      const r = b.getBoundingClientRect();
      return r.width > 0 && r.height < 43.5;
    }).map((b) => b.textContent.trim());
  });
  check(smallBtns.length === 0, `${name}: all tray buttons >= 44 px (${smallBtns.join(', ')})`);
  check(await overflow(p) <= 1, `${name}: zero horizontal overflow (${await overflow(p)})`);
  await shot(p, `paused-${name}`);

  if (largeText) {
    await p.addStyleTag({ content: 'html{font-size:200%!important}' });
    await p.waitForTimeout(150);
    check(await overflow(p) <= 1, `${name}: zero overflow at 200% text (${await overflow(p)})`);
    await shot(p, `paused-${name}-200pct`);
    await p.addStyleTag({ content: 'html{font-size:100%!important}' });
    await p.waitForTimeout(100);
  }

  // Keyboard: focus resume button and press Enter.
  const resumeBtn = p.locator('[data-tray-job="jpause"] [data-tray-resume]');
  const aria = await resumeBtn.getAttribute('aria-label');
  check(!!aria && aria.includes('Big-Model-Q4.gguf'), `${name}: resume button has screen reader label (${aria})`);
  await resumeBtn.focus();
  await p.keyboard.press('Enter');
  await p.waitForTimeout(250);
  check(await p.locator('[data-tray-job="jpause"] [data-tray-pause]').count() === 1, `${name}: keyboard Enter resumed download and showed Pause`);
  await ctx.close();
}

async function runDesktopLegacyAndConfirm(browser, base) {
  const ctx = await browser.newContext({ viewport: { width: 1280, height: 900 }, locale: 'en-GB', colorScheme: 'dark', deviceScaleFactor: 2, reducedMotion: 'reduce' });
  const p = await ctx.newPage();
  p.on('pageerror', (e) => check(false, `desktop: page error ${e.message}`));
  let caps = true;
  let cancelCalls = 0;
  await p.route('**/api/model-manager/downloads', (r) => r.fulfill({
    json: caps
      ? { jobs: PAUSED_JOBS, capabilities: { pause: true } }
      : { jobs: [{ id: 'jrun', repo: 'synth-org/Big', filename: 'Big.gguf', status: 'downloading', bytes: 10e9, downloaded: 2e9, pct: 20 }] },
  }));
  await p.route('**/api/model-manager/downloads/*/cancel', (r) => { cancelCalls += 1; return r.fulfill({ json: { ok: true } }); });

  await signIn(p, base, 'dark');
  await p.goto(`${base}/ui-v2.html#/chat`);
  await p.locator('[data-downloads-tray] [data-tray-toggle]').waitFor({ timeout: 15000 });
  await p.click('[data-tray-toggle]');
  await p.locator('[data-tray-job="jpause"]').waitFor({ timeout: 5000 });
  check((await p.locator('[data-tray-job="jpause"] [data-tray-bytes]').innerText()).trim() === 'Paused, 6.1 of 14.2 GB are here', 'desktop: English paused wording');
  await p.click('[data-tray-job="jpause"] [data-tray-cancel]');
  await p.locator('[data-tray-cancel-dialog]').waitFor({ timeout: 5000 });
  check(cancelCalls === 0, 'desktop: > 1 GB cancel asks before deleting');
  await p.click('[data-tray-cancel-confirm]');
  await p.waitForTimeout(200);
  check(cancelCalls === 1, 'desktop: confirming deletes the part');
  await shot(p, 'paused-1280-en-dark');

  // Older manager without pause capability: no Pause button.
  caps = false;
  await p.goto('about:blank');
  await p.goto(`${base}/ui-v2.html#/chat`);
  await p.locator('[data-downloads-tray] [data-tray-toggle]').waitFor({ timeout: 15000 });
  await p.click('[data-tray-toggle]');
  await p.locator('[data-tray-job="jrun"]').waitFor({ timeout: 5000 });
  check(await p.locator('[data-tray-pause]').count() === 0, 'desktop: older manager hides Pause button');
  await ctx.close();
}

(async () => {
  if (!fs.existsSync(path.join(DIST, 'index.html'))) { check(false, `${DIST} has no index.html`); process.exit(1); }
  const port = takePort();
  const base = `http://127.0.0.1:${port}`;
  const stub = startStub(port);
  let browser;
  try {
    await waitUp(base);
    browser = await chromium.launch(process.env.QA_CHROME_PATH ? { executablePath: process.env.QA_CHROME_PATH } : { channel: 'chrome' });
    await runPhoneDe(browser, base, { name: '320-de-black', width: 320, height: 740, largeText: true });
    await runPhoneDe(browser, base, { name: '393-de-black', width: 393, height: 852 });
    await runDesktopLegacyAndConfirm(browser, base);
  } catch (e) {
    check(false, `run threw: ${e && e.stack ? e.stack : e}`);
  } finally {
    if (browser) await browser.close();
    stub.kill();
  }
  console.log(`SUMMARY: ${failed === 0 ? 'PASS' : 'FAIL'} (${passed} passed, ${failed} failed)`);
  process.exit(failed === 0 ? 0 : 1);
})();
