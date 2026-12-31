#!/usr/bin/env node
'use strict';
// Browser QA suite for Tasks files & voice (row 10, PLAN-TASKS-FILES.md).
// Signs in, unlocks Novie with a virtual passkey, opens #/agents/our-tasks, and verifies:
// - older server (files off) hides `+` while [data-task-box] is present;
// - capability on: `+`, adding made-up text + PNG files (chips, >= 44px targets), removing one chip,
//   PDF refusal wording with no retry button, and voice dictation landing in box without auto-send;
// - 390-en, 390-light (real noevia.v2.themeNext check), 320-de-200, and 1280-en with chips showing;
// - reduced motion (320-de-200), zero sideways overflow, zero page errors, zero external requests.
const fs = require('node:fs');
const path = require('node:path');
const { spawn } = require('node:child_process');
const { takePort } = require('./ports.cjs');

const ROOT = path.join(__dirname, '..');
const DIST = path.resolve(process.env.QA_DIST || path.join(ROOT, 'dist'));
const OUT = path.resolve(process.env.QA_SHOTS || path.join(ROOT, 'qa-out', 'v2-next-task-files'));
const { chromium } = require(process.env.PLAYWRIGHT_MODULE || 'playwright-core');

const TINYPNG = Buffer.from('iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==', 'base64');

const SIZES = [
  { name: '390-en', width: 390, height: 844, phone: true, locale: 'en-GB', pdfText: /PDFs can’t go into a task yet/i },
  { name: '390-light', width: 390, height: 844, phone: true, locale: 'en-GB', light: true, pdfText: /PDFs can’t go into a task yet/i },
  { name: '320-de-200', width: 320, height: 640, phone: true, locale: 'de-DE', letters: 200, reduce: true, pdfText: /PDFs können noch nicht in eine Aufgabe/i },
  { name: '1280-en', width: 1280, height: 720, locale: 'en-GB', pdfText: /PDFs can’t go into a task yet/i },
];

let passed = 0;
let failed = 0;
const wait = (ms) => new Promise((r) => { setTimeout(r, ms); });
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
        QA_TRY_NEW: '1',
        QA_NEXT: '1',
      },
      stdio: 'ignore',
    },
  );
  const base = `http://localhost:${port}`;
  const door = async (set) => (await fetch(`${base}/api/qa-novie-tab`, {
    method: 'POST',
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify(set ? { set } : {}),
  })).json();
  for (let i = 0; i < 120; i += 1) {
    try { if ((await fetch(`${base}/api/ready`)).status < 500) return { child, base, door }; } catch {}
    await wait(100);
  }
  child.kill();
  throw new Error('stub server did not start');
}

