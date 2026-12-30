#!/usr/bin/env node
'use strict';
// The next front end at its own address: the locked page and "What opens her" (src/v2/next/chat/Locked.tsx, src/v2/next/menu/opens), against the made-up door, with pictures. Every password is made up.
const fs = require('node:fs');
const path = require('node:path');
const { spawn } = require('node:child_process');
const { takePort } = require('./ports.cjs');

const DIST = path.resolve(process.env.QA_DIST || path.join(__dirname, '..', 'dist'));
const OUT = path.resolve(process.env.QA_SHOTS || path.join(__dirname, '..', 'qa-out', 'v2-next-opens'));
const pw = require(process.env.PLAYWRIGHT_MODULE || 'playwright');
const WORD = 'green kettles sing at noon';
let passed = 0, failed = 0;
const check = (ok, label, detail) => { if (ok) passed += 1; else failed += 1; console.log(`${ok ? 'PASS' : 'FAIL'} ${label}${ok || detail === undefined ? '' : `: ${JSON.stringify(detail)}`}`); };
const wait = (ms) => new Promise((r) => setTimeout(r, ms));
/** One browser of his. `passkey`: `hers` opens her, `none` is a browser that knows no passkeys, `fails` one whose window comes to nothing, as without Bluetooth. */
async function device(browser, base, { w, h, locale, phone = false, light = false }, passkey, key) {
  const ctx = await browser.newContext({ viewport: { width: w, height: h }, isMobile: phone, hasTouch: phone, colorScheme: light ? 'light' : 'dark', locale, reducedMotion: 'reduce', deviceScaleFactor: 2 });
  if (!(await ctx.request.post(`${base}/api/auth/login/password`, { data: { username: 'qa-v2', password: 'qa-v2-password' } })).ok()) throw new Error('login failed');
  await ctx.addInitScript(([l, how]) => {
    try { localStorage.setItem('noevia.v2.themeNext', JSON.stringify(l ? 'light' : 'dark')); } catch { /* no storage */ }
    if (how === 'none') { delete window.PublicKeyCredential; try { Object.defineProperty(navigator, 'credentials', { value: undefined }); } catch { /* as it is */ } }
    if (how === 'fails') { window.__asked = 0; navigator.credentials.get = async () => { window.__asked += 1; await new Promise((r) => setTimeout(r, 1200)); throw new DOMException('The operation either timed out or was not allowed.', 'NotAllowedError'); }; }
    if (window.PublicKeyCredential) window.PublicKeyCredential.getClientCapabilities = async () => ({ hybridTransport: how !== 'fails' });
  }, [light, passkey]);
  const page = await ctx.newPage(), errors = [], said = [];
  page.on('pageerror', (e) => errors.push(e.message));
  page.on('console', (m) => said.push(m.text()));
  page.on('request', (r) => said.push(`${r.url()} ${JSON.stringify(r.headers())}`));
  if (passkey === 'hers') {
    const cdp = await ctx.newCDPSession(page);
    await cdp.send('WebAuthn.enable');
    const { authenticatorId } = await cdp.send('WebAuthn.addVirtualAuthenticator', { options: { protocol: 'ctap2', transport: 'internal', hasResidentKey: true, hasUserVerification: true, isUserVerified: true, automaticPresenceSimulation: true } });
    await cdp.send('WebAuthn.addCredential', { authenticatorId, credential: { credentialId: Buffer.from(key.id, 'base64url').toString('base64'), rpId: 'localhost', privateKey: key.privateKey, signCount: 0, isResidentCredential: false } });
  }
  await ctx.request.put(`${base}/api/account/preferences`, { data: { locale } }).catch(() => {});
  return { ctx, page, errors, said, phone, de: locale === 'de-DE' };
}

