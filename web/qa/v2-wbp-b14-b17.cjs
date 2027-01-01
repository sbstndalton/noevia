#!/usr/bin/env node
// Chromium QA verification for Working-Before-Pretty final pure-UI accessibility fixes:
// - UI-B14: Zero empty [role="alert"] nodes across /next routes (desktop 1440×900 & phone 393×852).
// - UI-B17: Non-empty single <h1> on phone #/code, phone #/agents/more/code, and phone #/settings.
'use strict';
const fs = require('node:fs');
const path = require('node:path');
const { spawn } = require('node:child_process');
const { takePort } = require('./ports.cjs');

const DIST = path.resolve(process.env.QA_DIST || path.join(__dirname, '..', 'dist'));
const OUT = path.resolve(process.env.QA_SHOTS || path.join(__dirname, '..', '..', 'reports', 'ui-wbp-b14-b17'));
fs.mkdirSync(OUT, { recursive: true });
const { chromium } = require(process.env.PLAYWRIGHT_MODULE || 'playwright-core');

let failed = 0;
let passed = 0;
const check = (ok, what, seen) => {
  if (ok) passed += 1;
  else failed += 1;
  console.log(`${ok ? 'PASS' : 'FAIL'}: ${what}${ok || seen === undefined ? '' : ` ${JSON.stringify(seen)}`}`);
  return ok;
};

function startStub(port) {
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
      QA_FRAMING: '1',
      QA_ENGINE_VIEW: '1',
      QA_APPEARANCE: '1',
      QA_CATALOG: '1',
      QA_CONTEXT: '1',
      QA_CONNECT: '1',
      QA_DEVICES: '1',
      QA_CONTINUE: '1',
      QA_ALL_FEATURES: '1',
      QA_AI_PANE: '1',
    },
    stdio: 'ignore',
  });
  return { child, base };
}

async function waitUp(base) {
  for (let i = 0; i < 120; i += 1) {
    try {
      const r = await fetch(`${base}/api/ready`);
      if (r.status < 500) return;
    } catch { /* retry */ }
    await new Promise((r) => setTimeout(r, 100));
  }
  throw new Error('stub did not start');
}

async function setupPasskey(ctx, page, base) {
  const resp = await fetch(`${base}/api/qa-novie-tab`, {
    method: 'POST',
    headers: { 'content-type': 'application/json' },
    body: '{}',
  });
  if (!resp.ok) throw new Error(`qa-novie-tab failed: ${resp.status}`);
  const { key } = await resp.json();
  const cdp = await ctx.newCDPSession(page);
  await cdp.send('WebAuthn.enable');
  const { authenticatorId } = await cdp.send('WebAuthn.addVirtualAuthenticator', {
    options: {
      protocol: 'ctap2',
      transport: 'internal',
      hasResidentKey: true,
      hasUserVerification: true,
      isUserVerified: true,
      automaticPresenceSimulation: true,
    },
  });
  await cdp.send('WebAuthn.addCredential', {
    authenticatorId,
    credential: {
      credentialId: Buffer.from(key.id, 'base64url').toString('base64'),
      isResidentCredential: false,
      rpId: 'localhost',
      privateKey: key.privateKey,
      signCount: 0,
    },
  });
}

async function probe(page) {
  return page.evaluate(() => {
    const alerts = [...document.querySelectorAll('[role="alert"]')].map((el) => ({
      tag: el.tagName,
      cls: el.className,
      text: (el.textContent || '').trim(),
    }));
    const empty = alerts.filter((a) => !a.text);
    const modal = document.querySelector('[data-settings-modal], [role="dialog"][data-state="open"]');
    const scope = modal || document;
    const h1s = [...scope.querySelectorAll('h1')]
      .filter((el) => !el.closest('[hidden]'))
      .map((el) => ({
        text: (el.textContent || '').trim(),
        srOnly: el.classList.contains('sr-only'),
      }));
    return { hash: location.hash, alertCount: alerts.length, emptyAlerts: empty, h1s, modalOpen: Boolean(modal) };
  });
}

