#!/usr/bin/env node
// The Diary in the new front (ui-next.html) in a real browser, over the stub server, made-up words only. Phone 390 and 320 (German), computer 1440; black.
// Checks: its top and foot; every place one tap away and back; the search box ready to type; nothing sideways; 44 px for a finger; every control with a name; today's page without any of it.
//   npm run build && QA_SHOTS=<dir> node qa/v2-next-diary.cjs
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
const VIEWS = [{ w: 390, h: 844, phone: true }, { w: 1440, h: 900 }, { w: 320, h: 568, phone: true, lang: 'de-DE' }];
const ME = 'The first frost was on the garden this morning, and I stood there with my tea until it had gone.';
const HER = 'So you saw the whole of it, from white to green. What were you thinking about while it went?';
const NOTE = 'He watched the first frost melt in the garden with his tea.';
const day = (n) => new Date(Date.now() - n * 86_400_000).toISOString().slice(0, 10);
const id = (n) => `00000000-0000-4000-8000-0000000000${String(n).padStart(2, '0')}`;
const days = { [day(1)]: [{ xid: id(1), time: '09:12', me: ME, assistant: NOTE }], [day(2)]: [{ raw: 'Beans planted by hand, two rows.\n' }, { xid: id(2), time: '19:40', me: 'Soup, rain, an early night.', assistant: 'A quiet evening.' }] };
const records = [{ id: id(1), day: day(1), kind: 'capture', save: 'words-first', state: 'complete', message: ME, entryTime: `${day(1)}T09:12:00+00:00`, startedAt: 1, words: { state: 'saved' }, answer: { state: 'complete', by: 'companion' }, summary: { state: 'saved', text: NOTE }, content: HER }];

