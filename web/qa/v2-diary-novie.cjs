#!/usr/bin/env node
// The Diary when Novie answers, in a real browser over the stub server, made-up words only: what waits and why, her question, and the choice under the box.
//   npm run build && QA_SHOTS=<dir> node qa/v2-diary-novie.cjs
'use strict';
const fs = require('node:fs'), path = require('node:path'), { spawn } = require('node:child_process');
const { takePort } = require('./ports.cjs');
const { chromium } = require(process.env.PLAYWRIGHT_MODULE || 'playwright');
const DIST = process.env.QA_DIST || path.join(__dirname, '..', 'dist'), SHOTS = process.env.QA_SHOTS || '';
let failed = 0; const check = (ok, m) => { if (!ok) failed += 1; console.log(`${ok ? 'PASS' : 'FAIL'}: ${m}`); };
const VIEWS = [{ w: 393, h: 852, phone: true, theme: 'black' }, { w: 393, h: 852, phone: true, theme: 'light' }, { w: 320, h: 568, phone: true, theme: 'black', lang: 'de-DE' }, { w: 1280, h: 800, theme: 'black' }];
const SAID = 'I put the letter in the box today, the one I kept rewriting.';
const COMMAND = 'grep -ril "letter" ~/made-up/notes \\\n  --include="*.md" \\\n  | head -n 20';

