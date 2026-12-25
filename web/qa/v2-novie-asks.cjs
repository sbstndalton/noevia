#!/usr/bin/env node
// "Novie may ask bigger models" in a real browser over the stub server and a made-up server for the questions (qa/novie-asks-stub.cjs). Phones 393 and 320 wide with touch, computer 1280;
// dark and light; English and German. Checks: nothing sideways or cut, 44 px for a finger, AA contrast, the way through by keyboard, nothing of it without the server's yes, no page error.
//   npm run build && QA_SHOTS=<dir> node qa/v2-novie-asks.cjs
'use strict';
const path = require('node:path');
const fs = require('node:fs');
const net = require('node:net');
const { spawn } = require('node:child_process');
const { asksServer, asked, provider, MODELS } = require('./novie-asks-stub.cjs');
const DIST = path.resolve(process.env.QA_DIST || path.join(__dirname, '..', 'dist'));
const SHOTS = process.env.QA_SHOTS || '';
const { chromium } = require(process.env.PLAYWRIGHT_MODULE || 'playwright');
let failed = 0;
const check = (ok, m) => { if (!ok) failed++; console.log(`${ok ? 'PASS' : 'FAIL'}: ${m}`); };
const freePort = () => new Promise((res, rej) => { const s = net.createServer(); s.once('error', rej); s.listen(0, '127.0.0.1', () => { const { port } = s.address(); s.close(() => res(port)); }); });

const NAMES = [['claude', 'Claude'], ['chatgpt', 'ChatGPT'], ['gemini', 'Gemini']];
const at = (s) => Math.floor(Date.now() / 1000) - s;
/** As it is the first time: everything off, nothing asked. */
const first = () => asksServer({ providers: NAMES.map(([id, name], i) => provider({ id, name, ways: i === 1 ? ['signin'] : ['signin', 'key'] })) });
/** In use: one on, one switched off by the server, one with a paid key taking a break. */
const inUse = () => asksServer({
  providers: [provider({ id: 'claude', name: 'Claude', on: true }), provider({ id: 'chatgpt', name: 'ChatGPT', ways: ['signin'], state: 'switched_off', why: 'refused', at: at(3000) }), provider({ id: 'gemini', name: 'Gemini', on: true, way: 'key', model: 'synth-large', models: MODELS, hasKey: true, state: 'paused', until: at(-3600) })],
  limits: { hour: 6, day: 20, monthCents: 500 }, used: { hour: 6, day: 9, monthCents: 37, reservedCents: 24, resets: { hour: at(-1500), day: at(-40000), month: Date.UTC(2027, 0, 1, 12) / 1000 } }, refusedToday: { count: 3, last: 'ask_limit', at: at(200) },
  asks: [
    asked({ at: at(20), state: 'running', answer: null, seconds: null, model: null, question: 'A tomato plant on a cool balcony flowers but sets no fruit. What are the three most likely reasons, and how would one tell them apart without a laboratory?' }),
    asked({ at: at(1900), provider: 'gemini', model: 'synth-large', way: 'key', cents: 4, question: 'Why does a lighthouse lamp turn? Two sentences, please.', answer: 'So that a ship sees a flash with a rhythm of its own and knows which lighthouse it is.\n\nA turning lens also gathers the light into beams, which reach much farther than a lamp shining to all sides.' }),
    asked({ at: at(3000), provider: 'chatgpt', model: 'Synth Large', state: 'refused', answer: null, seconds: 2, question: 'Is there a simple proof that the square root of two is irrational?' }),
    asked({ at: at(90000), model: 'Synth Middle', question: 'What is a good order for repainting a small wooden boat?', answer: `${'Clean, sand, prime, let it dry, and only then paint. '.repeat(60)}`, seconds: 14 }),
  ],
});
const contrast = () => {
  const px = (c) => { const x = document.createElement('canvas').getContext('2d', { willReadFrequently: true }); x.fillStyle = c; x.fillRect(0, 0, 1, 1); return [...x.getImageData(0, 0, 1, 1).data]; };
  const lum = (c) => { const [r, g, b] = c.map((v) => { const s = v / 255; return s <= 0.03928 ? s / 12.92 : ((s + 0.055) / 1.055) ** 2.4; }); return 0.2126 * r + 0.7152 * g + 0.0722 * b; };
  const out = [];
  for (const e of document.querySelectorAll('[data-novie-asks] *')) {
    if (![...e.childNodes].some((n) => n.nodeType === 3 && n.textContent.trim()) || e.closest('button:disabled, [hidden]')) continue;
    let up = e; let back = [0, 0, 0, 0];
    while (up && back[3] < 255) { back = px(getComputedStyle(up).backgroundColor); up = up.parentElement; }
    const [a, b] = [lum(px(getComputedStyle(e).color).slice(0, 3)), lum(back.slice(0, 3))].sort((x, y) => y - x);
    const r = (a + 0.05) / (b + 0.05);
    if (r < 4.5) out.push(`${e.textContent.trim().slice(0, 24)} ${r.toFixed(2)}`);
  }
  return out;
};
const measure = () => {
  const box = document.querySelector('[data-novie-asks]'); const r = box.getBoundingClientRect(); const seen = (e) => e.getClientRects().length > 0 && !e.closest('.sr-only');
  // A switch is drawn small; what a finger reaches is its row of 44 px (phone:tap).
  const small = [...box.querySelectorAll('button:not([role="switch"]), input')].filter((e) => seen(e) && e.getBoundingClientRect().height < 43.5).map((e) => (e.textContent || e.getAttribute('aria-label') || e.tagName).slice(0, 24));
  const wide = [...box.querySelectorAll('p, span, button, h3, label, input')].filter((e) => seen(e) && (e.getBoundingClientRect().right > r.right + 14 || e.getBoundingClientRect().right > innerWidth || e.getBoundingClientRect().left < r.left - 14)).map((e) => e.textContent.slice(0, 30));
  const cut = [...box.querySelectorAll('p, span:not([class*="line-clamp"]), button')].filter((e) => seen(e) && getComputedStyle(e).overflowX !== 'visible' && e.scrollWidth > e.clientWidth + 1).map((e) => e.textContent.slice(0, 30));
  return { page: document.documentElement.scrollWidth - innerWidth, small, wide, cut };
};

