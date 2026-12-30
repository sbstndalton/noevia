#!/usr/bin/env node
'use strict';
// What she did in an answer that is over, on Novie's page in a real browser, with the made-up door only (never her real chat, home or door).
// Phone 320 (German) and 393, computer 1280, black and light: asked for only at a tap, every step readable, what a tool said is only text, and what he reads stays where it is.
const fs = require('node:fs');
const path = require('node:path');
const { spawn } = require('node:child_process');
const { takePort } = require('./ports.cjs');

const ROOT = path.join(__dirname, '..');
const DIST = path.resolve(process.env.QA_DIST || path.join(ROOT, 'dist'));
const OUT = path.resolve(process.env.QA_SHOTS || path.join(ROOT, 'qa-out', 'v2-novie-steps'));
const pw = require(process.env.PLAYWRIGHT_MODULE || 'playwright');

let passed = 0;
let failed = 0;
const check = (ok, label, detail = '') => {
  if (ok) { passed += 1; console.log(`PASS ${label}${detail ? `: ${detail}` : ''}`); }
  else { failed += 1; console.log(`FAIL ${label}${detail ? `: ${detail}` : ''}`); }
};

const wait = (ms) => new Promise((r) => setTimeout(r, ms));
async function waitUp(base) {
  for (let i = 0; i < 120; i += 1) {
    try { if ((await fetch(`${base}/api/ready`)).status < 500) return; } catch {}
    await wait(100);
  }
  throw new Error('stub server did not start');
}

async function doorApi(base, set) {
  const res = await fetch(`${base}/api/qa-novie-tab`, {
    method: 'POST',
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify(set ? { set } : {}),
  });
  return res.json();
}

