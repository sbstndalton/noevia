#!/usr/bin/env node
'use strict';
// His last message to Novie once more, with other words, and the talk made shorter: browser check on the stub server's made-up door. A phone of 320 px in German and one of 393 px, a computer.
const fs = require('node:fs');
const path = require('node:path');
const { spawn } = require('node:child_process');
const { takePort } = require('./ports.cjs');

const DIST = path.resolve(process.env.QA_DIST || path.join(__dirname, '..', 'dist'));
const OUT = path.resolve(process.env.QA_SHOTS || path.join(__dirname, '..', 'qa-out', 'v2-novie-redo'));
const { chromium } = require(process.env.PLAYWRIGHT_MODULE || 'playwright');
const SIZES = [
  { name: '320-de', width: 320, height: 640, phone: true, schemes: ['dark', 'light'], locale: 'de-DE' }, { name: '393', width: 393, height: 852, phone: true, schemes: ['dark'] },
  { name: '1440', width: 1440, height: 900, schemes: ['dark', 'light'] },
];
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
const TALK = [['him', 'Hey, what’s new?'], ['novie', 'All quiet here.\n\nShall we go through the balcony list?'], ['him', 'Yes, start with the ferns.'], ['novie', 'Two in the corner by the wall.'], ['him', 'And which pot for my lemon tree?'], ['novie', 'The blue one, from the shed.']]
  .map(([who, text], i) => ({ message: `m_${i}`, at: ago(30 - i), who, text, cut: false, pictures: 0 }));