(async () => {
  const port = await freePort();
  const BASE = `http://127.0.0.1:${port}`;
  const server = spawn(process.execPath, [path.join(__dirname, 'v2-stub-server.cjs'), String(port)], { env: { ...process.env, QA_DIST: DIST, QA_AI_PANE: '1', QA_CLI_RUNNER: '1' }, stdio: 'ignore' });
  const browser = await chromium.launch({ executablePath: process.env.QA_CHROME_PATH || undefined, args: ['--no-sandbox'] });
  try {
    for (let i = 0; i < 100; i++) { try { if ((await fetch(`${BASE}/api/ready`)).status < 500) break; } catch { /* not yet */ } await new Promise((r) => setTimeout(r, 100)); }
    if (SHOTS) fs.mkdirSync(SHOTS, { recursive: true });
    const VIEWS = [[393, 852, 'dark'], [393, 852, 'light'], [1280, 800, 'dark'], [1280, 800, 'light'], [320, 640, 'dark', 'de-DE'], [1280, 800, 'light', 'de-DE']];
    await Promise.all(VIEWS.map(async ([w, h, theme, lang = 'en-GB']) => {
      const phone = w < 768; const tag = `${w}-${theme}${lang === 'en-GB' ? '' : '-de'}`;
      const ctx = await browser.newContext({ viewport: { width: w, height: h }, locale: lang, timezoneId: 'America/New_York', colorScheme: theme, deviceScaleFactor: phone ? 2 : 1, reducedMotion: 'reduce', ...(phone ? { isMobile: true, hasTouch: true } : {}) });
      await ctx.request.post(`${BASE}/api/auth/login/password`, { data: { username: 'qa-v2', password: 'qa-v2-password' } });
      await ctx.addInitScript((t) => { try { localStorage.setItem('noevia.v2.theme', JSON.stringify(t)); } catch { /* blank */ } }, theme);
      const p = await ctx.newPage(); let s = first();
      p.on('pageerror', (e) => check(false, `${tag}: page error ${e.message}`));
      await p.route(/\/api\/novie-door\//, (route) => { const q = route.request(); const u = new URL(q.url()); const r = s.routes(u.pathname + u.search, q.method(), q.postDataJSON() ?? undefined); return r.body === null ? route.fulfill({ status: r.status }) : route.fulfill({ status: r.status, json: r.body }); });
      const shot = async (n) => { if (SHOTS) await p.screenshot({ path: path.join(SHOTS, `${n}-${tag}.png`) }); };
      const group = phone ? 'accounts-ai' : 'providers';
      const go = async (hash, wait) => { await p.goto('about:blank'); await p.goto(`${BASE}/ui-v2.html${hash}`); await p.locator(wait).first().waitFor({ state: 'visible', timeout: 20000 }); await p.waitForTimeout(400); };
      const press = (sel) => (phone ? p.locator(sel).first().tap() : p.locator(sel).first().click());
      const look = async (n) => {
        await p.waitForTimeout(250); await shot(n);
        const m = await p.evaluate(measure); check(m.page <= 0 && !m.wide.length && !m.cut.length && (!phone || !m.small.length), `${tag} ${n}: nothing sideways, cut or too small (${JSON.stringify(m)})`);
        const weak = await p.evaluate(contrast); check(!weak.length, `${tag} ${n}: every word is readable (${weak.join(' | ') || 'all 4.5 and more'})`);
      };
      const step = async (n, f) => { try { await f(); await look(n); } catch (e) { await shot(`${n}-stopped`); check(false, `${tag} ${n}: ${e.message.split('\n')[0]}`); } };
      const show = (sel) => p.locator(sel).first().scrollIntoViewIfNeeded();

      try {
        await go(`#/settings/${group}`, '[data-novie-asks-row]'); await show('[data-novie-asks-row]'); await p.waitForTimeout(200); await shot('1-row');
        const b = await p.locator('[data-novie-asks-row]').boundingBox(); check(b.height >= 43.5 && b.x >= 0 && b.x + b.width <= w, `${tag}: the row is whole and big enough (${Math.round(b.height)})`);
      } catch (e) { await shot('1-row-stopped'); check(false, `${tag} 1-row: ${e.message.split('\n')[0]}`); }
      await step('2-first', async () => {
        await press('[data-novie-asks-row]'); await p.locator('[data-novie-asks]').waitFor(); await p.locator('[data-asked-none]').waitFor({ state: 'attached' }); await p.waitForTimeout(500);
        check(await p.locator('h1:visible').last().evaluate((e) => { const r = e.getBoundingClientRect(); return /Novie/.test(e.textContent) && r.top >= 60 && r.bottom <= innerHeight / 2; }), `${tag}: the page opens at its top`);
      });
      await step('3-before-on', async () => { await press('[data-ask-provider="claude"] [role="switch"]'); await p.locator('[data-sure="on"] [data-sure-yes]:enabled').waitFor(); });
      await step('4-key', async () => {
        await press('[data-sure-no]'); await press('[data-ask-provider="gemini"] [data-ask-more]'); await press('[data-ask-provider="gemini"] [data-ask-how] button[role="combobox"]');
        await p.getByRole('option').nth(1).click(); await p.locator('[data-ask-provider="gemini"] [data-ask-key]').waitFor(); await show('[data-ask-provider="gemini"] [data-ask-key]');
      });
      try {
        await press(phone ? '[data-settings-back]' : '[data-novie-asks-back]'); await p.locator('[data-novie-asks]').waitFor({ state: 'detached', timeout: 5000 });
        check(new URL(p.url()).hash === `#/settings/${group}`, `${tag}: Back leads to the accounts (${new URL(p.url()).hash})`);
      } catch (e) { await shot('4-back-stopped'); check(false, `${tag} back: ${e.message.split('\n')[0]}`); }
      s = inUse();
      await step('5-in-use', () => go(`#/settings/${group}#novie-asks`, '[data-novie-asks]'));
      await step('6-limits', () => show('[data-ask-limit="month"]'));
      await step('7-list', async () => { await p.locator('[data-asked]').first().waitFor(); await p.locator('[data-asked]').last().scrollIntoViewIfNeeded(); });
      await step('8-open', async () => { await press('[data-asked]:nth-child(2) [aria-expanded]'); await p.locator('[data-asked]:nth-child(2) [data-asked-answer]').waitFor(); await show('[data-asked]:nth-child(2) [data-asked-delete]'); });
      await step('9-delete', async () => { await press('[data-asked]:nth-child(2) [data-asked-delete]'); await p.locator('[data-sure="one"]').waitFor(); await show('[data-sure="one"] [data-sure-no]'); await p.locator('[data-sure="one"] [data-sure-yes]:enabled').waitFor(); });
      await step('10-stopped', async () => { await press('[data-asked-stop]'); await p.locator('[data-asked-stop]').waitFor({ state: 'detached', timeout: 8000 }); });
      if (!phone && lang === 'en-GB') {
        try {
          s = first(); await go('#/settings/providers', '[data-novie-asks-row]'); await p.locator('[data-novie-asks-row]').focus(); await p.keyboard.press('Enter'); await p.locator('[data-novie-asks]').waitFor(); await p.waitForTimeout(300);
          check(await p.evaluate(() => document.activeElement?.tagName === 'H1'), `${tag}: the focus goes to the page's title`);
          const on = () => p.evaluate(() => document.activeElement?.matches('[data-ask-provider="claude"] [role="switch"]'));
          for (let i = 0; i < 30 && !(await on()); i++) await p.keyboard.press('Tab');
          check(await p.evaluate(() => { const c = getComputedStyle(document.activeElement); return c.outlineStyle !== 'none' || c.boxShadow !== 'none'; }), `${tag}: the focus is seen on a switch`);
          await p.keyboard.press('Space'); await p.locator('[data-sure="on"]').waitFor();
          check(await p.evaluate(() => document.activeElement?.matches('[data-sure="on"]')), `${tag}: the question has the focus`);
          await p.locator('[data-sure-yes]:enabled').waitFor(); await p.keyboard.press('Tab'); check(await p.evaluate(() => document.activeElement?.matches('[data-sure-yes]')), `${tag}: and Tab leads to its yes`); await p.waitForTimeout(700);
          await p.keyboard.press('Enter'); await p.locator('[data-ask-provider="claude"] [role="switch"][aria-checked="true"]').waitFor({ timeout: 5000 }); await p.waitForTimeout(150);
          check(await on(), `${tag}: switched on by keyboard, and the focus is back on the switch`);
        } catch (e) { await shot('11-keyboard-stopped'); check(false, `${tag} keyboard: ${e.message.split('\n')[0]}`); }
      }
      try {
        s.off = true; await go(`#/settings/${group}#novie-asks`, '[data-accounts-ai-pane]'); await p.waitForTimeout(600); await shot('12-off');
        check((await p.locator('[data-novie-asks], [data-novie-asks-row]').count()) === 0, `${tag}: without the server's yes there is neither row nor page`);
      } catch (e) { check(false, `${tag} off: ${e.message.split('\n')[0]}`); }
      await ctx.close();
    }));
  } finally { await browser.close(); server.kill(); }
  console.log(failed ? `${failed} failed` : 'all passed'); process.exit(failed ? 1 : 0);
})();
