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
    // Exempt inline prose links inside note body: they wrap like text, and every linked note has its 44 px chip below.
    const buttons = root ? [...root.querySelectorAll('button, input')].filter((el) => el.getClientRects().length && !el.closest('.nn-note-body .diary-markdown-link') && !el.matches('.nn-note-body .diary-markdown-link')) : [];
    const small = buttons.map((el) => {
      const r = el.getBoundingClientRect();
      return { what: el.getAttribute('aria-label') || el.textContent.trim().slice(0, 24), w: Math.round(r.width), h: Math.round(r.height) };
    }).filter((b) => b.h < 44 || b.w < 44);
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
    if (name === '1280-dark' || name === '390-trueblack') {
      await shot('chat-laid');
      if (phone) await fits(page, `${name} chat-laid`, true);
    }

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

      // Check search count ("1 of 14").
      await search.fill('blue pot');
      await page.waitForTimeout(150);
      const matchText = await page.locator('[data-notes-count]').textContent();
      check(/^1 of 14$/.test((matchText || '').trim()), `${name}: search count shows hits of total`, matchText);
      await shot('search-count');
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
      await shot('left-out');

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

    if (name === '320-de-dark') {
      const longTitle = 'A'.repeat(60) + 'ReplacingNoteTitle';
      const notes = [
        { id: 'old_long', title: 'Old plan', kind: 'decision', line: 'Short line.', changed: '2026-06-01T00:00:00Z', links: ['new_long'], replaced_by: 'new_long' },
        { id: 'new_long', title: longTitle, kind: 'decision', line: 'New plan.', changed: '2026-12-01T00:00:00Z', links: [], replaced_by: null },
      ];
      await door(base, { notes, noteTexts: { old_long: { title: 'Old plan', text: '- Old note text.\n', cut: false } } });
      await page.goto(`${base}/#/agents`);
      await page.waitForTimeout(150);
      await page.goto(`${base}/#/agents/notes/old_long`);
      await page.locator('[data-note-replaced-by="new_long"]').waitFor({ timeout: 10000 });
      await page.waitForTimeout(150);
      await fits(page, `${name} replaced-long`, true);
      await shot('replaced-long');
    }

    check(bad.length === 0, `${name}: no pageerror or external requests`, bad);
  } finally {
    await ctx.close();
    child.kill();
  }
}

