#!/usr/bin/env node
'use strict';
// Novie asks for permission, or a new device asks to be added, while he has something of hers open in a window: a large picture, a preview, the list of what opens her. Each lies over
// the whole page, on any screen, and both wait five minutes at most. He opened it himself, so it stays: a line in it says that somebody asks, and leads there with one press.
// A real browser and the made-up door only. 393 in the light, 320 in German, 1280.
const fs = require('node:fs');
const path = require('node:path');
const { spawn } = require('node:child_process');
const { takePort } = require('./ports.cjs');

const ROOT = path.join(__dirname, '..');
const DIST = path.resolve(process.env.QA_DIST || path.join(ROOT, 'dist'));
const OUT = path.resolve(process.env.QA_SHOTS || path.join(ROOT, 'qa-out', 'v2-novie-ask-over-views'));
const pw = require(process.env.PLAYWRIGHT_MODULE || 'playwright');

let passed = 0, failed = 0;
const check = (ok, label, detail = '') => { if (ok) passed += 1; else failed += 1; console.log(`${ok ? 'PASS' : 'FAIL'} ${label}${detail ? `: ${detail}` : ''}`); };
const wait = (ms) => new Promise((r) => setTimeout(r, ms));
async function waitUp(base) {
  for (let i = 0; i < 120; i += 1) { try { if ((await fetch(`${base}/api/ready`)).status < 500) return; } catch { /* not yet */ } await wait(100); }
  throw new Error('stub server did not start');
}
const DE = { locale: 'de-DE', phone: true };
const SIZES = { '320-de': { w: 320, h: 568, ...DE }, '393-light': { w: 393, h: 852, locale: 'en-GB', phone: true, light: true }, 'sideways-de': { w: 568, h: 320, ...DE }, 1280: { w: 1280, h: 800, locale: 'en-GB' } };

/** Whether he sees this button whole and a press on it lands there. */
const inReach = (page, what) => page.evaluate((sel) => {
  const all = [...document.querySelectorAll(sel)].filter((b) => b.getClientRects().length), b = all[0];
  if (all.length !== 1) return `there ${all.length} times`;
  const r = b.getBoundingClientRect(), low = window.visualViewport.offsetTop + window.visualViewport.height, y = (r.top + r.bottom) / 2;
  if (r.top < 0 || r.bottom > low + 0.5) return `at ${Math.round(r.top)} to ${Math.round(r.bottom)} of ${Math.round(low)}`;
  const hit = [r.left + r.height / 2, (r.left + r.right) / 2, r.right - r.height / 2].map((x) => document.elementFromPoint(x, y));
  return hit.every((h) => b.contains(h)) ? '' : `under ${hit.find((h) => !b.contains(h))?.className || 'something'}`;
}, what);

async function one(browser, name, how, run) {
  const port = takePort(), base = `http://localhost:${port}`;
  const child = spawn(process.execPath, [path.join(__dirname, 'v2-stub-server.cjs'), String(port)], { env: { ...process.env, QA_DIST: DIST, QA_NOVIE_TAB: '1' }, stdio: 'ignore' });
  const door = async (set) => (await fetch(`${base}/api/qa-novie-tab`, { method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify(set ? { set } : {}) })).json();
  let ctx, page;
  const shot = async (n) => { fs.mkdirSync(OUT, { recursive: true }); await page.screenshot({ path: path.join(OUT, `${name}-${n}.png`) }); };
  try {
    await waitUp(base);
    const block = (lang, code) => '```' + lang + '\n' + code + '\n```', at = new Date(Date.now() - 60000).toISOString();
    await door({ history: [{ message: 'm_1', at, who: 'him', text: 'A lemon, please', cut: false, pictures: 0 }, { message: 'm_2', at, who: 'novie', text: `Here is the page:\n\n${block('html', '<!doctype html><html><body><h1>Lemons</h1><p>One more, please.</p></body></html>')}`, cut: false, pictures: 0 }] });
    ctx = await browser.newContext({ viewport: { width: how.w, height: how.h }, isMobile: !!how.phone, hasTouch: !!how.phone, colorScheme: how.light ? 'light' : 'dark', locale: how.locale, reducedMotion: 'reduce', deviceScaleFactor: 2 });
    if (!(await ctx.request.post(`${base}/api/auth/login/password`, { data: { username: 'qa-v2', password: 'qa-v2-password' } })).ok()) throw new Error('login failed');
    await ctx.request.put(`${base}/api/account/preferences`, { data: { locale: how.locale } });
    await ctx.addInitScript((l) => { try { localStorage.setItem('noevia.v2.theme', JSON.stringify(l ? 'light' : 'dark')); } catch { /* no storage */ } }, how.light);
    page = await ctx.newPage(); const errors = []; page.on('pageerror', (e) => errors.push(e.message));
    const cdp = await ctx.newCDPSession(page), { key } = await door();
    await cdp.send('WebAuthn.enable');
    const { authenticatorId } = await cdp.send('WebAuthn.addVirtualAuthenticator', { options: { protocol: 'ctap2', transport: 'internal', hasResidentKey: true, hasUserVerification: true, isUserVerified: true, automaticPresenceSimulation: true } });
    await cdp.send('WebAuthn.addCredential', { authenticatorId, credential: { credentialId: Buffer.from(key.id, 'base64url').toString('base64'), isResidentCredential: false, rpId: 'localhost', privateKey: key.privateKey, signCount: 0 } });
    await page.goto(`${base}/#/agents`);
    await page.locator('[data-novie-tab="open"], [data-novie-unlock]').first().waitFor({ timeout: 15000 });
    if (await page.locator('[data-novie-unlock]').count()) await page.locator('[data-novie-unlock]').click({ timeout: 3000 }).catch(() => {});
    await page.locator('[data-novie-tab="open"]').waitFor({ timeout: 10000 });
    const say = async (words) => { await page.locator('[data-novie-box]').fill(words); await page.locator('[data-novie-send]').click(); };
    await say('#draw'); await page.locator('[data-novie-picture]').first().waitFor({ timeout: 15000 }); await page.locator('[data-novie-stop]').waitFor({ state: 'detached', timeout: 15000 });
    await run({ page, door, say, shot });
    const side = await page.evaluate(() => document.documentElement.scrollWidth - innerWidth); check(side <= 0, `${name}: nothing sideways`, String(side));
    check(!errors.length, `${name}: no page error`, errors.join(' | '));
  } catch (e) { check(false, `${name}: ${String(e.message).split('\n')[0]}`); if (page) await shot('broken').catch(() => {}); } finally { await ctx?.close().catch(() => {}); child.kill(); }
}
const DENY = '[data-novie-deny]';

