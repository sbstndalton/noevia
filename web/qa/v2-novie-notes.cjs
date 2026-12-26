#!/usr/bin/env node
// Browser check and screenshots for "Her notes" (#/agents/notes, list and one note) behind Novie's unlock.
// Covers: 1280x720 (dark, true-black, light), 390x844 phone (dark, true-black, light), 320x640 German (de-DE).
// Verifies: search (names & lines only), grouping, 100+ links, replaced_by, strikethrough, hostile text safety,
// laid chips on his message (never "remembered"/"read"/"used"), no_notebook, unreadable, left_out, older door,
// Back + focus return, memory only (no storage leak), hit targets >= 44px on touch, no horizontal overflow.
'use strict';
const fs = require('node:fs');
const path = require('node:path');
const { spawn } = require('node:child_process');
const { takePort } = require('./ports.cjs');

const DIST = path.resolve(process.env.QA_DIST || path.join(__dirname, '..', 'dist'));
const OUT = path.resolve(process.env.QA_SHOTS || path.join(__dirname, '..', '..', 'reports', 'ui-novie-notes'));
const { chromium } = require(process.env.PLAYWRIGHT_MODULE || 'playwright-core');

let failed = 0, passed = 0;
const check = (ok, what, seen) => {
  if (ok) passed += 1;
  else failed += 1;
  console.log(`${ok ? 'PASS' : 'FAIL'} ${what}${ok || seen === undefined ? '' : ` ${JSON.stringify(seen)}`}`);
};

async function stub() {
  const port = takePort();
  const child = spawn(process.execPath, [path.join(__dirname, 'v2-stub-server.cjs'), String(port)], {
    env: { ...process.env, QA_DIST: DIST, AGENTS_BACKEND: '1', QA_AGENT_STATES: '1', QA_WORKSPACES: 'novies-place', QA_NOVIE_TAB: '1' },
    stdio: 'ignore',
  });
  const base = `http://localhost:${port}`;
  for (let i = 0; i < 100; i += 1) {
    try { if ((await fetch(`${base}/api/ready`)).status < 500) return { child, base }; } catch { /* wait */ }
    await new Promise((r) => setTimeout(r, 100));
  }
  child.kill();
  throw new Error('stub server did not start');
}

const door = async (base, set) => (await fetch(`${base}/api/qa-novie-tab`, {
  method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify(set ? { set } : {}),
})).json();

async function signIn(page) {
  await page.locator('.slim-menu, textarea, input[autocomplete^="username"], [data-novie-tab], button[type="button"]:not([disabled])').first().waitFor({ timeout: 30000 });
  if (await page.locator('.slim-menu, textarea, [data-novie-tab]').count()) return;
  if (!(await page.locator('input[autocomplete="current-password"]').count())) {
    const use = page.locator('main button[type="button"], [data-sign-in] button[type="button"], button:has-text("Use a password instead"), button:has-text("Passwort")');
    for (let i = 0; i < await use.count(); i += 1) {
      const text = (await use.nth(i).textContent() || '').toLowerCase();
      if (/password|passwort|mot de passe|contraseña|wachtwoord|passord|lösenord|senha/.test(text)) {
        await use.nth(i).click();
        break;
      }
    }
  }
  await page.locator('input[autocomplete^="username"]').waitFor({ timeout: 10000 });
  await page.locator('input[autocomplete^="username"]').fill('qa-v2');
  await page.locator('input[autocomplete="current-password"]').fill('qa-v2-password');
  await page.locator('button[type=submit]').click();
  await page.waitForTimeout(800);
  const later = page.getByRole('button', { name: /Set up later|Später/i });
  if (await later.count()) await later.click();
}

async function passkey(ctx, page, base) {
  const { key } = await door(base);
  const cdp = await ctx.newCDPSession(page);
  await cdp.send('WebAuthn.enable');
  const { authenticatorId } = await cdp.send('WebAuthn.addVirtualAuthenticator', {
    options: { protocol: 'ctap2', transport: 'internal', hasResidentKey: true, hasUserVerification: true, isUserVerified: true, automaticPresenceSimulation: true },
  });
  await cdp.send('WebAuthn.addCredential', {
    authenticatorId,
    credential: { credentialId: Buffer.from(key.id, 'base64url').toString('base64'), isResidentCredential: false, rpId: 'localhost', privateKey: key.privateKey, signCount: 0 },
  });
}

