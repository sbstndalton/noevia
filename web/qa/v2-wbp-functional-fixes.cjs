#!/usr/bin/env node
// Chromium QA verification for Working-Before-Pretty Step 3/4 functional fixes:
// UI-B08 (Settings sub-routes + Coding agents unclipped + modal h1),
// UI-B10 (NovieComputer non-empty real h1 + zero bottom overlap above HerFoot),
// UI-B13 (Her screen live dot <= 12px circle on desktop sidebar & phone HerMenu).
'use strict';
const fs = require('node:fs');
const path = require('node:path');
const { spawn } = require('node:child_process');
const { takePort } = require('./ports.cjs');

const DIST = path.resolve(process.env.QA_DIST || path.join(__dirname, '..', 'dist'));
const OUT = path.resolve(process.env.QA_SHOTS || path.join(__dirname, '..', '..', 'reports', 'ui-wbp-fixes'));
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

async function unlockWithPasskey(ctx, page, base) {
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
  await page.goto(`${base}/ui-next.html#/agents`, { waitUntil: 'domcontentloaded' });
  const unlock = page.locator('[data-novie-unlock]');
  const box = page.locator('[data-novie-box], [data-novie-tab="open"]');
  await unlock.or(box).first().waitFor({ timeout: 20000 });
  if (await unlock.count()) {
    await unlock.first().click({ timeout: 5000 }).catch(() => {});
  }
  await box.first().waitFor({ timeout: 20000 });
  await page.waitForTimeout(500);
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

    // ── Desktop 1440×900 ──────────────────────────────────────────────────────
    const dCtx = await browser.newContext({ viewport: { width: 1440, height: 900 }, ignoreHTTPSErrors: true });
    if (!(await dCtx.request.post(`${stub.base}/api/auth/login/password`, { data: { username: 'qa-v2', password: 'qa-v2-password' } })).ok()) {
      throw new Error('desktop login failed');
    }
    const dPage = await dCtx.newPage();
    dPage.on('pageerror', (err) => console.log('PAGEERROR(desktop):', String(err)));
    await unlockWithPasskey(dCtx, dPage, stub.base);

    // UI-B13 (desktop sidebar dot)
    await dPage.waitForSelector('.nx-side-live-dot', { timeout: 10000 });
    await dPage.waitForTimeout(300);
    const dDot = await dPage.evaluate(() => {
      const el = document.querySelector('.nx-side-live-dot');
      if (!el) return null;
      const r = el.getBoundingClientRect();
      return { w: Math.round(r.width * 10) / 10, h: Math.round(r.height * 10) / 10, bg: getComputedStyle(el).backgroundColor };
    });
    check(!!dDot && dDot.w > 0 && dDot.w <= 12 && dDot.h > 0 && dDot.h <= 12 && Math.abs(dDot.w - dDot.h) <= 1, 'UI-B13 desktop Her screen live dot is compact circle (<= 12px)', dDot);
    await dPage.screenshot({ path: path.join(OUT, 'desktop-novie-sidebar-dot.png') });

    // UI-B10 (desktop NovieComputer h1 + zero overlap above HerFoot)
    await dPage.evaluate(() => { window.location.hash = '#/workspace/novie-computer'; });
    await dPage.waitForSelector('.her-screen', { timeout: 12000 });
    await dPage.waitForTimeout(1500);
    const comp = await dPage.evaluate(() => {
      const h1El = document.querySelector('h1');
      const h1List = document.querySelectorAll('main h1, main [role="heading"][aria-level="1"]');
      const room = document.querySelector('.her-screen-room');
      const head = document.querySelector('.her-screen-head');
      const act = document.querySelector('.her-screen-act');
      const scroll = document.querySelector('.nx-screen-scroll');
      const foot = document.querySelector('[data-next-foot]');
      const box = (el) => {
        if (!el) return null;
        const r = el.getBoundingClientRect();
        return { top: Math.round(r.top), bottom: Math.round(r.bottom), left: Math.round(r.left), right: Math.round(r.right), w: Math.round(r.width), h: Math.round(r.height) };
      };
      return {
        h1: h1El?.textContent?.trim() || '',
        h1Count: h1List.length,
        state: document.querySelector('.her-screen')?.getAttribute('data-novie-computer'),
        room: box(room),
        head: box(head),
        act: box(act),
        scroll: box(scroll),
        foot: box(foot),
      };
    });
    check(comp.h1.length > 0 && comp.h1Count === 1, 'UI-B10 NovieComputer has single real non-empty <h1>', comp);
    check(
      !comp.foot || !comp.room || comp.room.bottom <= comp.foot.top + 1,
      'UI-B10 NovieComputer screen room does not overlap bottom HerFoot composer',
      comp,
    );
    check(
      !comp.foot || !comp.scroll || comp.scroll.bottom <= comp.foot.top + 1,
      'UI-B10 NovieComputer scroll area ends cleanly above HerFoot composer',
      comp,
    );
    check(!!comp.head && comp.head.top >= 0 && (!comp.foot || comp.head.bottom <= comp.foot.top + 1), 'UI-B10 NovieComputer controls/status visible above composer', comp);
    await dPage.screenshot({ path: path.join(OUT, 'desktop-novie-computer.png') });

    // UI-B08 (desktop Settings home + Coding agents unclipped + sub-routes distinct)
    await dPage.evaluate(() => { window.location.hash = '#/settings'; });
    await dPage.waitForSelector('[data-settings-modal] [data-providers-models]', { timeout: 12000 });
    await dPage.waitForTimeout(900);
    const provInfo = await dPage.evaluate(() => {
      const h1 = document.querySelector('[data-settings-modal] h1')?.textContent?.trim() || '';
      const agentsRow = document.querySelector('[data-pm-row="agents"]');
      const addBtn = document.querySelector('[data-add-service]');
      const scroll = document.querySelector('.ai-providers-scroll');
      const rA = agentsRow?.getBoundingClientRect();
      const rAdd = addBtn?.getBoundingClientRect();
      const rS = scroll?.getBoundingClientRect();
      return {
        h1,
        hash: location.hash,
        agents: rA ? { top: Math.round(rA.top), bottom: Math.round(rA.bottom), h: Math.round(rA.height) } : null,
        add: rAdd ? { top: Math.round(rAdd.top), bottom: Math.round(rAdd.bottom) } : null,
        scroll: rS ? { top: Math.round(rS.top), bottom: Math.round(rS.bottom) } : null,
      };
    });
    check(provInfo.h1.length > 0 && !/What should we work on/i.test(provInfo.h1), 'UI-B08 Settings home has real modal <h1> (not #/code heading)', provInfo);
    check(
      !!provInfo.agents && !!provInfo.add && provInfo.agents.bottom <= provInfo.add.top + 1 && (!provInfo.scroll || provInfo.agents.bottom <= provInfo.scroll.bottom + 1),
      'UI-B08 Coding agents row is NOT clipped under Add provider',
      provInfo,
    );
    await dPage.screenshot({ path: path.join(OUT, 'desktop-settings-providers.png') });

    const subRoutes = [
      ['#/settings/models', 'desktop-settings-models.png', (s) => s.hash.includes('#/settings/engine#models') && s.h1 !== provInfo.h1],
      ['#/settings/ai', 'desktop-settings-ai.png', (s) => s.hash.includes('#/settings/engine#ai') && s.hasAiTab],
      ['#/settings/schedules', 'desktop-settings-schedules.png', (s) => (s.hash === '#/settings/agent' || s.hash === '#/settings/environments') && s.h1 !== provInfo.h1],
      ['#/settings/notices', 'desktop-settings-notices.png', (s) => s.hash === '#/settings/about' && s.hasNotices && s.h1 !== provInfo.h1],
    ];
    for (const [route, shot, okFn] of subRoutes) {
      await dPage.evaluate((r) => { window.location.hash = r; }, route);
      await dPage.waitForSelector('[data-settings-modal] h1', { timeout: 12000 });
      await dPage.waitForFunction((r) => {
        const h = location.hash;
        if (r === '#/settings/models') return h.includes('#/settings/engine#models');
        if (r === '#/settings/ai') return h.includes('#/settings/engine#ai') && !!document.querySelector('[data-engine-ai-tab]');
        if (r === '#/settings/schedules') return h === '#/settings/agent' || h === '#/settings/environments';
        if (r === '#/settings/notices') return h === '#/settings/about' && !!document.querySelector('[data-notices]');
        return true;
      }, route, { timeout: 10000 }).catch(() => {});
      await dPage.waitForTimeout(400);
      const info = await dPage.evaluate(() => ({
        hash: location.hash,
        h1: document.querySelector('[data-settings-modal] h1')?.textContent?.trim() || '',
        hasAiTab: !!document.querySelector('[data-engine-ai-tab]'),
        hasNotices: !!document.querySelector('[data-notices]'),
      }));
      check(info.h1.length > 0 && !/What should we work on/i.test(info.h1) && okFn(info), `UI-B08 route ${route} opens real section`, info);
      await dPage.screenshot({ path: path.join(OUT, shot) });
    }
    await dCtx.close();

    // ── Phone 390×844 ─────────────────────────────────────────────────────────
    const pCtx = await browser.newContext({ viewport: { width: 390, height: 844 }, ignoreHTTPSErrors: true, isMobile: true, hasTouch: true });
    if (!(await pCtx.request.post(`${stub.base}/api/auth/login/password`, { data: { username: 'qa-v2', password: 'qa-v2-password' } })).ok()) {
      throw new Error('phone login failed');
    }
    const pPage = await pCtx.newPage();
    pPage.on('pageerror', (err) => console.log('PAGEERROR(phone):', String(err)));
    await unlockWithPasskey(pCtx, pPage, stub.base);
    const menuBtn = pPage.locator('[data-menu-button], header button[aria-label*="menu" i], header button[aria-label*="Menu" i]').first();
    await menuBtn.click({ timeout: 8000 });
    await pPage.waitForSelector('.nx-menu[data-open="true"] .nx-side-live-dot', { timeout: 10000 });
    await pPage.waitForTimeout(400);
    const pDot = await pPage.evaluate(() => {
      const el = document.querySelector('.nx-menu[data-open="true"] .nx-side-live-dot');
      if (!el) return null;
      const r = el.getBoundingClientRect();
      return { w: Math.round(r.width * 10) / 10, h: Math.round(r.height * 10) / 10, bg: getComputedStyle(el).backgroundColor };
    });
    check(!!pDot && pDot.w > 0 && pDot.w <= 12 && pDot.h > 0 && pDot.h <= 12 && Math.abs(pDot.w - pDot.h) <= 1, 'UI-B13 phone HerMenu Her screen live dot is compact circle (<= 12px)', pDot);
    await pPage.screenshot({ path: path.join(OUT, 'phone-her-menu-dot.png') });
    await pCtx.close();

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
