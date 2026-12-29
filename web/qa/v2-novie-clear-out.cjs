#!/usr/bin/env node
// Browser check and pictures of Novie's cleared menu and of the line that says what she is doing, on the stub server's made-up door.
// - her menu: the talk, her computer, the rest; no "Earlier tasks" (their way is Settings > Agent), and "Novie's Place" only while there is a page of hers
// - an old link to that page says that there is none, with the way back to the talk; her first page brings the entry without a reload
// - the line under his message names her step and how long it runs; after a reload it says what her door does: since when she answers and the step, only the time, or neither
'use strict';
const fs = require('node:fs');
const path = require('node:path');
const { spawn } = require('node:child_process');
const { takePort } = require('./ports.cjs');

const DIST = path.resolve(process.env.QA_DIST || path.join(__dirname, '..', 'dist'));
const OUT = path.resolve(process.env.QA_SHOTS || path.join(__dirname, '..', '..', 'reports', 'novie-clear-out'));
const { chromium } = require(process.env.PLAYWRIGHT_MODULE || 'playwright-core');
let failed = 0, passed = 0;
const check = (ok, what, seen) => { if (ok) passed += 1; else failed += 1; console.log(`${ok ? 'PASS' : 'FAIL'} ${what}${ok || seen === undefined ? '' : ` ${JSON.stringify(seen)}`}`); };
const P = { phone: true }, SIZES = [{ w: 393, h: 852, l: 'en-GB', ...P }, { w: 320, h: 640, l: 'de-DE', ...P }, { w: 320, h: 640, l: 'en-GB', ...P }, { w: 393, h: 852, l: 'de-DE', ...P }, { w: 1280, h: 800, l: 'en-GB' }];
const WORDS = {
  'en-GB': { talk: 'Our talk', earlier: 'Earlier tasks', none: 'There is no page of hers here yet.', has: /^She has your message · 0:\d\d$/, runs: /^Running a command · 0:\d\d$/, told: /^Answering · 1:\d\d · reading a web page$/, time: /^Answering · 1:\d\d$/, still: /^Still answering\. It appears here when she is done\.$/ },
  'de-DE': { talk: 'Unser Gespräch', earlier: 'Frühere Aufgaben', none: 'Hier gibt es noch keine Seite von ihr.', has: /^Sie hat deine Nachricht · 0:\d\d$/, runs: /^Führt einen Befehl aus · 0:\d\d$/, told: /^Antwortet · 1:\d\d · liest eine Webseite$/, time: /^Antwortet · 1:\d\d$/, still: /^Antwortet noch\./ },
};