async function walk(browser, size, scheme) {
  const at = `${size.name}/${scheme}`, de = !!size.locale, { child, base } = await stub();
  const ctx = await browser.newContext({ viewport: { width: size.width, height: size.height }, colorScheme: scheme, isMobile: !!size.phone, deviceScaleFactor: size.phone ? 2 : 1, hasTouch: !!size.phone, reducedMotion: 'reduce', locale: size.locale || 'en-US' });
  const page = await ctx.newPage(), shot = (name) => page.screenshot({ path: path.join(OUT, `${size.name}-${scheme}-${name}.png`) });
  const box = page.locator('[data-novie-box]'), again = page.locator('[data-novie-again]'), change = page.locator('[data-novie-change-last]'), edit = page.locator('[data-novie-edit-box]');
  const talk = () => page.locator('.nt-col').innerText(), mine = () => page.locator('[data-novie-him]').last();
  /** The row of his last message is there for a tap or the mouse. */
  const show = async () => { if (size.phone) { if (!(await page.locator('.nt-msg[data-open] [data-novie-again]').count())) await mine().tap({ position: { x: 10, y: 10 } }); } else await mine().hover(); await page.waitForTimeout(250); };
  const answered = async (words) => { await page.waitForFunction((w) => !document.querySelector('[data-novie-live]') && [...document.querySelectorAll('[data-novie-said]')].at(-1)?.textContent.includes(w), words, { timeout: 10000 }); await page.waitForTimeout(150); };
  const fits = async (what, inside) => {
    const l = await page.evaluate((s) => {
      const el = document.querySelector(s); if (!el) return { gone: s };
      const all = [...el.querySelectorAll('button, textarea')].filter((e) => e.getClientRects().length), r = all.map((e) => e.getBoundingClientRect());
      return { over: document.documentElement.scrollWidth - innerWidth, out: r.some((b) => b.left < -0.5 || b.right > innerWidth + 0.5), low: Math.min(...r.map((b) => Math.round(b.height))), narrow: Math.min(...r.map((b) => Math.round(b.width))), cut: [...el.querySelectorAll('p, button')].some((e) => e.getClientRects().length && e.scrollWidth > e.clientWidth + 1),
        meet: r.some((a, i) => r.some((b, k) => k > i && Math.min(a.right, b.right) - Math.max(a.left, b.left) > 1 && Math.min(a.bottom, b.bottom) - Math.max(a.top, b.top) > 1)) };
    }, inside);
    check(l.over <= 0 && !l.out && !l.cut && !l.meet && (!size.phone || (l.low >= 44 && l.narrow >= 44)), `${at}: ${what}: it fits, big enough, nothing is cut`, l);
  };
  const list = size.phone ? '[data-novie-talks]' : '[data-novie-talks-rail]';
  const showList = async () => { if (!size.phone) return; await page.locator('[data-novie-talks-open]').click(); await page.locator(list).waitFor(); await page.waitForTimeout(400); };
  try {
    await ctx.request.post(`${base}/api/auth/login/password`, { data: { username: 'qa-v2', password: 'qa-v2-password' } });
    await ctx.addInitScript((s) => { try { localStorage.setItem('noevia.v2.theme', JSON.stringify(s)); } catch { /* none */ } Document.prototype.hasFocus = () => true; }, scheme);
    if (size.locale) await ctx.request.put(`${base}/api/account/preferences`, { data: { locale: size.locale } });
    page.on('pageerror', (e) => check(false, `${at}: page error ${String(e).slice(0, 160)}`));
    await passkey(ctx, page, base);
    await door(base, { history: TALK });
    const open = async () => { await page.goto(`${base}/#/agents`); await page.reload(); await page.locator('[data-novie-tab="open"]').waitFor({ timeout: 20000 }); await box.waitFor(); await page.waitForTimeout(400); };
    await open();
    check(await page.locator('[data-novie-again], [data-novie-change-last], [data-novie-shorten]').count() === 0, `${at}: her door doesn't offer it: nothing of it is there`);
    await door(base, { redo: true }); await open();
    await again.waitFor({ state: 'attached', timeout: 8000 });
    check(await again.count() === 1 && await page.locator('.nt-msg:has([data-novie-again]) [data-novie-him]').innerText() === 'And which pot for my lemon tree?', `${at}: at his last message, and at no other`);
    await show(); await fits('the row of his last message', '.nt-msg:has([data-novie-again])'); await shot('1-row');

    await box.fill('my draft');
    await again.click(); await answered('Bertha, of course.');
    let words = await talk();
    check(!words.includes('The blue one, from the shed.') && words.split('And which pot for my lemon tree?').length === 2 && words.includes('Two in the corner'), `${at}: asked again: one new answer in the place of the old one, and the rest stands`, words.slice(-160));
    check(await box.inputValue() === 'my draft', `${at}: what stood in the box is still there`);

    await show(); await change.click(); await edit.waitFor();
    check(await edit.inputValue() === 'And which pot for my lemon tree?' && await edit.evaluate((e) => e === document.activeElement), `${at}: his words, ready to be changed`);
    await edit.fill('And which pot for the lime?'); await page.waitForTimeout(150);
    check(new RegExp(de ? 'was sie dafür getan hat, bleibt getan' : 'what she did for it stays done').test(await page.locator('[data-novie-edit]').innerText()), `${at}: said before: what she did stays done`);
    await fits('changing it', '[data-novie-edit]'); await shot('2-change');
    // A click of this script would bring a button into view by itself; he sees what is there.
    const free = () => page.evaluate(() => ['[data-novie-edit-box]', '[data-novie-edit-drop]', '[data-novie-edit-send]'].filter((s) => { const b = document.querySelector(s), r = b.getBoundingClientRect(); return ![[.05, .5], [.95, .5], [.5, .1], [.5, .9], [.5, .5]].map(([x, y]) => [r.left + r.width * x, r.top + r.height * y]).every(([x, y]) => b.contains(document.elementFromPoint(x, y))); }));
    let under = await free(); check(!under.length, `${at}: nothing lies over his words or the buttons below them`, under);
    await edit.fill(Array.from({ length: 4 }, (_, i) => `Line ${i + 1} about the lime tree`).join('\n')); await page.waitForTimeout(200);
    under = await free(); check(!under.length, `${at}: nor when he writes more`, under); await shot('2-longer');
    await edit.fill('And which pot for the lime?'); await page.waitForTimeout(150);
    // A reload in the middle: his words are in the box.
    await page.reload(); await page.locator('[data-novie-tab="open"]').waitFor({ timeout: 20000 }); await box.waitFor(); await page.waitForTimeout(300);
    check(await box.inputValue() === 'my draft\n\nAnd which pot for the lime?', `${at}: after a reload they stand in the box`, await box.inputValue());
    await box.fill('my draft'); await again.waitFor({ state: 'attached' });
    await show(); await change.click(); await edit.fill('And which pot for the lime?'); await page.locator('[data-novie-edit-send]').click(); await answered('All good here.');
    words = await talk();
    check(words.includes('And which pot for the lime?') && !words.includes('lemon tree') && await edit.count() === 0 && await box.inputValue() === 'my draft', `${at}: changed: the new words stand there, with a new answer`, words.slice(-200));

    // The talk had gone back and nothing went to her.
    await door(base, { redoFails: 'away' });
    await show(); await again.click();
    await page.waitForFunction(() => document.querySelector('[data-novie-box]').value.startsWith('And which pot for the lime?'), undefined, { timeout: 8000 });
    check(await box.inputValue() === 'And which pot for the lime?\n\nmy draft' && await page.locator('[data-novie-note]').innerText() !== '', `${at}: it came to nothing: his words are in the box, and the page says why`);
    await shot('3-came-back');
    await door(base, { redoFails: null, history: [...TALK, ...TALK.map((m) => ({ ...m, message: `${m.message}b` }))] }); await box.fill('my draft'); await open();

    // Shorter, asked once.
    await showList();
    const open2 = page.locator(`${list} [data-novie-shorten]`);
    await open2.waitFor(); await fits('where the talks stand', `${list} [data-novie-short]`);
    await open2.click(); await page.locator('[data-novie-short="asks"]').waitFor();
    check(new RegExp(de ? 'Du siehst weiter alles, und ihr Gedächtnis bleibt' : 'You still see all of it, and her memory stays').test(await page.locator('[data-novie-short="asks"]').innerText()), `${at}: asked once, and it says what stays`);
    await fits('the question', '[data-novie-short="asks"]'); await shot('4-asks');
    await page.locator('[data-novie-short-no]').click();
    check((await door(base)).heard.every((h) => h.do !== 'shorten') && await open2.evaluate((e) => e === document.activeElement), `${at}: "Cancel" does nothing, and the focus is back`);
    await door(base, { shortMs: 2500 });
    await open2.click(); await page.locator('[data-novie-short-yes]').click();
    await page.locator('[data-novie-short-line="going"]').waitFor({ timeout: 5000 });
    if (size.phone) await page.locator(list).waitFor({ state: 'detached', timeout: 5000 });
    await box.fill('And the letters'); await box.press('Enter'); await page.waitForTimeout(200);
    if (size.phone) await page.locator('[data-novie-send]').click().catch(() => {});
    check((await box.inputValue()).trim() === 'And the letters' && (await door(base)).heard.filter((h) => h.do === 'send').length === 0, `${at}: what he sends meanwhile waits in the box`);
    await fits('while it goes on', '.nt-foot-run'); await shot('5-going');
    await page.locator('[data-novie-short-line="done"]').waitFor({ timeout: 8000 });
    check((await page.locator('[data-novie-him]').count()) === 6, `${at}: he still sees the whole talk`);
    await shot('6-done');
    await page.locator('[data-novie-send]').click(); await page.waitForFunction(() => !document.querySelector('[data-novie-box]').value, undefined, { timeout: 5000 });
    check(await page.locator('[data-novie-short-line]').count() === 0, `${at}: he goes on, and the line about it is gone`);
  } catch (e) { check(false, `${at}: ${String(e).split('\n').slice(0, 2).join(' ')}`); await shot('broken').catch(() => {}); } finally { await ctx.close().catch(() => {}); child.kill(); }
}

