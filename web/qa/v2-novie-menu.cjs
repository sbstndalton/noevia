#!/usr/bin/env node
// Her menu and the head of her page with a door that tells the days, what she is doing, and can stop everything: browser check and pictures, on the stub
// server's made-up door. And the same with older doors, which show none of it.
'use strict';
const fs = require('node:fs');
const net = require('node:net');
const path = require('node:path');
const { spawn } = require('node:child_process');

const DIST = path.resolve(process.env.QA_DIST || path.join(__dirname, '..', 'dist'));
const OUT = path.resolve(process.env.QA_SHOTS || path.join(__dirname, '..', '..', 'reports', 'novie-menu'));
const { chromium } = require(process.env.PLAYWRIGHT_MODULE || 'playwright-core');
const SIZES = [
  { name: '390', width: 390, height: 844, phone: true, schemes: ['dark', 'light'] }, { name: '320-de', width: 320, height: 640, phone: true, schemes: ['dark'], locale: 'de-DE' },
  { name: '1440', width: 1440, height: 900, schemes: ['dark', 'light'] },
];
let failed = 0, passed = 0;
const check = (ok, what, seen) => { if (ok) passed += 1; else failed += 1; console.log(`${ok ? 'PASS' : 'FAIL'} ${what}${ok || seen === undefined ? '' : ` ${JSON.stringify(seen)}`}`); };

async function stub() {
  const port = await new Promise((r) => { const s = net.createServer(); s.listen(0, '127.0.0.1', () => { const p = s.address().port; s.close(() => r(p)); }); });
  const child = spawn(process.execPath, [path.join(__dirname, 'v2-stub-server.cjs'), String(port)], { env: { ...process.env, QA_DIST: DIST, AGENTS_BACKEND: '1', QA_AGENT_STATES: '1', QA_WORKSPACES: 'novies-place', QA_NOVIE_TAB: '1', QA_CODE: '1' }, stdio: 'ignore' });
  const base = `http://localhost:${port}`;
  for (let i = 0; i < 100; i += 1) { try { if ((await fetch(`${base}/api/ready`)).status < 500) return { child, base }; } catch { /* not up yet */ } await new Promise((r) => setTimeout(r, 100)); }
  throw new Error('stub server did not start');
}
const door = async (base, set) => (await fetch(`${base}/api/qa-novie-tab`, { method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify({ set }) })).json();
async function passkey(ctx, page, base) {
  const { key } = await door(base);
  const cdp = await ctx.newCDPSession(page);
  await cdp.send('WebAuthn.enable');
  const { authenticatorId } = await cdp.send('WebAuthn.addVirtualAuthenticator', { options: { protocol: 'ctap2', transport: 'internal', hasResidentKey: true, hasUserVerification: true, isUserVerified: true, automaticPresenceSimulation: true } });
  await cdp.send('WebAuthn.addCredential', { authenticatorId, credential: { credentialId: Buffer.from(key.id, 'base64url').toString('base64'), isResidentCredential: false, rpId: 'localhost', privateKey: key.privateKey, signCount: 0 } });
}
/** A made-up talk over `n` days. Yesterday is longer than a screen, so its beginning has to be looked for. */
const talk = (n) => {
  const out = [], now = new Date();
  for (let d = n - 1; d >= 0; d -= 1) for (let i = 0; i < (d === 1 ? 14 : 4); i += 1) {
    const at = new Date(now.getFullYear(), now.getMonth(), now.getDate() - d, d ? 9 + Math.floor(i / 2) : 0, i);
    out.push({ message: `m_${d}_${i}`, at: at.toISOString(), who: i % 2 ? 'novie' : 'him', text: i % 2 ? `The fern by the wall is fine. Day ${d}, answer ${i}. It likes the drip from the gutter, and there is no sun there before noon.` : `How is the balcony, day ${d}?`, cut: false, pictures: 0 });
  }
  return out;
};