async function view(browser, { w, h, phone = false, lang = 'en-US' }) {
  const at = `${w}x${h}${lang === 'en-US' ? '' : `-${lang.slice(0, 2)}`}`, port = takePort(), base = `http://127.0.0.1:${port}`;
  const server = spawn(process.execPath, [path.join(__dirname, 'v2-stub-server.cjs'), String(port)], { env: { ...process.env, QA_DIST: DIST, QA_DIARY_TALK: '1' }, stdio: 'ignore' });
  try {
    for (let i = 0; i < 100; i += 1) { try { if ((await fetch(`${base}/api/ready`)).status < 500) break; } catch { /* not yet */ } await new Promise((r) => setTimeout(r, 100)); }
    const ctx = await browser.newContext({ viewport: { width: w, height: h }, timezoneId: 'UTC', locale: lang, colorScheme: 'dark', deviceScaleFactor: 2, reducedMotion: 'reduce', ...(phone ? { isMobile: true, hasTouch: true } : {}) });
    await ctx.addInitScript(() => { try { localStorage.setItem('noevia.v2.themeNext', JSON.stringify('dark')); localStorage.setItem('noevia.v2.appearanceNext', JSON.stringify({ trueBlack: true })); } catch { /* no storage */ } });
    await ctx.request.post(`${base}/api/auth/login/password`, { data: { username: 'qa-v2', password: 'qa-v2-password' } });
    await ctx.request.post(`${base}/api/qa-diary`, { data: { talk: { days, records, next: [{ answer: HER, summary: NOTE }] } } });
    const p = await ctx.newPage();
    p.on('pageerror', (e) => check(false, `${at}: page error ${e.message}`));
    const shot = async (name) => { await p.waitForTimeout(350); if (!SHOTS) return; fs.mkdirSync(SHOTS, { recursive: true }); await p.screenshot({ path: path.join(SHOTS, `${at}-${name}.png`) }); };
    const whole = async (what) => {
      const m = await p.evaluate(() => {
        const seen = (e) => { const r = e.getBoundingClientRect(); return r.width > 0 && r.height > 0; };
        const all = [...document.querySelectorAll('[data-diary-top] button, [data-diary-under] button')].filter(seen);
        return { side: document.documentElement.scrollWidth - innerWidth, small: all.filter((e) => { const r = e.getBoundingClientRect(); return r.width < 43.5 || r.height < 43.5; }).map((e) => e.textContent.trim()), nameless: all.filter((e) => !(e.getAttribute('aria-label') || e.textContent.trim())).length, wide: all.filter((e) => e.getBoundingClientRect().right > innerWidth + 1).length, h1: [...document.querySelectorAll('h1')].filter(seen).length };
      });
      check(m.side <= 1 && m.wide === 0, `${at}: ${what}: nothing sideways (${m.side}, ${m.wide})`);
      if (phone) check(m.small.length === 0, `${at}: ${what}: 44 px for a finger ${m.small.join(', ')}`);
      check(m.nameless === 0 && m.h1 === 1, `${at}: ${what}: names, and one heading (${m.nameless}, ${m.h1})`);
    };
    const place = (name) => p.locator(`[data-diary-top="${name}"]`).waitFor({ timeout: 15000 });
    const top = () => p.locator('.run-talk').evaluate((e) => { const v = e.querySelector('[data-radix-scroll-area-viewport]') ?? e; v.scrollTop = 0; });
    const box = p.locator('.composer textarea');
    await p.goto(`${base}/ui-next.html#/diary`); await box.waitFor({ timeout: 15000 }); await place('talk'); await shot('1-today'); await whole('today');
    const moon = async (what) => {
      await p.waitForTimeout(400);
      const m = await p.evaluate(() => {
        const c = document.querySelector('[data-sky-canvas] canvas[data-dots="back"]'), stage = document.querySelector('[data-diary-ground] [data-sky-stage]'); let lit = 0;
        if (c && c.width) { const d = c.getContext('2d').getImageData(0, 0, c.width, Math.min(c.height, 900)).data; for (let i = 3; i < d.length; i += 4) if (d[i] > 40) lit += 1; }
        return { canvases: document.querySelectorAll('[data-sky-canvas]').length, lit, room: Math.round(stage?.getBoundingClientRect().height ?? -1), grounds: getComputedStyle(document.querySelector('[data-diary-ground]')).backgroundColor };
      });
      check(m.canvases === 1 && m.lit > 200 && /^(transparent|rgba\(0, 0, 0, 0\))$/.test(m.grounds), `${at}: ${what}: one moon behind it (${m.canvases}, ${m.lit} lit, room ${m.room}, ${m.grounds})`);
    };
    check(await p.locator('[data-diary-yesterday]').waitFor({ timeout: 5000 }).then(() => true, () => false), `${at}: yesterday in one line`);
    { const g = await p.evaluate(() => { const r = (s) => document.querySelector(s).getBoundingClientRect(), c = r('[data-diary-yesterday]'), n = r('.nd-top'), b = [...document.querySelectorAll('[data-diary-top] nav button')].at(-1).getBoundingClientRect(); return { left: Math.round(n.left - c.left), right: Math.round(c.right - n.right), gap: Math.round(c.top - b.bottom) }; }); check(g.left === 4 && g.right === 4 && g.gap >= 6 && g.gap <= 24, `${at}: the card stands even, close under the row (${JSON.stringify(g)})`); }
    await moon('today');
    const front = await p.evaluate(() => { const b = document.querySelector('.nd-box').getBoundingClientRect(), n = document.querySelector('.top .nx-word'), says = document.querySelector('.top .nx-name p'); return { high: Math.round(b.height), left: Math.round(b.left), right: Math.round(innerWidth - b.right), name: n?.textContent, says: says?.textContent, apart: n && says ? Math.abs(n.getBoundingClientRect().left - says.getBoundingClientRect().left) : 0, days: document.querySelectorAll('.dt-day').length, calendars: document.querySelectorAll('[data-diary-calendar]').length }; });
    { const g = await p.evaluate(() => { const all = [...document.querySelectorAll('[data-diary-top] nav:first-of-type button')], find = document.querySelector('[data-diary-find]'), card = document.querySelector('[data-diary-yesterday]').getBoundingClientRect(), box = document.querySelector('.nd-box').getBoundingClientRect(); return { rows: new Set(all.map((e) => Math.round(e.getBoundingClientRect().top))).size, sign: find.dataset.diaryFind, name: find.getAttribute('aria-label'), least: Math.min(...all.map((e) => Math.min(e.getBoundingClientRect().width, e.getBoundingClientRect().height))), over: all.some((e) => e.getBoundingClientRect().right > innerWidth - 8), card: Math.round(box.top - card.top) }; });
      check(g.rows === 1 && !!g.name && g.least >= 43.5 && !g.over && g.sign === '' && g.card > 0, `${at}: all ways on in one row, in words, and yesterday's card begins above the box (${JSON.stringify(g)})`); }
    // In a language with longer words the last one is a sign, and a word again when there is room.
    if (phone) {
      const files = p.locator('[data-diary-files]'), was = await files.textContent(), set = (word) => files.evaluate((e, x) => { e.firstChild.data = x; }, word), sign = (is) => p.waitForFunction((x) => (document.querySelector('[data-diary-find]').dataset.diaryFind === 'sign') === x, is, { timeout: 3000 }).then(() => true, () => false);
      await set(w === 320 ? 'Dateienxxxx' : 'Filesxxxxxx'); const turned = await sign(true);
      const g = await p.evaluate(() => { const all = [...document.querySelectorAll('[data-diary-top] nav:first-of-type button')], find = document.querySelector('[data-diary-find]'), b = find.getBoundingClientRect(); return { rows: new Set(all.map((e) => Math.round(e.getBoundingClientRect().top))).size, name: find.getAttribute('aria-label'), wide: Math.round(b.width), high: Math.round(b.height), sign: !!find.querySelector('svg'), over: b.right > innerWidth - 8 }; });
      check(turned && g.rows === 1 && !!g.name && g.wide >= 44 && g.high >= 44 && g.sign && !g.over, `${at}: without room for its word the last one is a sign with its name, in the same row (${JSON.stringify(g)})`); await shot('1b-sign');
      await set(was); check(await sign(false), `${at}: with room it is a word again`);
    }
    // On a phone's first screen: the words begin under the whole moon, all ways on in one row, the box just above the bar.
    const first = await p.evaluate(() => { const r = (s) => document.querySelector(s)?.getBoundingClientRect(), rows = new Set([...document.querySelectorAll('[data-diary-top] nav button')].map((e) => Math.round(e.getBoundingClientRect().top))); return { title: Math.round(r('.nd-title').top), rows: rows.size, gap: Math.round(r('[data-next-bar]')?.top - r('.nd-box').bottom), scrolled: Math.round((document.querySelector('.run-talk [data-radix-scroll-area-viewport]') ?? document.querySelector('.run-talk')).scrollTop) }; });
    check(first.scrolled === 0, `${at}: an empty day opens at its top (${JSON.stringify(first)})`);
    // Measured in the concept's page: the letters begin at 300 and 376, their line about five px higher.
    if (w === 1440) check(Math.abs(first.title - 371) <= 5, `${at}: the words begin where the concept's do (${first.title})`);
    if (w === 390) check(Math.abs(first.title - 295) <= 5 && first.rows === 1 && Math.abs(first.gap - 7) <= 2, `${at}: the first screen as in the concept (${JSON.stringify(first)})`);
    check(front.high <= 66 && front.left >= 0 && front.right >= 0, `${at}: an empty box is one row (${front.high} px, ${front.left}, ${front.right})`);
    check(!!front.name && front.apart <= 2 && front.days === 0 && front.calendars === 1, `${at}: name and line together, one calendar button (${JSON.stringify(front)})`);
    check(await p.locator('[data-diary-top] [data-diary-calendar]').isVisible(), `${at}: an empty day opens with its top in view`);
    await box.fill(ME); await p.locator('.composer [data-control=send]').click(); await p.locator('[data-summary-fold]').waitFor({ timeout: 20000 }); await shot('2-answered'); await whole('answered');
    const foot = await p.evaluate(() => {
      const f = document.querySelector('[data-diary-talk] > .run-foot'), c = getComputedStyle(f), v = document.querySelector('.run-talk'), bar = document.querySelector('[data-next-bar]'), box = f.querySelector('.composer').getBoundingClientRect();
      return { ground: c.backgroundImage === 'none' && /^(transparent|rgba\(0, 0, 0, 0\))$/.test(c.backgroundColor) && c.boxShadow === 'none' && (c.backdropFilter ?? 'none') === 'none', under: Math.round(v.getBoundingClientRect().bottom - f.getBoundingClientRect().top), bar: bar && bar.getBoundingClientRect().top > innerHeight / 2 ? Math.round(bar.getBoundingClientRect().top - box.bottom) : 0, glass: getComputedStyle(f.querySelector('.composer')).backgroundColor };
    });
    check(foot.ground, `${at}: the foot has no ground of its own`); check(foot.under <= 1 && foot.bar >= 0, `${at}: the talk ends above the box, the box above the bar (${foot.under}, ${foot.bar})`);
    await p.locator('[data-diary-earlier]').click(); await p.locator('[data-diary-on-this-day]').waitFor(); await shot('3-on-this-day'); await whole('on this day');
    await top(); await shot('4-top');
    await p.locator('[data-day-before]').click(); await p.locator('.msg-u').getByText(ME.slice(0, 20)).waitFor(); await top(); await shot('5-yesterday'); await whole('yesterday');
    if (w === 390) check(await p.evaluate(() => new Set([...document.querySelectorAll('[data-diary-top] nav button')].map((e) => Math.round(e.getBoundingClientRect().top))).size) === 1, `${at}: an older day has its ways on in one row too`);
    { const g = await p.locator('[data-diary-go-on]').boundingBox(); check(g.x >= 0 && g.x + g.width <= w && g.height >= 44, `${at}: "Go on writing" is the box it stands for (${Math.round(g.width)} x ${Math.round(g.height)})`); }
    await p.locator('[data-day-before]').click(); await p.locator('.msg-u').getByText('Beans planted').waitFor(); await p.locator('[data-diary-page]').click(); await place('day'); await shot('6-page'); await whole('the page of the day');
    await p.locator('[data-back-talk]').click(); await place('talk'); await top();
    await p.locator('[data-diary-top] [data-diary-calendar]').click(); await place('calendar'); await p.locator('.journal-days').waitFor(); await moon('calendar'); await shot('7-calendar'); await whole('calendar');
    await p.locator('[data-diary-find]').click(); await place('list'); await p.locator('[role=searchbox]').waitFor();
    let ready = false; for (let i = 0; i < 20 && !ready; i += 1) { ready = await p.evaluate(() => document.activeElement?.getAttribute('role') === 'searchbox'); if (!ready) await p.waitForTimeout(50); }
    check(ready, `${at}: the search box is ready to type`); await p.locator('[role=searchbox]').fill('frost'); await shot('8-search'); await whole('search');
    await p.locator('[data-diary-files]').click(); await place('files'); await p.locator('[data-diary-section=files] button').first().waitFor({ timeout: 15000 }); await moon('files'); await shot('9-files'); await whole('files');
    await p.locator('[data-back-talk]').click(); await place('talk'); check(true, `${at}: from the files back to the day`);
    await p.goto(`${base}/ui-v2.html#/diary`); await box.waitFor({ timeout: 15000 }); check(await p.locator('[data-diary-top], [data-diary-under]').count() === 0, `${at}: today's page has none of it`);
    await ctx.close();
  } finally { server.kill(); }
}
(async () => {
  const browser = await chromium.launch(process.env.QA_CHROME_PATH ? { executablePath: process.env.QA_CHROME_PATH } : {});
  try { await Promise.all(VIEWS.map((v) => view(browser, v).catch((e) => check(false, `${v.w}: ${e.message.split('\n').slice(0, 3).join(' ')}`)))); } finally { await browser.close(); }
  console.log(failed ? `${failed} failed` : 'all passed');
  process.exit(failed ? 1 : 0);
})();