async function view(browser, { w, h, phone = false, theme, lang = 'en-US' }) {
  const at = `${w}-${theme}${lang === 'en-US' ? '' : `-${lang.slice(0, 2)}`}`, port = takePort(), base = `http://127.0.0.1:${port}`;
  const server = spawn(process.execPath, [path.join(__dirname, 'v2-stub-server.cjs'), String(port)], { env: { ...process.env, QA_DIST: DIST, QA_DIARY_TALK: '1' }, stdio: 'ignore' });
  try {
    for (let i = 0; i < 100; i += 1) { try { if ((await fetch(`${base}/api/ready`)).status < 500) break; } catch { /* not yet */ } await new Promise((r) => { setTimeout(r, 100); }); }
    const ctx = await browser.newContext({ viewport: { width: w, height: h }, timezoneId: 'UTC', locale: lang, colorScheme: theme === 'light' ? 'light' : 'dark', deviceScaleFactor: 2, reducedMotion: 'reduce', ...(phone ? { isMobile: true, hasTouch: true } : {}) });
    await ctx.addInitScript((t) => { try { localStorage.setItem('noevia.v2.theme', JSON.stringify(t === 'light' ? 'light' : 'dark')); if (t === 'black') localStorage.setItem('noevia.v2.appearance', JSON.stringify({ trueBlack: true })); } catch { /* no storage */ } }, theme);
    await ctx.request.post(`${base}/api/auth/login/password`, { data: { username: 'qa-v2', password: 'qa-v2-password' } });
    const tell = (talk) => ctx.request.post(`${base}/api/qa-diary`, { data: { talk } });
    await tell({ novie: true });
    const p = await ctx.newPage(); p.on('pageerror', (e) => check(false, `${at}: page error ${e.message}`));
    const shot = async (name) => { if (!SHOTS) return; fs.mkdirSync(SHOTS, { recursive: true }); await p.screenshot({ path: path.join(SHOTS, `novie-${at}-${name}.png`) }); };
    const whole = async (what) => {
      const m = await p.evaluate(() => { const v = document.querySelector('.run-talk [data-radix-scroll-area-viewport]') ?? document.body; return { side: Math.max(document.documentElement.scrollWidth - innerWidth, v.scrollWidth - v.clientWidth), small: [...document.querySelectorAll('[data-diary-talk] button')].filter((e) => { const r = e.getBoundingClientRect(); return r.width && (r.height < 43.5 || r.width < 43.5); }).map((e) => e.getAttribute('aria-label') || e.textContent.trim()), gap: document.querySelector('.run-foot').getBoundingClientRect().top - [...document.querySelectorAll('.thread > *')].at(-1).getBoundingClientRect().bottom }; });
      check(m.side <= 1, `${at}: ${what}: nothing sideways (${m.side})`); check(m.gap >= -1, `${at}: ${what}: the end is above the box (${Math.round(m.gap)} px)`); if (phone) check(!m.small.length, `${at}: ${what}: 44 px for a finger ${m.small.join(', ')}`);
    };
    const box = p.locator('.composer textarea'), send = async (words) => { await box.fill(words); await p.locator('.composer [data-control=send]').click(); };
    await p.goto(`${base}/ui-v2.html#/diary`); await box.waitFor({ timeout: 15000 });
    await p.locator('[data-who=home]').click(); await p.locator('[data-choose=novie]').waitFor(); await p.waitForTimeout(200); await shot('1-choose'); await p.locator('[data-choose=novie]').click(); await p.locator('[data-who=novie]').waitFor(); check(true, `${at}: Novie is chosen under the box`);
    await send(SAID); await p.locator('[data-by=novie]').waitFor(); await p.locator('[data-summary-fold]').first().waitFor(); await p.waitForTimeout(300); await shot('2-answered'); await whole('answered');
    await tell({ next: [{ hers: { waits: 'asleep', until: new Date(Date.now() + 3 * 3_600_000).toISOString() } }, { hers: { waits: 'behind' } }] });
    await send('Good night, then.'); await p.locator('[data-novie-waits=asleep]').waitFor(); await send('And one thing for tomorrow.'); await p.locator('[data-novie-waits=behind]').waitFor(); await p.waitForTimeout(300);
    check(await p.locator('.composer .stop').count() === 0 && await box.isEnabled(), `${at}: the box is free while she sleeps`); await shot('3-asleep'); await whole('asleep');
    await p.reload(); await p.locator('[data-novie-waits=asleep]').waitFor(); await p.locator('[data-novie-waits=behind]').waitFor(); check(true, `${at}: the same after a reload`);
    const choose = async (who) => { await p.locator('[data-who]').click(); await p.locator(`[data-choose=${who}]`).click(); await p.locator(`[data-who=${who}]`).waitFor(); };
    await choose('home'); await p.locator('[data-novie-still]').waitFor(); await p.waitForTimeout(200); await shot('3b-back-home'); await whole('back to the home model'); await choose('novie');
    await p.locator('[data-novie-waits=behind] [data-take-back]').click(); await p.locator('[data-stopped]').waitFor(); await p.waitForTimeout(200); await shot('4-taken-back'); await whole('taken back');
    await tell({ unlocked: false }); await send('Said while she was locked.'); await p.locator('[data-diary-unlock]').waitFor(); await p.waitForTimeout(300); await shot('5-locked'); await whole('locked'); await tell({ unlocked: true });
    await tell({ next: [{ hers: { card: { run: 'run_1', request: 'req_1', generation: 1, command: COMMAND, reason: 'to find what you wrote about the letter', choices: ['once', 'deny'], expires: new Date(Date.now() + 280_000).toISOString() } } }] });
    await send('Where did I write about the letter before?'); await p.locator('[data-novie-ask]').waitFor(); await p.waitForTimeout(700); await shot('6-asks'); await whole('her question');
    check(await p.locator('[data-novie-ask] pre').textContent() === COMMAND, `${at}: the whole command stands there`); 
    // Longer than a small page: it opens at its end, "Allow once" waits, and the line above the buttons leads to the beginning.
    const more = p.locator('[data-novie-more]'), allow = p.locator('[data-novie-allow]'), longer = await more.count() > 0;
    if (w === 320) check(longer, `${at}: her question is longer than this page`);
    if (longer) {
      check(await more.getAttribute('data-novie-more') === 'above' && await allow.isDisabled(), `${at}: its beginning wasn't seen yet: it can't be allowed`);
      await more.click(); await p.waitForTimeout(700); await shot('7-beginning');
      check(await p.evaluate(() => { const v = document.querySelector('.run-talk [data-radix-scroll-area-viewport]').getBoundingClientRect(), r = document.querySelector('[data-novie-ask] [data-request-start]').getBoundingClientRect(), b = document.querySelector('[data-novie-deny]').getBoundingClientRect(); return r.top >= v.top - 1 && b.bottom <= v.bottom + 1; }), `${at}: the page stays at the beginning, with the buttons in sight`);
    }
    check(await allow.isEnabled(), `${at}: read from its beginning to its end, it can be allowed`);
    await ctx.close();
  } finally { server.kill(); }
}
(async () => {
  const browser = await chromium.launch(process.env.QA_CHROME_PATH ? { executablePath: process.env.QA_CHROME_PATH } : {});
  try { await Promise.all(VIEWS.map((v) => view(browser, v).catch((e) => check(false, `${v.w}-${v.theme}: ${e.message.split('\n').slice(0, 3).join(' ')}`)))); } finally { await browser.close(); }
  console.log(failed ? `${failed} failed` : 'all passed'); process.exit(failed ? 1 : 0);
})();