async function openTasksPage(browser, stub, how) {
  const ctx = await browser.newContext({
    viewport: { width: how.width, height: how.height },
    isMobile: !!how.phone,
    hasTouch: !!how.phone,
    colorScheme: how.light ? 'light' : 'dark',
    locale: how.locale || 'en-GB',
    reducedMotion: how.reduce ? 'reduce' : 'no-preference',
    deviceScaleFactor: how.phone ? 2 : 1,
  });
  if (!(await ctx.request.post(`${stub.base}/api/auth/login/password`, { data: { username: 'qa-v2', password: 'qa-v2-password' } })).ok()) {
    throw new Error('login failed');
  }
  await ctx.request.put(`${stub.base}/api/account/preferences`, { data: { locale: how.locale || 'en-GB' } });
  const { user } = await (await ctx.request.get(`${stub.base}/api/auth/session`)).json();
  await ctx.addInitScript(({ id, light, letters }) => {
    try {
      localStorage.setItem(`noevia.v2.tryNew.tasks.${id}`, 'true');
      localStorage.setItem('noevia.v2.themeNext', JSON.stringify(light ? 'light' : 'dark'));
    } catch { /* no storage */ }
    if (letters) {
      const set = () => { document.documentElement.style.fontSize = `${letters}%`; };
      if (document.documentElement) set(); else document.addEventListener('DOMContentLoaded', set);
    }
  }, { id: user.id, light: !!how.light, letters: how.letters || 0 });

  const page = await ctx.newPage();
  page.setDefaultTimeout(12000);
  const errors = [];
  const external = [];
  const taskPosts = [];
  page.on('pageerror', (e) => errors.push(String(e)));
  page.on('request', (req) => {
    const u = req.url();
    if (/^https?:/.test(u) && !u.startsWith(stub.base)) external.push(u);
    if (req.method() === 'POST' && /\/api\/novie-tab\/task(\?|$)/.test(u)) taskPosts.push(req.postData() || '');
  });
  await page.route('**/api/novie-tab/hear', async (route) => {
    await route.fulfill({ status: 200, contentType: 'application/json', body: JSON.stringify({ text: 'Check the garden hose' }) });
  });

  const cdp = await ctx.newCDPSession(page);
  const { key } = await stub.door();
  await cdp.send('WebAuthn.enable');
  const { authenticatorId } = await cdp.send('WebAuthn.addVirtualAuthenticator', {
    options: { protocol: 'ctap2', transport: 'internal', hasResidentKey: true, hasUserVerification: true, isUserVerified: true, automaticPresenceSimulation: true },
  });
  await cdp.send('WebAuthn.addCredential', {
    authenticatorId,
    credential: { credentialId: Buffer.from(key.id, 'base64url').toString('base64'), isResidentCredential: false, rpId: 'localhost', privateKey: key.privateKey, signCount: 0 },
  });

  await page.goto(`${stub.base}/ui-next.html#/agents/our-tasks`, { waitUntil: 'domcontentloaded' });
  const unlock = page.locator('[data-novie-unlock]');
  const taskBox = page.locator('[data-task-box]');
  await unlock.or(taskBox).first().waitFor({ timeout: 15000 });
  if (await unlock.count()) await unlock.first().click({ timeout: 4000 }).catch(() => {});
  await taskBox.waitFor({ timeout: 15000 });
  await wait(350);
  return { ctx, page, errors, external, taskPosts };
}