/** What he can open over her page, and how. */
const VIEWS = {
  picture: { opens: (page) => page.locator('[data-novie-picture]').first().click(), view: '[data-novie-large]' },
  preview: { opens: (page) => page.locator('[data-novie-preview]').first().click(), view: '[data-novie-previewed]' },
  keys: { view: '[data-novie-keys]', opens: async (page, how) => { if (how.phone) await page.locator('[data-menu-button]').first().click(); await page.locator('.nav-i', { hasText: how.locale === 'de-DE' ? 'Was sie öffnet' : 'What opens her' }).click(); } },
};
const LINE = '[data-novie-behind]', CARD = '[data-novie-new-device]';
const soon = (ms) => new Date(Date.now() + ms).toISOString().replace(/\.\d+/, '');
const asking = { keys: { most: 8, asking: { ask: 'k_3Fq9sT2vXa7LmC4pRw8JdN', name: 'Windows', since: soon(0), until: soon(300000) }, list: [{ ask: null, name: null, at: null, noted: true }] } };
const back = (page) => page.evaluate(() => window.dispatchEvent(new Event('online')));

const CASES = [];
for (const [name, how] of Object.entries(SIZES)) for (const [what, { opens, view }] of Object.entries(VIEWS)) {
  CASES.push((b) => one(b, `${name}-${what}`, how, async ({ page, door, say, shot }) => {
    const at = `${name}, ${what}`, box = page.locator(view);
    // She is at some steps; he opens it meanwhile, and then she asks.
    await say('#steps #command'); await opens(page, how); await box.waitFor({ timeout: 8000 });
    await page.locator('[data-novie-ask]').first().waitFor({ state: 'attached', timeout: 15000 }); await page.waitForTimeout(700); await shot('asks');
    const hidden = await inReach(page, DENY), line = await inReach(page, LINE);
    check(!hidden || !line, `${at}: he can see that she asks`, `the question: ${hidden || 'in reach'}; the line: ${line || 'in reach'}`);
    check(await box.isVisible(), `${at}: what he opened stays open`);
    if (line) return;
    await page.locator(LINE).click(); await box.waitFor({ state: 'detached', timeout: 6000 }); await page.waitForTimeout(900); await shot('led');
    const no = await inReach(page, DENY); check(!no, `${at}: one press closes it and leads to her question`, no);
    check(await page.evaluate(() => !!document.activeElement?.closest('[data-novie-ask]')), `${at}: a keyboard and a screen reader are there too`);
    await page.locator(DENY).click({ timeout: 4000 }); await page.waitForFunction(() => !document.querySelector('[data-novie-ask]'), null, { timeout: 8000 });
    await page.locator('[data-novie-stop]').waitFor({ state: 'detached', timeout: 15000 });
    // Nobody asks: no line. Then a new device does.
    await opens(page, how); await box.waitFor({ timeout: 8000 }); check(await page.locator(LINE).count() === 0, `${at}: and no line when nobody asks`);
    await door({ falsely: { state: asking } }); await back(page); await page.locator(LINE).waitFor({ timeout: 10000 }); await page.waitForTimeout(300); await shot('device');
    const dev = await inReach(page, LINE); check(!dev && await box.isVisible(), `${at}: a new device asks, and the line says so`, dev);
    await page.locator(LINE).click(); await box.waitFor({ state: 'detached', timeout: 6000 }); await page.waitForTimeout(900); await shot('device-led');
    const card = await page.evaluate((sel) => { const r = document.querySelector(sel)?.getBoundingClientRect(); return r && r.top >= 0 && r.top < innerHeight / 2 && !!document.activeElement?.closest(sel); }, CARD);
    check(card, `${at}: one press leads to the card of the device`);
  }));
}

(async () => {
  if (!fs.existsSync(path.join(DIST, 'ui-v2.html'))) { console.error(`no build at ${DIST}`); process.exit(1); }
  const browser = await pw.chromium.launch(process.env.QA_CHROME_PATH ? { executablePath: process.env.QA_CHROME_PATH } : {});
  try { const todo = [...CASES]; await Promise.all(Array.from({ length: 5 }, async () => { while (todo.length) await todo.shift()(browser); })); } finally { await browser.close(); }
  console.log(`SUMMARY: ${passed} passed, ${failed} failed`); process.exit(failed ? 1 : 0);
})();