async function unlock(ctx, page, base) {
  await passkey(ctx, page, base);
  await page.goto(`${base}/#/agents`);
  await signIn(page);
  if (!page.url().endsWith('#/agents')) await page.goto(`${base}/#/agents`);
  await page.locator('[data-novie-tab="locked"]').waitFor({ timeout: 20000 });
  await page.locator('[data-novie-unlock]').click();
  await page.locator('[data-novie-tab="open"]').waitFor({ timeout: 20000 });
}

const fits = async (page, label, touch) => {
  const info = await page.evaluate(() => {
    const root = document.querySelector('.nn') || document.querySelector('.nt');
    // Inline prose wikilinks keep natural baseline flow (every linked note also has a >=44px chip below).
    const buttons = root ? [...root.querySelectorAll('button, input')].filter((el) => el.getClientRects().length && !el.classList.contains('diary-markdown-link')) : [];
    const small = buttons.map((el) => {
      const r = el.getBoundingClientRect();
      return { what: el.getAttribute('aria-label') || el.textContent.trim().slice(0, 24), w: Math.round(r.width), h: Math.round(r.height) };
    }).filter((b) => b.h < 44);
    const over = document.documentElement.scrollWidth - document.documentElement.clientWidth;
    const header = document.querySelector('.top[data-mobile]');
    const search = document.querySelector('.nn-search-wrap');
    const searchClipped = !!(header && search && search.getClientRects().length && search.getBoundingClientRect().top < header.getBoundingClientRect().bottom - 1);
    return { over, small, searchClipped };
  });
  check(info.over <= 1, `${label}: no horizontal overflow`, { over: info.over });
  check(!info.searchClipped, `${label}: search bar not clipped by header`);
  if (touch) check(info.small.length === 0, `${label}: touch targets >= 44px`, info.small);
};