const SIZES = [
  { name: '390', w: 390, h: 844, locale: 'en-GB', phone: true }, { name: '390-light', w: 390, h: 844, locale: 'en-GB', phone: true, light: true }, { name: '320-de', w: 320, h: 568, locale: 'de-DE', phone: true },
  { name: 'side-de', w: 740, h: 340, locale: 'de-DE', phone: true }, { name: '1280', w: 1280, h: 800, locale: 'en-GB' }, { name: '1280-light', w: 1280, h: 800, locale: 'en-GB', light: true },
];
const OPENS = '/next#/agents/more/opens';
async function looks(d, at, what) {
  await d.page.waitForTimeout(300);
  const l = await d.page.evaluate(() => {
    const all = [...document.querySelectorAll(':is([data-nx-locked], [data-nx-opens]) :is(button, input)')].filter((e) => e.getClientRects().length && !e.classList.contains('sr-only')), r = (e) => e.getBoundingClientRect();
    const name = (e) => `${(e.textContent || e.getAttribute('aria-label') || e.name).trim().slice(0, 30)} ${Math.round(r(e).width)}x${Math.round(r(e).height)}`;
    return { over: document.documentElement.scrollWidth - innerWidth, small: all.filter((e) => r(e).width < 43.5 || r(e).height < 43.5).map(name), out: all.filter((e) => r(e).left < -0.5 || r(e).right > innerWidth + 0.5).map(name), cut: all.filter((e) => e.tagName === 'BUTTON' && e.scrollWidth > e.clientWidth + 1).map(name) };
  });
  check(l.over <= 0 && !l.out.length && !l.cut.length, `${at}: ${what}: nothing is cut or wider than the window`, l);
  if (d.phone) check(!l.small.length, `${at}: ${what}: big enough for a thumb`, l.small);
  fs.mkdirSync(OUT, { recursive: true });
  await d.page.screenshot({ path: path.join(OUT, `${at}-${what.replace(/ /g, '-')}.png`) });
}
async function walk(browser, size) {
  const at = size.name, port = takePort(), base = `http://localhost:${port}`, all = [];
  const child = spawn(process.execPath, [path.join(__dirname, 'v2-stub-server.cjs'), String(port)], { env: { ...process.env, QA_DIST: DIST, AGENTS_BACKEND: '1', QA_NEXT: '1', QA_NOVIE_TAB: '1' }, stdio: 'ignore' });
  const door = async (set) => (await fetch(`${base}/api/qa-novie-tab`, { method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify(set ? { set } : {}) })).json();
  try {
    for (let i = 0; ; i += 1) { try { if ((await fetch(`${base}/api/ready`)).status < 500) break; } catch { /* not up yet */ } if (i > 120) throw new Error('stub server did not start'); await wait(100); }
    const { key } = await door({ password: WORD });
    const make = async (passkey) => { const d = await device(browser, base, size, passkey, key); all.push(d); await d.page.addInitScript(() => { Document.prototype.hasFocus = () => false; }); return d; };
    // Without passkeys: the password at once.
    const there = await make('none');
    await there.page.goto(`${base}${OPENS}`); await there.page.locator('[data-nx-locked] [data-novie-word="open"]').waitFor({ timeout: 20000 });
    check(await there.page.locator('[data-novie-unlock], [data-novie-phone]').count() === 0, `${at}: without passkeys no button for one`);
    await looks(there, at, 'locked without passkeys');
    await there.page.locator('[data-novie-word="open"]').fill(WORD); await there.page.locator('[data-novie-password-open]').click(); await there.page.locator('[data-nx-opens]').waitFor({ timeout: 10000 });
    check(true, `${at}: the password opens the page behind`); await looks(there, at, 'opened with the password');
    await there.page.locator('[data-nx-opens-row="password"]').click(); await there.page.locator('[data-novie-needs]').waitFor({ timeout: 10000 });
    await looks(there, at, 'password needs passkey');
    // Without https, in a browser with passkeys and in one without: one sentence and nothing else.
    for (const how of ['hers', 'none']) {
      const plain = await make(how); await plain.page.addInitScript(() => { Object.defineProperty(window, 'isSecureContext', { value: false, configurable: true }); });
      await plain.page.goto(`${base}${OPENS}`); await plain.page.locator('[data-nx-locked] [data-novie-password-https]').waitFor({ timeout: 20000 }); await plain.page.waitForTimeout(300);
      check(await plain.page.locator('.nx-lock-middle :is(button, input)').count() === 0 && await plain.page.locator('.nx-lock-middle > [data-novie-key]').count() === 0, `${at}: without https one sentence, nothing beside it (${how})`, await plain.page.locator('.nx-lock-middle').innerText());
      await looks(plain, at, `locked without https ${how}`);
    }
    // With a passkey: three ways, and the page itself.
    const his = await make('hers'), page = his.page;
    await page.goto(`${base}${OPENS}`); await page.locator('[data-nx-locked] [data-novie-unlock]').waitFor({ timeout: 20000 }); await page.locator('[data-novie-password]').waitFor({ timeout: 10000 });
    check(await page.locator('[data-nx-opens]').count() === 0, `${at}: nothing of the page behind`);
    await looks(his, at, 'locked');
    const middle = await page.evaluate(() => { const el = document.querySelector('[data-nx-locked]'), box = el.getBoundingClientRect(), pad = getComputedStyle(el), lock = { top: box.top + parseFloat(pad.paddingTop), bottom: box.bottom - parseFloat(pad.paddingBottom) }, of = [...document.querySelectorAll('.nx-lock-middle > *')].filter((e) => e.getClientRects().length).map((e) => e.getBoundingClientRect()); return { above: Math.round(Math.min(...of.map((r) => r.top)) - lock.top), below: Math.round(lock.bottom - Math.max(...of.map((r) => r.bottom))), scrolls: document.querySelector('[data-nx-locked]').scrollHeight > document.querySelector('[data-nx-locked]').clientHeight + 1 }; });
    check(middle.scrolls || Math.abs(middle.above - middle.below) <= 48, `${at}: it stands in the middle`, middle);
    check(await page.locator('[data-novie-unlock]').evaluate((e) => { const r = e.getBoundingClientRect(), x = r.left + r.width / 2; return [r.top + 2, r.bottom - 2].every((y) => e.contains(document.elementFromPoint(x, y))); }), `${at}: the button is in sight without scrolling`);
    await page.locator('[data-novie-password]').click(); await page.locator('[data-novie-word="open"]').waitFor({ timeout: 5000 }); await looks(his, at, 'locked with the box');
    await page.locator('[data-novie-unlock]').click(); await page.locator('[data-nx-opens-rows]').waitFor({ timeout: 10000 });
    await looks(his, at, 'what opens her');
    await page.locator('[data-nx-opens-row="open"]').click(); await page.locator('[data-novie-session]').nth(1).waitFor({ timeout: 10000 });
    await looks(his, at, 'what is open');
    await page.locator('[data-novie-close-others]').click(); await page.waitForFunction(() => document.querySelectorAll('[data-novie-session]').length === 1, null, { timeout: 8000 });
    await page.locator('[data-nx-opens-back]').click();
    await page.locator('[data-nx-opens-row="password"]').click();
    await page.locator('[data-novie-password-change]').click(); await page.locator('[data-novie-password-new]').scrollIntoViewIfNeeded(); await looks(his, at, 'a new password');
    await page.locator('[data-novie-password-cancel]').click();
    await there.page.evaluate(() => window.dispatchEvent(new Event('online'))); await there.page.locator('[data-nx-locked]').waitFor({ timeout: 10000 });
    check(await there.page.locator('[data-nx-opens]').count() === 0, `${at}: "Close all others" locks the other page, and nothing of it stays`);
    check(all.every((d) => !d.errors.length), `${at}: no page error`, all.flatMap((d) => d.errors));
  } catch (e) { check(false, `${at}: ${String(e.message).split('\n')[0]}`); fs.mkdirSync(OUT, { recursive: true }); for (const [i, d] of all.entries()) await d.page.screenshot({ path: path.join(OUT, `${at}-broken-${i}.png`) }).catch(() => {}); } finally { for (const d of all) await d.ctx.close().catch(() => {}); child.kill(); }
}
(async () => {
  if (!fs.existsSync(path.join(DIST, 'ui-next.html'))) { console.error(`no build of the next page at ${DIST}`); process.exit(1); }
  const browser = await pw.chromium.launch(process.env.QA_CHROME_PATH ? { executablePath: process.env.QA_CHROME_PATH } : {});
  try { await Promise.all(SIZES.map((s) => walk(browser, s))); } finally { await browser.close(); }
  console.log(`SUMMARY: ${passed} passed, ${failed} failed`); process.exit(failed ? 1 : 0);
})();
