#!/usr/bin/env node
// Playwright verification + screenshots for the Web chip state on every turn (noevia-rs#924) at 1280x800 and 390x844 (touch), light and dark.
// The stub runs with QA_WEB_SAVED=1: the QA project has web search in its saved tools list. In its chat the chip starts ON, a tap turns it
// OFF and the next turn's body carries webChip:false and no web toolbox. A free chat (nothing saved) starts OFF and sends webChip:false.
// Every wait is on an element that only appears after the change it checks. A fresh stub per viewport.
//   npm run build && QA_SHOTS=<dir> node qa/v2-webchip.cjs
'use strict';
const path = require('node:path');
const fs = require('node:fs');
const { spawn } = require('node:child_process');

const ROOT = path.join(__dirname, '..');
const DIST = path.resolve(process.env.QA_DIST || path.join(ROOT, 'dist'));
const PORT = Number(process.env.QA_PORT || 31807);
const SHOTS = process.env.QA_SHOTS || process.env.QA_SCREENSHOTS || '';
const { chromium } = require(process.env.PLAYWRIGHT_MODULE || 'playwright');
const BASE = `http://127.0.0.1:${PORT}`;

let failed = 0;
const pass = (m) => console.log(`PASS: ${m}`);
const fail = (m) => { failed++; console.log(`FAIL: ${m}`); };
const check = (ok, m) => (ok ? pass(m) : fail(m));
const shot = async (p, name) => {
  if (!SHOTS) return;
  fs.mkdirSync(SHOTS, { recursive: true });
  await p.screenshot({ path: path.join(SHOTS, `${name}.png`) });
  console.log(`SHOT: ${name}.png`);
};

async function waitUp() {
  for (let i = 0; i < 100; i++) {
    try { if ((await fetch(`${BASE}/api/ready`)).status < 500) return; } catch { /* not yet */ }
    await new Promise((r) => setTimeout(r, 100));
  }
  throw new Error('stub server did not start');
}

async function signIn(p, username) {
  await p.locator('button:has-text("Use a password instead"), input[autocomplete^="username"], textarea[aria-label="Message"]').first().waitFor({ state: 'visible', timeout: 10000 });
  if (await p.locator('textarea[aria-label="Message"]').count()) return;
  const use = p.getByRole('button', { name: 'Use a password instead' });
  if (await use.count()) await use.click();
  await p.locator('input[autocomplete^="username"]').fill(username);
  await p.locator('input[autocomplete="current-password"]').fill('qa-v2-password');
  await p.locator('button[type=submit]').click();
  await p.locator('textarea[aria-label="Message"], button:has-text("Set up later")').first().waitFor({ state: 'visible', timeout: 15000 });
  const later = p.getByRole('button', { name: 'Set up later' });
  if (await later.count()) { await later.click(); await p.locator('textarea[aria-label="Message"]').waitFor({ state: 'visible', timeout: 10000 }); }
}

const lastChat = async () => (await fetch(`${BASE}/api/qa-last-chat`)).json();