async function walk(browser, size, scheme) {
  const at = `${size.name}/${scheme}`;
  const { child, base } = await stub();
  let page, ctx;
  const shot = (name) => page.screenshot({ path: path.join(OUT, `${size.name}-${scheme}-m${name}.png`) });
  try {
    await fetch(`${base}/api/auth/login/password`, { method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify({ username: 'qa-v2', password: 'qa-v2-password' }) });
    ctx = await browser.newContext({ viewport: { width: size.width, height: size.height }, colorScheme: scheme, isMobile: !!size.phone, deviceScaleFactor: size.phone ? 2 : 1, hasTouch: !!size.phone, reducedMotion: 'reduce', locale: size.locale || 'en-US' });
    await ctx.addInitScript((s) => { try { localStorage.setItem('noevia.v2.theme', JSON.stringify(s)); } catch { /* none */ } Document.prototype.hasFocus = () => true; }, scheme);
    if (size.locale) await ctx.route('**/api/auth/session', async (r) => { const res = await r.fetch(); const b = await res.json(); if (b.user) b.user.locale = size.locale; await r.fulfill({ response: res, json: b }); });
    page = await ctx.newPage();
    page.on('pageerror', (e) => check(false, `${at}: page error ${String(e).slice(0, 160)}`));
    await passkey(ctx, page, base);
    await door(base, { history: talk(12) });
    await page.goto(`${base}/`);
    await page.locator('[data-novie-tab="open"]').waitFor({ timeout: 20000 });
    const menu = size.phone ? '[data-phone-menu]' : '.side';
    const open = async () => { if (size.phone) { await page.locator('main [data-menu-button]').tap(); await page.waitForTimeout(500); } };
    const close = async () => { if (size.phone) { await page.locator('[data-menu-close]').evaluate((b) => b.click()); await page.waitForTimeout(400); } };
    const fits = async (what) => {
      const l = await page.evaluate((m) => {
        const seen = (e) => e.getClientRects().length > 0;
        return { over: document.documentElement.scrollWidth - innerWidth,
          cut: [...document.querySelectorAll(`${m} .nav-i > span, ${m} .recent > span, .nt-past h2, .nt-past button, .nt-bar small`)].filter((e) => seen(e) && e.scrollWidth > e.clientWidth + 1).map((e) => e.textContent),
          small: [...document.querySelectorAll(`${m} button, .nt-past button`)].filter(seen).map((e) => ({ t: e.textContent.slice(0, 20), h: Math.round(e.getBoundingClientRect().height) })).filter((r) => r.h < 44) };
      }, menu);
      check(l.over <= 0 && !l.cut.length, `${at}: ${what}: nothing sticks out or is cut`, l);
      if (size.phone) check(!l.small.length, `${at}: ${what}: big enough for a thumb`, l.small);
    };
    const doing = { kind: 'own', words: 'Sorting your photos', done: 214, of: 380, since: null };
    await door(base, { doing });
    await page.reload(); await page.locator('[data-novie-tab="open"]').waitFor({ timeout: 20000 });
    await page.waitForFunction(() => /214/.test(document.querySelector('.nt-bar small')?.textContent || ''), null, { timeout: 8000 });
    await open();
    await page.locator(`${menu} [data-novie-day]`).first().waitFor({ timeout: 8000 });
    check(await page.locator(`${menu} [data-novie-day]`).count() === 7, `${at}: a week of days, the rest on request`);
    check(/214/.test(await page.locator(`${menu} [data-novie-doing]`).innerText()), `${at}: what she is doing, in the menu too`);
    await fits('menu'); await shot('1-menu');
    await page.locator(`${menu} [data-novie-day]`).first().click();
    await page.locator('[data-novie-past]').waitFor({ timeout: 8000 });
    await page.waitForTimeout(600);
    const top = await page.evaluate(() => document.querySelector('[data-novie-begins]').getBoundingClientRect().top - document.querySelector('.nt-scroll').getBoundingClientRect().top);
    check(top >= 0 && top < 80, `${at}: the day opens where it begins`, top);
    await fits('an earlier day'); await shot('2-day');
    await page.locator('.nt-scroll').evaluate((el) => { el.scrollTop = el.scrollHeight; });
    await page.waitForTimeout(150); await shot('3-day-end');
    await page.locator('[data-novie-next-day]').click();
    await page.waitForFunction(() => !document.querySelector('[data-novie-past]'), null, { timeout: 8000 });
    check(true, `${at}: at its end it goes on to the next day, here today`);
    await door(base, { left_after: [{ where: 'job' }, { where: 'program' }] });
    await open();
    await page.locator(`${menu} [data-agent-stop] button`).last().click();
    await page.locator('[role="alertdialog"]').waitFor(); await page.waitForTimeout(250);
    await shot('4-stop-asks');
    await page.locator('[role="alertdialog"] button').last().click();
    await page.waitForFunction((m) => document.querySelector(`${m} [data-agent-stop] [role="status"]`)?.textContent, menu, { timeout: 15000 });
    const line = await page.locator(`${menu} [data-agent-stop] [role="status"]`).innerText();
    check(size.locale ? /geplanter Auftrag und ein Programm/.test(line) : /Still going on: a scheduled job and a program she started\./.test(line), `${at}: it says what goes on`, line);
    await fits('after the stop'); await shot('5-stopped');
    await close();
    // Older doors: the one from before all of it, and the one that has only the days.
    for (const [older, days] of [[true, false], ['days', true]]) {
      await door(base, { older, doing: null });
      await page.reload(); await page.locator('[data-novie-tab="open"]').waitFor({ timeout: 20000 });
      await open(); await page.waitForTimeout(700);
      const seen = await page.evaluate((m) => ({ days: !!document.querySelector(`${m} [data-novie-days]`), doing: !!document.querySelector('[data-novie-doing]'), stop: document.querySelector(`${m} [data-agent-stop]`)?.textContent }), menu);
      check(seen.days === days && !seen.doing && !/everything|Alles/.test(seen.stop || ''), `${at}: an older door (${older}): ${days ? 'only the days' : 'none of it'}`, seen);
      if (older === true) await shot('6-older-door');
      await close();
    }
  } catch (e) { check(false, `${at}: ${String(e).split('\n')[0]}`); await page?.screenshot({ path: path.join(OUT, `${size.name}-${scheme}-mbroken.png`) }).catch(() => {}); } finally { await ctx?.close().catch(() => {}); child.kill(); }
}

(async () => {
  fs.mkdirSync(OUT, { recursive: true });
  const browser = await chromium.launch({ executablePath: process.env.QA_CHROME_PATH || undefined });
  try { await Promise.all(SIZES.map(async (size) => { for (const scheme of size.schemes) await walk(browser, size, scheme); })); } finally { await browser.close(); }
  console.log(`${passed} passed, ${failed} failed`);
  process.exit(failed ? 1 : 0);
})();
