#!/usr/bin/env node
// Playwright verification + screenshots for UI PR4 (plan 2026-12-03-9slot-autorouter §2.3, §3.1, §3.3) at 1280x800 and 390x844 (touch):
// the Agents run chooser on GET /api/code/harnesses (an unavailable harness in plain words, a disabled "Sign in in terminal"), the
// Always / Ask / Never policy with Always off for writes, the "Answered by cloud" chip and the "Busy, using …" notice, live and (#291) on a
// reloaded saved chat, in light and dark. Runs the stub with QA_HARNESSES=1.
//   npm run build && QA_SHOTS=<dir> node qa/v2-agent-harnesses.cjs
'use strict';
const path = require('node:path');
const fs = require('node:fs');
const { spawn } = require('node:child_process');

const ROOT = path.join(__dirname, '..');
const DIST = path.resolve(process.env.QA_DIST || path.join(ROOT, 'dist'));
const PORT = Number(process.env.QA_PORT || 31798);
const SHOTS = process.env.QA_SHOTS || process.env.QA_SCREENSHOTS || '';
const { chromium } = require(process.env.PLAYWRIGHT_MODULE || 'playwright');
const BASE = `http://127.0.0.1:${PORT}`;

let failed = 0;
const pass = (m) => console.log(`PASS: ${m}`);
const fail = (m) => { failed++; console.log(`FAIL: ${m}`); };
const check = (ok, m) => (ok ? pass(m) : fail(m));
const shot = async (p, name, fullPage = false) => {
  if (!SHOTS) return;
  fs.mkdirSync(SHOTS, { recursive: true });
  await p.screenshot({ path: path.join(SHOTS, `${name}.png`), fullPage });
  console.log(`SHOT: ${name}.png`);
};
const api = (p, method = 'POST') => fetch(`${BASE}${p}`, { method, headers: { 'content-type': 'application/json' }, body: '{}' });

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
  await p.waitForTimeout(1500);
  const later = p.getByRole('button', { name: 'Set up later' });
  if (await later.count()) { await later.click(); await p.waitForTimeout(1000); }
}

async function newPage(browser, opts, username) {
  await api('/api/auth/logout');
  const ctx = await browser.newContext(opts);
  // The run chooser sits in the Agents composer, which shows with "Show unfinished features" on (an administrator's switch, kept in this browser).
  await ctx.addInitScript(() => { try { localStorage.setItem('noevia.v2.showUnfinished', 'true'); } catch { /* ignore */ } });
  const p = await ctx.newPage();
  p.on('pageerror', (e) => fail(`page error: ${e.message}`));
  await p.goto(`${BASE}/ui-v2.html`);
  await signIn(p, username);
  return { ctx, p };
}

/** Every control in `scope` that a thumb hits is at least 44 px tall (Radix radio dots grow through their label row). */
async function smallControls(p, scope) {
  return p.locator(`${scope} button:visible:not([data-slot="radio-group-item"]):not([role="switch"]), ${scope} label:visible`)
    .evaluateAll((els) => els.filter((e) => e.getBoundingClientRect().height < 43.5).map((e) => e.outerHTML.slice(0, 90)));
}