async function visitAndCheck(page, label, hash, waitSel, { requireH1 = false, shot } = {}) {
  await page.evaluate((h) => { window.location.hash = h; }, hash);
  await page.waitForSelector(waitSel, { timeout: 15000 });
  await page.waitForTimeout(500);
  const info = await probe(page);
  check(info.emptyAlerts.length === 0, `UI-B14 ${label} (${hash}): 0 empty [role="alert"]`, info.emptyAlerts);
  if (requireH1) {
    const nonEmpty = info.h1s.filter((h) => h.text.length > 0);
    check(info.h1s.length === 1 && nonEmpty.length === 1, `UI-B17 ${label} (${hash}): exactly 1 non-empty <h1>`, info.h1s);
  }
  if (shot) {
    await page.screenshot({ path: path.join(OUT, shot) });
  }
}

async function runViewport(browser, base, label, ctxOpts, isPhone) {
  const ctx = await browser.newContext({ ...ctxOpts, ignoreHTTPSErrors: true });
  try {
    const login = await ctx.request.post(`${base}/api/auth/login/password`, {
      data: { username: 'qa-v2', password: 'qa-v2-password' },
    });
    if (!login.ok()) throw new Error(`${label} login failed: ${login.status()}`);
    const page = await ctx.newPage();
    page.on('pageerror', (err) => console.log(`PAGEERROR(${label}):`, String(err)));
    await setupPasskey(ctx, page, base);

    // 1. Locked #/agents
    await page.goto(`${base}/ui-next.html#/agents`, { waitUntil: 'domcontentloaded' });
    const unlock = page.locator('[data-novie-unlock]');
    const box = page.locator('[data-novie-box], [data-novie-tab="open"]');
    await unlock.or(box).first().waitFor({ timeout: 20000 });
    await page.waitForTimeout(400);
    if (await unlock.count()) {
      const lockedInfo = await probe(page);
      check(lockedInfo.emptyAlerts.length === 0, `UI-B14 ${label} locked (#/agents): 0 empty [role="alert"]`, lockedInfo.emptyAlerts);
      await page.screenshot({ path: path.join(OUT, `${label}-locked-agents.png`) });
      await unlock.first().click({ timeout: 5000 }).catch(() => {});
    }
    await box.first().waitFor({ timeout: 20000 });
    await page.waitForTimeout(500);

    // 2. Unlocked #/agents
    const unlockedInfo = await probe(page);
    check(unlockedInfo.emptyAlerts.length === 0, `UI-B14 ${label} unlocked (#/agents): 0 empty [role="alert"]`, unlockedInfo.emptyAlerts);

    // 3. Remaining routes
    await visitAndCheck(page, label, '#/agents/our-tasks', '[data-next-tasks], [data-next-page="tasks"]', {});
    await visitAndCheck(page, label, '#/agents/more/channels', '[data-next-page="channels"]', {});
    await visitAndCheck(page, label, '#/agents/more/made', '[data-next-page="made"]', {});
    await visitAndCheck(page, label, '#/workspace/novie-computer', '.her-screen', { requireH1: true });
    await visitAndCheck(page, label, '#/code', '[data-code-page], .code-note', {
      requireH1: isPhone,
      shot: isPhone ? 'phone-code.png' : undefined,
    });
    await visitAndCheck(page, label, '#/agents/more/code', '[data-next-page="code"]', {
      requireH1: isPhone,
      shot: isPhone ? 'phone-next-code.png' : undefined,
    });
    await visitAndCheck(page, label, '#/settings', '[data-settings-page]', {
      requireH1: true,
      shot: isPhone ? 'phone-settings.png' : undefined,
    });
  } finally {
    await ctx.close();
  }
}

async function main() {
  const port = takePort();
  const stub = startStub(port);
  let browser;
  try {
    await waitUp(stub.base);
    const opts = { headless: true, args: ['--no-sandbox', '--disable-dev-shm-usage', '--disable-gpu'] };
    if (process.env.QA_CHROME_PATH) opts.executablePath = process.env.QA_CHROME_PATH;
    browser = await chromium.launch(opts);

    await runViewport(browser, stub.base, 'desktop', { viewport: { width: 1440, height: 900 } }, false);
    await runViewport(browser, stub.base, 'phone', { viewport: { width: 393, height: 852 }, isMobile: true, hasTouch: true }, true);

    if (failed === 0) {
      console.log(`PASS: UI-B14 & UI-B17 desktop + phone verified (${passed} checks, 0 failures)`);
    }
    console.log(`SUMMARY: passed=${passed} failed=${failed}`);
    if (failed > 0) process.exitCode = 1;
  } finally {
    if (browser) await browser.close().catch(() => {});
    stub.child.kill('SIGTERM');
  }
}

main().catch((err) => {
  console.error(err);
  process.exitCode = 1;
});
