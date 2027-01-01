#!/usr/bin/env node
'use strict';
// How much Novie thinks, at her message box: browser check on the stub server's made-up door. A phone of 320 px in German and one of 393 px, a computer.
// What her door says is set must stand there, never what was pressed; the box, its buttons and the slider have to fit.
const fs = require('node:fs');
const path = require('node:path');
const { spawn } = require('node:child_process');
const { takePort } = require('./ports.cjs');

const DIST = path.resolve(process.env.QA_DIST || path.join(__dirname, '..', 'dist'));
const OUT = path.resolve(process.env.QA_SHOTS || path.join(__dirname, '..', 'qa-out', 'v2-novie-level'));
const { chromium } = require(process.env.PLAYWRIGHT_MODULE || 'playwright');
const SIZES = [
  { name: '320-de', width: 320, height: 640, phone: true, schemes: ['dark', 'light'], locale: 'de-DE' }, { name: '393', width: 393, height: 852, phone: true, schemes: ['dark'] },
  { name: '844-low', width: 844, height: 390, phone: true, schemes: ['dark'], locale: 'de-DE' }, { name: '1440', width: 1440, height: 900, schemes: ['dark', 'light'] },
];
const EN = { off: 'Off', low: 'Low', high: 'High' }, DE = { off: 'Aus', low: 'Niedrig', high: 'Hoch' };
let failed = 0, passed = 0;
const check = (ok, what, seen) => { if (ok) passed += 1; else failed += 1; console.log(`${ok ? 'PASS' : 'FAIL'} ${what}${ok || seen === undefined ? '' : ` ${JSON.stringify(seen)}`}`); };

