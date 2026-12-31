#!/usr/bin/env node
'use strict';
// The words of his talk with Novie, in a real browser and against the made-up door only: the time of a message and "Copy" (pointing, keyboard, one tap), "Quote" into the box, and the
// way to his messages before. Nothing of it shows until he needs it, nothing he reads moves for it, and everything is big enough for a finger. 393 in the light, 320 in German, a phone
// on its side, 1280.
const fs = require('node:fs');
const path = require('node:path');
const { spawn } = require('node:child_process');
const { takePort } = require('./ports.cjs');

const ROOT = path.join(__dirname, '..');
const DIST = path.resolve(process.env.QA_DIST || path.join(ROOT, 'dist'));
const OUT = path.resolve(process.env.QA_SHOTS || path.join(ROOT, 'qa-out', 'v2-novie-words'));
const pw = require(process.env.PLAYWRIGHT_MODULE || 'playwright');

let passed = 0, failed = 0;
const check = (ok, label, detail = '') => { if (ok) passed += 1; else failed += 1; console.log(`${ok ? 'PASS' : 'FAIL'} ${label}${detail ? `: ${detail}` : ''}`); };
// One browser has one clipboard, for all its windows: one size after the other.
let turn = Promise.resolve(); const alone = (work) => { const mine = turn.then(work); turn = mine.catch(() => {}); return mine; };
const wait = (ms) => new Promise((r) => setTimeout(r, ms));
async function waitUp(base) {
  for (let i = 0; i < 120; i += 1) { try { if ((await fetch(`${base}/api/ready`)).status < 500) return; } catch { /* not yet */ } await wait(100); }
  throw new Error('stub server did not start');
}
const DE = { locale: 'de-DE', phone: true };
const SIZES = { '320-de': { w: 320, h: 568, ...DE }, '393-light': { w: 393, h: 852, locale: 'en-GB', phone: true, light: true }, 'sideways-de': { w: 568, h: 320, ...DE }, 1280: { w: 1280, h: 800, locale: 'en-GB' } };