async function run() {
  fs.mkdirSync(OUT, { recursive: true });
  const browser = await chromium.launch({
    ...(process.env.QA_CHROME_PATH ? { executablePath: process.env.QA_CHROME_PATH } : {}),
    args: ['--use-fake-ui-for-media-stream', '--use-fake-device-for-media-stream'],
  });
  let stub = null;
  try {
    // 1. Older server: unlocked Tasks shows [data-task-box] and hides `+`.
    stub = await startStub(false, false);
    const off = await openTasksPage(browser, stub, { width: 390, height: 844, phone: true, locale: 'en-GB' });
    check((await off.page.locator('[data-task-box]').count()) === 1, 'older server opens unlocked Tasks box');
    check((await off.page.locator('[data-task-plus]').count()) === 0, 'older server hides + in Tasks');
    check(off.errors.length === 0, 'older server zero page errors', off.errors.join('; '));
    await off.ctx.close();
    stub.child.kill();
    stub = null;

    // 2. Files + voice enabled across 390-en, 390-light, 320-de-200, 1280-en.
    stub = await startStub(true, true);
    for (const s of SIZES) {
      const opened = await openTasksPage(browser, stub, s);
      const { ctx, page, errors, external, taskPosts } = opened;
      const wantTheme = s.light ? 'light' : 'dark';
      check((await page.evaluate(() => document.documentElement.dataset.theme)) === wantTheme, `${s.name}: theme is ${wantTheme}`);
      check((await page.locator('[data-task-box]').count()) === 1, `${s.name}: task box visible`);
      check((await page.locator('[data-task-plus]').count()) === 1, `${s.name}: + button visible`);

      const checkEmptyTray = await page.evaluate(() => {
        const tray = document.querySelector('[data-task-tray]');
        return tray ? Math.round(tray.getBoundingClientRect().height) : 0;
      });
      check(checkEmptyTray === 0, `${s.name}: empty tray adds no height`, String(checkEmptyTray));

      // Add a made-up text file and a picture; wait for chips to render.
      await page.locator('[data-task-file-input]').setInputFiles([
        { name: 'notes.txt', mimeType: 'text/plain', buffer: Buffer.from('Shelf notes') },
        { name: 'lemon.png', mimeType: 'image/png', buffer: TINYPNG },
      ]);
      let readyChips = 0;
      for (let i = 0; i < 100; i += 1) {
        readyChips = await page.locator('[data-task-file="ready"]').count();
        if (readyChips === 2) break;
        await wait(100);
      }
      await wait(150);
      check(readyChips === 2 && (await page.locator('[data-task-file]').count()) === 2, `${s.name}: 2 waiting file chips shown`, String(readyChips));

      // Measure touch targets on +, Talk, Send, and chip remove buttons (plus overflow).
      const geom = await page.evaluate(() => {
        const btns = [...document.querySelectorAll('[data-task-plus], [data-task-speak], [data-task-send], [data-task-file-remove]')].filter((b) => b.getClientRects().length);
        const small = btns.map((b) => {
          const r = b.getBoundingClientRect();
          return { label: b.getAttribute('aria-label') || b.textContent.trim(), w: Math.round(r.width), h: Math.round(r.height) };
        }).filter((x) => x.h < 43.5 || x.w < 43.5);
        return { overflow: document.documentElement.scrollWidth - document.documentElement.clientWidth, small };
      });
      const checkBoxAndRemovables = async (stage) => {
        const res = await page.evaluate(() => {
          const head = document.querySelector('header.top');
          const box = document.querySelector('[data-task-box]').getBoundingClientRect();
          const textarea = document.querySelector('[data-task-box] textarea').getBoundingClientRect();
          const headBottom = head ? head.getBoundingClientRect().bottom : 0;
          const hits = [...document.querySelectorAll('[data-task-file-remove]')].map((el) => {
            el.scrollIntoView({ block: 'center' });
            const r = el.getBoundingClientRect();
            const cx = r.left + r.width / 2;
            const cy = r.top + r.height / 2;
            const topEl = document.elementFromPoint(cx, cy);
            return {
              label: el.getAttribute('aria-label') || el.textContent.trim(),
              inView: r.top >= headBottom - 0.5 && r.bottom <= innerHeight + 0.5,
              hitSelf: !!topEl && (topEl === el || el.contains(topEl)),
              hitTag: topEl ? `${topEl.tagName.toLowerCase()}.${String(topEl.className || '').trim().split(/\s+/).slice(0, 2).join('.')}` : 'none',
            };
          });
          return {
            hasHead: !!head,
            headBottom: Math.round(headBottom),
            boxTop: Math.round(box.top),
            boxBottom: Math.round(box.bottom),
            words: [Math.round(textarea.width), Math.round(textarea.height)],
            sees: innerHeight,
            hits,
          };
        });
        check(
          res.hasHead
            && res.words[0] >= 90
            && res.boxTop >= res.headBottom - 0.5
            && res.hits.every((h) => h.inView && h.hitSelf),
          `${s.name} (${stage}): box below header, room for his words, every × pressable`,
          JSON.stringify(res),
        );
      };
      await checkBoxAndRemovables('2 files');
      check(geom.overflow <= 1, `${s.name}: no sideways overflow with chips`, String(geom.overflow));
      if (s.phone) check(geom.small.length === 0, `${s.name}: +, Talk, Send >= 44px`, JSON.stringify(geom.small));
      await page.screenshot({ path: path.join(OUT, `tasks-files-${s.name}.png`), fullPage: false });

      if (s.name === '320-de-200') {
        // Prove useTrayReveal scrolls the voice bar back into sight after scrolling the tray down.
        const scrolledBefore = await page.evaluate(() => {
          const tray = document.querySelector('[data-task-tray]');
          if (!tray) return { ok: false, scrollTop: 0, scrollHeight: 0, clientHeight: 0 };
          tray.scrollTop = tray.scrollHeight;
          return { ok: tray.scrollTop > 0, scrollTop: Math.round(tray.scrollTop), scrollHeight: Math.round(tray.scrollHeight), clientHeight: Math.round(tray.clientHeight) };
        });
        check(scrolledBefore.ok, `${s.name}: tray scrolled down before Talk`, JSON.stringify(scrolledBefore));
        await page.locator('[data-task-speak="off"]').click();
        await page.locator('[data-task-hear-bar]').waitFor({ timeout: 8000 });
        await wait(120);
        const revealed = await page.evaluate(() => {
          const tray = document.querySelector('[data-task-tray]');
          const bar = document.querySelector('[data-task-hear-bar]');
          if (!tray || !bar) return { ok: false, reason: 'missing' };
          const tr = tray.getBoundingClientRect();
          const br = bar.getBoundingClientRect();
          return { ok: tray.scrollTop === 0 && br.top >= tr.top - 0.5 && br.bottom <= tr.bottom + 0.5, scrollTop: Math.round(tray.scrollTop), tray: [Math.round(tr.top), Math.round(tr.bottom)], bar: [Math.round(br.top), Math.round(br.bottom)] };
        });
        check(revealed.ok, `${s.name}: Talk scrolls voice bar into view inside tray`, JSON.stringify(revealed));
        await page.locator('[data-task-hear-cancel]').click();
        await wait(150);
      }

      // Remove one file chip.
      await page.locator('[data-task-file-remove]').first().click();
      await wait(200);
      check((await page.locator('[data-task-file]').count()) === 1, `${s.name}: removing chip leaves 1`);

      // Refused PDF shows its sentence with no retry button.
      await page.locator('[data-task-file-input]').setInputFiles([
        { name: 'receipt.pdf', mimeType: 'application/pdf', buffer: Buffer.from('%PDF-1.4\n%%EOF\n') },
      ]);
      await page.locator('[data-task-file="pdf_not_yet"]').waitFor({ timeout: 8000 });
      check(s.pdfText.test(await page.locator('[data-task-file="pdf_not_yet"]').innerText()), `${s.name}: PDF refused with clear sentence`);
      check((await page.locator('[data-task-file="pdf_not_yet"] [data-task-file-retry]').count()) === 0, `${s.name}: PDF refusal offers no retry`);
      await checkBoxAndRemovables('after refused PDF');
      if (s.name === '320-de-200') {
        await page.screenshot({ path: path.join(OUT, `tasks-files-${s.name}-pdf.png`), fullPage: false });
      }

      // Clear waiting chips before testing voice on 390-en.
      while (await page.locator('[data-task-file-remove]').count()) {
        await page.locator('[data-task-file-remove]').first().click();
        await wait(120);
      }
      if (s.name === '390-en') {
        const postsBefore = taskPosts.length;
        await page.locator('[data-task-speak="off"]').click();
        await page.locator('[data-task-hear-bar]').waitFor({ timeout: 8000 });
        const hearInTray = await page.evaluate(() => {
          const tray = document.querySelector('[data-task-tray]');
          const bar = document.querySelector('[data-task-hear-bar]');
          if (!tray || !bar) return { ok: false, reason: 'missing' };
          const tr = tray.getBoundingClientRect();
          const br = bar.getBoundingClientRect();
          return { ok: br.top >= tr.top - 0.5 && br.bottom <= tr.bottom + 0.5, tray: [Math.round(tr.top), Math.round(tr.bottom)], bar: [Math.round(br.top), Math.round(br.bottom)] };
        });
        check(hearInTray.ok, `${s.name}: voice bar visible inside tray`, JSON.stringify(hearInTray));
        // hearing.ts drops clips shorter than 0.3 s (SHORTEST_BYTES).
        await wait(900);
        await page.locator('[data-task-speak="listening"]').click();
        let val = '';
        for (let i = 0; i < 80; i += 1) {
          val = await page.locator('[data-task-box] textarea').inputValue();
          if (val.includes('Check the garden hose')) break;
          await wait(100);
        }
        const hearWhy = await page.locator('[data-task-hear-why]').getAttribute('data-task-hear-why').catch(() => null);
        check(val.includes('Check the garden hose'), `${s.name}: voice words land in box`, JSON.stringify({ val, hearWhy }));
        check(taskPosts.length === postsBefore, `${s.name}: voice does not auto-send`, `${taskPosts.length}`);
      }

      check(errors.length === 0, `${s.name}: zero page errors`, errors.join('; '));
      check(external.length === 0, `${s.name}: zero external requests`, external.join('; '));
      await ctx.close();
    }

    // 3. Real built-app screenshot of a version viewer inside an open task (390 dark).
    const verTaskId = '11111111-2222-4333-8444-555555555555';
    await stub.door({
      taskFlags: { versions: true },
      tasks: [
        ['add', 'Balcony planter plan', verTaskId],
        ['ends', verTaskId, 'First draft: place herbs on the sunny rail and basil near the kitchen window.'],
        ['is', verTaskId, 'working'],
        ['ends', verTaskId, 'Updated plan: two cedar boxes, basil and mint in shade, rosemary in full sun.'],
      ],
    });
    const ver = await openTasksPage(browser, stub, { width: 390, height: 844, phone: true, locale: 'en-GB' });
    const madeBody = 'Cedar box plan: basil and mint in shade, rosemary in full sun.';
    let madeMode = 'ok';
    await ver.page.route('**/api/novie-tab/task-version*', async (route) => {
      await route.fulfill({
        status: 200,
        contentType: 'application/json',
        body: JSON.stringify({
          task: verTaskId,
          version: 1,
          round: 1,
          at: Date.now() - 3600_000,
          text: 'First draft: place herbs on the sunny rail and basil near the kitchen window.',
          cut: false,
          kept: false,
          gone: false,
          file_count: 2,
          files: [
            { made: 'made-plan-1', name: 'plan.txt', type: 'text/plain', size: Buffer.byteLength(madeBody) },
            { made: 'made-plan-2', name: 'notes.txt', type: 'text/plain', size: Buffer.byteLength(madeBody) },
          ],
        }),
      });
    });
    await ver.page.route('**/api/novie-tab/made*', async (route) => {
      const id = new URL(route.request().url()).searchParams.get('made');
      if (id === 'made-plan-2') {
        await route.abort('failed');
        return;
      }
      if (madeMode === 'gone') {
        await route.fulfill({
          status: 404,
          contentType: 'application/json',
          body: JSON.stringify({ event: 'error', code: 'not_found' }),
        });
        return;
      }
      await route.fulfill({
        status: 200,
        contentType: 'text/plain; charset=utf-8',
        body: madeBody,
      });
    });
    await ver.page.evaluate((id) => { window.location.hash = `#/agents/our-tasks/${id}`; }, verTaskId);
    await ver.page.locator('[data-version-open="1"]').waitFor({ timeout: 15000 });
    await ver.page.locator('[data-version-open="1"]').click();
    await ver.page.locator('[data-version-viewer="1"]').waitFor({ timeout: 10000 });
    await ver.page.locator('[data-version-not-kept]').waitFor({ timeout: 10000 });
    const notKeptText = await ver.page.locator('[data-version-not-kept]').innerText();
    check(/Novie keeps this version\. It isn’t saved in this app\./.test(notKeptText) && !/\bdoor\b/i.test(notKeptText), 'real task version: plain copy without door', notKeptText);
    const openBtn = ver.page.locator('[data-version-file-open="made-plan-1"]');
    const saveBtn = ver.page.locator('[data-version-file-save="made-plan-1"]');
    check((await openBtn.count()) === 1 && (await saveBtn.count()) === 1, 'real task version: Open file and Save file buttons shown');
    const fileGap = await ver.page.evaluate(() => {
      const meta = document.querySelector('[data-version-file="made-plan-1"] .nxv-file-meta');
      const acts = document.querySelector('[data-version-file="made-plan-1"] .nxv-file-acts');
      if (!meta || !acts) return { ok: false, gap: -1 };
      const gap = Math.round(acts.getBoundingClientRect().top - meta.getBoundingClientRect().bottom);
      return { ok: gap >= 0 && gap < 32, gap };
    });
    check(fileGap.ok, 'real task version: no vertical hole between meta and Open file', JSON.stringify(fileGap));
    const btnHeights = await ver.page.evaluate(() => {
      const done = document.querySelector('[data-task-done]');
      const nq = document.querySelector('[data-version-not-quite]');
      if (!done || !nq) return { ok: false, doneH: -1, nqH: -1 };
      const doneH = Math.round(done.getBoundingClientRect().height);
      const nqH = Math.round(nq.getBoundingClientRect().height);
      return { ok: Math.abs(doneH - nqH) <= 1 && doneH <= 46, doneH, nqH };
    });
    check(btnHeights.ok, 'real task version: Done and Not quite same height', JSON.stringify(btnHeights));
    const verOverflow = await ver.page.evaluate(() => document.documentElement.scrollWidth - document.documentElement.clientWidth);
    check(verOverflow <= 1, 'real task version: no sideways overflow', String(verOverflow));
    await ver.page.locator('[data-version-viewer="1"]').scrollIntoViewIfNeeded();
    await wait(250);
    await ver.page.screenshot({ path: path.join(OUT, 'versions-390-real-task.png'), fullPage: false });
    // Press Open file once and verify the made viewer opens with the file contents.
    await openBtn.click();
    await ver.page.locator('[data-novie-made-open="here"]').waitFor({ timeout: 8000 });
    const viewerText = await ver.page.locator('[data-novie-made-open="here"]').innerText();
    check(viewerText.includes(madeBody), 'real task version: Open file opens made viewer with exact text', viewerText.slice(0, 80));
    await ver.page.keyboard.press('Escape');
    await ver.page.locator('[data-novie-made-open]').waitFor({ state: 'hidden', timeout: 8000 });
    // Save file when server reports 404 not_found -> "This file is gone." and both buttons aria-disabled.
    madeMode = 'gone';
    await saveBtn.click();
    await ver.page.locator('[data-version-file="made-plan-1"] [data-version-file-status="gone"]').waitFor({ timeout: 8000 });
    const goneText = await ver.page.locator('[data-version-file="made-plan-1"] [data-version-file-status="gone"]').innerText();
    check(/This file is gone\./.test(goneText), 'real task version: Save 404 shows gone sentence', goneText);
    check(
      (await openBtn.getAttribute('aria-disabled')) === 'true' && (await saveBtn.getAttribute('aria-disabled')) === 'true',
      'real task version: gone disables Open and Save with aria-disabled',
    );
    // Save file when server does not answer -> "It couldn’t be fetched."
    await ver.page.locator('[data-version-file-save="made-plan-2"]').click();
    await ver.page.locator('[data-version-file="made-plan-2"] [data-version-file-status="lost"]').waitFor({ timeout: 8000 });
    const lostText = await ver.page.locator('[data-version-file="made-plan-2"] [data-version-file-status="lost"]').innerText();
    check(/It couldn’t be fetched\./.test(lostText), 'real task version: Save network failure shows lost sentence', lostText);
    // Open the Not quite note box and check Done height + shot.
    await ver.page.locator('[data-version-not-quite]').click();
    await ver.page.locator('[data-version-note]').waitFor({ timeout: 8000 });
    const doneAfterNote = await ver.page.evaluate(() => {
      const done = document.querySelector('[data-task-done]');
      return done ? Math.round(done.getBoundingClientRect().height) : -1;
    });
    check(doneAfterNote > 0 && doneAfterNote <= 46, 'real task version: Done stays 44px with note open', String(doneAfterNote));
    await ver.page.locator('[data-version-note]').scrollIntoViewIfNeeded();
    await wait(200);
    await ver.page.screenshot({ path: path.join(OUT, 'versions-390-real-task-note.png'), fullPage: false });
    check(ver.errors.length === 0, 'real task version: zero page errors', ver.errors.join('; '));
    await ver.ctx.close();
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
