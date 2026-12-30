#!/usr/bin/env node
'use strict';
// The message box as his words grow: one line beside the buttons; from the second one on the whole width, with the buttons below; nine lines at most, fewer on a low view. While he types the box
// grows upwards only: its lower edge, his cursor and what stands in reach stay where they are. A real browser and the made-up door.
const fs = require('node:fs');
const path = require('node:path');
const { spawn } = require('node:child_process');
const { takePort } = require('./ports.cjs');

const ROOT = path.join(__dirname, '..');
const DIST = path.resolve(process.env.QA_DIST || path.join(ROOT, 'dist'));
const OUT = path.resolve(process.env.QA_SHOTS || path.join(ROOT, 'qa-out', 'v2-novie-box'));
const pw = require(process.env.PLAYWRIGHT_MODULE || 'playwright');

let passed = 0, failed = 0;
const check = (ok, label, detail = '') => { if (ok) passed += 1; else failed += 1; console.log(`${ok ? 'PASS' : 'FAIL'} ${label}${detail ? `: ${detail}` : ''}`); };
const wait = (ms) => new Promise((r) => setTimeout(r, ms));
async function waitUp(base) {
  for (let i = 0; i < 120; i += 1) { try { if ((await fetch(`${base}/api/ready`)).status < 500) return; } catch { /* not yet */ } await wait(100); }
  throw new Error('stub server did not start');
}
const PH = { phone: true }, EN = 'en-GB', GER = 'de-DE';
const SIZES = { '320-de': { w: 320, h: 568, locale: GER, ...PH, kb: 260 }, '393-en': { w: 393, h: 852, locale: EN, ...PH, kb: 516 }, '320-en': { w: 320, h: 568, locale: EN, ...PH, kb: 260 }, '393-de': { w: 393, h: 852, locale: GER, ...PH, kb: 516 }, 'sideways-de': { w: 568, h: 320, locale: GER, ...PH }, '393-large-de': { w: 393, h: 852, locale: GER, ...PH, letters: 200, kb: 516 }, 1280: { w: 1280, h: 800, locale: EN } };

/** Whether he sees this button whole and a press on it lands there. */
const inReach = (page, what) => page.evaluate((sel) => {
  const all = [...document.querySelectorAll(sel)].filter((b) => b.getClientRects().length), b = all[0];
  if (all.length !== 1) return `there ${all.length} times`;
  const r = b.getBoundingClientRect(), low = window.visualViewport.offsetTop + window.visualViewport.height, y = (r.top + r.bottom) / 2;
  if (r.top < 0 || r.bottom > low + 0.5) return `at ${Math.round(r.top)} to ${Math.round(r.bottom)} of ${Math.round(low)}`;
  const hit = [r.left + r.height / 2, (r.left + r.right) / 2, r.right - r.height / 2].map((x) => document.elementFromPoint(x, y));
  return hit.every((h) => b.contains(h)) ? '' : `under ${hit.find((h) => !b.contains(h))?.className || 'something'}`;
}, what);