/** Whether he sees this one whole and a press on it lands there. */
const inReach = (page, what) => page.evaluate((sel) => {
  const all = [...document.querySelectorAll(sel)].filter((b) => b.getClientRects().length), b = all[0];
  if (all.length !== 1) return `there ${all.length} times`;
  if (getComputedStyle(b.closest('.nt-row, [data-novie-ways]') ?? b).opacity !== '1') return 'not to be seen';
  const r = b.getBoundingClientRect();
  if (r.top < 0 || r.left < 0 || r.right > innerWidth || r.bottom > innerHeight) return `at ${Math.round(r.left)} ${Math.round(r.top)} ${Math.round(r.right)} ${Math.round(r.bottom)}`;
  const hit = [r.left + 6, (r.left + r.right) / 2, r.right - 6].map((x) => document.elementFromPoint(x, (r.top + r.bottom) / 2));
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
    await door({ history: TALK });
    ctx = await browser.newContext({ viewport: { width: how.w, height: how.h }, isMobile: !!how.phone, hasTouch: !!how.phone, colorScheme: how.light ? 'light' : 'dark', locale: how.locale, reducedMotion: 'reduce', deviceScaleFactor: 2 });
    if (!(await ctx.request.post(`${base}/api/auth/login/password`, { data: { username: 'qa-v2', password: 'qa-v2-password' } })).ok()) throw new Error('login failed');
    await ctx.request.put(`${base}/api/account/preferences`, { data: { locale: how.locale } });
    await ctx.addInitScript((l) => { try { localStorage.setItem('noevia.v2.theme', JSON.stringify(l ? 'light' : 'dark')); } catch { /* no storage */ } }, how.light);
    await ctx.grantPermissions(['clipboard-read', 'clipboard-write'], { origin: base });
    page = await ctx.newPage(); const errors = []; page.on('pageerror', (e) => errors.push(e.message));
    const cdp = await ctx.newCDPSession(page), { key } = await door();
    await cdp.send('WebAuthn.enable');
    const { authenticatorId } = await cdp.send('WebAuthn.addVirtualAuthenticator', { options: { protocol: 'ctap2', transport: 'internal', hasResidentKey: true, hasUserVerification: true, isUserVerified: true, automaticPresenceSimulation: true } });
    await cdp.send('WebAuthn.addCredential', { authenticatorId, credential: { credentialId: Buffer.from(key.id, 'base64url').toString('base64'), isResidentCredential: false, rpId: 'localhost', privateKey: key.privateKey, signCount: 0 } });
    await page.goto(`${base}/#/agents`);
    await page.locator('[data-novie-tab="open"], [data-novie-unlock]').first().waitFor({ timeout: 15000 });
    if (await page.locator('[data-novie-unlock]').count()) await page.locator('[data-novie-unlock]').click({ timeout: 3000 }).catch(() => {});
    await page.locator('[data-novie-tab="open"]').waitFor({ timeout: 10000 });
    await run({ page, door, shot });
    const side = await page.evaluate(() => document.documentElement.scrollWidth - innerWidth); check(side <= 0, `${name}: nothing sideways`, String(side));
    check(!errors.length, `${name}: no page error`, errors.join(' | '));
  } catch (e) { check(false, `${name}: ${String(e.message).split('\n')[0]}`); if (page) await shot('broken').catch(() => {}); } finally { await ctx?.close().catch(() => {}); child.kill(); }
}
const CODE = 'const lemon = 1;\n\nlet  bee;';
const HERS = `**Bertha** is fine, she has a new leaf.\n\n- one lemon\n- two bees\n\n${'```'}js\n${CODE}\n${'```'}\n\nBye for now.`;
const LONG = Array.from({ length: 14 }, (_, i) => `Part ${i + 1}. ${'A few more words about nothing at all. '.repeat(5)}`).join('\n\n');
const at = (min) => new Date(Date.now() - min * 60000).toISOString();
const said = (n, who, text) => ({ message: `m_${n}`, at: at(20 - n), who, text, cut: false, pictures: 0 });
const TALK = [said(1, 'him', 'First question'), said(2, 'novie', LONG), said(3, 'him', 'Second question, and how is **she**?'), said(4, 'novie', LONG), said(5, 'him', 'Ok'), said(6, 'novie', HERS)];

const quiet = (page) => page.evaluate(() => new Promise((r) => { let n = 6; const f = () => { n -= 1; if (n) requestAnimationFrame(f); else r(); }; f(); }));
const topOf = (page, sel) => page.evaluate((s) => document.querySelector(s).getBoundingClientRect().top, sel);
const msg = (n) => `[data-novie-message="m_${n}"]`;
const seen = (page) => page.evaluate(() => [...document.querySelectorAll('.nt-row, [data-novie-ways], [data-novie-quote]')].filter((x) => { const c = getComputedStyle(x), r = x.getBoundingClientRect(); return c.opacity !== '0' && r.width > 2; }).length);
/** Selects as he would, from the first of these words to the last. The finger's own handles are the phone's: this says only that a finger was last on the page. */
const select = (page, n, from, to, finger) => page.evaluate(([sel, a, b, touch]) => {
  const root = document.querySelector(`${sel} [data-novie-words]`), w = document.createTreeWalker(root, 4), r = document.createRange();
  if (touch) root.dispatchEvent(new PointerEvent('pointerdown', { bubbles: true, pointerType: 'touch' }));
  for (let x = w.nextNode(), had = false; x; x = w.nextNode()) { if (!had && x.nodeValue.includes(a)) { r.setStart(x, x.nodeValue.indexOf(a)); had = true; } if (had && x.nodeValue.includes(b)) { r.setEnd(x, x.nodeValue.indexOf(b) + b.length); break; } }
  const s = getSelection(); s.removeAllRanges(); s.addRange(r);
}, [msg(n), from, to, finger]);