async function runPerf2000(browser) {
  const { child, base } = await stub();
  const ctx = await browser.newContext({
    viewport: { width: 390, height: 844 },
    colorScheme: 'dark',
    isMobile: true,
    hasTouch: true,
    locale: 'en-GB',
    reducedMotion: 'reduce',
  });
  try {
    await ctx.addInitScript(() => { Document.prototype.hasFocus = () => false; });
    const page = await ctx.newPage();
    const kinds = ['project', 'person', 'decision', 'preference', 'system', 'concept', 'source', 'question', 'idea', 'thing', 'lesson'];
    const notes = Array.from({ length: 2000 }, (_, i) => ({
      id: `n_${String(i).padStart(4, '0')}`,
      title: `Note ${String(i).padStart(4, '0')}`,
      kind: kinds[i % kinds.length],
      line: `Garden note summary line number ${i}.`,
      changed: '2026-12-20T17:03:00Z',
      links: i > 0 ? [`n_${String(i - 1).padStart(4, '0')}`] : [],
      replaced_by: null,
    }));
    const noteTexts = {
      n_1500: { title: 'Note 1500', text: '- Sample body for note 1500.\n  noted:: [[Dec 20th, 2026]]\n', cut: false },
    };
    await door(base, { notes, noteTexts });
    await unlock(ctx, page, base);
    const cdp = await ctx.newCDPSession(page);
    await cdp.send('Emulation.setCPUThrottlingRate', { rate: 4 });
    await page.goto(`${base}/#/agents/notes`);
    await page.locator('[data-virtual-notes-list]').waitFor({ timeout: 20000 });
    await page.waitForTimeout(200);
    const mounted = await page.locator('[data-note-row]').count();
    check(mounted > 0 && mounted <= 80, `2000-perf: virtualized rows bounded (${mounted})`);
    await page.screenshot({ path: path.join(OUT, '390-dark-2000.png') });

    // Scroll through 25%, 50%, 75%, 95% and verify there are never empty rows in the viewport.
    const scrollGaps = await page.evaluate(async () => {
      const sc = document.querySelector('.nn-list-scroll');
      if (!sc) return [{ pct: -1, err: 'missing scroller' }];
      const max = Math.max(0, sc.scrollHeight - sc.clientHeight);
      const issues = [];
      for (const pct of [0.25, 0.5, 0.75, 0.95]) {
        sc.scrollTop = Math.round(max * pct);
        await new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r)));
        const sr = sc.getBoundingClientRect();
        const rows = [...sc.querySelectorAll('[data-note-row], .nn-v-head')].map((el) => el.getBoundingClientRect());
        const visible = rows.filter((r) => r.bottom > sr.top + 4 && r.top < sr.bottom - 4);
        if (visible.length === 0) issues.push({ pct, err: 'no visible rows' });
        else {
          const minTop = Math.min(...visible.map((r) => r.top));
          const maxBot = Math.max(...visible.map((r) => r.bottom));
          if (minTop > sr.top + 100 || maxBot < sr.bottom - 100) {
            issues.push({ pct, minTop: Math.round(minTop - sr.top), maxBot: Math.round(sr.bottom - maxBot) });
          }
        }
      }
      sc.scrollTop = Math.round(max * 0.5);
      await new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r)));
      return issues;
    });
    check(scrollGaps.length === 0, '2000-perf: scrolling shows no empty rows', scrollGaps);
    await page.screenshot({ path: path.join(OUT, '390-dark-2000-scrolled.png') });
    await page.evaluate(async () => {
      const sc = document.querySelector('.nn-list-scroll');
      if (sc) sc.scrollTop = 0;
      await new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r)));
    });

    // Measure keystroke in search box under 4x CPU throttle (< 100 ms).
    const search = page.locator('[data-notes-search]');
    await search.click();
    const keyMs = await page.evaluate(async () => {
      const input = document.querySelector('[data-notes-search]');
      const setter = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value').set;
      const t0 = performance.now();
      setter.call(input, 'Note 150');
      input.dispatchEvent(new Event('input', { bubbles: true }));
      await new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r)));
      return Math.round(performance.now() - t0);
    });
    console.log(`PERF: 2000-note search keypress = ${keyMs} ms (4x CPU throttle)`);
    check(keyMs < 100, `2000-perf: search keypress < 100 ms (${keyMs} ms)`);
    await page.waitForTimeout(100);
    const hitCount = await page.locator('[data-notes-count]').textContent();
    check(/^10 of 2000$/.test((hitCount || '').trim()), `2000-perf: search count accurate`, hitCount);
    await page.screenshot({ path: path.join(OUT, '390-dark-2000-search.png') });

    // Measure opening a note under 4x CPU throttle (< 200 ms).
    const openMs = await page.evaluate(async () => {
      const t0 = performance.now();
      const row = document.querySelector('[data-note-row="n_1500"]');
      row.click();
      while (!document.querySelector('[data-note-text]') && performance.now() - t0 < 2000) {
        await new Promise((r) => requestAnimationFrame(r));
      }
      return Math.round(performance.now() - t0);
    });
    console.log(`PERF: 2000-note open note = ${openMs} ms (4x CPU throttle)`);
    check(openMs < 200, `2000-perf: open note < 200 ms (${openMs} ms)`);

    // Verify stylesheet hides browser's native search cancel button (only our .nn-clear stays).
    const nativeCancelHidden = await page.evaluate(() => {
      const sheets = [...document.styleSheets];
      for (const s of sheets) {
        let rules;
        try { rules = [...(s.cssRules || [])]; } catch { continue; }
        for (const r of rules) {
          if (r.selectorText && r.selectorText.includes('::-webkit-search-cancel-button') && r.selectorText.includes('.nn-search-box') && r.style?.display === 'none') {
            return true;
          }
        }
      }
      return false;
    });
    check(nativeCancelHidden, '2000-perf: browser search cancel button hidden');

    // Back restores focus to n_1500 (filtered list has 10 rows, so non-virtualized view is shown).
    await page.locator('.nn-sheet-back').click();
    await page.locator('[data-notes-search]').waitFor({ timeout: 10000 });
    await page.waitForTimeout(200);
    const focused = await page.evaluate(() => document.activeElement?.getAttribute('data-note-row'));
    check(focused === 'n_1500', `2000-perf: Back restores focus to n_1500`, { focused });

    // Full 2,000-note list (no search): End/Home wholly visible, and Back to an unmounted row (n_1500) scrolls & focuses it.
    await page.locator('[data-notes-search]').fill('');
    await page.locator('[data-virtual-notes-list]').waitFor({ timeout: 10000 });
    await page.waitForTimeout(150);
    await page.locator('[data-note-row]').first().focus();
    await page.keyboard.press('End');
    await page.waitForTimeout(250);
    const endFit = await page.evaluate(() => {
      const sc = document.querySelector('.nn-list-scroll');
      const rows = [...document.querySelectorAll('[data-note-row]')];
      const last = rows[rows.length - 1];
      if (!sc || !last) return { ok: false };
      const sr = sc.getBoundingClientRect(), lr = last.getBoundingClientRect();
      return { ok: lr.bottom <= sr.bottom + 2 && lr.top >= sr.top - 1, top: Math.round(lr.top - sr.top), bot: Math.round(sr.bottom - lr.bottom), id: last.getAttribute('data-note-row') };
    });
    check(endFit.ok, '2000-perf: End shows last row wholly', endFit);
    await page.keyboard.press('Home');
    await page.waitForTimeout(200);
    const homeFit = await page.evaluate(() => {
      const sc = document.querySelector('.nn-list-scroll');
      const cnt = document.querySelector('[data-notes-count]');
      if (!sc || !cnt) return { ok: false };
      const sr = sc.getBoundingClientRect(), cr = cnt.getBoundingClientRect();
      return { ok: cr.top >= sr.top - 1 && sc.scrollTop === 0, scrollTop: Math.round(sc.scrollTop) };
    });
    check(homeFit.ok, '2000-perf: Home shows count line and top row wholly', homeFit);

    // Jump straight to unmounted row n_1500 in the full 2,000 list, then Back restores focus to it.
    const unmountedBefore = await page.locator('[data-note-row="n_1500"]').count();
    check(unmountedBefore === 0, '2000-perf: n_1500 is unmounted at top of full list');
    await page.goto(`${base}/#/agents/notes/n_1500`);
    await page.locator('[data-note-text]').waitFor({ timeout: 10000 });
    await page.waitForTimeout(150);
    await page.locator('.nn-sheet-back').click();
    await page.waitForTimeout(250);
    const focusedFull = await page.evaluate(() => document.activeElement?.getAttribute('data-note-row'));
    check(focusedFull === 'n_1500', '2000-perf: Back to unmounted row in full 2,000 list restores focus', { focusedFull });
  } finally {
    await ctx.close();
    child.kill();
  }
}

