#!/usr/bin/env node
// ONE-APP Step 5: Single-session 5-place cross-navigation E2E suite (Chromium + WebKit)
// with ALL 4 unified bridge modes enabled (QA_T3_TASKS_BRIDGE=1 -> code, chat, settings, tasks)
// plus OFF-default verification (0 iframes across all 5 places).
'use strict';
const crypto = require('node:crypto');
const fs = require('node:fs');
const http = require('node:http');
const path = require('node:path');
const { spawn } = require('node:child_process');
const { takePort } = require('./ports.cjs');

const DIST = path.resolve(process.env.QA_DIST || path.join(__dirname, '..', 'dist'));
const SHOTS = process.env.QA_SHOTS ? path.resolve(process.env.QA_SHOTS) : '';
const pw = require(process.env.PLAYWRIGHT_MODULE || 'playwright-core');

const FRAME_ANY = '[data-t3-code-frame], [data-t3-chat-frame], [data-t3-settings-frame], [data-t3-tasks-frame]';

let passed = 0;
let failed = 0;
const engineCounts = {};

function makeCheck(engine) {
  if (!engineCounts[engine]) engineCounts[engine] = { passed: 0, failed: 0 };
  return (ok, what, seen) => {
    if (ok) {
      passed += 1;
      engineCounts[engine].passed += 1;
    } else {
      failed += 1;
      engineCounts[engine].failed += 1;
    }
    console.log(`${ok ? 'PASS' : 'FAIL'}: [${engine}] ${what}${ok || seen === undefined ? '' : ` ${JSON.stringify(seen)}`}`);
    return ok;
  };
}

const wait = (ms) => new Promise((r) => setTimeout(r, ms));

async function startStub(extraEnv = {}) {
  const port = takePort();
  const base = `http://localhost:${port}`;
  const child = spawn(process.execPath, [path.join(__dirname, 'v2-stub-server.cjs'), String(port)], {
    env: {
      ...process.env,
      QA_DIST: DIST,
      AGENTS_BACKEND: '1',
      QA_AGENT_STATES: '1',
      QA_NOVIE_TAB: '1',
      QA_NOVIE_SCREEN: 'live',
      QA_WORKSPACES: 'novies-place',
      QA_NEXT: '1',
      QA_TRY_NEW: '1',
      QA_CODE: '1',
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
      ...extraEnv,
    },
    stdio: 'ignore',
  });
  for (let i = 0; i < 120; i += 1) {
    try {
      if ((await fetch(`${base}/api/ready`)).status < 500) break;
    } catch {
      // Waiting for stub startup.
    }
    await wait(100);
  }
  return { base, child };
}

