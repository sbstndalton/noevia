#!/usr/bin/env node
'use strict';
// A password for Novie's page in real browsers against the made-up door: a phone of 320 in German that knows no passkeys at all, one whose passkey call fails as without
// Bluetooth, and a computer that opens her with a passkey and sets it. Every password here is made up; the door's pauses are short only where a test says so.
const fs = require('node:fs');
const path = require('node:path');
const { spawn } = require('node:child_process');
const { takePort } = require('./ports.cjs');

const ROOT = path.join(__dirname, '..');
const DIST = path.resolve(process.env.QA_DIST || path.join(ROOT, 'dist'));
const OUT = path.resolve(process.env.QA_SHOTS || path.join(ROOT, 'qa-out', 'v2-novie-password'));
const pw = require(process.env.PLAYWRIGHT_MODULE || 'playwright');
const WORD = 'green kettles sing at noon', NEXT = 'seven slow lemon boats';

let passed = 0, failed = 0;
const check = (ok, label, detail = '') => { if (ok) passed += 1; else failed += 1; console.log(`${ok ? 'PASS' : 'FAIL'} ${label}${detail ? `: ${detail}` : ''}`); };
const wait = (ms) => new Promise((r) => setTimeout(r, ms));
async function waitUp(base) {
  for (let i = 0; i < 120; i += 1) { try { if ((await fetch(`${base}/api/ready`)).status < 500) return; } catch { /* not yet */ } await wait(100); }
  throw new Error('stub server did not start');
}
const LARGE = { w: 1280, h: 800, locale: 'en-GB' }, SMALL = { w: 320, h: 568, locale: 'de-DE', phone: true }, LIGHT = { w: 393, h: 852, locale: 'en-GB', phone: true, light: true }, SIDE = { w: 568, h: 320, locale: 'de-DE', phone: true };

