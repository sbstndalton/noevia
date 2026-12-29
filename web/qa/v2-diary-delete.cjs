#!/usr/bin/env node
// Deleting a message and a day of the Diary's conversation in a real browser, over the stub server, made-up words only. Phone 320 (German), 393 and lying down, tablet 820, computer 1280.
// Checks: the way there from the menus, one question that says what goes, whole and nothing sideways, 44 px for a finger, true black; keyboard: the focus begins on "Keep it", stays in the window,
// Escape gives it back; "deleted" only at the end, an error is said as one, a half-finished one stays on the page and can be finished; the day before is untouched; text at twice its size.
//   npm run build && QA_SHOTS=<dir> node qa/v2-diary-delete.cjs
'use strict';
const path = require('node:path');
const fs = require('node:fs');
const { spawn } = require('node:child_process');
const { takePort } = require('./ports.cjs');
const DIST = path.resolve(process.env.QA_DIST || path.join(__dirname, '..', 'dist'));
const SHOTS = process.env.QA_SHOTS || '';
const { chromium } = require(process.env.PLAYWRIGHT_MODULE || 'playwright');
let failed = 0;
const check = (ok, m) => { if (!ok) failed += 1; console.log(`${ok ? 'PASS' : 'FAIL'}: ${m}`); };
const VIEWS = [
  { w: 320, h: 568, phone: true, theme: 'black', lang: 'de-DE' }, { w: 393, h: 852, phone: true, theme: 'black' }, { w: 568, h: 320, phone: true, theme: 'black' }, { w: 820, h: 1180, phone: true, theme: 'light' },
  { w: 1280, h: 720, theme: 'black' }, { w: 1440, h: 900, theme: 'light' },
];
const id = (n) => `00000000-0000-4000-8000-0000000000${String(n).padStart(2, '0')}`;
const day = (n) => new Date(Date.now() - n * 86_400_000).toISOString().slice(0, 10);
const T = day(0), Y = day(1);
const record = (n, on, message, content, extra = {}) => ({ id: id(n), day: on, kind: 'capture', save: 'words-first', state: 'complete', message, entryTime: `${on}T09:0${n}:00+00:00`, startedAt: n, words: { state: 'saved' }, answer: { state: 'complete', by: 'companion' }, summary: { state: 'saved', text: `Note ${n}.` }, content, ...extra });
const WITH = { answer: { state: 'with', id: id(3), day: T }, summary: { state: 'none' }, content: '' };
const W1 = 'I left the blue umbrella at the harbour again.', W2 = 'The kettle is on.', W3 = 'Forget the kettle, I am going out.', W5 = 'A quiet day, nothing much.';
const days = { [T]: [{ xid: id(1), time: '09:01', me: W1, assistant: 'Note 1.' }, { xid: id(2), time: '09:02', me: W2, assistant: '' }, { xid: id(3), time: '09:03', me: W3, assistant: 'Note 3.' }, { raw: 'A line he wrote into the file himself.\n' }], [Y]: [{ xid: id(5), time: '09:05', me: W5, assistant: 'Note 5.' }] };
const records = [record(1, T, W1, 'It seems to like it there. What took you to the harbour?'), record(2, T, W2, '', WITH), record(3, T, W3, 'Then the kettle can wait. Is it too cold for the thin coat?', { with: [`${T}/${id(2)}.json`] }), record(5, Y, W5, 'Those are worth having too.')];

