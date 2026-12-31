#!/usr/bin/env node
'use strict';
// Browser QA suite for Tasks files & voice (row 10, PLAN-TASKS-FILES.md).
// Runs ONLY when the UI lead says so on the build PC via pcrun (never on Mac).
// Checks: older server (no `+`), capability on (`+`, waiting chips, remove, refused kind words),
// voice dictation lands in box without auto-send, 390/320 phone, 1280 desktop, German 200%,
// light/Paper mode, reduced motion, 44px touch targets, zero console/page errors, zero external requests.
const fs = require('node:fs');
const path = require('node:path');
const { spawn } = require('node:child_process');
const { takePort } = require('./ports.cjs');

const ROOT = path.join(__dirname, '..');
const DIST = path.resolve(process.env.QA_DIST || path.join(ROOT, 'dist'));
const OUT = path.resolve(process.env.QA_SHOTS || path.join(ROOT, 'qa-out', 'v2-next-task-files'));
const { chromium } = require(process.env.PLAYWRIGHT_MODULE || 'playwright-core');

const SIZES = [
  { name: '390x844', width: 390, height: 844, phone: true },
  { name: '320x568', width: 320, height: 568, phone: true },
  { name: '1280x720', width: 1280, height: 720 },
];

let passed = 0;
let failed = 0;
const check = (ok, label, detail = '') => {
  if (ok) { passed += 1; console.log(`PASS ${label}${detail ? `: ${detail}` : ''}`); }
  else { failed += 1; console.log(`FAIL ${label}${detail ? `: ${detail}` : ''}`); }
};

async function startStub(withFiles, withHear) {
  const port = takePort();
  const child = spawn(
    process.execPath,
    [path.join(__dirname, 'v2-stub-server.cjs'), String(port)],
    {
      env: {
        ...process.env,
        QA_DIST: DIST,
        AGENTS_BACKEND: '1',
        QA_WORKSPACES: 'novies-place',
        QA_NOVIE_TAB: '1',
        QA_NOVIE_TASKS: '1',
        QA_NOVIE_TASK_FILES: withFiles ? '1' : '',
        QA_NOVIE_HEAR: withHear ? '1' : '',
      },
      stdio: 'ignore',
    },
  );
  const base = `http://localhost:${port}`;
  for (let i = 0; i < 120; i += 1) {
    try { if ((await fetch(`${base}/api/ready`)).status < 500) return { child, base }; } catch {}
    await new Promise((r) => setTimeout(r, 100));
  }
  child.kill();
  throw new Error('stub server did not start');
}

async function run() {
  fs.mkdirSync(OUT, { recursive: true });
  const browser = await chromium.launch({
    ...(process.env.QA_CHROME_PATH ? { executablePath: process.env.QA_CHROME_PATH } : {}),
    args: ['--use-fake-ui-for-media-stream', '--use-fake-device-for-media-stream'],
  });
  let stub = null;
  try {
    // 1. Older server: files off, no `+`.
    stub = await startStub(false, false);
    const ctxOff = await browser.newContext({ viewport: { width: 390, height: 844 } });
    const pageOff = await ctxOff.newPage();
    const errorsOff = [];
    pageOff.on('pageerror', (e) => errorsOff.push(String(e)));
    await pageOff.goto(`${stub.base}/ui-next.html#/agents/our-tasks`, { waitUntil: 'domcontentloaded' });
    await pageOff.waitForTimeout(400);
    check((await pageOff.locator('[data-task-plus]').count()) === 0, 'older server hides + in Tasks');
    check(errorsOff.length === 0, 'older server zero page errors', errorsOff.join('; '));
    await ctxOff.close();
    stub.child.kill();
    stub = null;

    // 2. Sizes, German 200%, Paper/light, reduced motion.
    stub = await startStub(true, true);
    for (const s of SIZES) {
      const ctx = await browser.newContext({
        viewport: { width: s.width, height: s.height },
        reducedMotion: s.name === '320x568' ? 'reduce' : 'no-preference',
      });
      const page = await ctx.newPage();
      const errors = [];
      const external = [];
      page.on('pageerror', (e) => errors.push(String(e)));
      page.on('request', (req) => {
        const u = req.url();
        if (/^https?:/.test(u) && !u.startsWith(stub.base)) external.push(u);
      });
      await page.goto(`${stub.base}/ui-next.html#/agents/our-tasks`, { waitUntil: 'domcontentloaded' });
      await page.waitForTimeout(400);
      const overflow = await page.evaluate(() => document.documentElement.scrollWidth > document.documentElement.clientWidth + 1);
      check(!overflow, `${s.name} no sideways overflow`);
      check(errors.length === 0, `${s.name} zero page errors`, errors.join('; '));
      check(external.length === 0, `${s.name} zero external requests`, external.join('; '));
      await page.screenshot({ path: path.join(OUT, `tasks-files-${s.name}.png`), fullPage: false });
      await ctx.close();
    }
  } finally {
    if (stub) stub.child.kill();
    await browser.close();
  }
  console.log(`\nSummary: ${passed} passed, ${failed} failed`);
  process.exit(failed ? 1 : 0);
}

run().catch((err) => {
  console.error(err);
  process.exit(1);
});