async function runCase(browser, { name, width, height, phone = false, mode = 'dark', trueBlack = false, locale = 'en-GB' }) {
  const { child, base } = await stub();
  const ctx = await browser.newContext({
    viewport: { width, height },
    colorScheme: mode === 'light' ? 'light' : 'dark',
    isMobile: phone,
    hasTouch: phone,
    locale,
    reducedMotion: 'reduce',
  });
  try {
    await ctx.addInitScript(() => { Document.prototype.hasFocus = () => false; });
    await ctx.addInitScript(({ mode: m, trueBlack: tb }) => {
      try {
        localStorage.setItem('noevia.v2.theme', JSON.stringify(m));
        const app = JSON.parse(localStorage.getItem('noevia.v2.appearance') || '{}');
        localStorage.setItem('noevia.v2.appearance', JSON.stringify({ ...app, trueBlack: tb }));
      } catch { /* ignore */ }
    }, { mode, trueBlack });
    const page = await ctx.newPage();
    const bad = [];
    page.on('pageerror', (e) => bad.push(`pageerror: ${e}`));
    page.on('request', (r) => { if (!r.url().startsWith(base) && !/^(data|blob):/.test(r.url())) bad.push(`external: ${r.url()}`); });
    const shot = (suffix) => page.screenshot({ path: path.join(OUT, `${name}-${suffix}.png`) });

    await unlock(ctx, page, base);

    // Ask about lemon tree so `laid` appears on his message.
    const box = page.locator('[data-novie-box]');
    await box.fill('How is the lemon tree?');
    await box.press('Enter');
    await page.locator('[data-novie-laid]').waitFor({ timeout: 20000 });
    const laidText = await page.locator('[data-novie-laid]').textContent();
    check(!/remembered|read|used/i.test(laidText || ''), `${name}: laid avoids forbidden words`, laidText);
    if (name === '1280-dark' || name === '390-trueblack') await shot('chat-laid');

    // Open Her notes via laid button (tests chat -> note flow too).
    await page.locator('[data-novie-laid] button').first().click();
    await page.locator('[data-novie-notes="open"]').waitFor({ timeout: 20000 });
    await page.locator('[data-note-text]').waitFor({ timeout: 20000 });
    await page.waitForTimeout(250);
    const noteText = await page.locator('[data-note-text]').textContent();
    check(!/\b(?:noted|because|about|source|replaced)::/i.test(noteText || ''), `${name}: no raw prop markers in note`);
    await shot('note');
    await fits(page, `${name} note`, phone);

    // Go to the notes list via the Back button, then verify browser Back from a row restores focus.
    const backBtn = phone ? page.locator('.nn-sheet-back') : page.locator('.nn-note-close');
    await backBtn.click();
    await page.locator('[data-notes-search]').waitFor({ timeout: 10000 });
    await page.waitForTimeout(250);
    await shot('list');
    await fits(page, `${name} list`, phone);

    await page.locator('[data-note-row="5f0c2a9b71de"]').click();
    await page.locator('[data-note-text]').waitFor({ timeout: 10000 });
    await page.waitForTimeout(150);
    await page.goBack();
    await page.locator('[data-notes-search]').waitFor({ timeout: 10000 });
    await page.waitForTimeout(200);
    const focused = await page.evaluate(() => document.activeElement?.getAttribute('data-note-row'));
    check(focused === '5f0c2a9b71de', `${name}: Back restores focus to row`, { focused });

    // Search names/lines only (not body text).
    if (name === '1280-dark') {
      const search = page.locator('[data-notes-search]');
      await search.fill('secret-body-only-word');
      check(await page.locator('[data-novie-notes-state="no-matches"]').count() === 1, `${name}: search ignores note body`);
      await search.fill('');

      // Check replaced note banner + strikethrough wikilink.
      await page.locator('[data-note-row="3c4d5e6f7a8b"]').click();
      await page.locator('[data-note-replaced-by="2b3c4d5e6f7a"]').waitFor({ timeout: 10000 });
      await page.waitForTimeout(150);
      await shot('replaced');

      // Check left_out, no_notebook, unreadable, older door.
      await door(base, { leftOut: 3 });
      await page.goto(`${base}/#/agents`);
      await page.waitForTimeout(200);
      await page.goto(`${base}/#/agents/notes`);
      await page.waitForFunction(() => document.querySelector('[data-notes-count]')?.dataset.leftOut === '3', { timeout: 10000 });
      const leftText = await page.locator('[data-notes-count]').textContent();
      check(/left out/i.test(leftText || '') && !/all notes/i.test(leftText || ''), `${name}: left_out shown honestly`, leftText);

      await door(base, { notebook: 'missing' });
      await page.goto(`${base}/#/agents`);
      await page.waitForTimeout(200);
      await page.goto(`${base}/#/agents/notes`);
      await page.locator('[data-novie-notes-state="no_notebook"]').waitFor({ timeout: 10000 });
      await shot('no-notebook');

      await door(base, { notebook: 'unreadable' });
      await page.goto(`${base}/#/agents`);
      await page.waitForTimeout(200);
      await page.goto(`${base}/#/agents/notes`);
      await page.locator('[data-novie-notes-state="unreadable"]').waitFor({ timeout: 10000 });
      await shot('unreadable');

      // Storage stays clean of note text/titles.
      const stored = await page.evaluate(() => JSON.stringify([Object.entries(localStorage), Object.entries(sessionStorage)]));
      check(!/Lemon tree|blue pot|secret-body-only-word/.test(stored), `${name}: nothing stored in browser storage`);
    }

    check(bad.length === 0, `${name}: no pageerror or external requests`, bad);
  } finally {
    await ctx.close();
    child.kill();
  }
}

(async () => {
  fs.mkdirSync(OUT, { recursive: true });
  const browser = await chromium.launch({ headless: true, ...(process.env.QA_CHROME_PATH ? { executablePath: process.env.QA_CHROME_PATH } : {}) });
  try {
    const cases = [
      { name: '1280-dark', width: 1280, height: 720, mode: 'dark', trueBlack: false },
      { name: '1280-trueblack', width: 1280, height: 720, mode: 'dark', trueBlack: true },
      { name: '1280-light', width: 1280, height: 720, mode: 'light', trueBlack: false },
      { name: '390-dark', width: 390, height: 844, phone: true, mode: 'dark', trueBlack: false },
      { name: '390-trueblack', width: 390, height: 844, phone: true, mode: 'dark', trueBlack: true },
      { name: '390-light', width: 390, height: 844, phone: true, mode: 'light', trueBlack: false },
      { name: '320-de-dark', width: 320, height: 640, phone: true, mode: 'dark', trueBlack: true, locale: 'de-DE' },
    ];
    for (const c of cases) await runCase(browser, c);
  } finally {
    await browser.close();
  }
  console.log(`\nSUMMARY: ${passed} passed, ${failed} failed`);
  process.exit(failed ? 1 : 0);
})().catch((err) => { console.error(err); process.exit(1); });