async function view(browser, { w, h, phone = false, theme, lang = 'en-US' }) {
  const at = `${w}x${h}-${theme}${lang === 'en-US' ? '' : `-${lang.slice(0, 2)}`}`, port = takePort(), base = `http://127.0.0.1:${port}`;
  const server = spawn(process.execPath, [path.join(__dirname, 'v2-stub-server.cjs'), String(port)], { env: { ...process.env, QA_DIST: DIST, QA_DIARY_TALK: '1' }, stdio: 'ignore' });
  try {
    for (let i = 0; i < 100; i += 1) { try { if ((await fetch(`${base}/api/ready`)).status < 500) break; } catch { /* not yet */ } await new Promise((r) => setTimeout(r, 100)); }
    const ctx = await browser.newContext({ viewport: { width: w, height: h }, timezoneId: 'UTC', locale: lang, colorScheme: theme === 'light' ? 'light' : 'dark', deviceScaleFactor: 2, reducedMotion: 'reduce', ...(phone ? { isMobile: true, hasTouch: true } : {}) });
    await ctx.addInitScript((t) => { try { localStorage.setItem('noevia.v2.theme', JSON.stringify(t === 'light' ? 'light' : 'dark')); if (t === 'black') localStorage.setItem('noevia.v2.appearance', JSON.stringify({ trueBlack: true })); } catch { /* no storage */ } }, theme);
    await ctx.request.post(`${base}/api/auth/login/password`, { data: { username: 'qa-v2', password: 'qa-v2-password' } });
    const next = (deletes) => ctx.request.post(`${base}/api/qa-diary`, { data: { talk: { days: {}, deletes } } });
    await ctx.request.post(`${base}/api/qa-diary`, { data: { talk: { days, records } } });
    const p = await ctx.newPage();
    p.on('pageerror', (e) => check(false, `${at}: page error ${e.message}`));
    if (w === 393) { const cdp = await ctx.newCDPSession(p); await cdp.send('Emulation.setSafeAreaInsetsOverride', { insets: { top: 59, bottom: 34 } }).catch(() => undefined); }
    const shot = async (name) => { if (!SHOTS) return; fs.mkdirSync(SHOTS, { recursive: true }); await p.screenshot({ path: path.join(SHOTS, `${at}-${name}.png`) }); };
    const win = p.locator('[data-delete-question]'), yes = p.locator('[data-delete-yes]');
    const looks = async (what) => {
      const m = await win.evaluate((e) => { const r = e.getBoundingClientRect(); const all = [...e.querySelectorAll('button')].map((b) => b.getBoundingClientRect()); return { in: r.left >= -0.5 && r.right <= innerWidth + 0.5 && r.top >= -0.5 && r.bottom <= innerHeight + 0.5, side: Math.max(e.scrollWidth - e.clientWidth, document.documentElement.scrollWidth - innerWidth), small: all.filter((b) => b.height < 43.5 || b.width < 43.5).length, over: all.some((a, i) => all.some((b, j) => i < j && a.left < b.right - 0.5 && b.left < a.right - 0.5 && a.top < b.bottom - 0.5 && b.top < a.bottom - 0.5)) }; });
      check(m.in && m.side <= 1 && !m.over, `${at}: ${what}: whole on the screen, nothing sideways (${m.side})`);
      if (phone) check(m.small === 0, `${at}: ${what}: 44 px for a finger`);
    };
    const page = async (what) => { const m = await p.evaluate(() => ({ side: document.documentElement.scrollWidth - innerWidth, small: [...document.querySelectorAll('[data-diary-talk] button, .top button')].filter((e) => { const r = e.getBoundingClientRect(); return r.width && (r.height < 43.5 || r.width < 43.5); }).length })); check(m.side <= 1 && (!phone || m.small === 0), `${at}: ${what}: nothing sideways, 44 px for a finger (${m.side}, ${m.small})`); };
    const menuOf = (n) => p.locator(`[data-turn="${id(n)}"] [data-turn-menu]`);
    const pick = async (trigger, item) => { await trigger.scrollIntoViewIfNeeded(); await trigger.click(); const it = p.locator(item); await it.waitFor(); if (phone) check((await it.boundingBox()).height >= 43.5, `${at}: ${item} is 44 px high`); return it; };
    const focused = (sel) => p.waitForFunction((s) => !!document.activeElement?.closest(s), sel, { timeout: 3000 }).then(() => true, () => false);

    await p.goto(`${base}/ui-v2.html#/diary`); await p.locator('.msg-u').nth(3).waitFor({ timeout: 15000 }); await p.locator('[data-day-menu]').waitFor(); await p.waitForTimeout(300);
    await page('the day'); await shot('1-day');
    if (theme === 'black') check(await p.evaluate(() => getComputedStyle(document.body).backgroundColor) === 'rgb(0, 0, 0)', `${at}: true black`);

    // A message: the menu, the question, away again with the keyboard.
    let item = await pick(menuOf(1), '[data-delete-message]'); await shot('2-menu'); await item.click(); await win.waitFor(); await p.waitForTimeout(250);
    await shot('3-question-message'); await looks('the question');
    check(await focused('[data-delete-question]') && !(await yes.evaluate((e) => e === document.activeElement)), `${at}: the focus begins on "Keep it", not on Delete`);
    for (let i = 0; i < 5; i += 1) await p.keyboard.press('Tab');
    check(await focused('[data-delete-question]'), `${at}: Tab stays in the window`);
    check(await win.evaluate((e) => !!document.getElementById(e.getAttribute('aria-labelledby') ?? '')?.textContent && (document.getElementById(e.getAttribute('aria-describedby') ?? '')?.textContent.length ?? 0) > 60 && e.getAttribute('role') === 'alertdialog'), `${at}: a screen reader hears the question and what goes`);
    await p.keyboard.press('Escape'); await win.waitFor({ state: 'detached' });
    check(await focused('[data-turn-menu]') && await p.locator('.msg-u').count() === 4, `${at}: Escape: nothing is deleted, and the focus is back`);

    // Text at twice its size: the window scrolls, nothing is cut off.
    item = await pick(menuOf(3), '[data-delete-message]'); await item.click(); await win.waitFor();
    await win.evaluate((e) => { for (const x of [e, ...e.querySelectorAll('*')]) { const s = getComputedStyle(x); x.dataset.big = ''; const size = parseFloat(s.fontSize), line = parseFloat(s.lineHeight); requestAnimationFrame(() => { x.style.fontSize = `${size * 2}px`; if (line) x.style.lineHeight = `${line * 2}px`; }); } }); await p.waitForTimeout(250);
    await shot('4-question-shared-large'); check(await win.evaluate((e) => e.scrollWidth - e.clientWidth <= 1 && e.getBoundingClientRect().bottom <= innerHeight + 0.5), `${at}: large text: whole or scrolled, nothing sideways`);
    await yes.scrollIntoViewIfNeeded(); check(await yes.isVisible(), `${at}: large text: Delete can be reached`);
    await p.keyboard.press('Escape'); await win.waitFor({ state: 'detached' });

    // Yes: it says that it is being deleted, and deleted only at the end.
    await next([{ ms: 1200 }]);
    item = await pick(menuOf(1), '[data-delete-message]'); await item.click(); await yes.click(); await yes.click({ force: true }); await p.waitForTimeout(200);
    check(await p.locator('[data-deleted]').count() === 0 && await yes.getAttribute('aria-disabled') === 'true', `${at}: while it runs, nothing is called deleted`); await shot('5-deleting'); await looks('while it runs');
    await p.locator('[data-deleted=message]').waitFor(); await win.waitFor({ state: 'detached' });
    check(!(await p.locator('.thread').textContent()).includes('umbrella') && await p.locator('.msg-u').count() === 3, `${at}: the message is gone, the others are there`);
    check(await p.evaluate(() => document.activeElement !== document.body), `${at}: the focus has a place after it`); await p.waitForTimeout(200); await shot('6-deleted'); await page('deleted');

    // Not finished: said as that, in the window and on the page, and finished there.
    await next([{ code: 'storageAway', changed: false }, { code: 'companionAway', changed: true }]);
    item = await pick(menuOf(2), '[data-delete-message]'); await item.click(); await yes.click(); await p.locator('[data-delete-failed=storageAway]').waitFor(); await p.waitForTimeout(150); await shot('7-not-deleted'); await looks('not deleted');
    await yes.click(); await p.locator('[data-delete-failed=companionAway]').waitFor(); await p.keyboard.press('Escape'); await win.waitFor({ state: 'detached' });
    await p.locator('[data-deleting=left]').waitFor(); check(await p.locator('[data-deleting=left] button').count() === 1 && await p.locator('[data-deleted]').count() === 0, `${at}: half finished is said on the page, and nothing is called deleted beside it`); await p.locator('[data-deleting=left]').scrollIntoViewIfNeeded(); await p.waitForTimeout(150); await shot('8-half'); await page('half finished');
    await p.locator('[data-deleting=left] button').click(); await p.locator('[data-deleting]').waitFor({ state: 'detached' });
    check(await p.locator('[data-no-answer=answerDeleted]').waitFor({ timeout: 5000 }).then(() => true, () => false), `${at}: the other message of that answer says what became of it`); await shot('9-answer-gone');

    // The day, from its own menu.
    item = await pick(p.locator('[data-day-menu]'), '[data-delete-day]'); await shot('10-day-menu'); await item.click(); await win.waitFor(); await p.waitForTimeout(250); await shot('11-question-day'); await looks('the question about the day');
    check((await win.locator('p').count()) >= 2 && /conversation goes too|außerhalb des Gesprächs/.test(await win.textContent()), `${at}: what he wrote into the file himself is named`);
    await yes.click(); await p.locator('[data-deleted=day]').waitFor(); await win.waitFor({ state: 'detached' }); await p.waitForTimeout(200);
    check(await p.locator('.msg-u').count() === 0 && await p.locator('[data-day-menu]').count() === 0, `${at}: the day is empty`); await shot('12-day-deleted'); await page('the empty day');
    await p.reload(); await p.locator('[data-day-before]').waitFor(); await p.waitForTimeout(400); check(await p.locator('.msg-u').count() === 0, `${at}: also after a reload`);
    await p.locator('[data-day-before]').click(); await p.locator('.msg-u').first().waitFor(); check(await p.locator('.msg-u').first().textContent() === W5, `${at}: the day before is as it was`);
    await ctx.close();
  } finally { server.kill(); }
}
(async () => {
  const browser = await chromium.launch(process.env.QA_CHROME_PATH ? { executablePath: process.env.QA_CHROME_PATH } : {});
  try { await Promise.all(VIEWS.map((v) => view(browser, v).catch((e) => check(false, `${v.w}x${v.h}-${v.theme}: ${e.message.split('\n').slice(0, 4).join(' ')}`)))); } finally { await browser.close(); }
  console.log(failed ? `${failed} failed` : 'all passed');
  process.exit(failed ? 1 : 0);
})();