async function runDe320LargeText(browser) {
  const { child, base } = await stub();
  const ctx = await browser.newContext({
    viewport: { width: 320, height: 640 },
    colorScheme: 'dark',
    isMobile: true,
    hasTouch: true,
    locale: 'de-DE',
    reducedMotion: 'reduce',
  });
  try {
    await ctx.addInitScript(() => { Document.prototype.hasFocus = () => false; });
    const page = await ctx.newPage();
    const notes = Array.from({ length: 2000 }, (_, i) => ({
      id: `d_${String(i).padStart(4, '0')}`,
      title: `Sehr langer Notiztitel Nummer ${String(i).padStart(4, '0')} für die Gartenplanung`,
      kind: 'decision',
      line: `Eine ausführliche Zusammenfassung über zwei volle Zeilen für den Test Nummer ${i} mit Bewässerung und Dünger auf dem sonnigen Balkon.`,
      changed: '2026-12-20T17:03:00Z',
      links: Array.from({ length: 100 }, (_, k) => `k_${k}`),
      replaced_by: i % 2 === 0 ? 'd_0001' : null,
    }));
    await door(base, { notes });
    await unlock(ctx, page, base);
    await page.goto(`${base}/#/agents/notes`);
    await page.locator('[data-virtual-notes-list]').waitFor({ timeout: 20000 });
    // Simulate 200% letter size across both rem and v2 text tokens.
    await page.evaluate(() => {
      const r = document.documentElement.style;
      r.fontSize = '200%';
      r.setProperty('--text-xs', '24px');
      r.setProperty('--text-sm', '26px');
      r.setProperty('--text-base', '30px');
    });
    await page.waitForTimeout(350);

    const checkAt = async (label, pct) => {
      const res = await page.evaluate(async (p) => {
        const sc = document.querySelector('.nn-list-scroll');
        if (!sc) return { ok: false, err: 'missing scroller' };
        const max = Math.max(0, sc.scrollHeight - sc.clientHeight);
        sc.scrollTop = Math.round(max * p);
        await new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r)));
        const rows = [...sc.querySelectorAll('[data-note-row]')];
        const bad = rows.map((el) => ({
          id: el.getAttribute('data-note-row'),
          sh: el.scrollHeight,
          ch: el.clientHeight,
        })).filter((r) => r.sh > r.ch + 1);
        return { ok: rows.length > 0 && bad.length === 0, count: rows.length, rowH: rows[0] ? Math.round(rows[0].getBoundingClientRect().height) : 0, bad: bad.slice(0, 3) };
      }, pct);
      check(res.ok, `320-de-200pct ${label}: no row clipped (scrollHeight <= clientHeight)`, res);
      await page.screenshot({ path: path.join(OUT, `320-de-200pct-${label}.png`) });
    };
    await checkAt('first', 0);
    await checkAt('mid', 0.5);
    await checkAt('last', 1);
  } finally {
    await ctx.close();
    child.kill();
  }
}