async function stub() {
  const port = await takePort();
  const child = spawn(process.execPath, [path.join(__dirname, 'v2-stub-server.cjs'), String(port)], { env: { ...process.env, QA_DIST: DIST, AGENTS_BACKEND: '1', QA_NOVIE_TAB: '1', QA_CODE: '1' }, stdio: 'ignore' });
  const base = `http://localhost:${port}`;
  for (let i = 0; i < 100; i += 1) { try { if ((await fetch(`${base}/api/ready`)).status < 500) return { child, base }; } catch { /* not up yet */ } await new Promise((r) => { setTimeout(r, 100); }); }
  child.kill();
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
const ago = (m) => `${new Date(Date.now() - m * 60000).toISOString().slice(0, 19)}Z`;
const TALK = [['him', 'Hey, what’s new?', 24], ['novie', 'All quiet here.\n\nShall we go through the balcony list?', 24], ['him', 'Yes, start with the ferns.', 6], ['novie', 'Two in the corner by the wall. They like it there: no sun, and the drip from the gutter.', 6]]
  .map(([who, text, m], i) => ({ message: `m_${i}`, at: ago(m), who, text, cut: false, pictures: 0 }));

const word = '.nt-box [data-novie-level] button', slider = '[data-step-slider]', menu = '[data-model-picker]';

async function walk(browser, size, scheme) {
  const at = `${size.name}/${scheme}`, says = size.locale ? DE : EN, { child, base } = await stub();
  const ctx = await browser.newContext({ viewport: { width: size.width, height: size.height }, colorScheme: scheme, isMobile: !!size.phone, deviceScaleFactor: size.phone ? 2 : 1, hasTouch: !!size.phone, reducedMotion: 'reduce', locale: size.locale || 'en-US' });
  const page = await ctx.newPage(), shot = (name) => page.screenshot({ path: path.join(OUT, `${size.name}-${scheme}-${name}.png`) });
  const set = async () => (await (await ctx.request.get(`${base}/api/novie-tab/choices`)).json()).thinking?.now;
  const shows = (id) => page.waitForFunction(([w, t]) => document.querySelector(w)?.textContent === t, [word, says[id]], { timeout: 6000 }).then(() => true, () => false);
  /** Everything of the box is in it, nothing lies over something else, and the words keep room. */
  const fits = async (what, least) => {
    const l = await page.evaluate(() => {
      const box = document.querySelector('.nt-box .composer').getBoundingClientRect(), all = [...document.querySelectorAll('.nt-box .composer button, .nt-box .composer textarea')].filter((e) => e.getClientRects().length), at = all.map((e) => e.getBoundingClientRect());
      return { over: document.documentElement.scrollWidth - innerWidth, out: at.some((r) => r.left < box.left - 0.5 || r.right > box.right + 0.5 || r.bottom > box.bottom + 0.5), small: at.some((r) => r.height < 43.5 || r.width < 43.5),
        meet: at.some((a, i) => at.some((b, k) => k > i && Math.min(a.right, b.right) - Math.max(a.left, b.left) > 1 && Math.min(a.bottom, b.bottom) - Math.max(a.top, b.top) > 1)), words: Math.round(document.querySelector('[data-novie-box]').getBoundingClientRect().width), cut: [...document.querySelectorAll('.nt-box .composer button')].some((e) => e.scrollWidth > e.clientWidth + 1) };
    });
    check(l.over <= 0 && !l.out && !l.meet && !l.cut && (!size.phone || !l.small) && l.words >= least, `${at}: ${what}: the box holds it all, big enough, and the words have room`, l);
  };
  try {
    await ctx.request.post(`${base}/api/auth/login/password`, { data: { username: 'qa-v2', password: 'qa-v2-password' } });
    await ctx.addInitScript((s) => { try { localStorage.setItem('noevia.v2.theme', JSON.stringify(s)); } catch { /* none */ } Document.prototype.hasFocus = () => true; }, scheme);
    if (size.locale) await ctx.request.put(`${base}/api/account/preferences`, { data: { locale: size.locale } });
    page.on('pageerror', (e) => check(false, `${at}: page error ${String(e).slice(0, 160)}`));
    await passkey(ctx, page, base);
    await door(base, { history: TALK });
    await page.goto(`${base}/#/agents`);
    await page.locator('[data-novie-tab="open"]').waitFor({ timeout: 20000 });
    await page.locator(word).waitFor({ timeout: 8000 });
    check(await shows('low'), `${at}: what is set stands at the box`, await page.locator(word).innerText());
    check(!(await page.content()).includes('MARKER'), `${at}: which model it is, no page is told`);
    await page.evaluate(() => document.activeElement?.blur?.());
    await fits('at rest', 200); await shot('1-rest');
    const box = page.locator('[data-novie-box]');
    await box.fill('And the basil?');
    await fits('with words', 200); await shot('2-words');
    await page.evaluate(() => document.activeElement?.blur?.());
    await page.locator(word).click(); await page.locator(slider).waitFor(); await page.waitForTimeout(500);
    check(await page.locator(`${menu}[data-model-picker="${size.phone && size.width < 768 ? 'mobile' : 'desktop'}"] ${slider}`).count() === 1, `${at}: the slider opens, ${size.phone ? 'as a sheet' : 'as a menu'}`);
    const seen = await page.evaluate(() => { const m = document.querySelector('[data-model-picker]').getBoundingClientRect(), n = [...document.querySelectorAll('.nt-levels-note')].find((e) => e.textContent), r = n.getBoundingClientRect(); return { in: m.left >= 0 && m.right <= innerWidth && m.top >= 0 && m.bottom <= innerHeight + 1, whole: r.bottom <= m.bottom && n.scrollWidth <= n.clientWidth + 1, slider: document.querySelector('[data-step-slider]').getBoundingClientRect().height, dots: document.querySelectorAll('.step-dot').length }; });
    check(seen.in && seen.whole && seen.slider >= 44 && seen.dots === 3, `${at}: all of it is in sight, with a dot for each level her door names`, seen);
    await shot('3-open');
    const r = await page.locator(slider).boundingBox(), y = r.y + r.height / 2, x = (p) => r.x + 24 + p * (r.width - 48);
    await page.mouse.move(x(0.5), y); await page.mouse.down(); await page.mouse.move(x(0.86), y, { steps: 6 });
    check(await set() === 'low' && await page.locator(word).textContent() === says.low, `${at}: while it slides nothing is chosen, and nothing else is said to be set`);
    await page.mouse.up();
    check(await shows('high') && await set() === 'high', `${at}: let go, it is set`);
    await shot('4-high');
    // The door sets another one than he pressed.
    await door(base, { falsely: { chosen: 'off' } });
    await page.locator(slider).focus(); await page.keyboard.press('ArrowLeft');
    check(await shows('off') && await page.locator('[data-novie-level-why="refused"]').isVisible() && await page.locator(slider).getAttribute('aria-valuetext') === says.off, `${at}: another one is set than he pressed: that one stands there, and it is said`, await page.locator(word).textContent());
    await shot('5-another');
    await door(base, { falsely: null, levels: ['off', 'low'] });
    await page.keyboard.press('End');
    await page.waitForFunction(() => document.querySelectorAll('.step-dot').length === 2, undefined, { timeout: 6000 }).catch(() => {});
    check(await page.locator('.step-dot').count() === 2 && await page.locator(word).textContent() === says.off, `${at}: a level that is no longer offered goes, and nothing changed`);
    await page.keyboard.press('Escape'); await page.locator(slider).waitFor({ state: 'detached' });
    check(await box.inputValue() === 'And the basil?', `${at}: Escape closes it, and what he wrote is still there`);
    // While she answers: from when it counts.
    await box.fill('#tillstop'); await page.keyboard.press('Enter');
    await page.locator('[data-novie-stop]:not([disabled])').waitFor({ timeout: 8000 });
    await fits('while she answers', 200); await shot('6-answering');
    await box.fill('And then the letters');
    await page.locator('[data-novie-send="later"]').waitFor();
    if (size.name !== '844-low') await page.evaluate(() => document.activeElement?.blur?.());
    await fits('while she answers and he writes', 200); await shot('7-both');
    await page.evaluate(() => document.activeElement?.blur?.());
    await page.locator(word).click(); await page.locator(slider).waitFor(); await page.waitForTimeout(400);
    check(new RegExp(size.locale ? 'gerade gibt, behält ihre Stufe' : 'giving now keeps its level').test(await page.locator('[data-novie-levels]').innerText()), `${at}: while she answers it says that this answer keeps its level`);
    await shot('8-answering-open');
    await page.keyboard.press('Escape'); await page.locator(slider).waitFor({ state: 'detached' });
    await page.locator('[data-novie-stop]').click(); await page.locator('[data-novie-stop]').waitFor({ state: 'detached', timeout: 10000 });
    if (size.width < 500) {
      // With a phone's keyboard open the talk needs that row.
      await page.setViewportSize({ width: size.width, height: 340 }); await box.focus(); await page.waitForTimeout(200);
      check(!(await page.locator(word).isVisible()), `${at}: with the keyboard open the level leaves its row to the talk`);
      await fits('with the keyboard open', 140); await shot('9-keyboard');
      // The words have exactly the room they have without it.
      const room = await page.evaluate(() => {
        const text = document.querySelector('[data-novie-box]'), level = document.querySelector('.nt-box .nt-level'), high = () => Math.round(document.querySelector('.nt-box .composer').getBoundingClientRect().height), wide = () => Math.round(text.getBoundingClientRect().width);
        const parts = [...document.querySelectorAll('.nt-box .composer > *, .nt-box .nt-acts > *')].filter((e) => e.getClientRects().length).map((e) => `${e.tagName} ${e.className} ${Math.round(e.getBoundingClientRect().width)}`);
        const now = [wide(), high()], next = level.nextSibling, at = level.parentElement; level.remove(); const without = [wide(), high()]; at.insertBefore(level, next); return { now, without, parts };
      });
      check(JSON.stringify(room.now) === JSON.stringify(room.without), `${at}: with the keyboard open the box is as it is without the level`, room);
      console.log(`     ${at}: ${JSON.stringify(room)}`);
      await page.setViewportSize({ width: size.width, height: size.height }); await page.locator(word).waitFor({ timeout: 4000 });
      check(await page.locator(word).isVisible(), `${at}: and is back afterwards`);
    }
    for (const older of ['choices', 'days', true]) {
      await door(base, { older }); await page.reload(); await page.locator('[data-novie-tab="open"]').waitFor({ timeout: 20000 }); await page.locator('[data-novie-box]').waitFor(); await page.waitForTimeout(400);
      check(await page.locator(`[data-novie-level], ${slider}`).count() === 0, `${at}: an older door (${older}): nothing of it is there`);
    }
  } catch (e) { check(false, `${at}: ${String(e).split('\n')[0]}`); await shot('broken').catch(() => {}); } finally { await ctx.close().catch(() => {}); child.kill(); }
}

/** His browser's text size at 200 %. */
async function large(browser, size) {
  // A computer comes with #4948: until then the frame of the whole app doesn't stand at 200 % there.
  const at = `${size.name}/200 %`, { child, base } = await stub();
  const ctx = await browser.newContext({ viewport: { width: size.width, height: size.height }, colorScheme: 'dark', isMobile: !!size.phone, deviceScaleFactor: size.phone ? 2 : 1, hasTouch: !!size.phone, reducedMotion: 'reduce', locale: size.locale || 'en-US' });
  const page = await ctx.newPage(), shot = (name) => page.screenshot({ path: path.join(OUT, `${size.name}-200-${name}.png`) });
  /** What is there stays in the window, and nothing lies on something else. */
  const clear = (inside) => page.evaluate((s) => {
    const els = [...document.querySelectorAll(s)].filter((e) => e.getClientRects().length), r = els.map((e) => e.getBoundingClientRect());
    return { n: els.length, over: document.documentElement.scrollWidth - innerWidth, out: els.filter((_, i) => r[i].left < -0.5 || r[i].right > innerWidth + 0.5 || r[i].bottom > innerHeight + 0.5).map((e) => e.className || e.tagName), cut: els.filter((e) => e.tagName !== 'TEXTAREA' && e.scrollWidth > e.clientWidth + 1).map((e) => e.className),
      meet: r.some((a, i) => r.some((b, k) => k > i && !els[i].contains(els[k]) && Math.min(a.right, b.right) - Math.max(a.left, b.left) > 1 && Math.min(a.bottom, b.bottom) - Math.max(a.top, b.top) > 1)) };
  }, inside);
  const good = (l) => l.n > 0 && l.over <= 0 && !l.out.length && !l.cut.length && !l.meet;
  try {
    await ctx.request.post(`${base}/api/auth/login/password`, { data: { username: 'qa-v2', password: 'qa-v2-password' } });
    await ctx.addInitScript(() => { try { localStorage.setItem('noevia.v2.theme', '"dark"'); } catch { /* none */ } Document.prototype.hasFocus = () => true; });
    if (size.locale) await ctx.request.put(`${base}/api/account/preferences`, { data: { locale: size.locale } });
    await passkey(ctx, page, base); await door(base, { history: TALK });
    await page.goto(`${base}/#/agents`); await page.locator('[data-novie-tab="open"]').waitFor({ timeout: 20000 }); await page.locator(word).waitFor({ timeout: 8000 });
    await page.locator('[data-novie-box]').fill('And the basil?'); await page.evaluate(() => document.activeElement?.blur?.()); await page.waitForTimeout(300); await shot('1-words');
    const row = await clear('.nt-box .composer button, .nt-box .composer textarea'), letters = await page.locator(word).evaluate((e) => parseFloat(getComputedStyle(e).fontSize));
    check(good(row) && letters === 28, `${at}: the level at the box is twice as large, and all of the box is there`, { ...row, letters });
    await page.locator(word).click(); await page.locator(slider).waitFor(); await page.waitForTimeout(500); await shot('2-open');
    const open = await clear('[data-novie-levels] .nt-levels-head > *, [data-novie-levels] [data-step-slider], [data-novie-levels] .nt-levels-note');
    check(good(open), `${at}: open, all of it is in sight`, open);
  } catch (e) { check(false, `${at}: ${String(e).split('\n')[0]}`); await shot('broken').catch(() => {}); } finally { await ctx.close().catch(() => {}); child.kill(); }
}

(async () => {
  fs.mkdirSync(OUT, { recursive: true });
  const executablePath = process.env.QA_CHROME_PATH || undefined, browser = await chromium.launch({ executablePath }), big = await chromium.launch({ executablePath, args: ['--blink-settings=defaultFontSize=32'] });
  try { await Promise.all([...SIZES.flatMap((size) => size.schemes.map((scheme) => walk(browser, size, scheme))), ...SIZES.filter((s) => s.phone && s.name !== '844-low').map((size) => large(big, size))]); } finally { await browser.close(); await big.close(); }
  console.log(`${passed} passed, ${failed} failed`);
  process.exit(failed ? 1 : 0);
})();