const openKeyboard = (page, px) => page.evaluate((left) => {
  const real = window.qaViewport ??= window.visualViewport, put = CSSStyleDeclaration.prototype.setProperty;
  window.qaLeft = left;
  if (!window.qaPut) { window.qaPut = put; CSSStyleDeclaration.prototype.setProperty = function (n, v, p) { return put.call(this, n, n === '--visible-viewport-height' && window.qaLeft ? `${window.qaLeft}px` : v, p); }; const mark = Element.prototype.toggleAttribute; /* the page's own script holds on to the real viewport, and would take the mark of a low one away again */ Element.prototype.toggleAttribute = function (n, on) { return mark.call(this, n, n === 'data-short-viewport' && window.qaLeft ? window.qaLeft <= 550 : on); }; }
  Object.defineProperty(window, 'visualViewport', { configurable: true, get: () => (window.qaLeft ? new Proxy(real, { get: (o, x) => (x === 'height' ? window.qaLeft : typeof o[x] === 'function' ? o[x].bind(o) : o[x]) }) : real) });
  document.documentElement.style.setProperty('--visible-viewport-height', `${left || innerHeight}px`);
  document.documentElement.toggleAttribute('data-short-viewport', (left || innerHeight) <= 550);
  real.dispatchEvent(new Event('resize')); window.dispatchEvent(new Event('resize')); window.dispatchEvent(new Event('noevia:viewport'));
}, px);
async function one(browser, name, how, run) {
  const port = takePort(), base = `http://localhost:${port}`;
  const child = spawn(process.execPath, [path.join(__dirname, 'v2-stub-server.cjs'), String(port)], { env: { ...process.env, QA_DIST: DIST, QA_NOVIE_TAB: '1' }, stdio: 'ignore' });
  const door = async (set) => (await fetch(`${base}/api/qa-novie-tab`, { method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify(set ? { set } : {}) })).json();
  let ctx, page;
  const shot = async (n) => { fs.mkdirSync(OUT, { recursive: true }); await page.screenshot({ path: path.join(OUT, `${name}-${n}.png`) }); };
  try {
    await waitUp(base);
    const at = new Date(Date.now() - 60000).toISOString(); await door({ history: [{ message: 'm_1', at, who: 'him', text: 'What is still missing for the balcony?', cut: false, pictures: 0 }, { message: 'm_2', at, who: 'novie', text: 'Soil, and the blue pot. The lemon tree is on the list already.', cut: false, pictures: 0 }] });
    ctx = await browser.newContext({ viewport: { width: how.w, height: how.h }, isMobile: !!how.phone, hasTouch: !!how.phone, colorScheme: how.light ? 'light' : 'dark', locale: how.locale, reducedMotion: 'reduce', deviceScaleFactor: 2 });
    if (!(await ctx.request.post(`${base}/api/auth/login/password`, { data: { username: 'qa-v2', password: 'qa-v2-password' } })).ok()) throw new Error('login failed');
    await ctx.request.put(`${base}/api/account/preferences`, { data: { locale: how.locale } });
    await ctx.addInitScript((l) => { try { localStorage.setItem('noevia.v2.theme', JSON.stringify(l ? 'light' : 'dark')); } catch { /* no storage */ } }, how.light);
    if (how.letters) await ctx.addInitScript((n) => { const set = () => { document.documentElement.style.fontSize = `${n}%`; }; if (document.documentElement) set(); else document.addEventListener('DOMContentLoaded', set); }, how.letters);
    page = await ctx.newPage(); const errors = []; page.on('pageerror', (e) => errors.push(e.message));
    const cdp = await ctx.newCDPSession(page), { key } = await door();
    await cdp.send('WebAuthn.enable');
    const { authenticatorId } = await cdp.send('WebAuthn.addVirtualAuthenticator', { options: { protocol: 'ctap2', transport: 'internal', hasResidentKey: true, hasUserVerification: true, isUserVerified: true, automaticPresenceSimulation: true } });
    await cdp.send('WebAuthn.addCredential', { authenticatorId, credential: { credentialId: Buffer.from(key.id, 'base64url').toString('base64'), isResidentCredential: false, rpId: 'localhost', privateKey: key.privateKey, signCount: 0 } });
    await page.goto(`${base}/ui-next.html#/agents`);
    await page.locator('[data-novie-tab="open"], [data-novie-unlock]').first().waitFor({ timeout: 15000 });
    if (await page.locator('[data-novie-unlock]').count()) await page.locator('[data-novie-unlock]').click({ timeout: 3000 }).catch(() => {});
    await page.locator('[data-novie-tab="open"]').waitFor({ timeout: 10000 });
    const say = async (words) => { await page.locator('[data-novie-box]').fill(words); await page.locator('[data-novie-send]').click(); };
    await run({ page, door, say, shot });
    check(!errors.length, `${name}: no page error`, errors.join(' | '));
  } catch (e) { check(false, `${name}: ${String(e.message).split('\n')[0]}`); if (page) await shot('broken').catch(() => {}); } finally { await ctx?.close().catch(() => {}); child.kill(); }
}

/** The box as it stands: his words, the row of buttons, and where all of it is. */
const look = (page) => page.evaluate(() => {
  const form = document.querySelector('.nt-box .composer'), box = form.querySelector('textarea'), row = form.querySelector('.comp-row'), r = (e) => e.getBoundingClientRect(), css = getComputedStyle(box), line = parseFloat(css.lineHeight);
  const inside = r(form).width - parseFloat(getComputedStyle(form).paddingLeft) - parseFloat(getComputedStyle(form).paddingRight), seen = window.visualViewport.height;
  return { tall: form.hasAttribute('data-tall'), whole: r(box).width >= inside - 1, below: r(row).top >= r(box).bottom - 1, lines: Math.round((r(box).height - 20) / line * 10) / 10, low: Math.round(r(form).bottom), top: Math.round(r(form).top), seen, out: document.documentElement.scrollWidth - innerWidth,
    cursor: box.scrollTop + box.clientHeight >= box.scrollHeight - 12 - line / 8 /* the space below the last line */, cut: [...form.querySelectorAll('button')].filter((b) => b.getClientRects().length).some((b) => r(b).right > r(form).right + 0.5 || r(b).left < r(form).left - 0.5 || b.scrollWidth > b.clientWidth + 1),
    small: matchMedia('(pointer: coarse)').matches && [...form.querySelectorAll('button')].filter((b) => b.getClientRects().length).some((b) => r(b).height < 43.5), talk: Math.round(r(form).top - r(document.querySelector('.nt-scroll')).top) };
});
const WORDS = 'The fern needs a bigger pot and the lemon tree wants more light than the corner has to give it now. ';