async function runViewport(browser, opts) {
  const tag = `${opts.viewport.width}-${opts.colorScheme || 'light'}`;
  const touch = !!opts.hasTouch;
  const tap = (loc) => (touch ? loc.tap() : loc.click());
  const { ctx, p } = await newPage(browser, opts, 'qa-v2');

  // ── Agents: the run chooser on the live registry ──
  await p.goto(`${BASE}/ui-v2.html#/agents`);
  const box = p.locator('textarea[aria-label="Message"]').last();
  await box.waitFor({ state: 'visible', timeout: 15000 });
  await box.fill('QA: tidy the notes folder');
  await box.press('Enter');
  await p.locator('[data-harness-chooser="ready"]').waitFor({ state: 'visible', timeout: 15000 });
  check(await p.locator('[data-harness]').count() === 4, `${tag}: four harnesses from the server`);
  check((await p.locator('[data-harness="qa-harness-a"]').textContent()).includes('QA harness A'), `${tag}: labels come from the server`);
  check(await p.locator('[data-harness="qa-harness-d"] [data-harness-reason]').isVisible(), `${tag}: the unavailable harness says why`);
  const chooserText = await p.locator('[data-harness-chooser]').textContent();
  check(!/cannot_pin/.test(chooserText), `${tag}: no raw reason code`);
  check(await p.locator('[data-harness="qa-harness-b"] [data-harness-signin-action]').isDisabled(), `${tag}: "Sign in in terminal" is shown and off`);
  check(await p.locator('[data-harness="qa-harness-a"] [role="radio"]').getAttribute('aria-checked') === 'true', `${tag}: the first available harness is chosen`);
  await p.locator('[data-harness-chooser]').scrollIntoViewIfNeeded();
  await shot(p, `chooser-${tag}`);

  // ── Always / Ask / Never ──
  await tap(p.locator('[data-harness-policy] > button'));
  await p.locator('[data-policy-row]').nth(6).waitFor({ state: 'visible', timeout: 10000 });
  for (const [c, why] of [['edit_workspace', 'Writes always ask'], ['shell', 'Commands always ask'], ['os_actions', 'Writes always ask']]) {
    check(await p.locator(`[data-policy-row="${c}"] [data-policy-mode="always"]`).isDisabled(), `${tag}: ${c} Always is off`);
    check((await p.locator(`[data-policy-row="${c}"] [data-policy-writes]`).textContent()) === why, `${tag}: ${c} says "${why}"`);
  }
  await tap(p.locator('[data-policy-row="read_workspace"] [data-policy-mode="always"]'));
  await p.locator('[data-policy-note="saved"]').waitFor({ state: 'visible', timeout: 10000 });
  const stored = await (await fetch(`${BASE}/api/code/policy`, { headers: { cookie: (await ctx.cookies()).map((c) => `${c.name}=${c.value}`).join('; ') } })).json();
  check(stored.policy && stored.policy.read_workspace === 'always', `${tag}: the choice is saved on the server`);
  await p.locator('[data-policy-row="edit_workspace"]').scrollIntoViewIfNeeded();
  await shot(p, `policy-${tag}`);
  await shot(p, `policy-full-${tag}`, true);
  if (touch) {
    const small = await smallControls(p, '[data-harness-chooser]');
    check(small.length === 0, `${tag}: chooser and policy controls are 44 px tall on the phone (${small.join(' | ')})`);
  }
  // Put the profile back so the other viewport starts the same.
  await tap(p.locator('[data-policy-row="read_workspace"] [data-policy-mode="ask"]'));
  await p.waitForTimeout(300);

  // ── Chat: "Answered by cloud" and "Busy, using …" ──
  await p.goto(`${BASE}/ui-v2.html#/chat`);
  const msg = p.locator('textarea[aria-label="Message"]').first();
  await msg.waitFor({ state: 'visible', timeout: 15000 });
  await msg.fill('QA cloud-answer please');
  await msg.press('Enter');
  await p.locator('[data-testid="answered-by-cloud"]').first().waitFor({ state: 'visible', timeout: 15000 });
  check((await p.locator('[data-testid="answered-by-cloud"]').first().textContent()) === 'Answered by cloud · QA cloud account', `${tag}: cloud chip with the label`);
  await p.waitForTimeout(1500);
  await shot(p, `cloud-chip-${tag}`);
  await msg.fill('QA busy-lane please');
  await msg.press('Enter');
  await p.locator('[data-testid="overflow-notice"]').first().waitFor({ state: 'visible', timeout: 15000 });
  check((await p.locator('[data-testid="overflow-notice"]').first().textContent()) === 'Busy, using QA quick lane', `${tag}: busy notice with the label`);
  check(await p.locator('[data-testid="answered-by-cloud"]').count() === 1, `${tag}: the second reply has no cloud chip`);
  await p.waitForTimeout(1500);
  await shot(p, `busy-notice-${tag}`);

  // ── #291: a saved chat keeps both after a reload ──
  await p.goto(`${BASE}/ui-v2.html#/chat/qa-disclosure`);
  await p.reload();
  await p.locator('[data-testid="answered-by-cloud"]').first().waitFor({ state: 'visible', timeout: 15000 });
  check((await p.locator('[data-testid="answered-by-cloud"]').first().textContent()) === 'Answered by cloud · QA cloud account', `${tag}: reloaded chat keeps the cloud chip`);
  await p.locator('[data-testid="overflow-notice"]').first().waitFor({ state: 'visible', timeout: 15000 });
  check((await p.locator('[data-testid="overflow-notice"]').first().textContent()) === 'Busy, using QA quick lane', `${tag}: reloaded chat keeps the busy notice`);
  check(!(await p.locator('body').textContent()).includes('image_gen'), `${tag}: no slot code after reload`);
  await p.waitForTimeout(500);
  await shot(p, `reloaded-disclosure-${tag}`);
  await ctx.close();
}

(async () => {
  if (!fs.existsSync(path.join(DIST, 'ui-v2.html'))) {
    console.error(`no build at ${DIST}: run npm run build first`);
    process.exit(1);
  }
  const server = spawn(process.execPath, [path.join(__dirname, 'v2-stub-server.cjs'), String(PORT)], {
    env: { ...process.env, QA_DIST: DIST, QA_HARNESSES: '1' },
    stdio: 'ignore',
  });
  let browser;
  try {
    await waitUp();
    browser = await chromium.launch();
    for (const colorScheme of ['light', 'dark']) {
      await runViewport(browser, { viewport: { width: 1280, height: 800 }, colorScheme });
      await runViewport(browser, { viewport: { width: 390, height: 844 }, isMobile: true, hasTouch: true, colorScheme });
    }
  } catch (e) {
    fail(`run: ${e.stack || e.message}`);
  } finally {
    if (browser) await browser.close();
    server.kill();
  }
  console.log(failed ? `RESULT: FAIL (${failed})` : 'RESULT: PASS');
  process.exit(failed ? 1 : 0);
})();
