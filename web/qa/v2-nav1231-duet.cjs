#!/usr/bin/env node
'use strict';
// Real shell against the synthetic QA server. No production account or content.
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const { spawn } = require('node:child_process');
const { takePort } = require('./ports.cjs');

const DIST = path.resolve(process.env.QA_DIST || path.join(__dirname, '..', 'dist'));
const OUT = path.resolve(process.env.QA_SHOTS || path.join(__dirname, '..', '..', 'reports', 'ui-nav1231-duet-layout'));
const { chromium } = require(process.env.PLAYWRIGHT_MODULE || 'playwright-core');
function startStub(envExtra = {}) {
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
      QA_FRAMING: '1',
      ...envExtra,
    },
    stdio: 'ignore',
  });
  return { port, base, child };
}

async function waitUp(base) {
  for (let i = 0; i < 100; i += 1) {
    try { if ((await fetch(`${base}/api/ready`)).status < 500) return; } catch { /* wait */ }
    await new Promise((r) => setTimeout(r, 100));
  }
  throw new Error('stub did not start');
}

async function unlockWithPasskey(ctx, page, base) {
  const { key } = await (await fetch(`${base}/api/qa-novie-tab`, {
    method: 'POST',
    headers: { 'content-type': 'application/json' },
    body: '{}',
  })).json();
  const cdp = await ctx.newCDPSession(page);
  await cdp.send('WebAuthn.enable');
  const { authenticatorId } = await cdp.send('WebAuthn.addVirtualAuthenticator', {
    options: { protocol: 'ctap2', transport: 'internal', hasResidentKey: true, hasUserVerification: true, isUserVerified: true, automaticPresenceSimulation: true },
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
  await page.reload({ waitUntil: 'domcontentloaded' });
  await page.waitForTimeout(800);
  const lock = page.locator('[data-novie-unlock]');
  if ((await lock.count()) && (await lock.last().isEnabled().catch(() => false))) {
    await lock.last().click({ timeout: 5000 }).catch(() => {});
  }
  await page.locator('[data-novie-tab="open"]').first().waitFor({ timeout: 15000 });
  await page.waitForTimeout(500);
}

const day = ['diary', 'classic', 'novie', 'code', 'settings'];
const own = ['agent', 'tasks', 'back', 'made', 'screen'];
const sizes = [[1440, 900], [390, 844], [320, 568], [1280, 720], [568, 320], [820, 1180]];
let checks = 0;
function equal(seen, want, label) {
  assert.deepEqual(seen, want, label + ': ' + JSON.stringify(seen));
  console.log('PASS', label);
  checks++;
}

async function measure(page, label, anchor, light) {
  const data = await page.evaluate((selector) => {
    const root = document.documentElement;
    const panel = document.querySelector(selector);
    const control = panel.querySelector('[data-side-mode], [aria-current], button');
    const box = panel.getBoundingClientRect();
    const css = getComputedStyle(control);
    const g = document.createElement('canvas').getContext('2d');
    const paint = (color) => {
      g.fillStyle = color;
      g.fillRect(0, 0, 1, 1);
      const rgb = [...g.getImageData(0, 0, 1, 1).data].slice(0, 3);
      const [r, green, b] = rgb.map((c) => c / 255).map((c) => c <= 0.04045 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4);
      return 0.2126 * r + 0.7152 * green + 0.0722 * b;
    };
    const base = paint(getComputedStyle(root).getPropertyValue('--bg').trim());
    paint(getComputedStyle(panel).backgroundColor);
    if (control.matches('.nx-place[aria-current]')) paint(getComputedStyle(panel, '::before').backgroundColor);
    const background = paint(css.backgroundColor);
    const text = paint(css.color);
    const overflow = Math.max(0, ...[root, panel, ...document.querySelectorAll('main, [data-make-owner], .nx-scroll')].map((e) => e.scrollWidth - e.clientWidth));
    const glow = [...document.querySelectorAll('.nx-place, .nx-place em, [data-side-mode], [data-make-owner] h2, [data-make-shelf]')].filter((e) => {
      const s = getComputedStyle(e);
      return s.textShadow !== 'none' || s.boxShadow !== 'none' || s.filter.includes('drop-shadow');
    }).map((e) => e.className);
    return { overflow, glow, base, contrast: (Math.max(text, background) + .05) / (Math.min(text, background) + .05),
      box: [box.x, box.y, box.width, box.height], lang: root.lang };
  }, anchor);
  equal(data.overflow, 0, label + ' horizontal overflow');
  equal(data.contrast >= 7, true, label + ' text contrast ' + data.contrast.toFixed(2));
  if (light) equal(data.glow, [], label + ' Paper glow');
  else equal(data.base, 0, label + ' true black');
  return data.box;
}

async function run(browser, width, height) {
  const { base, child } = startStub({ QA_ENGINE_VIEW: '1' });
  const phone = width < 768;
  const ctx = await browser.newContext({ viewport: { width, height }, hasTouch: true, deviceScaleFactor: 2,
    locale: width === 320 ? 'de-DE' : 'en-GB', colorScheme: 'dark', reducedMotion: 'reduce' });
  const errors = [];
  try {
    await waitUp(base);
    await ctx.request.post(base + '/api/auth/login/password', { data: { username: 'qa-v2', password: 'qa-v2-password' } });
    let channels = [];
    const privateRequests = [];
    const page = await ctx.newPage();
    page.setDefaultTimeout(10000);
    page.on('pageerror', (e) => errors.push(e.message));
    page.on('request', (req) => {
      if (/\/api\/(channels|diary|novie-tab\/made|engine\/brain-mode)/.test(req.url())) privateRequests.push(new URL(req.url()).pathname);
    });
    await ctx.route(/\/api\/channels(?:\?|$)/, (r) => r.fulfill({ json: { channels } }));
    await ctx.route(/\/api\/agents\/outputs/, (r) => r.fulfill({ json: { outputs: [] } }));
    await ctx.route(/\/api\/novie-tab\/made-all/, (r) => r.fulfill({ json: { list: [], complete: true, older: null } }));
    await ctx.route('**/api/engine/brain-mode', (r) => r.fulfill({ json: { running: 'split', state: 'ready', model: { id: 'test' } } }));
    await ctx.route('**/api/engine/devices', (r) => r.fulfill({ json: { machines: [], measuredAt: new Date().toISOString(),
      activity: [{ model: 'test', slots: [{ id: 0, contextUsed: 3, contextSize: 4 }, { id: 1, contextUsed: 1, contextSize: 4 }] }] } }));
    await page.goto(base + '/next#/agents');
    await page.locator('[data-novie-unlock]').last().waitFor();
    await page.waitForTimeout(300);
    equal(privateRequests, [], width + ' locked private reads');
    equal(await page.locator('[data-channel-groups], [data-context-mode], [data-make-owner], [data-next-menu-foot]').count(), 0, width + ' locked private rows');
    await unlockWithPasskey(ctx, page, base);
    if (width === 320) await page.evaluate(() => { document.documentElement.style.fontSize = '200%'; });
    const anchor = phone ? '[data-next-bar=""]' : '[data-next-side]';
    const bar = page.locator(anchor);
    const pick = async (id) => bar.locator('[data-next-place="' + id + '"]').click();
    const ids = () => bar.locator('[data-next-place]').evaluateAll((els) => els.map((e) => e.dataset.nextPlace));
    const route = async (hash) => {
      await page.evaluate((h) => { location.hash = h; }, hash);
      await page.waitForURL('**/next' + hash);
      await page.waitForTimeout(400);
    };
    for (const light of [false, true]) {
      await route('#/chat');
      await page.evaluate((paper) => {
        const root = document.documentElement;
        root.dataset.theme = paper ? 'light' : 'dark';
        root.dataset.preset = paper ? 'matcha' : 'burgundy';
        root.toggleAttribute('data-oled', !paper);
      }, light);
      const label = width + '-' + (light ? 'paper' : 'black');
      const shot = async (name) => {
        await page.waitForTimeout(400);
        await page.screenshot({ path: path.join(OUT, label + '-' + name + '.png') });
      };
      await shot('chat');
      const before = await measure(page, label + ' Chat', anchor, light);
      if (phone) {
        equal(await ids(), day, label + ' everyday order');
        await pick('novie');
      } else {
        equal(await ids(), [], label + ' closed chooser');
        await bar.locator('[data-side-mode="chat"]').click();
        await page.locator('[role=menu] [data-next-place="agent"]').click();
      }
      await page.locator('[data-novie-tab="open"]').first().waitFor();
      await shot('agents');
      equal(await measure(page, label + ' Novie', anchor, light), before, label + ' zero navigation shift');
      if (phone) {
        equal(await ids(), own, label + ' Novie order');
        equal(await bar.locator('button:nth-child(3).nx-back svg').count(), 1, label + ' centered arrow');
        if (width === 390) {
          equal(await bar.locator('button').evaluateAll((els) => els.map((e) => e.getAttribute('aria-label') || e.querySelector('.nx-face > span:not(.sr-only)')?.textContent)),
            ['Main thread', 'Tasks', 'Back', 'Make', 'Her computer'], label + ' Novie labels');
        }
        await pick('tasks');
        await page.waitForURL('**/next#/agents/our-tasks');
        await pick('made');
      } else {
        equal(await bar.locator('[data-side-mode]').count(), 1, label + ' only one visible mode');
        equal(await bar.locator('[data-channel-groups], [data-next-line^="channel:"]').count(), 0, label + ' no seeded channels');
        await bar.locator('[data-context-mode="split"]').waitFor();
        equal(await bar.locator('[role=meter]').evaluateAll((els) => els.map((e) => e.getAttribute('aria-valuenow'))), ['75', '25'], label + ' measured split slots');
        await bar.locator('[data-next-line="made"]').click();
      }
      await page.locator('[data-make-owner="his"] [data-make-empty]').waitFor();
      await page.locator('[data-make-owner="hers"] [data-next-made-nothing]').waitFor();
      equal(await page.locator('[data-make-owner="hers"] [data-make-shelf]').count(), 1, label + ' her shelf inside Hers');
      equal(await page.locator('[data-next-made-output], [data-make-owner] :is(article,li), [data-make-owner="his"] [data-make-shelf]').count(), 0, label + ' no seeded outputs or shelf items');
      await shot('made');
      equal(await measure(page, label + ' Make', anchor, light), before, label + ' zero Make shift');
      if (phone) {
        await pick('back');
        await page.waitForURL('**/next#/chat');
        await page.waitForTimeout(350);
        equal(await ids(), day, label + ' Back restores Chat');
      } else {
        await bar.locator('[data-next-line="settings"]').click();
        await page.locator('[data-settings-modal]').waitFor();
        await shot('settings');
        await page.keyboard.press('Escape');
      }
    }
    if (width === 1440) {
      channels = ['backend-api', 'daily-diary'].map((name, i) => ({ name, id: 'c' + i, createdAt: 1, projectId: 'p' + i, memoryNamespace: 'chan:self:' + i, personaPrompt: '', workerLane: 'lane_' + i }));
      await page.goto(base + '/next#/agents/more/channels');
      await page.reload();
      await page.locator('[data-next-channel-row="backend-api"]').waitFor();
      equal(await page.locator('[data-next-channel-row], [data-next-line^="channel:"]').count(), 2, 'one real channel in both lists');
      equal((await page.locator('body').innerText()).includes('daily-diary'), false, 'zero Diary leaks');
    }
    equal(errors, [], width + ' browser errors');
  } finally {
    await ctx.close();
    child.kill();
  }
}

(async () => {
  fs.mkdirSync(OUT, { recursive: true });
  const browser = await chromium.launch(process.env.QA_CHROME_PATH ? { executablePath: process.env.QA_CHROME_PATH } : {});
  try {
    for (const [w, h] of sizes) await run(browser, w, h);
    console.log('PASS NAV-1231', checks, 'checks');
  } finally { await browser.close(); }
})().catch((err) => { console.error(err); process.exitCode = 1; });