const CASES = Object.entries(SIZES).map(([name, how]) => (b) => one(b, name, how, async ({ page, say, shot }) => {
  const box = page.locator('[data-novie-box]'), type = async (t) => { await page.keyboard.insertText(t); await page.waitForTimeout(16); };
  await box.click(); let s = await look(page); const low = s.low; /* on a narrow phone, and in German on every one, the row has no room for a few words beside the buttons (next/chat/chat.css) */ check(!s.tall && (!s.below || how.w <= 320 || (how.w < 400 && /-de/.test(name))) && s.lines <= (how.letters ? 2.1 /* what stands in it until he writes */ : 1.1), `${name}: empty: one line, the buttons beside it`, JSON.stringify(s));
  // Letter by letter over the edge and back.
  let changes = 0, moved = 0, was = false; for (const c of WORDS.slice(0, how.w > 600 ? 100 : 60) + (how.w > 1000 ? WORDS : '')) { await type(c); s = await look(page); if (s.tall !== was) changes += 1; was = s.tall; if (Math.abs(s.low - low) > 1) moved += 1; if (s.tall !== (s.whole && s.below)) moved += 100; }
  check(changes === 1 && s.tall && s.whole && s.below, `${name}: a second line: once, to the whole width with the buttons below`, JSON.stringify({ changes, ...s })); check(moved === 0, `${name}: the lower edge never moves while he types`, String(moved)); check(!s.cut && !s.small && s.out <= 0, `${name}: no button cut, small or outside`, JSON.stringify(s)); await shot('1-two-lines');
  changes = 0; for (let i = 0; i < 160 && await box.inputValue(); i += 1) { await page.keyboard.press('Backspace'); s = await look(page); if (s.tall !== was) changes += 1; was = s.tall; } check(changes === 1 && !s.tall, `${name}: and once on the way back`, JSON.stringify({ changes, tall: s.tall }));
  await box.fill(Array.from({ length: 14 }, (_, i) => `Line ${i + 1}`).join('\n')); await page.keyboard.press('End'); await page.waitForTimeout(150); s = await look(page);
  check(s.lines <= 9.1 && s.lines >= (how.h > 700 && !how.letters ? 8.9 : 1), `${name}: nine lines at most: ${s.lines}`); check(Math.abs(s.lines - Math.round(s.lines)) <= 0.11, `${name}: whole lines`, String(s.lines)); check(s.talk >= 24, `${name}: a line of the talk stays in view`, String(s.talk)); check(s.cursor, `${name}: where he writes is in view`); check(Math.abs(s.low - low) <= 1, `${name}: the lower edge stays with long words`, `${s.low} of ${low}`); await shot('2-nine-lines');
  if (how.kb) { await openKeyboard(page, how.kb); await page.waitForTimeout(300); s = await look(page); check(s.low <= how.kb + 1 && s.talk >= 24 && !s.cut && !s.small && s.cursor && Math.abs(s.lines - Math.round(s.lines)) <= 0.11, `${name}: the keyboard is open: the box above it, whole lines and the one he writes, a line of the talk, every button`, JSON.stringify(s)); await shot('3-keyboard'); await openKeyboard(page, 0); await page.waitForTimeout(200); }
  // She answers, and he writes on; then she asks.
  await box.fill(''); await say('#tillstop'); await page.locator('[data-novie-stop]').waitFor({ timeout: 8000 }); await box.fill(`${WORDS}${WORDS}`); await page.waitForTimeout(200); s = await look(page); check(s.whole && s.below && !s.cut && !s.small && s.out <= 0, `${name}: while she answers: the same, with both ways to send`, JSON.stringify(s)); await shot('4-she-answers');
  await box.fill(''); await page.locator('[data-novie-stop]').click(); await page.locator('[data-novie-stop]').waitFor({ state: 'detached', timeout: 15000 });
  await say('#command'); await page.locator('[data-novie-ask]').waitFor({ timeout: 15000 }); await page.waitForTimeout(400);
  if (await box.isVisible()) { await box.fill(Array.from({ length: 12 }, (_, i) => `Line ${i + 1}`).join('\n')); await page.waitForTimeout(300); s = await look(page); check(s.lines <= 4.1, `${name}: while she asks the box takes less: ${s.lines}`); }
  const no = await inReach(page, '[data-novie-deny]'); check(!no, `${name}: and "Deny" is in reach`, no); await shot('5-she-asks');
}));

(async () => {
  if (!fs.existsSync(path.join(DIST, 'ui-v2.html'))) { console.error('build first'); process.exit(2); }
  const browser = await pw.chromium.launch({ executablePath: process.env.QA_CHROME_PATH || undefined });
  try { const list = [...CASES]; await Promise.all(Array.from({ length: 3 }, async () => { while (list.length) await list.shift()(browser); })); } finally { await browser.close(); }
  console.log(`SUMMARY: ${passed} passed, ${failed} failed`); process.exit(failed ? 1 : 0);
})();