function makeV67Fixtures() {
  const now = Date.now();
  const channels = [
    { id: 'c1', name: 'backend-api', createdAt: now - 86400000, projectId: 'proj-qa1', memoryNamespace: 'chan:self:1', personaPrompt: '', workerLane: 'lane_1' },
    { id: 'c2', name: 'daily-diary', createdAt: now - 86400000, projectId: 'proj-qa2', memoryNamespace: 'chan:self:2', personaPrompt: '', workerLane: 'lane_2' },
  ];
  const runs = [
    {
      id: 'run-need-1', channel: 'backend-api', title: 'Approve database migration check', state: 'needs-input',
      archived: false, createdAt: now - 90000, updatedAt: now - 10000,
      codeTask: { id: 'qa-t1', projectId: 'proj-qa1', channel: 'backend-api', status: 'waiting_approval', stage: 'edit', agent: 'codex', model: 'synth', branch: 'feat/mig', approvalDetail: 'Confirm dry-run migration' },
    },
    {
      id: 'run-work-1', channel: 'backend-api', title: 'Update sidebar active width token', state: 'running',
      archived: false, createdAt: now - 120000, updatedAt: now - 2000,
      steps: [
        { id: 's1', label: 'Read layout css', state: 'done' },
        { id: 's2', label: 'Measure rail width', state: 'running' },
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
  const feed = [
    {
      id: 'feed-ap-1', kind: 'approval', runId: 'run-need-1', channel: 'backend-api', title: 'Approve dry-run',
      action: 'run migration dry-run', detail: 'Synthetic QA approval only', createdAt: now - 9000,
      approval: { id: 'ap-qa-1', state: 'open' },
    },
  ];
  return { channels, runs, feed };
}

async function installV67Routes(ctx) {
  const { channels, runs, feed } = makeV67Fixtures();
  await ctx.route(/\/api\/channels(?:\?|$)/, (r) => r.fulfill({ json: { channels } }));
  await ctx.route(/\/api\/agents\/runs(?:\?|$)/, (r) => r.fulfill({ json: { runs } }));
  await ctx.route(/\/api\/agents\/runs\/([^/?]+)(?:\?|$)/, (r) => {
    const id = decodeURIComponent(r.request().url().split('/api/agents/runs/')[1].split('?')[0]);
    const found = runs.find((x) => x.id === id);
    if (!found) return r.fulfill({ status: 404, json: { error: 'not found' } });
    return r.fulfill({ json: { ...found, goal: found.title, model: 'synth', steerable: false, steps: found.steps || [], steers: [], outputs: [], attachments: [] } });
  });
  await ctx.route(/\/api\/agents\/feed(?:\?|$)/, (r) => r.fulfill({ json: { items: feed } }));
  await ctx.route(/\/api\/agents\/outputs/, (r) => r.fulfill({ json: { outputs: [] } }));
  await ctx.route(/\/api\/novie-tab\/made-all/, (r) => r.fulfill({ json: { list: [], complete: true, older: null } }));
  await ctx.route('**/api/engine/brain-mode', (r) => r.fulfill({ json: { running: 'split', state: 'ready', model: { id: 'test' } } }));
  await ctx.route('**/api/engine/devices', (r) => r.fulfill({ json: { machines: [], measuredAt: new Date().toISOString(), activity: [] } }));
}

async function doorApi(base) {
  const res = await fetch(`${base}/api/qa-novie-tab`, {
    method: 'POST',
    headers: { 'content-type': 'application/json' },
    body: '{}',
  });
  if (!res.ok) throw new Error(`qa-novie-tab failed: ${res.status}`);
  return res.json();
}

async function unlockWithPasskey(ctx, page, base) {
  const { key } = await doorApi(base);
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
  const lock = page.locator('[data-novie-unlock]');
  const open = page.locator('[data-novie-tab="open"]');
  const deadline = Date.now() + 15000;
  let clicked = false;
  while (Date.now() < deadline) {
    if (await open.first().isVisible().catch(() => false)) return;
    if (!clicked && (await lock.count()) > 0 && await lock.last().isEnabled().catch(() => false)) {
      clicked = true;
      await lock.last().click({ timeout: 5000 }).catch(() => { clicked = false; });
    }
    await wait(150);
  }
  await open.first().waitFor({ timeout: 5000 });
}

// WebKit has no CDP virtual authenticator, so we sign the WebAuthn challenge using Node crypto
// against the stub door and inject the resulting HttpOnly cookie.
async function unlockWithCookie(ctx, page, base, cookieDomain = 'localhost') {
  const sha = (v) => crypto.createHash('sha256').update(v).digest();
  const { key } = await doorApi(base);
  const ask = (data) => ctx.request.post(`${base}/api/novie-tab/unlock`, { data });
  const { challenge_id, options } = await (await ask({ step: 'begin' })).json();
  const said = Buffer.from(JSON.stringify({ type: 'webauthn.get', challenge: options.challenge, origin: base, crossOrigin: false }));
  const data = Buffer.concat([sha(options.rpId), Buffer.from([5, 0, 0, 0, 0])]);
  const signature = crypto.sign('sha256', Buffer.concat([data, sha(said)]), crypto.createPrivateKey({ key: Buffer.from(key.privateKey, 'base64'), format: 'der', type: 'pkcs8' }));
  const res = await ask({ step: 'answer', challenge_id, credential: { id: key.id, rawId: key.id, type: 'public-key', response: { clientDataJSON: said.toString('base64url'), authenticatorData: data.toString('base64url'), signature: signature.toString('base64url'), userHandle: null } } });
  const setCookie = res.headersArray().find((h) => /^set-cookie$/i.test(h.name))?.value || '';
  const match = /noevia_novie_pass=([^;]+)/.exec(setCookie);
  if (!match) throw new Error(`WebKit cookie unlock missing cookie (status=${res.status()})`);
  await ctx.addCookies([{ name: 'noevia_novie_pass', value: match[1], domain: cookieDomain, path: '/api/novie-tab', httpOnly: true }]);
  await page.goto(`${base}/next#/agents`, { waitUntil: 'domcontentloaded' });
  const lock = page.locator('[data-novie-unlock]');
  const open = page.locator('[data-novie-tab="open"]');
  await open.or(lock).first().waitFor({ timeout: 15000 });
  if ((await open.count()) === 0 && (await lock.count()) > 0) {
    await lock.last().click({ timeout: 5000 }).catch(() => {});
  }
  await open.first().waitFor({ timeout: 15000 });
}

async function applyTheme(page, themeMode) {
  await page.evaluate((mode) => {
    if (mode === 'paper') {
      document.documentElement.dataset.theme = 'light';
      delete document.documentElement.dataset.preset;
    } else {
      document.documentElement.dataset.theme = 'dark';
      document.documentElement.dataset.preset = 'burgundy';
    }
  }, themeMode);
}

async function probeHygiene(page) {
  return page.evaluate(() => {
    const emptyAlerts = [...document.querySelectorAll('[role="alert"]')]
      .filter((el) => !(el.textContent || '').trim())
      .map((el) => `${el.tagName}.${el.className}`);
    const overflow = Math.round(document.documentElement.scrollWidth - window.innerWidth);
    const modal = document.querySelector('[data-settings-modal], [role="dialog"][data-state="open"]');
    const scope = modal || document;
    const h1s = [...scope.querySelectorAll('h1')]
      .filter((el) => !el.closest('[hidden]'))
      .map((el) => (el.textContent || '').trim());
    return { emptyAlerts, overflow, h1s };
  });
}

async function probeBarAndFrame(page, frameSel, barSel, actSel, hostSel) {
  return page.evaluate(({ frameSel, barSel, actSel, hostSel }) => {
    const frame = document.querySelector(frameSel);
    const bar = document.querySelector(barSel);
    const host = document.querySelector(hostSel);
    const frameRect = frame ? frame.getBoundingClientRect() : null;
    const barRect = bar ? bar.getBoundingClientRect() : null;
    const hostRect = host ? host.getBoundingClientRect() : null;
    const docScrollDiff = Math.round(document.documentElement.scrollHeight - window.innerHeight);
    const acts = [...document.querySelectorAll(actSel)].map((el) => {
      const r = el.getBoundingClientRect();
      return { text: (el.textContent || '').trim(), h: Math.round(r.height * 10) / 10, w: Math.round(r.width * 10) / 10 };
    });
    const barShadow = bar ? getComputedStyle(bar).boxShadow : 'missing';
    const hostShadow = host ? getComputedStyle(host).boxShadow : 'missing';
    const framesAll = [...document.querySelectorAll('[data-t3-code-frame], [data-t3-chat-frame], [data-t3-settings-frame], [data-t3-tasks-frame]')]
      .map((el) => el.getAttribute('src'));
    return {
      src: frame ? frame.getAttribute('src') : null,
      w: frameRect ? Math.round(frameRect.width) : 0,
      h: frameRect ? Math.round(frameRect.height) : 0,
      barH: barRect ? Math.round(barRect.height) : 0,
      hostH: hostRect ? Math.round(hostRect.height) : 0,
      docScrollDiff,
      acts,
      barShadow,
      hostShadow,
      framesAll,
    };
  }, { frameSel, barSel, actSel, hostSel });
}

async function runSingleSession(browser, engineName, profile) {
  const check = makeCheck(engineName);
  const { label, viewport, isMobile, themeMode, shotPrefix } = profile;
  const { base, child } = await startStub({ QA_T3_TASKS_BRIDGE: '1' });
  let ctx;
  const pageErrors = [];
  let t3StatusCalls = 0;
  try {
    ctx = await browser.newContext({
      viewport,
      isMobile,
      hasTouch: isMobile,
      deviceScaleFactor: isMobile ? 2 : 1,
      colorScheme: themeMode === 'paper' ? 'light' : 'dark',
      reducedMotion: 'reduce',
      locale: 'en-GB',
    });
    await ctx.request.post(`${base}/api/auth/login/password`, { data: { username: 'qa-v2', password: 'qa-v2-password' } });
    await installV67Routes(ctx);
    const page = await ctx.newPage();
    page.setDefaultTimeout(15000);
    page.on('pageerror', (e) => pageErrors.push(String(e).slice(0, 160)));
    page.on('request', (req) => {
      if (/\/api\/t3\/status(\?|$)/.test(req.url())) t3StatusCalls += 1;
    });
    if (themeMode === 'paper') {
      await page.addInitScript(() => {
        try {
          localStorage.setItem('noevia.v2.theme', JSON.stringify('light'));
          localStorage.setItem('noevia.v2.appearanceNext', JSON.stringify({ preset: 'burgundy', trueBlack: false, ambient: 'off', glass: 'off' }));
        } catch {
          // Ignore storage error.
        }
      });
    }

    const expectClean = async (stepName) => {
      const h = await probeHygiene(page);
      check(h.emptyAlerts.length === 0, `${label} ${stepName}: 0 empty [role="alert"]`, h.emptyAlerts);
      check(h.overflow <= 0, `${label} ${stepName}: 0 horizontal overflow`, h.overflow);
      return h;
    };

    // 1. Diary (#/diary) — strict zero-fetch & zero-iframe wall.
    t3StatusCalls = 0;
    await page.goto(`${base}/next#/diary`, { waitUntil: 'domcontentloaded' });
    await wait(700);
    await applyTheme(page, themeMode);
    check(t3StatusCalls === 0, `${label} diary: 0 /api/t3/status requests`, t3StatusCalls);
    check((await page.locator(FRAME_ANY).count()) === 0, `${label} diary: 0 T3 iframes`);
    await expectClean('diary');

    // 2. Chat (#/chat) — unified /t3/?embed=noevia&room=chat + toggle round-trip.
    await page.evaluate(() => { location.hash = '#/chat'; });
    const chatMounted = await page.locator('[data-t3-chat-frame]').waitFor({ timeout: 15000 }).then(() => true, () => false);
    if (!check(chatMounted, `${label} chat: mounts [data-t3-chat-frame]`, {
      url: page.url(),
      t3StatusCalls,
      pageErrors,
      ground: await page.evaluate(() => document.querySelector('[data-next-chat-ground]')?.outerHTML.slice(0, 300) || null),
      body: await page.evaluate(() => document.body.innerText.slice(0, 300)),
    })) return;
    await page.frameLocator('[data-t3-chat-frame]').locator('[data-synthetic-t3="1"]').waitFor({ timeout: 10000 });
    await applyTheme(page, themeMode);
    await wait(200);
    const chatProbe = await probeBarAndFrame(page, '[data-t3-chat-frame]', '[data-t3-chat-bar]', '.nx-t3-chat-act', '[data-t3-chat-host]');
    check(chatProbe.src === '/t3/?embed=noevia&room=chat', `${label} chat: exact iframe src`, chatProbe.src);
    check(chatProbe.framesAll.length === 1, `${label} chat: 0 leftover T3 iframes`, chatProbe.framesAll);
    check(chatProbe.acts.length >= 2 && chatProbe.acts.every((a) => a.h >= 43.5), `${label} chat: controls >= 44px`, chatProbe.acts);
    check(chatProbe.docScrollDiff <= 1 && chatProbe.h >= 200, `${label} chat: zero double scrollbar & fills viewport`, chatProbe);
    if (themeMode === 'paper') {
      check(chatProbe.barShadow === 'none' && chatProbe.hostShadow === 'none', `${label} chat: Paper-light zero glow`, { barShadow: chatProbe.barShadow, hostShadow: chatProbe.hostShadow });
    }
    await expectClean('chat-unified');
    if (SHOTS && shotPrefix && isMobile && themeMode === 'dark') {
      await page.screenshot({ path: path.join(SHOTS, `${shotPrefix}-mobile-393-unified-chat.png`) });
    }

    await page.locator('[data-next-chat-today]').click();
    await page.locator('[data-next-chat]').waitFor({ timeout: 10000 });
    check((await page.locator('[data-t3-chat-frame]').count()) === 0, `${label} chat: "Chat as today" hides iframe`);
    const useUnifiedChatBtn = page.locator('[data-t3-chat-use-unified]');
    if (check(await useUnifiedChatBtn.waitFor({ timeout: 2500 }).then(() => true, () => false), `${label} chat: "Use unified chat" button visible`)) {
      await useUnifiedChatBtn.click();
      await page.locator('[data-t3-chat-frame]').waitFor({ timeout: 10000 });
      check((await page.locator('[data-t3-chat-frame]').getAttribute('src')) === '/t3/?embed=noevia&room=chat', `${label} chat: "Use unified chat" restores iframe`);
    }

    // 3. Novie Locked (#/agents & #/agents/our-tasks) — zero /api/t3/status & zero iframes.
    t3StatusCalls = 0;
    await page.evaluate(() => { location.hash = '#/agents'; });
    await page.locator('[data-novie-unlock]').first().waitFor({ timeout: 15000 });
    await wait(500);
    await expectClean('novie-locked-agents');
    await page.evaluate(() => { location.hash = '#/agents/our-tasks'; });
    await wait(600);
    check(t3StatusCalls === 0, `${label} locked Novie (#/agents & #/agents/our-tasks): 0 /api/t3/status requests`, t3StatusCalls);
    check((await page.locator(FRAME_ANY).count()) === 0, `${label} locked Novie: 0 T3 iframes`);
    await expectClean('novie-locked-tasks');

    // 4. Unlock Novie -> Main -> Tasks -> Make -> Her computer.
    await page.evaluate(() => { location.hash = '#/agents'; });
    await wait(200);
    if (engineName === 'webkit') {
      await unlockWithCookie(ctx, page, base);
    } else {
      await unlockWithPasskey(ctx, page, base);
    }
    await applyTheme(page, themeMode);
    await wait(300);
    check((await page.locator(FRAME_ANY).count()) === 0, `${label} novie-main: 0 T3 iframes`);
    await expectClean('novie-main');

    // 4b. Tasks (#/agents/our-tasks)
    await page.evaluate(() => { location.hash = '#/agents/our-tasks'; });
    await page.locator('[data-t3-tasks-frame]').waitFor({ timeout: 15000 });
    await page.frameLocator('[data-t3-tasks-frame]').locator('[data-synthetic-t3="1"]').waitFor({ timeout: 10000 });
    await applyTheme(page, themeMode);
    await wait(200);
    const tasksProbe = await probeBarAndFrame(page, '[data-t3-tasks-frame]', '[data-t3-tasks-bar]', '.nx-t3-tasks-act', '[data-t3-tasks-host]');
    check(tasksProbe.src === '/t3/tasks?embed=noevia', `${label} tasks: exact iframe src`, tasksProbe.src);
    check(tasksProbe.framesAll.length === 1, `${label} tasks: 0 leftover T3 iframes`, tasksProbe.framesAll);
    check(tasksProbe.acts.length >= 1 && tasksProbe.acts.every((a) => a.h >= 43.5), `${label} tasks: controls >= 44px`, tasksProbe.acts);
    check(tasksProbe.docScrollDiff <= 1 && tasksProbe.h >= 200, `${label} tasks: zero double scrollbar & fills viewport`, tasksProbe);
    if (themeMode === 'paper') {
      check(tasksProbe.barShadow === 'none' && tasksProbe.hostShadow === 'none', `${label} tasks: Paper-light zero glow`, { barShadow: tasksProbe.barShadow, hostShadow: tasksProbe.hostShadow });
    }
    await expectClean('tasks-unified');
    if (SHOTS && shotPrefix && themeMode === 'dark') {
      const name = isMobile ? `${shotPrefix}-mobile-393-unified-tasks.png` : `${shotPrefix}-desktop-dark-unified-tasks.png`;
      await page.screenshot({ path: path.join(SHOTS, name) });
    }

    // "Tasks as today" -> native v67 3-group Tasks -> "Use unified tasks"
    await page.locator('[data-t3-tasks-fallback-btn]').click();
    await page.locator('[data-task-group="working"]').waitFor({ timeout: 15000 });
    const groupIds = await page.locator('[data-task-group]').evaluateAll((els) => els.map((e) => e.dataset.taskGroup));
    check(JSON.stringify(groupIds) === JSON.stringify(['needs_you', 'working', 'done']), `${label} tasks: native v67 3 groups`, groupIds);
    check((await page.locator('[data-task="run:run-diary-leak"]').count()) === 0, `${label} tasks: 0 diary run leak`);
    check((await page.locator('[data-t3-tasks-frame]').count()) === 0, `${label} tasks: "Tasks as today" hides iframe`);
    await page.locator('[data-t3-tasks-use-unified]').click();
    await page.locator('[data-t3-tasks-frame]').waitFor({ timeout: 10000 });
    check((await page.locator('[data-t3-tasks-frame]').count()) === 1, `${label} tasks: "Use unified tasks" restores iframe`);

    // 4c. Make (#/agents/more/made)
    await page.evaluate(() => { location.hash = '#/agents/more/made'; });
    await page.locator('[data-next-page="made"]').waitFor({ timeout: 15000 });
    await wait(300);
    check((await page.locator(FRAME_ANY).count()) === 0, `${label} make: 0 T3 iframes`);
    await expectClean('make');

    // 4d. Her computer (#/workspace/novie-computer)
    await page.evaluate(() => { location.hash = '#/workspace/novie-computer'; });
    await page.locator('.her-screen').waitFor({ timeout: 15000 });
    await wait(300);
    check((await page.locator(FRAME_ANY).count()) === 0, `${label} her-computer: 0 T3 iframes`);
    await expectClean('her-computer');

    // 5. Code (#/agents/more/code)
    await page.evaluate(() => { location.hash = '#/agents/more/code'; });
    await page.locator('[data-t3-code-frame]').waitFor({ timeout: 15000 });
    await page.frameLocator('[data-t3-code-frame]').locator('[data-synthetic-t3="1"]').waitFor({ timeout: 10000 });
    await applyTheme(page, themeMode);
    await wait(200);
    const codeProbe = await probeBarAndFrame(page, '[data-t3-code-frame]', '[data-t3-code-bar]', '.nx-t3-act', '[data-t3-code-host]');
    check(codeProbe.src === '/t3/?embed=noevia', `${label} code: exact iframe src`, codeProbe.src);
    check(codeProbe.framesAll.length === 1, `${label} code: 0 leftover Tasks/Chat/Settings iframes`, codeProbe.framesAll);
    check(codeProbe.acts.length >= 2 && codeProbe.acts.every((a) => a.h >= 43.5), `${label} code: controls >= 44px`, codeProbe.acts);
    check(codeProbe.docScrollDiff <= 1 && codeProbe.h >= 200, `${label} code: zero double scrollbar & fills viewport`, codeProbe);
    if (themeMode === 'paper') {
      check(codeProbe.barShadow === 'none' && codeProbe.hostShadow === 'none', `${label} code: Paper-light zero glow`, { barShadow: codeProbe.barShadow, hostShadow: codeProbe.hostShadow });
    }
    await expectClean('code-unified');
    if (SHOTS && shotPrefix && !isMobile && themeMode === 'dark') {
      await page.screenshot({ path: path.join(SHOTS, `${shotPrefix}-desktop-dark-unified-code.png`) });
    }

    // 6. Settings Harness (#/settings/providers & #/settings/schedules)
    await page.evaluate(() => { location.hash = '#/settings/providers'; });
    await page.locator('[data-t3-settings-frame]').waitFor({ timeout: 15000 });
    await page.frameLocator('[data-t3-settings-frame]').locator('[data-synthetic-t3="1"]').waitFor({ timeout: 10000 });
    await applyTheme(page, themeMode);
    await wait(200);
    const setProbe = await probeBarAndFrame(page, '[data-t3-settings-frame]', '[data-t3-settings-bar]', '.nx-t3-settings-act', '[data-t3-settings-host]');
    check(setProbe.src === '/t3/settings?embed=noevia&section=providers', `${label} settings/providers: exact iframe src`, setProbe.src);
    check(setProbe.framesAll.length === 1, `${label} settings/providers: 0 leftover T3 iframes`, setProbe.framesAll);
    check(setProbe.acts.length >= 1 && setProbe.acts.every((a) => a.h >= 43.5), `${label} settings/providers: controls >= 44px`, setProbe.acts);
    check(setProbe.docScrollDiff <= 1 && setProbe.h >= 200, `${label} settings/providers: zero double scrollbar & fills host`, setProbe);
    if (themeMode === 'paper') {
      check(setProbe.barShadow === 'none' && setProbe.hostShadow === 'none', `${label} settings/providers: Paper-light zero glow`, { barShadow: setProbe.barShadow, hostShadow: setProbe.hostShadow });
      if (SHOTS && shotPrefix && !isMobile) {
        await page.screenshot({ path: path.join(SHOTS, `${shotPrefix}-desktop-paper-unified-settings.png`) });
      }
    }
    await expectClean('settings-providers');

    await page.evaluate(() => { location.hash = '#/settings/schedules'; });
    await page.waitForFunction(() => document.querySelector('[data-t3-settings-frame]')?.getAttribute('src') === '/t3/settings?embed=noevia&section=schedules', null, { timeout: 10000 });
    check(true, `${label} settings/schedules: exact iframe src`);

    await page.locator('[data-t3-settings-fallback-btn]').click();
    await page.locator('[data-t3-settings-fallback]').waitFor({ timeout: 10000 });
    check((await page.locator('[data-t3-settings-frame]').count()) === 0, `${label} settings: "Settings as today" hides iframe`);
    await page.locator('[data-t3-settings-use-unified]').click();
    await page.locator('[data-t3-settings-frame]').waitFor({ timeout: 10000 });
    check((await page.locator('[data-t3-settings-frame]').count()) === 1, `${label} settings: "Use unified settings" restores iframe`);

    if (!isMobile) {
      const todayHref = await page.locator('[data-today-front], [data-next-line="today"]').first().getAttribute('href').catch(() => null);
      check(typeof todayHref === 'string' && todayHref.length > 0 && todayHref.startsWith('/'), `${label} settings: "Today's Noevia" way-back link valid`, todayHref);
    }

    // 6b. Noevia-exclusive Settings panes (#/settings/privacy & #/settings/appearance) — 0 /api/t3/status calls!
    await wait(250);
    t3StatusCalls = 0;
    for (const [name, hash] of [['privacy', '#/settings/privacy'], ['appearance', '#/settings/appearance']]) {
      await page.evaluate((h) => { location.hash = h; }, hash);
      await wait(450);
      check((await page.locator(FRAME_ANY).count()) === 0, `${label} settings/${name}: 0 T3 iframes`);
      await expectClean(`settings-${name}`);
    }
    check(t3StatusCalls === 0, `${label} settings/privacy+appearance: 0 /api/t3/status requests`, t3StatusCalls);

    // 7. Phone checks: #/settings root ([data-today-front] + h1) and #/code (h1).
    if (isMobile) {
      await page.evaluate(() => { location.hash = '#/settings'; });
      await page.locator('[data-settings-page]').waitFor({ timeout: 15000 });
      await wait(300);
      const setH = await expectClean('phone-settings-root');
      check(setH.h1s.some((s) => s.length > 0), `${label} phone #/settings: non-empty <h1>`, setH.h1s);
      const todayHref = await page.locator('[data-today-front]').first().getAttribute('href').catch(() => null);
      check(typeof todayHref === 'string' && todayHref.length > 0 && todayHref.startsWith('/'), `${label} phone #/settings: [data-today-front] valid`, todayHref);

      await page.evaluate(() => { location.hash = '#/code'; });
      await page.locator('[data-code-page], .code-note').first().waitFor({ timeout: 15000 });
      await wait(300);
      const codeH = await expectClean('phone-code');
      check(codeH.h1s.some((s) => s.length > 0), `${label} phone #/code: non-empty <h1>`, codeH.h1s);
    }

    // 8. Cross-mode return to Diary (#/diary) AFTER visiting all 4 unified modes!
    await wait(250);
    t3StatusCalls = 0;
    await page.evaluate(() => { location.hash = '#/diary'; });
    await wait(650);
    check(t3StatusCalls === 0, `${label} return-to-diary: 0 /api/t3/status requests`, t3StatusCalls);
    check((await page.locator(FRAME_ANY).count()) === 0, `${label} return-to-diary: 0 T3 iframes`);
    await expectClean('return-to-diary');

    check(pageErrors.length === 0, `${label}: 0 pageerror across full 5-place journey`, pageErrors);
  } finally {
    child.kill();
    await ctx?.close().catch(() => {});
  }
}

async function runOffDefault(browser, engineName) {
  const check = makeCheck(engineName);
  const { base, child } = await startStub({}); // QA_T3_TASKS_BRIDGE intentionally unset!
  let ctx;
  const pageErrors = [];
  try {
    ctx = await browser.newContext({ viewport: { width: 1440, height: 900 }, colorScheme: 'dark', reducedMotion: 'reduce', locale: 'en-GB' });
    await ctx.request.post(`${base}/api/auth/login/password`, { data: { username: 'qa-v2', password: 'qa-v2-password' } });
    await installV67Routes(ctx);
    const page = await ctx.newPage();
    page.setDefaultTimeout(15000);
    page.on('pageerror', (e) => pageErrors.push(String(e).slice(0, 160)));

    await page.goto(`${base}/next#/agents`, { waitUntil: 'domcontentloaded' });
    if (engineName === 'webkit') {
      await unlockWithCookie(ctx, page, base);
    } else {
      await unlockWithPasskey(ctx, page, base);
    }

    for (const [name, hash] of [
      ['diary', '#/diary'],
      ['chat', '#/chat'],
      ['tasks', '#/agents/our-tasks'],
      ['code', '#/agents/more/code'],
      ['settings-providers', '#/settings/providers'],
    ]) {
      await page.evaluate((h) => { location.hash = h; }, hash);
      await wait(500);
      const count = await page.locator(FRAME_ANY).count();
      check(count === 0, `off-default ${name}: 0 T3 iframes`, count);
    }
    check(pageErrors.length === 0, 'off-default: 0 pageerror', pageErrors);
  } finally {
    child.kill();
    await ctx?.close().catch(() => {});
  }
}

async function startOriginB(parentOrigin, parentRedeemBase) {
  const port = takePort();
  const origin = `http://localhost:${port}`;
  const state = { redeemCount: 0, redeemedTargets: [], sessions: new Set() };
  const server = http.createServer((req, res) => {
    const url = new URL(req.url, origin);
    const p = url.pathname;
    if (p === '/t3/_handover' && req.method === 'GET') {
      res.writeHead(200, {
        'content-type': 'text/html; charset=utf-8',
        'content-security-policy': `default-src 'self' 'unsafe-inline'; frame-ancestors ${parentOrigin}`,
        'cache-control': 'no-store',
        'referrer-policy': 'no-referrer',
      });
      return res.end(`<!doctype html><html><head><meta charset="utf-8"><title>Handover</title></head><body><script>
(function () {
  var ticket = location.hash ? location.hash.slice(1) : '';
  try { history.replaceState(null, '', '/t3/_handover'); } catch (e) {}
  fetch('/t3/_handover', {
    method: 'POST',
    credentials: 'same-origin',
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify({ ticket: ticket }),
  }).then(function (r) { return r.json().then(function (j) { return { ok: r.ok, j: j }; }); })
    .then(function (out) {
      if (out.ok && out.j && out.j.redirectTo) location.replace(out.j.redirectTo);
      else document.body.textContent = 'handover_failed';
    }).catch(function () { document.body.textContent = 'handover_error'; });
})();
</script></body></html>`);
    }
    if (p === '/t3/_handover' && req.method === 'POST') {
      let raw = '';
      req.on('data', (c) => { raw += c; });
      req.on('end', async () => {
        try {
          const parsed = raw ? JSON.parse(raw) : {};
          const r = await fetch(`${parentRedeemBase}/api/qa-t3-redeem`, {
            method: 'POST',
            headers: { 'content-type': 'application/json' },
            body: JSON.stringify({ ticket: parsed.ticket || '' }),
          });
          const j = await r.json();
          if (!r.ok || !j.ok || !j.targetPath) {
            res.writeHead(403, { 'content-type': 'application/json', 'cache-control': 'no-store' });
            return res.end(JSON.stringify({ error: 'invalid_ticket' }));
          }
          const sid = crypto.randomBytes(16).toString('base64url');
          state.sessions.add(sid);
          state.redeemCount += 1;
          state.redeemedTargets.push(j.targetPath);
          res.writeHead(200, {
            'content-type': 'application/json',
            'cache-control': 'no-store',
            'set-cookie': `t3_opt_c=${sid}; Path=/t3; HttpOnly; SameSite=Lax`,
          });
          return res.end(JSON.stringify({ redirectTo: j.targetPath }));
        } catch {
          res.writeHead(500, { 'content-type': 'application/json', 'cache-control': 'no-store' });
          return res.end(JSON.stringify({ error: 'redeem_error' }));
        }
      });
      return;
    }
    if (p === '/t3' || p.startsWith('/t3/')) {
      const cookies = String(req.headers.cookie || '');
      const m = /(?:^|;\s*)t3_opt_c=([^;]+)/.exec(cookies);
      if (!m || !state.sessions.has(m[1])) {
        res.writeHead(401, { 'content-type': 'application/json', 'cache-control': 'no-store' });
        return res.end(JSON.stringify({ error: 'unauthorized' }));
      }
      res.writeHead(200, {
        'content-type': 'text/html; charset=utf-8',
        'content-security-policy': `default-src 'self' 'unsafe-inline'; frame-ancestors ${parentOrigin}`,
        'cache-control': 'no-store',
      });
      return res.end(`<!doctype html><html lang="en"><head><meta charset="utf-8"><title>Synthetic T3 Option C</title></head><body data-synthetic-t3="1" data-synthetic-t3-opt-c="1" style="margin:0;padding:24px;font:16px system-ui"><h1>Synthetic T3 Option C</h1><p id="t3-url"></p><p id="t3-sop" data-sop-blocked="unknown"></p><button type="button" id="t3-back" data-t3-stub-back="">Back to task</button><button type="button" id="t3-watch-in-code" data-t3-stub-watch="">Watch in Code</button><script>
var p = new URLSearchParams(location.search);
document.getElementById('t3-url').textContent = location.pathname + location.search;
var sopEl = document.getElementById('t3-sop');
try {
  var x = window.parent.document;
  sopEl.dataset.sopBlocked = x ? 'false' : 'false';
  sopEl.textContent = 'SOP_NOT_BLOCKED';
} catch (err) {
  sopEl.dataset.sopBlocked = 'true';
  sopEl.textContent = 'SOP_BLOCKED:' + (err && err.name || 'Error');
}
document.getElementById('t3-back').addEventListener('click', function () {
  window.parent.postMessage({ type: 'noevia:back-to-task', taskId: p.get('fromTask') || 'task-opt-c-1' }, ${JSON.stringify(parentOrigin)});
});
document.getElementById('t3-watch-in-code').addEventListener('click', function () {
  window.parent.postMessage({ type: 'noevia:watch-in-code', threadId: p.get('thread') || 'thr-opt-c-42', taskId: p.get('fromTask') || 'run:run-work-1' }, ${JSON.stringify(parentOrigin)});
});
</script></body></html>`);
    }
    res.writeHead(404, { 'content-type': 'application/json' });
    res.end('{"error":"not found"}');
  });
  await new Promise((resolve) => server.listen(port, '127.0.0.1', resolve));
  return { origin, server, state };
}

async function runOptionCTwoOrigin(browser, engineName) {
  const check = makeCheck(engineName);
  const portA = takePort();
  const baseA = `http://localhost:${portA}`;
  const originB = await startOriginB(baseA, `http://127.0.0.1:${portA}`);
  const child = spawn(process.execPath, [path.join(__dirname, 'v2-stub-server.cjs'), String(portA)], {
    env: {
      ...process.env,
      QA_DIST: DIST,
      AGENTS_BACKEND: '1',
      QA_AGENT_STATES: '1',
      QA_NOVIE_TAB: '1',
      QA_NOVIE_SCREEN: 'live',
      QA_WORKSPACES: 'novies-place',
      QA_NEXT: '1',
      QA_TRY_NEW: '1',
      QA_CODE: '1',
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
      QA_T3_FRAME_ORIGIN: originB.origin,
    },
    stdio: 'ignore',
  });
  for (let i = 0; i < 120; i += 1) {
    try { if ((await fetch(`${baseA}/api/ready`)).status < 500) break; } catch { /* wait */ }
    await wait(100);
  }
  let ctx;
  const pageErrors = [];
  let statusCalls = 0;
  const handoverCalls = [];
  try {
    ctx = await browser.newContext({
      viewport: { width: 1440, height: 900 },
      colorScheme: 'dark',
      reducedMotion: 'reduce',
      locale: 'en-GB',
    });
    await ctx.request.post(`${baseA}/api/auth/login/password`, { data: { username: 'qa-v2', password: 'qa-v2-password' } });
    await installV67Routes(ctx);
    const page = await ctx.newPage();
    page.setDefaultTimeout(15000);
    page.on('pageerror', (e) => pageErrors.push(String(e).slice(0, 160)));
    page.on('request', (req) => {
      if (/\/api\/t3\/status(\?|$)/.test(req.url())) statusCalls += 1;
      if (/\/api\/t3\/handover(\?|$)/.test(req.url()) && req.method() === 'POST') {
        handoverCalls.push({
          csrf: req.headers()['x-csrf-token'] || '',
          body: req.postData() || '',
        });
      }
    });

    // 1. Diary (#/diary): 0 status & 0 handover calls.
    statusCalls = 0;
    handoverCalls.length = 0;
    await page.goto(`${baseA}/next#/diary`, { waitUntil: 'domcontentloaded' });
    await wait(600);
    check(statusCalls === 0, 'option-c diary: 0 /api/t3/status calls', statusCalls);
    check(handoverCalls.length === 0, 'option-c diary: 0 /api/t3/handover calls', handoverCalls.length);

    // 2. Locked Novie (#/agents/our-tasks): 0 status & 0 handover calls.
    statusCalls = 0;
    handoverCalls.length = 0;
    await page.evaluate(() => { location.hash = '#/agents/our-tasks'; });
    await page.locator('[data-novie-unlock]').first().waitFor({ timeout: 15000 });
    await wait(500);
    check(statusCalls === 0, 'option-c locked Novie: 0 /api/t3/status calls', statusCalls);
    check(handoverCalls.length === 0, 'option-c locked Novie: 0 /api/t3/handover calls', handoverCalls.length);

    // 3. Chat (#/chat) -> cross-origin handover + real SOP block + Open full screen fresh mint.
    await page.evaluate(() => { location.hash = '#/chat'; });
    await page.frameLocator('[data-t3-chat-frame]').locator('[data-synthetic-t3-opt-c="1"]').waitFor({ timeout: 15000 });
    const chatSop = await page.frameLocator('[data-t3-chat-frame]').locator('#t3-sop').getAttribute('data-sop-blocked');
    const chatUrl = await page.frameLocator('[data-t3-chat-frame]').locator('#t3-url').textContent();
    check(chatSop === 'true', 'option-c chat: browser SOP blocks Origin B from reading window.parent.document', chatSop);
    check(chatUrl === '/t3/?embed=noevia&room=chat', 'option-c chat: Origin B redirected to exact targetPath', chatUrl);
    check(handoverCalls.length === 1 && handoverCalls[0].csrf.length === 43, 'option-c chat: POST /api/t3/handover included X-CSRF-Token', handoverCalls.length);
    const chatFullTag = await page.locator('[data-t3-chat-open-full]').evaluate((el) => el.tagName);
    check(chatFullTag === 'BUTTON', 'option-c chat: Open full screen is a <button> (no ticket in href)', chatFullTag);

    // 4. Unlock Novie -> Tasks (#/agents/our-tasks)
    await page.evaluate(() => { location.hash = '#/agents'; });
    await wait(200);
    if (engineName === 'webkit') {
      await unlockWithCookie(ctx, page, baseA);
    } else {
      await unlockWithPasskey(ctx, page, baseA);
    }
    await page.evaluate(() => { location.hash = '#/agents/our-tasks'; });
    await page.frameLocator('[data-t3-tasks-frame]').locator('[data-synthetic-t3-opt-c="1"]').waitFor({ timeout: 15000 });
    const tasksSop = await page.frameLocator('[data-t3-tasks-frame]').locator('#t3-sop').getAttribute('data-sop-blocked');
    const tasksUrl = await page.frameLocator('[data-t3-tasks-frame]').locator('#t3-url').textContent();
    check(tasksSop === 'true', 'option-c tasks: browser SOP blocks cross-origin parent access', tasksSop);
    check(tasksUrl === '/t3/tasks?embed=noevia', 'option-c tasks: Origin B redirected to exact targetPath', tasksUrl);

    // 4b. UI-B03 cross-origin noevia:watch-in-code spoof rejection + real Origin B jump into Code mode + Back to task!
    await page.evaluate(({ evilOrigin }) => {
      window.dispatchEvent(new MessageEvent('message', {
        origin: window.location.origin,
        source: document.querySelector('[data-t3-tasks-frame]')?.contentWindow || null,
        data: { type: 'noevia:watch-in-code', threadId: 'spoof-origin-a', taskId: 'run:run-work-1' },
      }));
      window.dispatchEvent(new MessageEvent('message', {
        origin: evilOrigin,
        source: window,
        data: { type: 'noevia:watch-in-code', threadId: 'spoof-wrong-source', taskId: 'run:run-work-1' },
      }));
    }, { evilOrigin: originB.origin });
    await wait(150);
    const tasksHashAfterSpoof = await page.evaluate(() => location.hash);
    check(tasksHashAfterSpoof === '#/agents/our-tasks', 'option-c tasks: spoofed Origin A / wrong-source watch-in-code rejected', tasksHashAfterSpoof);

    await page.frameLocator('[data-t3-tasks-frame]').locator('#t3-watch-in-code').click();
    let jumpedToCode = false;
    for (let i = 0; i < 100; i += 1) {
      if ((await page.evaluate(() => location.hash)) === '#/agents/more/code/thr-opt-c-42?fromTask=run%3Arun-work-1') {
        jumpedToCode = true;
        break;
      }
      await wait(100);
    }
    check(jumpedToCode, 'option-c tasks: real Origin B noevia:watch-in-code navigated to Code thread with fromTask');
    await page.frameLocator('[data-t3-code-frame]').locator('[data-synthetic-t3-opt-c="1"]').waitFor({ timeout: 15000 });
    const watchedCodeUrl = await page.frameLocator('[data-t3-code-frame]').locator('#t3-url').textContent();
    check(watchedCodeUrl === '/t3/threads/thr-opt-c-42?embed=noevia&fromTask=run%3Arun-work-1', 'option-c tasks->code: Code iframe loaded exact thread + fromTask', watchedCodeUrl);
    check((await page.locator('[data-t3-back-to-task]').count()) === 1, 'option-c tasks->code: [data-t3-back-to-task] visible');
    await page.locator('[data-t3-back-to-task]').click();
    let returnedToRun = false;
    for (let i = 0; i < 100; i += 1) {
      if ((await page.evaluate(() => location.hash)) === '#/agents/our-tasks/run%3Arun-work-1') {
        returnedToRun = true;
        break;
      }
      await wait(100);
    }
    check(returnedToRun, 'option-c tasks->code: Back to task returned to #/agents/our-tasks/run%3Arun-work-1');

    // 5. Settings (#/settings/providers)
    await page.evaluate(() => { location.hash = '#/settings/providers'; });
    await page.frameLocator('[data-t3-settings-frame]').locator('[data-synthetic-t3-opt-c="1"]').waitFor({ timeout: 15000 });
    const setSop = await page.frameLocator('[data-t3-settings-frame]').locator('#t3-sop').getAttribute('data-sop-blocked');
    const setUrl = await page.frameLocator('[data-t3-settings-frame]').locator('#t3-url').textContent();
    check(setSop === 'true', 'option-c settings: browser SOP blocks cross-origin parent access', setSop);
    check(setUrl === '/t3/settings?embed=noevia&section=providers', 'option-c settings: Origin B redirected to exact targetPath', setUrl);

    // 5b. Privacy & Appearance Settings -> 0 status & 0 handover calls.
    await wait(250);
    statusCalls = 0;
    const handoverBeforePriv = handoverCalls.length;
    await page.evaluate(() => { location.hash = '#/settings/privacy'; });
    await wait(450);
    await page.evaluate(() => { location.hash = '#/settings/appearance'; });
    await wait(450);
    check(statusCalls === 0, 'option-c settings/privacy+appearance: 0 /api/t3/status calls', statusCalls);
    check(handoverCalls.length === handoverBeforePriv, 'option-c settings/privacy+appearance: 0 /api/t3/handover calls', handoverCalls.length - handoverBeforePriv);

    // 6. Code (#/agents/more/code?fromTask=task-e2e-7) -> SOP + spoofed postMessage rejected + real Origin B postMessage accepted + Open full screen fresh mint!
    await page.evaluate(() => { location.hash = '#/agents/more/code?fromTask=task-e2e-7'; });
    await page.frameLocator('[data-t3-code-frame]').locator('[data-synthetic-t3-opt-c="1"]').waitFor({ timeout: 15000 });
    const codeSop = await page.frameLocator('[data-t3-code-frame]').locator('#t3-sop').getAttribute('data-sop-blocked');
    const codeUrl = await page.frameLocator('[data-t3-code-frame]').locator('#t3-url').textContent();
    check(codeSop === 'true', 'option-c code: browser SOP blocks cross-origin parent access', codeSop);
    check(codeUrl === '/t3/?embed=noevia&fromTask=task-e2e-7', 'option-c code: Origin B redirected to exact targetPath', codeUrl);

    // Spoofed Origin A postMessage & wrong-source postMessage MUST be rejected!
    await page.evaluate(({ evilOrigin }) => {
      window.dispatchEvent(new MessageEvent('message', {
        origin: window.location.origin,
        source: document.querySelector('[data-t3-code-frame]')?.contentWindow || null,
        data: { type: 'noevia:back-to-task', taskId: 'spoof-origin-a' },
      }));
      window.dispatchEvent(new MessageEvent('message', {
        origin: evilOrigin,
        source: window,
        data: { type: 'noevia:back-to-task', taskId: 'spoof-wrong-source' },
      }));
    }, { evilOrigin: originB.origin });
    await wait(150);
    const hashAfterSpoof = await page.evaluate(() => location.hash);
    check(hashAfterSpoof === '#/agents/more/code?fromTask=task-e2e-7', 'option-c code: spoofed Origin A / wrong-source postMessage rejected', hashAfterSpoof);

    // Real cross-origin postMessage from Origin B iframe MUST navigate to #/agents/our-tasks/task-e2e-7!
    await page.frameLocator('[data-t3-code-frame]').locator('#t3-back').click();
    let landedBack = false;
    for (let i = 0; i < 100; i += 1) {
      if ((await page.evaluate(() => location.hash)) === '#/agents/our-tasks/task-e2e-7') {
        landedBack = true;
        break;
      }
      await wait(100);
    }
    check(landedBack, 'option-c code: real Origin B noevia:back-to-task navigated to #/agents/our-tasks/task-e2e-7');

    // Open full screen fresh handover mint on Code (non-embedded targetPath)!
    await page.evaluate(() => { location.hash = '#/agents/more/code?fromTask=task-e2e-9'; });
    await page.frameLocator('[data-t3-code-frame]').locator('[data-synthetic-t3-opt-c="1"]').waitFor({ timeout: 15000 });
    const countBeforeFull = handoverCalls.length;
    await Promise.all([
      page.waitForURL(`${originB.origin}/t3/?fromTask=task-e2e-9`, { timeout: 15000 }),
      page.locator('[data-t3-open-full]').click(),
    ]);
    check(handoverCalls.length === countBeforeFull + 1, 'option-c code: Open full screen minted a fresh POST /api/t3/handover', handoverCalls.length - countBeforeFull);
    check(originB.state.redeemCount >= 5, 'option-c: Origin B redeemed every single-use handover ticket', originB.state.redeemCount);
    check(pageErrors.length === 0, 'option-c: 0 pageerror across 2-origin SOP journey', pageErrors);
  } finally {
    child.kill();
    originB.server.close();
    await ctx?.close().catch(() => {});
  }
}

async function runEngine(engineName) {
  if (engineName === 'webkit') {
    const execPath = pw.webkit.executablePath();
    if (!fs.existsSync(execPath)) {
      console.log(`SKIP: [webkit] browser binary not installed at ${execPath}`);
      return;
    }
  }
  const launchOpts = engineName === 'chromium' && process.env.QA_CHROME_PATH
    ? { executablePath: process.env.QA_CHROME_PATH }
    : {};
  let browser;
  try {
    browser = await pw[engineName].launch(launchOpts);
  } catch (err) {
    const msg = String(err?.message || err);
    if (engineName === 'webkit' && /missing dependencies|shared libraries|cannot open shared object/i.test(msg)) {
      engineCounts[engineName] = { skipped: 'missing_host_deps' };
      console.log(`SKIP: [webkit] host missing system shared libraries required to launch WebKit`);
      return;
    }
    throw err;
  }
  try {
    const profiles = [
      { label: 'desktop-1440-dark', viewport: { width: 1440, height: 900 }, isMobile: false, themeMode: 'dark', shotPrefix: engineName },
      { label: 'desktop-1440-paper', viewport: { width: 1440, height: 900 }, isMobile: false, themeMode: 'paper', shotPrefix: engineName },
      { label: 'phone-393-dark', viewport: { width: 393, height: 852 }, isMobile: true, themeMode: 'dark', shotPrefix: engineName },
    ];
    for (const profile of profiles) {
      await runSingleSession(browser, engineName, profile);
    }
    await runOffDefault(browser, engineName);
    await runOptionCTwoOrigin(browser, engineName);
  } finally {
    await browser.close();
  }
}

(async () => {
  if (SHOTS) fs.mkdirSync(SHOTS, { recursive: true });
  const engines = (process.env.QA_ENGINES || 'chromium webkit').split(/\s+/).filter(Boolean);
  for (const engineName of engines) {
    if (!pw[engineName]) {
      console.log(`FAIL: unknown Playwright engine ${engineName}`);
      failed += 1;
      continue;
    }
    await runEngine(engineName);
  }
  const breakdown = Object.entries(engineCounts)
    .map(([k, v]) => (v.skipped ? `${k}=SKIP(${v.skipped})` : `${k}=${v.passed}p/${v.failed}f`))
    .join(' ');
  console.log(`${failed ? 'FAIL' : 'PASS'}: v2-one-app-all-modes-e2e ${passed} passed, ${failed} failed (${breakdown})`);
  process.exit(failed ? 1 : 0);
})().catch((err) => {
  console.error(err);
  process.exit(1);
});