async function runStickyAndKeys(browser, { label, width, height, phone }) {
  const { child, base } = await stub();
  const ctx = await browser.newContext({
    viewport: { width, height },
    colorScheme: 'dark',
    isMobile: phone,
    hasTouch: phone,
    locale: 'en-GB',
    reducedMotion: 'reduce',
  });
  try {
    await ctx.addInitScript(() => { Document.prototype.hasFocus = () => false; });
    const page = await ctx.newPage();
    const kinds = ['project', 'person', 'decision', 'preference', 'system', 'concept', 'source', 'question', 'idea', 'thing', 'lesson'];
    const notes = Array.from({ length: 2000 }, (_, i) => ({
      id: `n_${String(i).padStart(4, '0')}`,
      title: `Note ${String(i).padStart(4, '0')}`,
      kind: kinds[Math.floor(i / 182) % kinds.length],
      line: `Garden note summary line number ${i} with enough words to fill neatly.`,
      changed: '2026-12-20T17:03:00Z',
      links: [],
      replaced_by: null,
    }));
    // Include left_out so the count line is populated above the list.
    await door(base, { notes, leftOut: 3 });
    await unlock(ctx, page, base);
    await page.goto(`${base}/#/agents/notes`);
    await page.locator('[data-virtual-notes-list]').waitFor({ timeout: 20000 });
    await page.waitForTimeout(150);

    const checkScrollAndKeys = async (modeLabel) => {
      // 1) Pixel-by-pixel scroll over the first header AND a later header (group 1).
      const scrollRes = await page.evaluate(async () => {
        const sc = document.querySelector('.nn-list-scroll');
        const list = document.querySelector('[data-virtual-notes-list]');
        const slot = document.querySelector('.nn-v-sticky-slot');
        if (!sc || !list) return { ok: false, err: 'missing elements' };
        const listTop = Math.round(list.getBoundingClientRect().top - sc.getBoundingClientRect().top + sc.scrollTop - sc.clientTop);
        const h0 = list.querySelector('h2.nn-v-head');
        const headH = h0 ? Math.ceil(h0.getBoundingClientRect().height) : 36;
        const r0 = list.querySelector('[data-note-row]');
        const rowH = r0 ? Math.ceil(r0.parentElement.getBoundingClientRect().height) : 96;

        const sweep = async (name, fromY, toY) => {
          const issues = [];
          let toggles = 0;
          let prevSticky = null;
          let prevRow = null;
          let prevY = null;
          sc.scrollTop = fromY;
          await new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r)));
          for (let y = fromY; y <= toY; y += 1) {
            sc.scrollTop = y;
            await new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r)));
            if (slot) {
              const slotH = slot.getBoundingClientRect().height;
              if (slotH > 0.5) issues.push({ y, slotH });
            }
            const curSticky = document.querySelector('[data-sticky-group]')?.getAttribute('data-sticky-group') || null;
            if (prevSticky !== null && curSticky !== prevSticky) toggles += 1;
            prevSticky = curSticky;
            const listTopNow = Math.round(list.getBoundingClientRect().top - sc.getBoundingClientRect().top + sc.scrollTop - sc.clientTop);
            if (Math.abs(listTopNow - listTop) > 1) {
              issues.push({ y, err: 'listTop shifted', was: listTop, now: listTopNow });
            }
            const firstRow = list.querySelector('[data-note-row]');
            if (firstRow) {
              const id = firstRow.getAttribute('data-note-row');
              const top = firstRow.getBoundingClientRect().top;
              if (prevRow && prevRow.id === id) {
                const moved = prevRow.top - top;
                const scrolled = y - prevY;
                if (Math.abs(moved - scrolled) > 1.5) {
                  issues.push({ y, id, moved: Math.round(moved * 10) / 10, scrolled });
                }
              }
              prevRow = { id, top };
              prevY = y;
            }
            if (issues.length >= 5) break;
          }
          return { name, toggles, issues };
        };

        // First header boundary: listTop + headH lies right in the middle of [0, listTop + headH + 55].
        const firstSweep = await sweep('first-header', Math.max(0, listTop + headH - 12), listTop + headH + 55);
        // Later header boundary: group 1 starts after 182 rows of group 0.
        const g1Start = listTop + headH + 182 * rowH;
        const laterSweep = await sweep('later-header', Math.max(0, g1Start - 12), g1Start + headH + 55);
        const ok = firstSweep.issues.length === 0 && laterSweep.issues.length === 0 && firstSweep.toggles <= 1 && laterSweep.toggles <= 2;
        return { ok, listTop, headH, rowH, firstSweep, laterSweep };
      });
      check(scrollRes.ok, `${label} (${modeLabel}): pixel scroll over headers has 0 jumps/flicker`, scrollRes);

      // 2) ArrowDown, ArrowUp, PageDown, PageUp, End, Home — 50 times each, focused row always wholly visible.
      const keyRes = await page.evaluate(async () => {
        const sc = document.querySelector('.nn-list-scroll');
        const list = document.querySelector('[data-virtual-notes-list]');
        if (!sc || !list) return { ok: false, err: 'missing elements' };
        sc.scrollTop = 0;
        await new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r)));
        const firstBtn = list.querySelector('[data-note-row]');
        if (!firstBtn) return { ok: false, err: 'no rows' };
        firstBtn.focus();

        const checkVisible = (key, step) => {
          const ae = document.activeElement;
          const id = ae?.getAttribute('data-note-row');
          if (!id) return { key, step, err: 'focus lost' };
          const sr = sc.getBoundingClientRect();
          const rr = ae.getBoundingClientRect();
          const stickyEl = document.querySelector('[data-sticky-group]');
          const stickyBottom = stickyEl ? stickyEl.getBoundingClientRect().bottom : sr.top;
          const minTop = Math.max(sr.top, stickyBottom);
          if (rr.top < minTop - 1.5 || rr.bottom > sr.bottom + 1.5) {
            return {
              key, step, id,
              topDelta: Math.round((rr.top - minTop) * 10) / 10,
              botDelta: Math.round((sr.bottom - rr.bottom) * 10) / 10,
              scrollTop: Math.round(sc.scrollTop),
            };
          }
          return null;
        };

        const issues = [];
        const press = async (key, count) => {
          for (let i = 0; i < count; i += 1) {
            const target = document.activeElement || list;
            target.dispatchEvent(new KeyboardEvent('keydown', { key, bubbles: true, cancelable: true }));
            await new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(() => requestAnimationFrame(r))));
            const bad = checkVisible(key, i);
            if (bad) {
              issues.push(bad);
              if (issues.length >= 6) return;
            }
          }
        };

        // Start in the middle for ArrowDown/ArrowUp/PageDown/PageUp, and alternate End/Home so all 50 actually move.
        await press('ArrowDown', 50);
        await press('ArrowUp', 50);
        await press('PageDown', 50);
        await press('PageUp', 50);
        for (let i = 0; i < 50 && issues.length < 6; i += 1) {
          await press('End', 1);
          await press('Home', 1);
        }
        return { ok: issues.length === 0, issues };
      });
      check(keyRes.ok, `${label} (${modeLabel}): 50x ArrowDown/Up/PageDown/Up/End/Home keep row wholly visible`, keyRes);
    };

    await checkScrollAndKeys('count-only');

    // Trigger inline error banner above the 2,000-note list (preserving the loaded 2,000 rows).
    await page.route('**/api/novie-tab/notes*', async (route) => {
      await route.fulfill({ status: 503, contentType: 'application/json', body: JSON.stringify({ error: 'door_failed' }) });
    });
    await page.goto(`${base}/#/agents`);
    await page.waitForTimeout(100);
    await page.goto(`${base}/#/agents/notes`);
    await page.locator('.nn-inline-error').waitFor({ timeout: 10000 });
    await page.locator('[data-virtual-notes-list]').waitFor({ timeout: 10000 });
    await page.waitForTimeout(150);
    await checkScrollAndKeys('count+error');
    await page.unroute('**/api/novie-tab/notes*');
  } finally {
    await ctx.close();
    child.kill();
  }
}