/** His browser's text size at 200 %: twice as large, nothing cut, and every button can be brought into view and lies free. */
async function large(browser, size) {
  // A computer comes with #4948: until then the frame of the whole app doesn't stand at 200 % there.
  const at = `${size.name}/200 %`, { child, base } = await stub();
  const ctx = await browser.newContext({ viewport: { width: size.width, height: size.height }, colorScheme: 'dark', isMobile: !!size.phone, deviceScaleFactor: size.phone ? 2 : 1, hasTouch: !!size.phone, reducedMotion: 'reduce', locale: size.locale || 'en-US' });
  const page = await ctx.newPage(), shot = (name) => page.screenshot({ path: path.join(OUT, `${size.name}-200-${name}.png`) });
  const free = async (what, sels) => {
    const bad = [];
    for (const s of sels) {
      const el = page.locator(s).first(); await el.scrollIntoViewIfNeeded(); await page.waitForTimeout(150);
      const l = await el.evaluate((e) => { const r = e.getBoundingClientRect(); return { cut: e.scrollWidth > e.clientWidth + 1, out: r.left < -0.5 || r.right > innerWidth + 0.5, free: [[0.1, 0.5], [0.9, 0.5], [0.5, 0.5]].every(([x, y]) => e.contains(document.elementFromPoint(r.left + r.width * x, r.top + r.height * y))) }; });
      if (l.cut || l.out || !l.free) bad.push([s, l]);
    }
    check(!bad.length && await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth), `${at}: ${what}: nothing is cut, and each button can be reached`, bad);
  };
  try {
    await ctx.request.post(`${base}/api/auth/login/password`, { data: { username: 'qa-v2', password: 'qa-v2-password' } });
    await ctx.addInitScript(() => { try { localStorage.setItem('noevia.v2.theme', '"dark"'); } catch { /* none */ } Document.prototype.hasFocus = () => true; });
    if (size.locale) await ctx.request.put(`${base}/api/account/preferences`, { data: { locale: size.locale } });
    await passkey(ctx, page, base); await door(base, { history: TALK, redo: true });
    await page.goto(`${base}/#/agents`); await page.locator('[data-novie-tab="open"]').waitFor({ timeout: 20000 }); await page.locator('[data-novie-again]').waitFor({ state: 'attached', timeout: 8000 });
    const mine = page.locator('[data-novie-him]').last(); await mine.scrollIntoViewIfNeeded();
    if (size.phone) await mine.tap({ position: { x: 10, y: 10 } }); else await mine.hover();
    await page.waitForTimeout(300); await free('the row of his last message', ['[data-novie-again]', '[data-novie-change-last]']); await shot('1-row');
    await page.locator('[data-novie-change-last]').click(); await page.locator('[data-novie-edit-box]').waitFor(); await page.waitForTimeout(300); await shot('2-change');
    check(await page.locator('[data-novie-edit-box]').evaluate((e) => { const r = e.getBoundingClientRect(); return e.contains(document.elementFromPoint(r.left + r.width / 2, r.top + 12)); }), `${at}: his words are in view at once`);
    await free('changing it', ['[data-novie-edit-drop]', '[data-novie-edit-send]']); await shot('3-buttons');
    await page.locator('[data-novie-edit-drop]').click();
    if (size.phone) { await page.locator('[data-novie-talks-open]').click(); await page.locator('[data-novie-talks]').waitFor(); await page.waitForTimeout(500); }
    const open = page.locator('[data-novie-shorten]'); await open.waitFor({ timeout: 8000 });
    const letters = await open.evaluate((e) => parseFloat(getComputedStyle(e).fontSize)); check(!size.phone || letters === 28, `${at}: twice as large`, letters);
    await open.click(); await page.locator('[data-novie-short="asks"]').waitFor(); await page.waitForTimeout(200); await shot('4-asks');
    await free('the question', ['[data-novie-short-no]', '[data-novie-short-yes]']);
  } catch (e) { check(false, `${at}: ${String(e).split('\n').slice(0, 2).join(' ')}`); await shot('broken').catch(() => {}); } finally { await ctx.close().catch(() => {}); child.kill(); }
}

(async () => {
  fs.mkdirSync(OUT, { recursive: true });
  const executablePath = process.env.QA_CHROME_PATH || undefined, browser = await chromium.launch({ executablePath }), big = await chromium.launch({ executablePath, args: ['--blink-settings=defaultFontSize=32'] });
  try { await Promise.all([...SIZES.flatMap((size) => size.schemes.map((scheme) => walk(browser, size, scheme))), ...SIZES.filter((size) => size.phone).map((size) => large(big, size))]); } finally { await browser.close(); await big.close(); }
  console.log(`${passed} passed, ${failed} failed`);
  process.exit(failed ? 1 : 0);
})();