async function walk(browser, { w, h, l, phone }) {
  const at = `${w} ${l.slice(0, 2)}`, words = WORDS[l], port = takePort(), base = `http://localhost:${port}`;
  const child = spawn(process.execPath, [path.join(__dirname, 'v2-stub-server.cjs'), String(port)], { env: { ...process.env, QA_DIST: DIST, AGENTS_BACKEND: '1', QA_AGENT_STATES: '1', QA_AGENT: '1', QA_WORKSPACES: 'novies-place', QA_NOVIE_TAB: '1', QA_NOVIE_SCREEN: 'live' }, stdio: 'ignore' });
  const post = async (p, b) => (await fetch(base + p, { method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify(b) })).json(), door = (set) => post('/api/qa-novie-tab', { set });
  let ctx, page;
  const shot = (name) => page.screenshot({ path: path.join(OUT, `${at.replace(' ', '-')}-${name}.png`) });
  const until = async (what, fn, arg, ms = 20000) => { for (const end = Date.now() + ms; Date.now() < end;) { if (await page.evaluate(fn, arg)) return true; await page.waitForTimeout(100); } check(false, `${at}: ${what} did not come`); return false; };
  const fits = async (what) => {
    const bad = await page.evaluate((touch) => {
      const seen = (e) => e.getClientRects().length > 0, box = (e) => e.getBoundingClientRect();
      const over = document.documentElement.scrollWidth - innerWidth, out = [...document.querySelectorAll('[data-novie-now], [data-phone-menu] .nav-i, [data-snapshot-state] button, [data-agent-earlier]')].filter(seen);
      return { over, sideways: out.filter((e) => box(e).right > innerWidth + 1 || box(e).left < -1 || e.scrollWidth > e.clientWidth + 1).map((e) => e.textContent), small: touch ? out.filter((e) => e.tagName === 'BUTTON' && box(e).height < 43.5).map((e) => e.textContent) : [] };
    }, !!phone);
    check(bad.over <= 0 && !bad.sideways.length && !bad.small.length, `${at}: ${what}: nothing sticks out, is cut or too small`, bad);
  };
  const MENU = phone ? '[data-phone-menu]' : 'nav[data-rail-mode="agents"]';
  const rows = () => page.evaluate((s) => [...document.querySelectorAll(`${s} button`)].filter((b) => b.getClientRects().length).map((b) => b.textContent.trim()), MENU);
  const has = (name) => until(`${name} in the menu`, ([s, n]) => [...document.querySelectorAll(`${s} button`)].some((b) => b.textContent.includes(n)), [MENU, name]);
  const line = (re) => until(`the line ${re}`, ([s, f]) => { const e = document.querySelector('[data-novie-now]'); return !!e && new RegExp(s, f).test(e.textContent); }, [re.source, re.flags]);
  try {
    let up = false; for (let i = 0; i < 100 && !up; i += 1) { up = await fetch(`${base}/api/ready`).then((r) => r.status < 500, () => false); if (!up) await new Promise((r) => { setTimeout(r, 100); }); }
    await post('/api/qa-novies-place', { state: 'missing' });
    ctx = await browser.newContext({ viewport: { width: w, height: h }, isMobile: !!phone, hasTouch: !!phone, deviceScaleFactor: phone ? 2 : 1, colorScheme: 'dark', reducedMotion: 'reduce', locale: l });
    await ctx.request.post(`${base}/api/auth/login/password`, { data: { username: 'qa-v2', password: 'qa-v2-password' } }); await ctx.request.put(`${base}/api/account/preferences`, { data: { locale: l } });
    await ctx.addInitScript(() => { try { localStorage.setItem('noevia.v2.theme', '"dark"'); localStorage.setItem('noevia.v2.appearance', JSON.stringify({ trueBlack: true })); } catch { /* none */ } });
    page = await ctx.newPage(); page.on('pageerror', (e) => check(false, `${at}: page error ${String(e).slice(0, 160)}`));
    const { key } = await door({}), cdp = await ctx.newCDPSession(page);
    await cdp.send('WebAuthn.enable');
    const { authenticatorId } = await cdp.send('WebAuthn.addVirtualAuthenticator', { options: { protocol: 'ctap2', transport: 'internal', hasResidentKey: true, hasUserVerification: true, isUserVerified: true, automaticPresenceSimulation: true } });
    await cdp.send('WebAuthn.addCredential', { authenticatorId, credential: { credentialId: Buffer.from(key.id, 'base64url').toString('base64'), isResidentCredential: false, rpId: 'localhost', privateKey: key.privateKey, signCount: 0 } });

    // An old link to her page, and there is none.
    await page.goto(`${base}/#/workspace/novies-place`); await page.locator('[data-novies-place-back]').waitFor({ timeout: 20000 });
    check((await page.locator('[data-snapshot-state="missing"]').innerText()).includes(words.none), `${at}: an old link says that there is no page`); await fits('no page'); await shot('1-no-page');
    await page.locator('[data-novies-place-back]').click();
    await page.locator('[data-novie-tab="open"], [data-novie-unlock]').first().waitFor({ timeout: 20000 }); await page.waitForTimeout(600);
    if (await page.locator('[data-novie-unlock]').count()) await page.locator('[data-novie-unlock]').click({ timeout: 3000 }).catch(() => {});
    await page.locator('[data-novie-tab="open"]').waitFor({ timeout: 15000 }); check(page.url().endsWith('#/agents'), `${at}: and one press leads to the talk`, page.url());

    if (phone) await page.locator('main [data-menu-button]').click(); await has(words.talk); await page.waitForTimeout(700);
    let now = await rows(); check(!now.some((r) => r === words.earlier || r.includes("Novie's Place")), `${at}: no earlier tasks and no page of hers in the menu`, now); await fits('the menu'); await shot('2-menu');
    await post('/api/qa-novies-place', { state: 'ok' }); await page.evaluate(() => document.dispatchEvent(new Event('visibilitychange')));
    await has("Novie's Place"); await page.waitForTimeout(300); now = await rows(); const place = now.findIndex((r) => r.includes("Novie's Place")), pc = now.findIndex((r) => r.includes("Novie's computer"));
    check(pc >= 0 && pc < place, `${at}: her first page brings the entry without a reload, below her computer`, now); await shot('3-menu-with-page');
    await post('/api/qa-novies-place', { state: 'invalid' }); await page.evaluate(() => document.dispatchEvent(new Event('visibilitychange'))); await page.waitForTimeout(800); check((await rows()).some((r) => r.includes("Novie's Place")), `${at}: a page of hers that can't be shown keeps its entry`); await post('/api/qa-novies-place', { state: 'ok' });
    if (phone) { await page.locator('[data-menu-close]').evaluate((b) => b.click()); /* only for a screen reader: a finger taps beside the menu */ await page.waitForTimeout(700); }

    // What she is doing.
    await page.locator('[data-novie-box]').fill('#thinks Which pot is the right one for the fern?'); await page.locator('[data-novie-send]').click();
    if (await line(words.has)) check(true, `${at}: until she has begun: she has it, with the time`); await fits('she has it'); await shot('4-has-it');
    await until('her answer', () => !document.querySelector('[data-novie-live]') && document.querySelectorAll('[data-novie-said]').length > 0);
    await page.locator('[data-novie-box]').fill('#tillstop Please look after the ferns.'); await page.locator('[data-novie-send]').click();
    await line(words.runs); const first = await page.locator('[data-novie-now]').innerText(); await page.waitForTimeout(2300); const later = await page.locator('[data-novie-now]').innerText();
    check(first !== later && words.runs.test(later), `${at}: her step, and the time goes on`, [first, later]); check(!/\d/.test(await page.locator('[data-novie-now-said]').innerText()), `${at}: a screen reader does not hear the seconds`); await fits('her step'); await shot('5-step');
    const here = { kind: 'here', words: null, done: null, of: null, where: null, thread: null };
    for (const [name, since, step, want] of [['6-told', 65000, 'browsing', words.told], ['7-time', 65000, null, words.time], ['7-untold', null, null, words.still]]) {
      await door({ doing: { ...here, since: since && Date.now() - since, step } }); await page.reload(); await page.locator('[data-novie-tab="open"]').waitFor({ timeout: 20000 });
      if (await line(want)) check(true, `${at}: after a reload, ${name.slice(2)}: what her door says`); await fits(name); await shot(name);
    }
    await door({ doing: null });

    // The tasks of Noevia's own agents have their way in Settings.
    await page.goto(`${base}/#/settings/agents-automation#agent`); const way = page.locator('[data-agent-earlier]'); await way.waitFor({ timeout: 20000 }); await way.scrollIntoViewIfNeeded(); await page.waitForTimeout(400); await fits('Settings'); await shot('8-settings');
    await way.click(); check(await until('the earlier tasks', () => location.hash === '#/agents/tasks'), `${at}: the earlier tasks are reached from Settings`); await page.waitForTimeout(800); await shot('9-earlier');
  } catch (e) { check(false, `${at}: ${String(e).split('\n')[0]}`); if (page) await shot('broken').catch(() => {}); } finally { await ctx?.close().catch(() => {}); child.kill(); }
}

(async () => {
  fs.mkdirSync(OUT, { recursive: true });
  const browser = await chromium.launch({ executablePath: process.env.QA_CHROME_PATH || undefined });
  try { await Promise.all(SIZES.map((s) => walk(browser, s))); } finally { await browser.close(); }
  console.log(`SUMMARY: ${passed} passed, ${failed} failed`); process.exit(failed ? 1 : 0);
})();
