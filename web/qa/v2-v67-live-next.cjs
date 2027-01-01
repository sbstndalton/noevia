#!/usr/bin/env node
'use strict';
// Synthetic QA harness for v66 + v67 live on /next. Zero production accounts or data.
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const { spawn } = require('node:child_process');
const { takePort } = require('./ports.cjs');

const DIST = path.resolve(process.env.QA_DIST || path.join(__dirname, '..', 'dist'));
const OUT = path.resolve(process.env.QA_SHOTS || path.join(__dirname, 'tmp-v67-shots'));
const { chromium } = require(process.env.PLAYWRIGHT_MODULE || 'playwright-core');

function startStub() {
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
      QA_ENGINE_VIEW: '1',
    },
    stdio: 'ignore',
  });
  return { base, child };
}

async function waitUp(base) {
  for (let i = 0; i < 100; i += 1) {
    try { if ((await fetch(`${base}/api/ready`)).status < 500) return; } catch { /* retry */ }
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
  await page.waitForTimeout(700);
  const lock = page.locator('[data-novie-unlock]');
  if ((await lock.count()) && (await lock.last().isEnabled().catch(() => false))) {
    await lock.last().click({ timeout: 5000 }).catch(() => {});
  }
  await page.locator('[data-novie-tab="open"]').first().waitFor({ timeout: 15000 });
  await page.waitForTimeout(400);
}

const now = Date.now();
const SYNTH_CHANNELS = [
  { id: 'c1', name: 'backend-api', createdAt: now - 86400000, projectId: 'proj-qa1', memoryNamespace: 'chan:self:1', personaPrompt: '', workerLane: 'lane_1' },
  { id: 'c2', name: 'daily-diary', createdAt: now - 86400000, projectId: 'proj-qa2', memoryNamespace: 'chan:self:2', personaPrompt: '', workerLane: 'lane_2' },
];
const SYNTH_RUNS = [
  {
    id: 'run-need-1', channel: 'backend-api', title: 'Approve database migration check', state: 'needs-input',
    archived: false, createdAt: now - 90000, updatedAt: now - 10000,
    codeTask: { id: 'qa-t1', projectId: 'proj-qa1', channel: 'backend-api', status: 'waiting_approval', stage: 'edit', agent: 'codex', model: 'synth', branch: 'feat/mig', approvalDetail: 'Confirm dry-run migration' },
  },
  {
    id: 'run-queue-1', channel: 'backend-api', title: 'Queued lint verification pass', state: 'queued',
    archived: false, createdAt: now - 60000, updatedAt: now - 5000,
  },
  {
    id: 'run-work-1', channel: 'backend-api', title: 'Update sidebar active width token', state: 'running',
    archived: false, createdAt: now - 120000, updatedAt: now - 2000,
    steps: [
      { id: 's1', label: 'Read layout css', state: 'done' },
      { id: 's2', label: 'Measure rail width', state: 'running' },
      { id: 's3', label: 'Verify contrast', state: 'pending' },
    ],
    codeTask: { id: 'qa-t2', projectId: 'proj-qa1', channel: 'backend-api', status: 'running', stage: 'test', agent: 'codex', model: 'synth', branch: 'feat/rail' },
  },
  {
    id: 'run-done-1', channel: 'backend-api', title: 'Finished release notes draft', state: 'done',
    archived: false, createdAt: now - 300000, updatedAt: now - 100000, resultSummary: 'Draft ready for review',
  },
  {
    id: 'run-diary-leak', channel: 'daily-diary', title: 'MUST NEVER APPEAR DIARY', state: 'running',
    archived: false, createdAt: now - 30000, updatedAt: now - 1000,
  },
];
const SYNTH_FEED = [
  {
    id: 'feed-ap-1', kind: 'approval', runId: 'run-need-1', channel: 'backend-api', title: 'Approve dry-run',
    action: 'run migration dry-run', detail: 'Synthetic QA approval only', createdAt: now - 9000,
    approval: { id: 'ap-qa-1', state: 'open' },
  },
];
const runDetail = (r) => ({
  ...r,
  goal: r.title,
  model: 'synth',
  steerable: r.state === 'running' || r.state === 'queued',
  steps: r.steps || [],
  steers: [],
  outputs: [],
  attachments: [],
});

async function installRoutes(ctx, state) {
  await ctx.route(/\/api\/channels(?:\?|$)/, (r) => r.fulfill({ json: { channels: SYNTH_CHANNELS } }));
  await ctx.route(/\/api\/agents\/runs(?:\?|$)/, (r) => r.fulfill({ json: { runs: SYNTH_RUNS } }));
  await ctx.route(/\/api\/agents\/runs\/([^/?]+)(?:\?|$)/, (r) => {
    const id = decodeURIComponent(r.request().url().split('/api/agents/runs/')[1].split('?')[0]);
    const found = SYNTH_RUNS.find((x) => x.id === id);
    if (!found) return r.fulfill({ status: 404, json: { error: 'not found' } });
    return r.fulfill({ json: runDetail(found) });
  });
  await ctx.route(/\/api\/agents\/feed(?:\?|$)/, (r) => r.fulfill({ json: { items: SYNTH_FEED } }));
  await ctx.route(/\/api\/agents\/outputs/, (r) => r.fulfill({ json: { outputs: [] } }));
  await ctx.route(/\/api\/novie-tab\/made-all/, (r) => r.fulfill({ json: { list: [], complete: true, older: null } }));
  await ctx.route('**/api/engine/brain-mode', (r) => r.fulfill({ json: { running: 'split', state: 'ready', model: { id: 'test' } } }));
  await ctx.route('**/api/engine/devices', (r) => r.fulfill({ json: { machines: [], measuredAt: new Date().toISOString(), activity: [] } }));
  ctx.on('request', (req) => {
    if (state.trackLocked && /\/api\/(channels|diary|novie-tab\/made|engine\/brain-mode)/.test(req.url())) {
      state.privateRequests.push(new URL(req.url()).pathname);
    }
  });
}

let checks = 0;
function ok(actual, expected, label) {
  assert.deepEqual(actual, expected, label + ' got=' + JSON.stringify(actual));
  console.log('PASS', label);
  checks += 1;
}

async function checkStyle(page, label, light) {
  const m = await page.evaluate((sel) => {
    const root = document.documentElement;
    const targets = [...document.querySelectorAll(sel)];
    const g = document.createElement('canvas').getContext('2d');
    const lum = (c) => {
      g.fillStyle = c; g.fillRect(0, 0, 1, 1);
      const [r, gr, b] = [...g.getImageData(0, 0, 1, 1).data].slice(0, 3).map((v) => v / 255).map((v) => v <= 0.04045 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4);
      return 0.2126 * r + 0.7152 * gr + 0.0722 * b;
    };
    const bgLum = lum(getComputedStyle(root).getPropertyValue('--bg').trim());
    const fgLum = lum(getComputedStyle(root).getPropertyValue('--text').trim());
    const contrast = (Math.max(fgLum, bgLum) + 0.05) / (Math.min(fgLum, bgLum) + 0.05);
    const overflow = root.scrollWidth - root.clientWidth;
    const glow = targets.filter((el) => {
      const s = getComputedStyle(el);
      return s.textShadow !== 'none' || s.boxShadow !== 'none' || s.filter.includes('drop-shadow');
    }).map((el) => el.className);
    return { bgLum, contrast, overflow, glow };
  }, '.vrail-btn, .nx-tcard, .nx-place');
  ok(m.overflow <= 0, true, label + ' no horizontal overflow');
  ok(m.contrast >= 7, true, label + ' primary contrast ' + m.contrast.toFixed(2));
  if (light) ok(m.glow, [], label + ' zero Paper glow');
  else ok(m.bgLum, 0, label + ' true black base');
}

async function runDesktop(browser, base) {
  const ctx = await browser.newContext({ viewport: { width: 1440, height: 900 }, deviceScaleFactor: 2, colorScheme: 'dark', reducedMotion: 'reduce' });
  const errors = [];
  const state = { trackLocked: true, privateRequests: [] };
  try {
    await ctx.request.post(base + '/api/auth/login/password', { data: { username: 'qa-v2', password: 'qa-v2-password' } });
    await installRoutes(ctx, state);
    const page = await ctx.newPage();
    page.setDefaultTimeout(10000);
    page.on('pageerror', (e) => errors.push(e.message));

    // Locked Novie wall.
    await page.goto(base + '/next#/agents');
    await page.locator('[data-novie-unlock]').last().waitFor();
    await page.waitForTimeout(300);
    ok(state.privateRequests, [], 'desktop locked zero private reads');
    ok(await page.locator('[data-channel-groups], [data-task-group]').count(), 0, 'desktop locked zero private rows');
    state.trackLocked = false;
    await unlockWithPasskey(ctx, page, base);

    // Everyday 72px vertical rail + no Settings clip + no second icon row.
    await page.evaluate(() => { location.hash = '#/chat'; });
    await page.waitForURL('**/next#/chat');
    await page.evaluate(() => {
      document.documentElement.dataset.theme = 'dark';
      document.documentElement.dataset.preset = 'burgundy';
      document.documentElement.toggleAttribute('data-oled', true);
    });
    await page.waitForTimeout(350);
    const rail = await page.evaluate(() => {
      const aside = document.querySelector('[data-next-side]');
      const vr = aside.querySelector('.vrail');
      const setBtn = vr.querySelector('[data-next-place="settings"]');
      const vrBox = vr.getBoundingClientRect();
      const setBox = setBtn.getBoundingClientRect();
      const activeW = getComputedStyle(document.documentElement).getPropertyValue('--nx-side-active-w').trim();
      const secondIconRow = aside.querySelectorAll('.vlist [data-next-place]').length;
      return { vrW: Math.round(vrBox.width), clipped: setBox.right - vrBox.right, activeW, secondIconRow, sideW: Math.round(aside.getBoundingClientRect().width) };
    });
    ok(rail.vrW, 72, 'desktop Everyday vrail is 72px');
    ok(rail.clipped <= 1, true, 'desktop Settings button 0px clipped');
    ok(rail.secondIconRow, 0, 'desktop vlist has 0 second icon row');
    await page.screenshot({ path: path.join(OUT, 'desktop-1440-dark-everyday.png') });
    await checkStyle(page, 'desktop dark everyday', false);

    // Inside Novie + unified #side + diary wall + fold/expand vlist.
    await page.locator('.vrail [data-next-place="novie"]').click();
    await page.locator('[data-novie-tab="open"]').first().waitFor();
    await page.waitForTimeout(350);
    const insideIds = await page.locator('.vrail [data-next-place]').evaluateAll((els) => els.map((e) => e.dataset.nextPlace));
    ok(insideIds, ['back', 'agent', 'tasks', 'made', 'screen'], 'desktop Inside Novie vrail order');
    ok((await page.locator('body').innerText()).includes('daily-diary'), false, 'desktop zero daily-diary leak');
    await page.locator('[data-side-fold]').click();
    await page.waitForTimeout(250);
    ok(await page.locator('.vlist').count(), 0, 'desktop fold collapses only vlist');
    ok(await page.locator('.vrail').count(), 1, 'desktop vrail remains visible when folded');
    ok(Math.round((await page.locator('[data-next-side]').boundingBox()).width), 72, 'desktop folded side shrinks to 72px');
    await page.screenshot({ path: path.join(OUT, 'desktop-1440-dark-folded.png') });
    await page.locator('[data-side-fold]').click();
    await page.waitForTimeout(250);
    ok(await page.locator('.vlist').count(), 1, 'desktop expand restores vlist');

    // Tasks 3-group cards + queued in Working + 0 tool badges + zero Diary run leak.
    await page.locator('.vrail [data-next-place="tasks"]').click();
    await page.waitForURL('**/next#/agents/our-tasks');
    await page.locator('[data-task-group="working"]').waitFor();
    await page.waitForTimeout(400);
    const groupIds = await page.locator('[data-task-group]').evaluateAll((els) => els.map((e) => e.dataset.taskGroup));
    ok(groupIds, ['needs_you', 'working', 'done'], 'desktop Tasks has exact 3 groups');
    ok(await page.locator('[data-task-group="working"] [data-task="run:run-queue-1"]').count(), 1, 'desktop queued run stays inside Working');
    ok(await page.locator('[data-task="run:run-diary-leak"]').count(), 0, 'desktop diary run never leaks');
    ok(await page.locator('.nx-tcard :is(.diff-summary, .tool-badge, [data-tool-call], [data-harness-badge])').count(), 0, 'desktop 0 tool/diff badges on cards');
    await page.screenshot({ path: path.join(OUT, 'desktop-1440-dark-tasks.png') });
    await checkStyle(page, 'desktop dark tasks', false);

    // Focused Task page -> Watch in Code -> Back to task.
    await page.locator('[data-task="run:run-work-1"]').click();
    await page.waitForURL('**/next#/agents/our-tasks/run%3Arun-work-1');
    await page.locator('.nx-tp-code-bar a').waitFor();
    await page.waitForTimeout(300);
    ok(await page.locator('.nx-tp-code-bar a').getAttribute('href'), '#/agents/more/code/run-work-1', 'desktop Watch in Code href');
    await page.screenshot({ path: path.join(OUT, 'desktop-1440-dark-runpage.png') });
    await page.locator('.nx-tp-code-bar a').click();
    await page.waitForURL('**/next#/agents/more/code/run-work-1');
    await page.locator('[data-back-to-task]').waitFor();
    await page.locator('[data-back-to-task]').click();
    await page.waitForURL('**/next#/agents/our-tasks/run%3Arun-work-1');
    ok(true, true, 'desktop Back to task round-trip');

    // Paper light (matcha) zero glow + >= 7:1 contrast.
    await page.evaluate(() => {
      document.documentElement.dataset.theme = 'light';
      document.documentElement.dataset.preset = 'matcha';
      document.documentElement.toggleAttribute('data-oled', false);
      location.hash = '#/agents/our-tasks';
    });
    await page.waitForURL('**/next#/agents/our-tasks');
    await page.waitForTimeout(400);
    await checkStyle(page, 'desktop paper light tasks', true);
    await page.screenshot({ path: path.join(OUT, 'desktop-1440-paper-tasks.png') });

    ok(errors, [], 'desktop zero pageerror');
  } finally { await ctx.close(); }
}

async function runPhone(browser, base) {
  const ctx = await browser.newContext({ viewport: { width: 390, height: 844 }, hasTouch: true, deviceScaleFactor: 2, colorScheme: 'dark', reducedMotion: 'reduce' });
  const errors = [];
  const state = { trackLocked: false, privateRequests: [] };
  try {
    await ctx.request.post(base + '/api/auth/login/password', { data: { username: 'qa-v2', password: 'qa-v2-password' } });
    await installRoutes(ctx, state);
    const page = await ctx.newPage();
    page.setDefaultTimeout(10000);
    page.on('pageerror', (e) => errors.push(e.message));

    await page.goto(base + '/next#/agents');
    await page.locator('[data-novie-unlock]').last().waitFor();
    await unlockWithPasskey(ctx, page, base);

    await page.evaluate(() => {
      document.documentElement.dataset.theme = 'dark';
      document.documentElement.dataset.preset = 'burgundy';
      document.documentElement.toggleAttribute('data-oled', true);
      location.hash = '#/chat';
    });
    await page.waitForURL('**/next#/chat');
    await page.waitForTimeout(350);
    const bar = page.locator('[data-next-bar=""]');
    ok(await bar.locator('[data-next-place]').evaluateAll((els) => els.map((e) => e.dataset.nextPlace)),
      ['diary', 'classic', 'novie', 'code', 'settings'], 'phone Everyday 5-item bar');
    await bar.locator('[data-next-place="novie"]').click();
    await page.locator('[data-novie-tab="open"]').first().waitFor();
    await page.waitForTimeout(350);
    ok(await bar.locator('[data-next-place]').evaluateAll((els) => els.map((e) => e.dataset.nextPlace)),
      ['agent', 'tasks', 'back', 'made', 'screen'], 'phone Inside Novie 5-item bar');
    await bar.locator('[data-next-place="tasks"]').click();
    await page.waitForURL('**/next#/agents/our-tasks');
    await page.locator('[data-task-group="working"]').waitFor();
    await page.waitForTimeout(350);
    ok(await page.locator('[data-task-group]').evaluateAll((els) => els.map((e) => e.dataset.taskGroup)),
      ['needs_you', 'working', 'done'], 'phone Tasks 3 groups');
    await checkStyle(page, 'phone dark tasks', false);
    await page.screenshot({ path: path.join(OUT, 'phone-390-dark-tasks.png') });

    await page.locator('[data-task="run:run-work-1"]').click();
    await page.waitForURL('**/next#/agents/our-tasks/run%3Arun-work-1');
    await page.locator('.nx-tp-code-bar a').waitFor();
    await page.waitForTimeout(300);
    await page.screenshot({ path: path.join(OUT, 'phone-390-dark-runpage.png') });

    ok(errors, [], 'phone zero pageerror');
  } finally { await ctx.close(); }
}

(async () => {
  fs.mkdirSync(OUT, { recursive: true });
  const { base, child } = startStub();
  const browser = await chromium.launch(process.env.QA_CHROME_PATH ? { executablePath: process.env.QA_CHROME_PATH } : {});
  try {
    await waitUp(base);
    await runDesktop(browser, base);
    await runPhone(browser, base);
    console.log('PASS: v2-v67-live-next', checks, 'checks');
  } finally {
    await browser.close();
    child.kill();
  }
})().catch((err) => { console.error(err); process.exitCode = 1; });