/** One browser of his. `passkey`: `hers` opens her, `none` is a browser that knows no passkeys, `fails` one whose window comes to nothing, as without Bluetooth. */
async function device(browser, base, { w, h, locale, phone = false, light = false }, passkey, key) {
  const ctx = await browser.newContext({ viewport: { width: w, height: h }, isMobile: phone, hasTouch: phone, colorScheme: light ? 'light' : 'dark', locale, reducedMotion: 'reduce', deviceScaleFactor: 2 });
  if (!(await ctx.request.post(`${base}/api/auth/login/password`, { data: { username: 'qa-v2', password: 'qa-v2-password' } })).ok()) throw new Error('login failed');
  await ctx.addInitScript(([l, how]) => {
    try { localStorage.setItem('noevia.v2.theme', JSON.stringify(l ? 'light' : 'dark')); } catch { /* no storage */ }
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
const open = async (page, base) => { await page.goto(`${base}/#/agents`); await page.locator('[data-novie-tab="open"], [data-novie-unlock], [data-novie-password-form]').first().waitFor({ timeout: 15000 }); };
const isOpen = (page) => page.locator('[data-novie-tab="open"]').waitFor({ timeout: 10000 });
const unlock = async (page) => { const b = page.locator('[data-novie-unlock]'); if (await b.count()) await b.click({ timeout: 3000 }).catch(() => {}); /* it may have gone by itself: the page asks once when it opens */ await isOpen(page); };
/** He comes back to the page: it looks at once. */
const back = (page) => page.evaluate(() => window.dispatchEvent(new Event('online')));
const layout = (page) => page.evaluate(() => {
  const seen = [...document.querySelectorAll('.nt button, .nt input, [data-novie-keys] button, [data-novie-keys] input')].filter((b) => b.getClientRects().length && !b.closest('.nt-stop') && !b.classList.contains('sr-only')).map((b) => { const r = b.getBoundingClientRect(); return { what: (b.textContent || b.getAttribute('aria-label') || b.id).trim().slice(0, 24), h: Math.round(r.height), w: Math.round(r.width), out: r.left < -1 || r.right > innerWidth + 1 }; });
  const boxes = [...document.querySelectorAll('[data-novie-keys], .nt-scroll')].map((e) => e.scrollWidth - e.clientWidth);
  return { side: Math.max(document.documentElement.scrollWidth - innerWidth, ...boxes), low: seen.filter((b) => b.h < 44 || b.w < 44), out: seen.filter((b) => b.out) };
});
async function looks(d, name, whole) {
  await d.page.waitForTimeout(250);
  const l = await layout(d.page);
  check(l.side <= 0 && !l.out.length, `${name}: nothing sideways`, JSON.stringify([l.side, l.out]));
  if (d.phone) check(!l.low.length, `${name}: everything is big enough for a finger`, JSON.stringify(l.low));
  fs.mkdirSync(OUT, { recursive: true });
  await d.page.screenshot({ path: path.join(OUT, `${name}.png`) });
  if (whole) await d.page.locator(whole).first().screenshot({ path: path.join(OUT, `${name}-part.png`) }).catch(() => {});
}
/** Whether a password is anywhere it doesn't belong: the page's code, its boxes, the browser's stores, an address, a header, the console. */
const left = async (d, word) => (await d.page.evaluate((w) => [document.documentElement.outerHTML, ...[...document.querySelectorAll('input, textarea')].map((i) => i.value), JSON.stringify({ ...localStorage }), JSON.stringify({ ...sessionStorage }), location.href].some((x) => x.includes(w)), word)) || d.said.some((x) => x.includes(word) || x.includes(encodeURIComponent(word)));

async function withDoor(browser, name, run) {
  const port = takePort(), base = `http://localhost:${port}`;
  const child = spawn(process.execPath, [path.join(__dirname, 'v2-stub-server.cjs'), String(port)], { env: { ...process.env, QA_DIST: DIST, QA_NOVIE_TAB: '1' }, stdio: 'ignore' });
  const door = async (set) => (await fetch(`${base}/api/qa-novie-tab`, { method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify(set ? { set } : {}) })).json();
  const all = [];
  try {
    await waitUp(base);
    const { key } = await door();
    const make = async (how, passkey) => { const d = await device(browser, base, how, passkey, key); all.push(d); return d; };
    await run({ base, door, make });
    check(all.every((d) => !d.errors.length), `${name}: no page error`, all.flatMap((d) => d.errors).join(' | '));
  } catch (e) { check(false, `${name}: ${String(e.message).split('\n')[0]}`); fs.mkdirSync(OUT, { recursive: true }); for (const [i, d] of all.entries()) await d.page.screenshot({ path: path.join(OUT, `${name}-broken-${i}.png`) }).catch(() => {}); } finally { for (const d of all) await d.ctx.close().catch(() => {}); child.kill(); }
}
const word = (page, box = 'open') => page.locator(`[data-novie-word="${box}"]`);
const heard = async (door, what) => (await door()).heard.filter((x) => x.do === what);
/** "What opens Novie", from her menu. */
async function panel(d) {
  const menu = d.page.locator('[data-menu-button]');
  if (d.phone && await menu.count()) await menu.first().click();
  await d.page.locator('.nav-i', { hasText: d.de ? 'Was sie öffnet' : 'What opens her' }).click();
  await d.page.locator('[data-novie-password-set]').waitFor({ timeout: 8000 });
}
async function set(d, one, two = one) {
  await word(d.page, 'first').fill(one); await word(d.page, 'second').fill(two);
  await d.page.locator('[data-novie-password-save]').click();
}
const enter = async (page, what) => { await word(page).fill(what); await page.locator('[data-novie-password-open]').click(); };

const CASES = [
  // The whole way: set on a computer, used on a phone that knows no passkeys, seen on the computer, "That wasn't me", a new one.
  ...[['de', { ...LARGE, locale: 'de-DE' }, SMALL], ['en', LIGHT, { ...LARGE }]].map(([name, home, away]) => (browser) => withDoor(browser, name, async ({ base, door, make }) => {
    const known = await make(home, 'hers'), there = await make(away, 'none');
    await open(known.page, base); await unlock(known.page);
    // Nothing is set yet: the other browser says how to get one, and nothing about whether there is one.
    await open(there.page, base); await word(there.page).waitFor({ timeout: 10000 });
    check(await there.page.locator('[data-novie-unlock]').count() === 0 && await there.page.locator('[data-novie-key]').count() === 1, `${name}: no passkeys here, so the password comes first, and it says why`);
    const none = await there.page.locator('[data-novie-password-none]').innerText();
    check(none.includes(there.de ? '„Was sie öffnet“' : '“What opens her”'), `${name}: and where to set one`, none);
    await looks(there, `${name}-locked`);
    await enter(there.page, WORD); await there.page.locator('[data-novie-password-why="wrong"]').waitFor({ timeout: 8000 });
    const unset = await there.page.locator('[data-novie-password-form]').innerText();

    await panel(known);
    await looks(known, `${name}-panel`, '[data-novie-keys]');
    await known.page.locator('[data-novie-password-change]').click();
    check(await word(known.page, 'first').evaluate((e) => e === document.activeElement), `${name}: the box is ready`);
    await set(known, 'short', 'short'); check(/12/.test(await known.page.locator('[data-novie-password-why]').innerText()), `${name}: too short, in words`);
    await set(known, 'novienovienovie'); await known.page.waitForFunction(() => !document.querySelector('[data-novie-password-save]').disabled && document.querySelector('[data-novie-password-why="weak"]'), null, { timeout: 8000 });
    await set(known, 'qa-v2-password'); await known.page.waitForFunction(() => /Noevia/.test(document.querySelector('[data-novie-password-why]')?.textContent ?? ''), null, { timeout: 8000 });
    check((await heard(door, 'password')).filter((x) => x.step === 'set').length === 1, `${name}: his Noevia password is refused before her door hears of it`);
    await word(known.page, 'first').fill(WORD); await word(known.page, 'second').fill(WORD);
    await looks(known, `${name}-setting`, '[data-novie-password-new]');
    await known.page.locator('[data-novie-word-show="first"]').click(); check(await word(known.page, 'first').getAttribute('type') === 'text', `${name}: one press shows it`);
    await known.page.keyboard.press('Tab'); await known.page.locator('[data-novie-password-save]').click();
    await known.page.locator('[data-novie-password-said="set"]').waitFor({ timeout: 8000 });
    check(!(await left(known, WORD)), `${name}: set, and nowhere on the page any more`);
    await looks(known, `${name}-set`);

    await enter(there.page, 'not this one, my friend'); await there.page.waitForFunction(() => !document.querySelector('[data-novie-password-open]').disabled, null, { timeout: 8000 });
    check(await there.page.locator('[data-novie-password-form]').innerText() === unset, `${name}: a wrong one looks like none at all`);
    await word(there.page).fill(WORD); await there.page.keyboard.press('Enter'); await isOpen(there.page);
    check(!(await left(there, WORD)), `${name}: open, and the password is in no address, header, store or box`);
    await there.page.locator('[data-novie-box]').fill('Hello'); await there.page.locator('[data-novie-send]').click();
    await there.page.locator('[data-novie-said]').first().waitFor({ timeout: 15000 });
    check(await there.page.locator('[data-novie-new-sign-in]').count() === 0, `${name}: the talk works, and the new device doesn't warn of itself`);

    await known.page.keyboard.press('Escape'); await back(known.page);
    await known.page.locator('[data-novie-new-sign-in]').waitFor({ timeout: 10000 });
    await looks(known, `${name}-new-sign-in`);
    // On the one with the password: less, and it says so.
    await panel(there); await there.page.locator('[data-novie-session]').nth(1).waitFor({ timeout: 8000 });
    check(await there.page.locator('[data-novie-password-change]').count() === 0 && await there.page.locator('[data-novie-needs="all"]').count() === 1, `${name}: with the password he can't set another one`);
    check(await there.page.locator('[data-novie-session-close]').count() === 1, `${name}: and close only what it has opened`);
    await looks(there, `${name}-panel-password`);
    await known.page.waitForTimeout(700);
    await panel(known).catch(() => {}); await known.page.locator('[data-novie-session]').nth(1).waitFor({ timeout: 8000 });
    await known.page.locator('[data-novie-sessions]').scrollIntoViewIfNeeded(); await looks(known, `${name}-sessions`, '[data-novie-sessions]');
    const rows = await known.page.locator('[data-novie-session]').allInnerTexts();
    check(rows.length === 2 && await known.page.locator('[data-novie-session][data-here]').count() === 1, `${name}: both are listed, this one marked`, rows.join(' | ').replace(/\n/g, ' '));
    await known.page.keyboard.press('Escape'); await known.page.waitForTimeout(700);
    await known.page.locator('[data-novie-not-me]').click();
    await known.page.locator('[data-novie-password-said="closed"]').waitFor({ timeout: 8000 });
    await looks(known, `${name}-not-me`);
    await back(there.page); await there.page.locator('[data-novie-tab="locked"]').waitFor({ timeout: 8000 });
    check(await there.page.locator('[data-novie-password-ended]').count() === 0, `${name}: the other one is locked, and claims no reason`);
    await set(known, NEXT); await known.page.locator('[data-novie-password-said="set"]').waitFor({ timeout: 8000 });
    await enter(there.page, WORD); await there.page.locator('[data-novie-password-why="wrong"]').waitFor({ timeout: 8000 });
    await enter(there.page, NEXT); await isOpen(there.page);
    check(true, `${name}: the old one opens nothing, the new one does`);
  })),
  // The passkey window comes to nothing, as on a computer without Bluetooth.
  ...[['fails-320', SMALL], ['fails-computer', LARGE], ['fails-sideways', SIDE]].map(([name, how]) => (browser) => withDoor(browser, name, async ({ base, door, make }) => {
    await door({ password: WORD });
    const d = await make(how, 'fails'), page = d.page;
    await open(page, base);
    const second = page.locator('[data-novie-password]'), passkey = page.locator('[data-novie-unlock]');
    await second.waitFor({ timeout: 10000 });
    const [a, b] = [await passkey.boundingBox(), await second.boundingBox()];
    check(a.y + a.height <= b.y, `${name}: the passkey stands first`, `${Math.round(a.y)} < ${Math.round(b.y)}`);
    if (!(await page.locator('[data-novie-key]').count())) await passkey.click({ timeout: 5000 }).catch(() => {});
    await page.locator('[data-novie-key]').waitFor({ timeout: 15000 });
    check(await passkey.count() === 1 && await second.count() === 1, `${name}: it came to nothing, and both ways are still there`);
    await looks(d, `${name}-both`);
    await second.click(); check(await passkey.count() === 1, `${name}: the passkey stays beside the box`);
    await word(page).fill(WORD);
    // Turned, with the word in the box.
    await page.setViewportSize({ width: how.h, height: how.w }); await page.waitForTimeout(400);
    check(await word(page).inputValue() === WORD, `${name}: turning it loses nothing`);
    await page.setViewportSize({ width: how.w, height: how.h });
    await page.locator('[data-novie-password-form]').scrollIntoViewIfNeeded(); await looks(d, `${name}-box`);
    // Away from the page and back: the box is empty.
    await page.evaluate(() => { location.hash = '#/chat'; }); await page.locator('[data-novie-password-form]').waitFor({ state: 'detached', timeout: 8000 }); await page.waitForTimeout(100);
    check(!(await left(d, WORD)), `${name}: gone with the page`);
    await page.evaluate(() => { location.hash = '#/agents'; }); await second.waitFor({ timeout: 10000 }); await second.click();
    check(await word(page).inputValue() === '', `${name}: and not there when he comes back`);
    await enter(page, WORD); await isOpen(page); check(true, `${name}: it opens her`);
  })),
  // Three wrong ones, and the door's pause.
  (browser) => withDoor(browser, 'pause', async ({ base, door, make }) => {
    await door({ password: WORD, pauseMs: 8000 });
    const d = await make(SMALL, 'none'), page = d.page;
    // Both moments by the page's own clock: when her door's answer was there, and when the button came to life. A press can come back later than the answer.
    await page.addInitScript(() => {
      const real = window.fetch; window.qaPause = {};
      window.fetch = async (...a) => { const r = await real(...a); if (String(a[0]).endsWith('/api/novie-tab/password') && r.status === 403) window.qaPause = { from: Date.now() }; return r; };
      new MutationObserver(() => { const b = document.querySelector('[data-novie-password-open]'), q = window.qaPause; if (b && !b.disabled && q.from && !q.to) q.to = Date.now(); }).observe(document, { subtree: true, childList: true, attributes: true, attributeFilter: ['disabled'] });
    });
    await open(page, base); await word(page).waitFor({ timeout: 10000 });
    for (let i = 0; i < 3; i += 1) { await enter(page, `wrong number ${i}`); await page.waitForFunction((n) => document.querySelector('[data-novie-password-why="wrong"]') && (n < 2 || document.querySelector('[data-novie-pause]')), i, { timeout: 8000 }); }
    const at = Number(await page.locator('[data-novie-pause]').getAttribute('data-novie-pause'));
    check(at >= 7 && at <= 8 && await page.locator('[data-novie-password-open]').isDisabled(), 'pause: the time her door has said, and no try meanwhile', String(at));
    await looks(d, 'pause-320');
    const before = (await heard(door, 'password')).length;
    await word(page).fill(WORD); await page.keyboard.press('Enter'); await page.waitForTimeout(300);
    check((await heard(door, 'password')).length === before, 'pause: Enter doesn’t get past it');
    await page.waitForFunction(() => !document.querySelector('[data-novie-password-open]').disabled, null, { timeout: 12000 });
    const { from, to } = await page.evaluate(() => window.qaPause);
    check(to - from >= 8000 && to - from < 12000, 'pause: never shorter than her door says', String(to - from));
    await page.locator('[data-novie-password-open]').click(); await isOpen(page); check(true, 'pause: then the right one opens her');
    // Shut until a passkey: no time is made up.
    await door({ misses: 50, forget: true }); await back(page); await word(page).waitFor({ timeout: 10000 }); await enter(page, WORD);
    await page.locator('[data-novie-password-why="too_many"]').waitFor({ timeout: 8000 });
    check(/Passkey/.test(await page.locator('[data-novie-password-why]').innerText()) && await page.locator('[data-novie-pause]').count() === 0, 'shut: says what opens it again, and no time');
    await looks(d, 'shut-320');
  }),
  // Its hours are over; and what the password may not do.
  (browser) => withDoor(browser, 'less', async ({ base, door, make }) => {
    await door({ password: WORD, passwordMs: 9000 });
    const d = await make({ ...SMALL, w: 390, h: 760 }, 'none'), page = d.page;
    await open(page, base); await word(page).waitFor({ timeout: 10000 }); await enter(page, WORD); await isOpen(page);
    await page.locator('[data-novie-box]').fill('#command'); await page.locator('[data-novie-send]').click();
    await page.locator('[data-novie-ask]').waitFor({ timeout: 8000 });
    check(await page.locator('[data-novie-allow]').count() === 0 && await page.locator('[data-novie-deny]').count() === 1 && await page.locator('[data-novie-ask-less]').count() === 1, 'less: her question can be denied, not allowed, and it says why');
    await looks(d, 'less-question');
    await page.locator('[data-novie-deny]:enabled').waitFor({ timeout: 5000 }); await page.waitForTimeout(600); await page.locator('[data-novie-deny]').click();
    await page.locator('[data-novie-ask]').waitFor({ state: 'detached', timeout: 8000 });
    await page.waitForTimeout(9000); await back(page);
    await page.locator('[data-novie-password-ended]').waitFor({ timeout: 10000 });
    check(true, 'less: when its hours are over the lock says so'); await looks(d, 'ended');
    await page.reload(); await page.locator('[data-novie-password-ended]').waitFor({ timeout: 10000 }); check(true, 'less: after a reload too');
  }),
  // In and out within a second, and only then his pages open: each of them says it, until he has read it there.
  (browser) => withDoor(browser, 'gone', async ({ base, door, make }) => {
    await door({ password: WORD });
    const there = await make(LARGE, 'none');
    await open(there.page, base); await word(there.page).waitFor({ timeout: 10000 }); await enter(there.page, WORD); await isOpen(there.page);
    await there.page.evaluate(() => fetch('/api/novie-tab/unlock', { method: 'POST', headers: { 'content-type': 'application/json' }, body: '{"step":"lock"}' }));
    for (const [name, how] of [['gone-320', SMALL], ['gone-light', LIGHT]]) {
      const his = await make(how, 'hers'), notice = his.page.locator('[data-novie-gone]');
      await open(his.page, base); await unlock(his.page); await notice.waitFor({ timeout: 10000 });
      check(await his.page.locator('[data-novie-new-sign-in]').count() === 0, `${name}: nobody is open, and he is told that somebody was`);
      await looks(his, name);
      await his.page.reload(); await notice.waitFor({ timeout: 15000 }); await his.page.waitForTimeout(700);
      await his.page.locator('[data-novie-gone-read]').click(); await notice.waitFor({ state: 'detached', timeout: 5000 });
      await his.page.reload(); await isOpen(his.page); await his.page.waitForTimeout(1500);
      check(await notice.count() === 0, `${name}: it stays over a reload, and goes when he has read it`);
    }
  }),
  // A stranger is in, he presses "That wasn't me", and the line is broken: it must not look done.
  (browser) => withDoor(browser, 'broken-line', async ({ base, door, make }) => {
    await door({ password: WORD });
    const known = await make(SMALL, 'hers'), there = await make(LARGE, 'none'), page = known.page, notice = page.locator('[data-novie-new-sign-in]');
    await open(page, base); await unlock(page);
    await open(there.page, base); await word(there.page).waitFor({ timeout: 10000 }); await enter(there.page, WORD); await isOpen(there.page);
    await back(page); await notice.waitFor({ timeout: 10000 }); await page.waitForTimeout(700);
    await page.route('**/api/novie-tab/**', (r) => r.abort()); await page.locator('[data-novie-not-me]').click();
    await page.locator('[data-novie-new-why="through"]').waitFor({ timeout: 8000 });
    check(await notice.count() === 1 && await page.locator('[data-novie-password-said="closed"]').count() === 0, 'broken-line: the notice stays, and he reads that it didn’t get through'); await looks(known, 'broken-line');
    await page.unroute('**/api/novie-tab/**'); await back(there.page); await there.page.waitForTimeout(500);
    check(await there.page.locator('[data-novie-tab="open"]').count() === 1, 'broken-line: and the other one is still in, as it says');
    await page.locator('[data-novie-new-again]').click(); await page.locator('[data-novie-new-why]').waitFor({ state: 'detached', timeout: 8000 }); await page.waitForTimeout(700);
    await page.locator('[data-novie-not-me]').click(); await page.locator('[data-novie-password-said="closed"]').waitFor({ timeout: 8000 });
    await back(there.page); await there.page.locator('[data-novie-tab="locked"]').waitFor({ timeout: 8000 }); check(true, 'broken-line: the second press closes it');
  }),
  // A door that keeps every opening: one that was here for a second, one that is open, and what he says about them counts in his other browser too.
  (browser) => withDoor(browser, 'openings', async ({ base, door, make }) => {
    await door({ password: WORD, seenNames: true });
    const away = [await make(LARGE, 'none'), await make(LIGHT, 'none')];
    for (const [i, a] of away.entries()) { await door({ place: i ? 'internet DE' : 'internet' }); await open(a.page, base); await word(a.page).waitFor({ timeout: 10000 }); await enter(a.page, WORD); await isOpen(a.page); }
    await away[0].page.evaluate(() => fetch('/api/novie-tab/unlock', { method: 'POST', headers: { 'content-type': 'application/json' }, body: '{"step":"lock"}' }));
    const his = await make(SMALL, 'hers'), page = his.page, notice = page.locator('[data-novie-openings]');
    await open(page, base); await unlock(page); await notice.waitFor({ timeout: 10000 });
    const text = (await page.locator('[data-novie-opening]').allInnerTexts()).join(' | ').replace(/\n/g, ' ');
    check(await notice.getAttribute('data-novie-openings') === '2' && /Gerade offen/.test(text) && /Auf dem Gerät selbst geschlossen/.test(text), 'openings: the one that is open, and the one that was here for a second', text);
    const gap = await notice.evaluate((e) => e.querySelector('li').getBoundingClientRect().top - e.firstElementChild.getBoundingClientRect().bottom);
    check(gap >= 0 && gap <= 24, 'openings: the first one stands right below the heading', String(gap));
    await looks(his, 'openings-320');
    await page.locator('[data-novie-were-me]').scrollIntoViewIfNeeded(); await looks(his, 'openings-320-end'); await page.waitForTimeout(700); /* what has just moved can't be pressed */ await page.locator('[data-novie-were-me]').click(); await notice.waitFor({ state: 'detached', timeout: 8000 });
    const other = await make({ ...LARGE, locale: 'de-DE' }, 'hers'); await open(other.page, base); await unlock(other.page); await other.page.waitForTimeout(1500);
    check(await other.page.locator('[data-novie-openings]').count() === 0, 'openings: his other browser doesn’t ask again');
    // With the password: seen, not answered, and it can be taken away there.
    await panel(away[1]); await looks(away[1], 'openings-remove');
    await away[1].page.locator('[data-novie-password-remove]').click(); await away[1].page.locator('[data-novie-password-remove-yes]').click();
    await away[1].page.locator('[data-novie-password-taken]').waitFor({ timeout: 8000 }); await looks(away[1], 'openings-taken');
    check(await away[1].page.locator('[data-novie-tab="locked"]').count() === 1, 'openings: the password is gone, and that page with it');
    check(await word(away[1].page).count() === 0 && await away[1].page.locator('[data-novie-password]').innerText() === 'I have set a new one', 'openings: and its lock offers no password that isn’t there');
  }),
  // Her door says that a tap is enough: then it is enough on a page the password has opened, too, and nothing else is.
  ...[['tap-320', SMALL], ['tap-computer', LARGE]].map(([name, how]) => (browser) => withDoor(browser, name, async ({ base, door, make }) => {
    await door({ password: WORD, byTap: true });
    const d = await make(how, 'none'), page = d.page;
    await open(page, base); await word(page).waitFor({ timeout: 10000 }); await enter(page, WORD); await isOpen(page);
    await page.locator('[data-novie-box]').fill('#command'); await page.locator('[data-novie-send]').click();
    const allow = page.locator('[data-novie-allow]'); await page.locator('[data-novie-ask]').waitFor({ timeout: 8000 });
    check(await allow.count() === 1 && await page.locator('[data-novie-ask-less]').count() === 0, `${name}: the question can be allowed here`);
    await looks(d, `${name}-question`);
    if (await page.locator('[data-novie-more]').count()) await page.locator('[data-novie-more]').click();
    await page.locator('[data-novie-allow]:enabled').waitFor({ timeout: 8000 }); await page.waitForTimeout(700); await allow.click();
    await page.locator('[data-novie-answered="once"]').waitFor({ timeout: 8000 });
    const once = (await heard(door, 'approval')).filter((x) => x.choice === 'once');
    check(once.length === 1 && !once[0].challenge_id && (await door()).touches === 0, `${name}: one tap, one answer, no touch`);
    await panel(d); check(await page.locator('[data-novie-needs="all"]').count() === 1 && await page.locator('[data-novie-password-change]').count() === 0, `${name}: the password itself still needs a passkey`);
  })),
  // Her door wants more than a tap, and takes the password for one question: typed again for each.
  ...[['typed-320', SMALL], ['typed-side', SIDE], ['typed-computer', LARGE]].map(([name, how]) => (browser) => withDoor(browser, name, async ({ base, door, make }) => {
    await door({ password: WORD, does: [] });
    const d = await make(how, 'none'), page = d.page, card = page.locator('[data-novie-ask]'), opener = card.locator('[data-novie-fresh-open="password"]');
    await open(page, base); await word(page).waitFor({ timeout: 10000 }); await enter(page, WORD); await isOpen(page);
    for (const [round, typed] of [[1, 'not this one, my friend'], [2, WORD]]) {
      if (round === 1) { await page.locator('[data-novie-box]').fill('#command'); await page.locator('[data-novie-send]').click(); await card.waitFor({ timeout: 8000 }); await looks(d, `${name}-question`); }
      if (await page.locator('[data-novie-more]').count()) await page.locator('[data-novie-more]').click();
      if (round === 1) { await card.locator('[data-novie-fresh-open="password"]:enabled').waitFor({ timeout: 8000 }); await page.waitForTimeout(700); await opener.click(); }
      await word(page, 'fresh').fill(typed);
      if (round === 1) { await looks(d, `${name}-box`); check(await card.locator('[data-novie-fresh-send]').isEnabled() && await card.locator('[data-novie-deny]').isEnabled(), `${name}: with the box open he can send it, and still say no`); }
      await card.locator('[data-novie-fresh-send]').click();
      if (round === 1) { await page.locator('[data-novie-fresh-why="wrong"]').waitFor({ timeout: 8000 }); await looks(d, `${name}-wrong`); }
    }
    await page.locator('[data-novie-answered="once"]').waitFor({ timeout: 8000 });
    const all = (await heard(door, 'approval')).filter((x) => x.choice === 'once');
    check(all.length === 2 && all.every((x) => 'password' in x && !x.challenge_id) && (await door()).touches === 0, `${name}: one wrong, one right, no touch`);
    check(!await left(d, WORD), `${name}: the password is left nowhere`);
  })),
  // Several are open: all others, and this one too.
  (browser) => withDoor(browser, 'several', async ({ base, door, make }) => {
    await door({ password: WORD });
    const others = [await make(SMALL, 'none'), await make(LARGE, 'none')], known = await make(SMALL, 'hers'); // the last one says the account's language
    await open(known.page, base); await unlock(known.page);
    for (const [i, o] of others.entries()) { await door({ place: i ? 'internet DE' : 'internet' }); await open(o.page, base); await word(o.page).waitFor({ timeout: 10000 }); await enter(o.page, WORD); await isOpen(o.page); }
    // Two new ones: "That wasn't me" for each, one "That was me" for both.
    await back(known.page); await known.page.locator('[data-novie-new-sign-in]').nth(1).waitFor({ timeout: 10000 }); await looks(known, 'several-new');
    check(await known.page.locator('[data-novie-were-me]').count() === 1 && await known.page.locator('[data-novie-was-me]').count() === 0 && await known.page.locator('[data-novie-not-me]').count() === 2, 'several: one answer says that all of them were him');
    await known.page.locator('[data-novie-were-me]').scrollIntoViewIfNeeded(); await known.page.waitForTimeout(700); /* what has just moved can't be pressed */ await known.page.locator('[data-novie-were-me]').click(); await known.page.locator('[data-novie-new-sign-in]').first().waitFor({ state: 'detached', timeout: 8000 });
    await panel(known); await known.page.locator('[data-novie-session]').nth(2).waitFor({ timeout: 8000 });
    const text = await known.page.locator('[data-novie-sessions]').innerText();
    check(/über das Internet, ungefähr aus Deutschland/.test(text) && !/Heim|zu Hause/.test(text), 'several: from where, in his language, and never that somebody is at home'); await known.page.locator('[data-novie-sessions]').scrollIntoViewIfNeeded(); await looks(known, 'several-list', '[data-novie-sessions]');
    await known.page.locator('[data-novie-close-others]').click();
    await known.page.waitForFunction(() => document.querySelectorAll('[data-novie-session]').length === 1, null, { timeout: 8000 });
    for (const o of others) { await back(o.page); await o.page.locator('[data-novie-tab="locked"]').waitFor({ timeout: 8000 }); }
    check(true, 'several: all others are closed at her door');
    await known.page.locator('[data-novie-close-all]').click(); await known.page.locator('[data-novie-tab="locked"]').waitFor({ timeout: 8000 });
    check(await known.page.locator('[data-novie-keys]').count() === 0, 'several: and then this one too');
  }),
  (browser) => withDoor(browser, 'older', async ({ base, door, make }) => {
    await door({ older: 'password', password: WORD });
    const known = await make(LARGE, 'hers'), there = await make(SMALL, 'none');
    await open(there.page, base); await there.page.waitForTimeout(1500);
    check(await word(there.page).count() === 0 && await there.page.locator('[data-novie-password]').count() === 0 && await there.page.locator('[data-novie-unlock]').count() === 1, 'older: a door without passwords offers none, and the lock is as it was');
    await there.page.locator('[data-novie-unlock]').click({ timeout: 8000 }); await there.page.locator('[data-novie-key]').waitFor({ timeout: 8000 });
    check(/gehen Passkeys nicht/.test(await there.page.locator('[data-novie-key]').innerText()) && await there.page.locator('[data-novie-phone]').count() === 0, 'older: and without passkeys a press says why, and offers no phone');
    await open(known.page, base); await unlock(known.page);
    await known.page.locator('.nav-i:has(.lucide-key-round)').click(); await known.page.locator('[data-novie-keys]').waitFor({ timeout: 8000 });
    check(await known.page.locator('[data-novie-password-set], [data-novie-sessions]').count() === 0, 'older: nor in her menu');
    check((await heard(door, 'password')).length === 0, 'older: and it was asked for none');
  }),
];

/** The lock screen without passkeys, the box for a new one and the list, in every language on the smallest phone. */
const LANGUAGES = ['en-GB', 'de-DE', 'es-ES', 'fr-FR', 'it-IT', 'nb-NO', 'nl-NL', 'pt-BR', 'sv-SE'];
CASES.push((browser) => withDoor(browser, 'languages', async ({ base, door, make }) => {
  await door({ password: WORD });
  const known = await make(SMALL, 'hers'), there = await make(SMALL, 'none'), seen = new Set();
  await open(known.page, base); await unlock(known.page);
  for (const locale of LANGUAGES) {
    for (const d of [known, there]) { await d.ctx.request.put(`${base}/api/account/preferences`, { data: { locale } }); await d.page.goto('about:blank'); await open(d.page, base); await d.page.waitForFunction((l) => document.documentElement.lang === l, locale, { timeout: 8000 }).catch(() => {}); }
    await word(there.page).waitFor({ timeout: 10000 }); await there.page.waitForTimeout(300);
    seen.add(await there.page.locator('[data-novie-password-none]').innerText());
    await looks(there, `lock-${locale}`);
    await known.page.locator('[data-menu-button]').first().click(); await known.page.locator('.nav-i:has(.lucide-key-round)').click();
    await known.page.locator('[data-novie-password-change]').click({ timeout: 8000 }); await known.page.locator('[data-novie-session]').first().waitFor({ timeout: 8000 });
    await looks(known, `panel-${locale}`);
  }
  check(seen.size === LANGUAGES.length, 'languages: nine of them');
}));

(async () => {
  if (!fs.existsSync(path.join(DIST, 'ui-v2.html'))) { console.error(`no build at ${DIST}`); process.exit(1); }
  const browser = await pw.chromium.launch(process.env.QA_CHROME_PATH ? { executablePath: process.env.QA_CHROME_PATH } : {});
  try { await Promise.all(CASES.map((c) => c(browser))); } finally { await browser.close(); }
  console.log(`SUMMARY: ${passed} passed, ${failed} failed`); process.exit(failed ? 1 : 0);
})();