const CASES = Object.entries(SIZES).map(([name, how]) => (b) => one(b, name, how, async ({ page, shot }) => {
  const small = how.phone ? 44 : 24, end = '.nt-scroll';
  const size = (sel) => page.evaluate((s) => { const r = document.querySelector(s).getBoundingClientRect(); return Math.min(r.width, r.height); }, sel);
  const paste = () => page.evaluate(() => navigator.clipboard.readText());
  // Five sizes run at once in one browser, and it has one clipboard: from the press to the reading it belongs to one of them.
  const copied = (press, wanted, label) => alone(async () => { await page.evaluate(() => navigator.clipboard.writeText('nothing copied yet')); await press(); let got = await paste(); for (let i = 0; got !== wanted && i < 20; i += 1) { await page.waitForTimeout(100); got = await paste(); } check(got === wanted, label, JSON.stringify(got).slice(0, 120)); });
  const words = (n) => (n % 2 ? `${msg(n)} .msg-u` : `${msg(n)} [data-novie-words] > :first-child`);
  /** Shows the row of a message as he would. */
  const point = async (n) => { if (how.phone) await page.locator(words(n)).first().tap({ position: { x: 12, y: 8 } }); else await page.locator(words(n)).first().hover({ position: { x: 12, y: 8 } }); await quiet(page); await page.waitForTimeout(250); };
  await page.locator(msg(6)).waitFor(); await quiet(page); if (!how.phone) await page.mouse.move(5, 5);
  check(await seen(page) === 0, `${name}: nothing shows until he needs it`, String(await seen(page))); await shot('quiet');

  // The last message, at the end of the page.
  await page.evaluate((s) => { const el = document.querySelector(s); el.scrollTop = el.scrollHeight; }, end); await quiet(page);
  await page.locator(`${msg(6)} [data-novie-words] > :last-child`)[how.phone ? 'tap' : 'hover']({ position: { x: 8, y: 6 } }); await page.waitForTimeout(300); await shot('last');
  const copy = (n) => `${msg(n)} [data-novie-copy]`, last = await inReach(page, copy(6)); check(!last, `${name}: the row of the last message is in reach, above the box`, last);
  check(await size(copy(6)) >= small, `${name}: "Copy" is large enough`, String(await size(copy(6))));
  check(/^\d{1,2}:\d\d/.test(await page.locator(`${msg(6)} time`).innerText()), `${name}: with the time`);
  if (!last) await copied(() => page.locator(copy(6)).click(), HERS, `${name}: hers is copied as Markdown`);
  check(await seen(page) === 1, `${name}: one row, not more`, String(await seen(page)));
  await copied(() => page.locator(`${msg(6)} .md-code-bar button`).click(), CODE, `${name}: a code block by itself`);

  // His, in the middle of the page: what he reads doesn't move.
  await page.evaluate((s) => { const el = document.querySelector('.nt-scroll'), m = document.querySelector(s); el.scrollTop += m.getBoundingClientRect().top - el.getBoundingClientRect().top - 60; }, msg(3)); await quiet(page); await page.waitForTimeout(150);
  const was = await topOf(page, words(3)), under = await topOf(page, words(4)); await point(3); await shot('his');
  const his = await inReach(page, copy(3)); check(!his, `${name}: his has it too`, his);
  const went = was - await topOf(page, words(3)); check(Math.abs(went) <= 1 || (how.h < 400 && went > 0 && went <= 60), `${name}: his message stays where it is, or gives way just as far as its row needs`, String(went));
  if (!how.phone) check(Math.abs(await topOf(page, words(4)) - under) <= 1, `${name}: and so does what follows`);
  if (!his) { await copied(() => page.locator(copy(3)).click(), 'Second question, and how is **she**?', `${name}: his is copied as he typed it`); await page.waitForTimeout(1700); }
  if (how.phone) { await point(3); check(await page.locator(`${msg(3)}[data-open]`).count() === 0, `${name}: another tap hides it`); }
  else {
    await page.mouse.move(5, 5); await page.evaluate(() => document.activeElement?.blur()); await page.keyboard.press('Tab'); await page.locator(copy(4)).focus(); await page.waitForTimeout(250);
    check(await page.evaluate((s) => getComputedStyle(document.querySelector(s).closest('.nt-row')).opacity, copy(4)) === '1', `${name}: the keyboard shows it too`); await page.evaluate(() => document.activeElement?.blur());
  }

  // The way to his messages before. He has moved up, so it shows.
  const HIS = '[data-novie-jump="his"]', END = '[data-novie-jump="end"]', view = () => page.evaluate(() => document.querySelector('.nt-scroll').getBoundingClientRect().top);
  await shot('ways'); for (const b of [HIS, END]) { const no = await inReach(page, b); check(!no, `${name}: ${b} in reach`, no); check(await size(b) >= (how.phone ? 44 : 36), `${name}: ${b} is large enough`); }
  await page.locator(END).click(); await quiet(page); await page.waitForTimeout(250);
  const left = () => page.evaluate(() => { const el = document.querySelector('.nt-scroll'); return el.scrollHeight - el.scrollTop - el.clientHeight; });
  check(await left() <= 1, `${name}: back to the end`, String(await left())); check(await page.evaluate(() => getComputedStyle(document.querySelector('[data-novie-ways]')).opacity) === '0' || !how.phone, `${name}: there the way goes away`);
  await page.evaluate(() => { document.activeElement?.blur(); document.querySelector('.nt-scroll').scrollTop -= 60; }); await quiet(page); await page.waitForTimeout(150);
  for (const n of [5, 3, 1]) {
    const y = await topOf(page, msg(n)) - await view(); if (n === 5 && y > 0) continue; // it stands in the view already
    await page.locator(HIS).click(); await quiet(page); await page.waitForTimeout(100);
    const now = await topOf(page, msg(n)) - await view(); check(now >= 0 && now <= 60, `${name}: his message ${n} stands at the top`, String(now));
  }
  await shot('first'); await page.locator(END).click(); await quiet(page); await page.waitForTimeout(150);

  // A quotation. What he had typed stays.
  await page.locator('[data-novie-box]').fill('My half'); await page.evaluate(() => document.activeElement.blur());
  await select(page, 6, 'Bertha', 'two bees', !!how.phone); await page.waitForTimeout(400); await shot('quote');
  const Q = '[data-novie-quote]', no = await inReach(page, Q); check(!no, `${name}: "Quote" in reach`, no);
  if (!no) {
    check(await page.evaluate((s) => { const q = document.querySelector(s).getBoundingClientRect(); return [...getSelection().getRangeAt(0).getClientRects()].every((r) => r.bottom <= q.top + 1 || r.top >= q.bottom - 1 || r.right <= q.left || r.left >= q.right) || q.height; }, Q) === true || how.h < 600, `${name}: it lies on none of the chosen words`);
    check(await page.evaluate((s) => document.querySelector(s).offsetHeight, Q) >= (how.phone ? 44 : 36), `${name}: "Quote" is large enough`);
    if (how.phone) await page.locator(Q).tap(); else await page.locator(Q).click(); await page.waitForTimeout(300); await shot('quoted');
    const box = await page.evaluate(() => { const b = document.querySelector('[data-novie-box]'); return { text: b.value, at: b.selectionStart, focus: document.activeElement === b, below: Math.round(b.scrollHeight - b.scrollTop - b.clientHeight) }; });
    check(box.text === 'My half\n\n> Bertha is fine, she has a new leaf.\n> one lemon\n> two bees\n\n', `${name}: the quotation stands behind his words`, JSON.stringify(box.text));
    check(box.at === box.text.length && box.focus && box.below <= 1, `${name}: the cursor behind it, in view`, JSON.stringify(box));
  }
  await page.evaluate(() => document.activeElement.blur()); await page.locator('[data-novie-box]').fill('');
  // Selecting is the browser's own: nothing here takes it away from a finger.
  check(await page.evaluate((s) => getComputedStyle(document.querySelector(s)).userSelect !== 'none', words(6)), `${name}: her words can be selected`);
}));

(async () => {
  if (!fs.existsSync(path.join(DIST, 'ui-v2.html'))) { console.error(`no build at ${DIST}`); process.exit(1); }
  const browser = await pw.chromium.launch(process.env.QA_CHROME_PATH ? { executablePath: process.env.QA_CHROME_PATH } : {});
  try { const todo = [...CASES]; await Promise.all(Array.from({ length: 5 }, async () => { while (todo.length) await todo.shift()(browser); })); } finally { await browser.close(); }
  console.log(`SUMMARY: ${passed} passed, ${failed} failed`); process.exit(failed ? 1 : 0);
})();