async function addPasskey(ctx, page, base) {
  const { key } = await doorApi(base);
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

async function setLanguage(ctx, base, locale) {
  await ctx.request.put(`${base}/api/account/preferences`, { data: { locale } }).catch(() => {});
}

const CASES = [
  { name: '320-de-black', w: 320, h: 640, locale: 'de-DE', phone: true },
  { name: '393-light', w: 393, h: 852, locale: 'en-GB', phone: true, light: true },
  { name: '1280-black', w: 1280, h: 800, locale: 'en-GB' },
  { name: '1280-light', w: 1280, h: 800, locale: 'en-GB', light: true },
];

async function one(browser, { name, w, h, locale, phone = false, light = false }) {
  const port = takePort(), base = `http://localhost:${port}`;
  const child = spawn(process.execPath, [path.join(__dirname, 'v2-stub-server.cjs'), String(port)], { env: { ...process.env, QA_DIST: DIST, QA_NOVIE_TAB: '1' }, stdio: 'ignore' });
  try {
    await waitUp(base);
    const ctx = await browser.newContext({ viewport: { width: w, height: h }, isMobile: phone, hasTouch: phone, colorScheme: light ? 'light' : 'dark', locale, reducedMotion: 'reduce', deviceScaleFactor: 2, acceptDownloads: true });
    const login = await ctx.request.post(`${base}/api/auth/login/password`, { data: { username: 'qa-v2', password: 'qa-v2-password' } });
    if (!login.ok()) throw new Error(`login failed: ${login.status()}`);
    await setLanguage(ctx, base, locale);
    const page = await ctx.newPage(), elsewhere = [], errors = [];
    page.on('request', (r) => { if (!r.url().startsWith(base) && !/^(data|blob):/.test(r.url())) elsewhere.push(r.url()); });
    page.on('pageerror', (e) => errors.push(e.message));
    await ctx.addInitScript((l) => { try { localStorage.setItem('noevia.v2.theme', JSON.stringify(l ? 'light' : 'dark')); if (!l) localStorage.setItem('noevia.v2.appearance', JSON.stringify({ trueBlack: true })); } catch { /* no storage */ } }, light);
    await addPasskey(ctx, page, base);
    // A talk he can scroll: in a short one everything stands at the bottom and grows upwards anyway.
    await doorApi(base, { history: Array.from({ length: 24 }, (_, i) => ({ message: `m_old${i}`, at: '2026-12-27T14:00:00Z', who: i % 2 ? 'novie' : 'him', text: i % 2 ? 'The basil is fine, and the lemon tree has a new leaf.' : 'How are the plants?', cut: false, pictures: 0 })) });
    await page.goto(`${base}/#/agents`);
    // It may open by itself; where the browser wants a press first, the button is there.
    await page.locator('[data-novie-tab="open"], [data-novie-unlock]').first().waitFor({ timeout: 15000 });
    if (await page.locator('[data-novie-tab="open"]').count() === 0) await page.locator('[data-novie-unlock]').click().catch(() => {});
    await page.locator('[data-novie-tab="open"]').waitFor({ timeout: 15000 });
    const say = async (words) => {
      const box = page.locator('[data-novie-tab] textarea');
      await box.fill(words);
      await page.keyboard.press(phone ? 'Control+Enter' : 'Enter');
      if (await box.inputValue()) await page.locator('[data-novie-tab] [data-novie-send], [data-novie-tab] button[type=submit]').first().click();
    };
    const shot = async (n) => { fs.mkdirSync(OUT, { recursive: true }); await page.screenshot({ path: path.join(OUT, `${name}-${n}.png`) }); };
    const noOverflow = async (what) => {
      const over = await page.evaluate(() => Math.max(Math.round(document.documentElement.scrollWidth - innerWidth), ...[...document.querySelectorAll('.nt-steps, .nt-steps *')].filter((e) => e.getClientRects().length).map((e) => Math.round(e.getBoundingClientRect().right - innerWidth))));
      check(over <= 0, `${name}: ${what}: no sideways overflow`, String(over));
    };
    const asked = async () => (await doorApi(base)).heard.filter((h) => h.do === 'steps').length;
    const de = locale === 'de-DE';

    await say('#past How is the lemon tree?');
    const line = page.locator('.nt-steps-line').first();
    await line.waitFor({ timeout: 15000 });
    check((await line.innerText()).trim() === (de ? '5 Schritte' : '5 steps'), `${name}: one quiet line under the answer`, await line.innerText());
    check(await asked() === 0, `${name}: nothing is asked before he taps`);
    const tall = (el) => el.evaluate((e) => Math.round(e.getBoundingClientRect().height));
    check(await tall(line) >= 44, `${name}: the line meets the 44px tap target`, `${await tall(line)}px`);
    await shot('1-line');

    const at = async () => Math.round((await line.boundingBox()).y);
    const long = await page.evaluate(() => { const e = document.querySelector('.nt-scroll'); return e.scrollHeight - e.clientHeight; });
    check(long > 200, `${name}: the talk is longer than the view`, String(long));
    const was = await at();
    if (phone) await line.click(); else { await line.focus(); await page.keyboard.press('Enter'); }
    const rows = page.locator('.nt-step');
    await rows.first().waitFor({ timeout: 8000 });
    await page.waitForTimeout(200);
    check(await rows.count() === 5 && await asked() === 1, `${name}: a tap lists them, asked once`, String(await rows.count()));
    const stood = await at(), view = await page.evaluate(() => {
      const talk = document.querySelector('.nt-scroll'), t = talk.getBoundingClientRect(), all = document.querySelector('.nt-steps').getBoundingClientRect();
      return { above: Math.round(all.top - t.top), below: Math.round(t.bottom - (parseFloat(getComputedStyle(talk).paddingBottom) || 0) - all.bottom), box: Math.round(document.querySelector('[data-novie-box]').getBoundingClientRect().top - all.bottom) };
    });
    check(view.above >= 0 && (view.below >= -1 || view.above <= 25), `${name}: what he opened is in view, and so is the line he tapped`, JSON.stringify({ was, stood, ...view }));
    // How many lines of it lie under the two arrows. What is longer than the view may: then the line he tapped comes first, right below the top.
    const under = (what) => page.evaluate((q) => {
      const all = [...document.querySelectorAll(q)].filter((e) => e.getClientRects().length), ways = document.querySelector('[data-novie-ways][data-up]')?.getBoundingClientRect();
      if (!ways || all[0].getBoundingClientRect().top - document.querySelector('.nt-scroll').getBoundingClientRect().top <= 25) return 0;
      return all.filter((e) => { const g = document.createRange(); g.selectNodeContents(e); return [...g.getClientRects()].some((r) => r.width && r.right > ways.left && r.left < ways.right && r.bottom > ways.top && r.top < ways.bottom); }).length;
    }, what);
    check(await under('.nt-steps-line, .nt-step-line') === 0, `${name}: the two arrows lie on nothing he has opened`);
    await page.waitForTimeout(1300);
    check(Math.abs(await at() - stood) <= 1, `${name}: and then it stays where it is`, `${stood} to ${await at()}`);
    check(await rows.nth(3).locator('.nt-step-failed').innerText() === (de ? 'hat nicht geklappt' : 'didn’t work') && await page.locator('.nt-step-failed').count() === 1, `${name}: the one that failed says so in words`);
    check(await rows.nth(2).locator('button').count() === 0, `${name}: her memory has nothing to open`);
    check((await rows.locator('button').evaluateAll((all) => all.map((e) => e.getBoundingClientRect().height))).every((h) => h >= 44), `${name}: every step that opens meets the 44px tap target`);
    check((await rows.nth(4).innerText()).startsWith(de ? 'Benutzt ein Werkzeug' : 'Using a tool') || (await rows.nth(4).innerText()).toLowerCase().startsWith(de ? 'benutzt ein werkzeug' : 'using a tool'), `${name}: a tool without a kind of its own is said in his language`, await rows.nth(4).innerText());
    await noOverflow('the list');
    await shot('2-list');

    await rows.nth(1).locator('button').click();
    check(await rows.nth(1).locator('pre').isVisible() && (await rows.nth(1).locator('.nt-step-out p').innerText()).length > 10, `${name}: the piece opens, and it says that there was more`);
    await page.waitForTimeout(200);
    check(await under('.nt-step:nth-child(2) :is(.nt-step-line, pre, p)') === 0, `${name}: nor on the piece he opened, and what it says below`);
    await shot('3-piece');
    await rows.nth(4).locator('button').click();
    await rows.nth(4).locator('pre').scrollIntoViewIfNeeded();
    const hostile = await page.evaluate(() => ({ bad: window.__bad ?? null, made: document.querySelectorAll('.nt-steps :is(a, img, script, b, strong)').length, text: document.querySelectorAll('.nt-step')[4].querySelector('pre').textContent }));
    check(hostile.bad === null && hostile.made === 0 && hostile.text.includes('<script>window.__bad=1</script>') && hostile.text.includes('](javascript:'), `${name}: HTML, links and script stay text`);
    await noOverflow('a very long word');
    await shot('4-hostile');

    await say('#privately Hello');
    await page.waitForFunction(() => document.querySelectorAll('[data-novie-said]').length >= 2 && !document.querySelector('[data-novie-live]'), null, { timeout: 15000 });
    const last = page.locator('.nt-steps').last();
    await page.waitForFunction(() => document.querySelectorAll('.nt-steps').length === 2, null, { timeout: 8000 });
    await last.locator('.nt-steps-line').click();
    const own = de ? 'Private Zeit' : 'Private time';
    await page.waitForFunction((w) => [...document.querySelectorAll('.nt-steps-said')].at(-1)?.textContent.startsWith(w), own, { timeout: 8000 }).catch(() => {});
    check((await last.innerText()).includes(own) && await last.locator('.nt-step').count() === 0, `${name}: private time says so and shows no steps`);
    await noOverflow('private');
    await shot('5-private');

    // Loaded again: the number stands in the history, and of private time there is nothing.
    await page.reload();
    await page.locator('[data-novie-tab="open"], [data-novie-unlock]').first().waitFor({ timeout: 15000 });
    if (await page.locator('[data-novie-tab="open"]').count() === 0) await page.locator('[data-novie-unlock]').click().catch(() => {});
    await line.waitFor({ timeout: 15000 });
    const left = await page.locator('.nt-steps').allInnerTexts();
    check(left.length === 1 && left[0].trim() === (de ? '5 Schritte' : '5 steps'), `${name}: after a reload the line is there at once, and none for the private answer`, left.join(' / '));

    check(elsewhere.length === 0, `${name}: no external requests`, elsewhere.join(' '));
    check(errors.length === 0, `${name}: no page errors`, errors.join(' | '));
    await ctx.close();
  } catch (e) { check(false, `${name}: ${String(e.message).split('\n')[0]}`); } finally { child.kill(); }
}

(async () => {
  if (!fs.existsSync(path.join(DIST, 'ui-v2.html'))) { console.error(`no build at ${DIST}`); process.exit(1); }
  const browser = await pw.chromium.launch(process.env.QA_CHROME_PATH ? { executablePath: process.env.QA_CHROME_PATH } : {});
  try { await Promise.all(CASES.map((c) => one(browser, c))); } finally { await browser.close(); }
  console.log(`SUMMARY: ${passed} passed, ${failed} failed`); process.exit(failed ? 1 : 0);
})();