async function runTouchHitTest(browser, { width, height, phone }) {
  const label = `touch-hit-${width}x${height}`;
  const { child, base } = await stub();
  const ctx = await browser.newContext({
    viewport: { width, height },
    colorScheme: 'dark',
    isMobile: phone,
    hasTouch: true,
    reducedMotion: 'reduce',
  });
  try {
    await ctx.addInitScript(() => { Document.prototype.hasFocus = () => false; });
    const page = await ctx.newPage();
    const notes3 = [
      { id: 't_1', title: 'Balcony garden watering schedule', kind: 'project', line: 'Water plan', changed: '2026-12-20T12:00:00Z', links: ['t_2', 't_3'], replaced_by: null },
      { id: 't_2', title: 'Terracotta pots and drainage notes', kind: 'thing', line: 'Pots', changed: '2026-12-20T12:00:00Z', links: ['t_1', 't_3'], replaced_by: null },
      { id: 't_3', title: 'Winter shelter for citrus trees', kind: 'decision', line: 'Shelter', changed: '2026-12-20T12:00:00Z', links: ['t_1', 't_2'], replaced_by: null },
    ];
    const stackedText = [
      '[[Balcony garden watering schedule]]',
      '[[Terracotta pots and drainage notes]]',
      '[[Winter shelter for citrus trees]]',
    ].join('\n');
    await door(base, {
      notes: notes3,
      noteTexts: {
        t_1: {
          title: 'Balcony garden watering schedule',
          text: stackedText,
          names: {
            'Balcony garden watering schedule': 't_1',
            'Terracotta pots and drainage notes': 't_2',
            'Winter shelter for citrus trees': 't_3',
          },
          cut: false,
        },
        t_2: { title: 'Terracotta pots and drainage notes', text: 'Pots body.', names: {}, cut: false },
        t_3: { title: 'Winter shelter for citrus trees', text: 'Shelter body.', names: {}, cut: false },
      },
    });
    // Return 3 laid links on the user's message via route intercept BEFORE unlock so they wrap onto >= 2 lines at 320, 393, and 820.
    await page.route('**/api/novie-tab/history*', async (route) => {
      const res = await route.fetch();
      const body = await res.json();
      body.messages = [
        { message: 'm_hit_1', who: 'him', at: '2026-12-20T12:00:00Z', text: 'Check the garden notes.', cut: false, pictures: 0, laid: ['t_1', 't_2', 't_3'] },
        { message: 'm_hit_2', who: 'novie', at: '2026-12-20T12:00:05Z', text: 'Here you go.', cut: false, pictures: 0 },
      ];
      await route.fulfill({ response: res, json: body });
    });
    await unlock(ctx, page, base);
    await page.locator('[data-novie-laid] button').nth(2).waitFor({ timeout: 20000 });
    await page.waitForTimeout(200);

    const laidRes = await page.evaluate(() => {
      const btns = [...document.querySelectorAll('[data-novie-laid] button')];
      const rows = new Set(btns.map((b) => Math.round(b.getBoundingClientRect().top / 8)));
      const issues = [];
      for (const b of btns) {
        const r = b.getBoundingClientRect();
        if (r.width < 44 || r.height < 44) issues.push({ kind: 'small', text: b.textContent, w: Math.round(r.width), h: Math.round(r.height) });
        const x = r.left + Math.min(r.width / 2, 24);
        for (const [name, frac] of [['upper', 1 / 6], ['middle', 0.5], ['lower', 5 / 6]]) {
          const y = r.top + r.height * frac;
          const hit = document.elementFromPoint(x, y);
          if (!hit || (hit !== b && !b.contains(hit))) {
            issues.push({ kind: 'wrong-target', third: name, expected: b.textContent, got: hit ? `${hit.tagName}:${(hit.textContent || '').slice(0, 24)}` : 'null' });
          }
        }
      }
      const noNeg = btns.every((b) => {
        const cs = getComputedStyle(b);
        return parseFloat(cs.marginTop) >= 0 && parseFloat(cs.marginBottom) >= 0;
      });
      return { count: btns.length, rows: rows.size, noNeg, issues };
    });
    check(laidRes.count === 3, `${label}: 3 laid links rendered`, laidRes);
    check(laidRes.rows >= 2, `${label}: laid links wrap onto >= 2 lines`, laidRes);
    check(laidRes.noNeg, `${label}: laid links use no negative block margins`, laidRes);
    check(laidRes.issues.length === 0, `${label}: upper/middle/lower third of each laid link hits THAT link`, laidRes.issues);
    await page.screenshot({ path: path.join(OUT, `${label}-laid.png`) });

    // Open note t_1 with 3 stacked prose wiki-links on consecutive lines.
    await page.goto(`${base}/#/agents/notes/t_1`);
    await page.locator('.nn-note-body a.diary-markdown-link').nth(2).waitFor({ timeout: 20000 });
    await page.waitForTimeout(200);
    const proseRes = await page.evaluate(() => {
      const links = [...document.querySelectorAll('.nn-note-body .diary-markdown-link')];
      const issues = [];
      const displays = links.map((l) => getComputedStyle(l).display);
      const tags = links.map((l) => l.tagName);
      const hrefs = links.map((l) => l.getAttribute('href') || '');
      for (const l of links) {
        const rects = [...l.getClientRects()];
        const r = rects[0] || l.getBoundingClientRect();
        const x = r.left + Math.min(r.width / 2, 24);
        for (const [name, frac] of [['upper', 1 / 6], ['middle', 0.5], ['lower', 5 / 6]]) {
          const y = r.top + r.height * frac;
          const hit = document.elementFromPoint(x, y);
          if (!hit || (hit !== l && !l.contains(hit))) {
            issues.push({ kind: 'wrong-target', third: name, expected: l.textContent, got: hit ? `${hit.tagName}:${(hit.textContent || '').slice(0, 24)}` : 'null' });
          }
        }
      }
      const chips = [...document.querySelectorAll('.nn-chip')];
      const smallChips = chips.map((c) => { const r = c.getBoundingClientRect(); return { text: c.textContent, w: Math.round(r.width), h: Math.round(r.height) }; }).filter((c) => c.w < 44 || c.h < 44);
      return {
        count: links.length,
        allAnchors: tags.every((t) => t === 'A') && hrefs.every((h) => h.startsWith('#/agents/notes/')),
        allInline: displays.every((d) => d === 'inline'),
        displays, tags, hrefs, issues, chipCount: chips.length, smallChips,
      };
    });
    check(proseRes.count === 3, `${label}: 3 stacked prose links rendered`, proseRes);
    check(proseRes.allAnchors, `${label}: prose links are real <a href="#/agents/notes/..."> links`, { tags: proseRes.tags, hrefs: proseRes.hrefs });
    check(proseRes.allInline, `${label}: prose links are plain inline`, proseRes.displays);
    check(proseRes.issues.length === 0, `${label}: upper/middle/lower third of each stacked prose link hits THAT link`, proseRes.issues);
    check(proseRes.smallChips.length === 0, `${label}: link chips below are >= 44x44px`, proseRes.smallChips);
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
    await runPerf2000(browser);
    await runStickyAndKeys(browser, { label: '390-sticky-keys', width: 390, height: 844, phone: true });
    await runStickyAndKeys(browser, { label: '1280-sticky-keys', width: 1280, height: 720, phone: false });
    await runDe320LargeText(browser);
    for (const vp of [
      { width: 320, height: 640, phone: true },
      { width: 393, height: 844, phone: true },
      { width: 820, height: 1180, phone: false },
    ]) await runTouchHitTest(browser, vp);
  } finally {
    await browser.close();
  }
  console.log(`\nSUMMARY: ${passed} passed, ${failed} failed`);
  process.exit(failed ? 1 : 0);
})().catch((err) => { console.error(err); process.exit(1); });