async function runViewport(browser, opts) {
  const tag = `${opts.colorScheme}-${opts.viewport.width}`;
  const phone = !!opts.hasTouch;
  const tap = (loc) => (phone ? loc.tap() : loc.click());
  await fetch(`${BASE}/api/auth/logout`, { method: 'POST', headers: { 'content-type': 'application/json' }, body: '{}' }).catch(() => undefined);
  const ctx = await browser.newContext(opts);
  const p = await ctx.newPage();
  p.on('pageerror', (e) => fail(`${tag}: page error: ${e.message}`));
  await p.goto(`${BASE}/ui-v2.html`);
  await signIn(p, 'qa-v2');

  // These checks are about chat replies: a composer left in Task mode is put back to Chat first.
  const chatMode = async () => {
    const trigger = p.locator('[data-mode-trigger="codeTask"]:visible');
    if (await trigger.count()) {
      await tap(trigger.first());
      await tap(p.getByRole('menuitem', { name: 'Chat' }));
      await p.locator('[data-mode-trigger="chat"]:visible').waitFor({ timeout: 10000 });
    }
    const radio = p.locator('[role="radio"][data-mode="chat"][aria-checked="false"]:visible');
    if (await radio.count()) { await tap(radio.first()); await p.locator('[role="radio"][data-mode="chat"][aria-checked="true"]:visible').waitFor({ timeout: 10000 }); }
  };
  // Send, then wait for this turn's own reply (it quotes the message), which only shows once the POST was answered.
  const send = async (text) => {
    await p.locator('textarea[aria-label="Message"]').fill(text);
    await p.locator('button[aria-label="Send"]:not([disabled])').click();
    await p.locator('[data-role="assistant"]', { hasText: `to: ${text}` }).last().waitFor({ state: 'visible', timeout: 15000 });
    return lastChat();
  };

  // ── The QA project has web search saved: the chip starts ON, a tap turns it OFF, the send carries webChip:false ──
  await p.goto(`${BASE}/ui-v2.html#/chat/qa-p1`);
  await p.locator('textarea[aria-label="Message"]').waitFor({ state: 'visible', timeout: 10000 });
  await chatMode();
  const on = p.locator('button[aria-label="Web search on"]:visible');
  await on.waitFor({ state: 'visible', timeout: 10000 });
  check(await on.getAttribute('aria-pressed') === 'true', `${tag}: the chip starts ON in a project with web search saved`);
  await shot(p, `webchip-saved-on-${tag}`);
  await tap(on);
  const off = p.locator('button[aria-label="Web search off"]:visible');
  await off.waitFor({ state: 'visible', timeout: 10000 });
  check(await off.getAttribute('aria-pressed') === 'false', `${tag}: a tap turns the chip OFF`);
  await shot(p, `webchip-saved-tapped-off-${tag}`);
  let body = await send('QA webchip off in saved project');
  check(body && body.webChip === false, `${tag}: the turn sends webChip:false (${JSON.stringify(body && body.webChip)})`);
  check(body && body.turnToolboxes === undefined, `${tag}: the turn adds no web toolbox (${JSON.stringify(body && body.turnToolboxes)})`);
  await shot(p, `webchip-saved-off-sent-${tag}`);

  // ── A free chat with nothing saved: the chip starts OFF and the turn sends webChip:false ──
  await p.goto(`${BASE}/ui-v2.html#/chat/qa-c1`);
  await p.locator('[data-role="assistant"]').first().waitFor({ state: 'visible', timeout: 10000 });
  await chatMode();
  await p.locator('button[aria-label="Web search off"]:visible').waitFor({ state: 'visible', timeout: 10000 });
  body = await send('QA webchip free chat');
  check(body && body.webChip === false, `${tag}: a free chat with nothing saved sends webChip:false (${JSON.stringify(body && body.webChip)})`);
  await shot(p, `webchip-free-off-${tag}`);
  await ctx.close();
}

(async () => {
  if (!fs.existsSync(path.join(DIST, 'ui-v2.html'))) {
    console.error(`no build at ${DIST}: run npm run build first`);
    process.exit(1);
  }
  let browser;
  try {
    browser = await chromium.launch(process.env.QA_CHROME_PATH ? { executablePath: process.env.QA_CHROME_PATH } : {});
    for (const colorScheme of ['light', 'dark']) {
      for (const opts of [{ viewport: { width: 1280, height: 800 }, colorScheme }, { viewport: { width: 390, height: 844 }, isMobile: true, hasTouch: true, colorScheme }]) {
        const server = spawn(process.execPath, [path.join(__dirname, 'v2-stub-server.cjs'), String(PORT)], { env: { ...process.env, QA_DIST: DIST, QA_WEB_SAVED: '1' }, stdio: 'ignore' });
        try {
          await waitUp();
          await runViewport(browser, opts);
        } catch (e) {
          fail(`${colorScheme}-${opts.viewport.width}: ${e.stack || e.message}`);
        } finally {
          server.kill();
          await new Promise((r) => server.once('exit', r));
        }
      }
    }
  } catch (e) {
    fail(`run: ${e.stack || e.message}`);
  } finally {
    if (browser) await browser.close();
  }
  console.log(failed ? `RESULT: FAIL (${failed})` : 'RESULT: PASS');
  process.exit(failed ? 1 : 0);
})();
