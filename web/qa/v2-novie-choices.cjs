#!/usr/bin/env node
// Model and thinking in Novie's message box: browser check and pictures on the stub server's made-up side. With QA_FILM=1 only a short film of it on a phone,
// as single pictures with their times (frames.txt is a list for ffmpeg's concat).
'use strict';
const fs = require('node:fs');
const net = require('node:net');
const path = require('node:path');
const { spawn } = require('node:child_process');

const DIST = path.resolve(process.env.QA_DIST || path.join(__dirname, '..', 'dist'));
const OUT = path.resolve(process.env.QA_SHOTS || path.join(__dirname, '..', '..', 'reports', 'novie-choices'));
const { chromium } = require(process.env.PLAYWRIGHT_MODULE || 'playwright-core');
const SIZES = [
  { name: '393', width: 393, height: 852, phone: true, schemes: ['dark', 'light'] }, { name: '320', width: 320, height: 640, phone: true, schemes: ['dark', 'light'] },
  { name: '320-de', width: 320, height: 640, phone: true, schemes: ['dark'], locale: 'de-DE' }, { name: '1440', width: 1440, height: 900, schemes: ['dark', 'light'] },
];
let failed = 0, passed = 0;
const check = (ok, what, seen) => { if (ok) passed += 1; else failed += 1; console.log(`${ok ? 'PASS' : 'FAIL'} ${what}${ok || seen === undefined ? '' : ` ${JSON.stringify(seen)}`}`); };

async function stub() {
  const port = await new Promise((r) => { const s = net.createServer(); s.listen(0, '127.0.0.1', () => { const p = s.address().port; s.close(() => r(p)); }); });
  const child = spawn(process.execPath, [path.join(__dirname, 'v2-stub-server.cjs'), String(port)], { env: { ...process.env, QA_DIST: DIST, AGENTS_BACKEND: '1', QA_AGENT_STATES: '1', QA_NOVIE_TAB: '1', QA_CODE: '1' }, stdio: 'ignore' });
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
const ago = (m) => new Date(Date.now() - m * 60000).toISOString();
const TALK = [['him', 'Hey, what’s new?', 24], ['novie', 'All quiet here.\n\nShall we go through the balcony list?', 24], ['him', 'Yes, start with the ferns.', 6], ['novie', 'Two in the corner by the wall. They like it there: no sun, and the drip from the gutter.', 6]]
  .map(([who, text, m], i) => ({ message: `m_${i}`, at: ago(m), who, text, cut: false, pictures: 0 }));

/** Her page, open, with the made-up side set. */
async function open(browser, size, scheme, set = {}, motion = 'reduce') {
  const { child, base } = await stub();
  await fetch(`${base}/api/auth/login/password`, { method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify({ username: 'qa-v2', password: 'qa-v2-password' }) });
  const ctx = await browser.newContext({ viewport: { width: size.width, height: size.height }, colorScheme: scheme, isMobile: !!size.phone, deviceScaleFactor: size.phone ? 2 : 1, hasTouch: !!size.phone, reducedMotion: motion, locale: size.locale || 'en-US' });
  await ctx.addInitScript((s) => { try { localStorage.setItem('noevia.v2.theme', JSON.stringify(s)); } catch { /* none */ } Document.prototype.hasFocus = () => true; }, scheme);
  if (size.locale) await ctx.route('**/api/auth/session', async (r) => { const res = await r.fetch(); const b = await res.json(); if (b.user) b.user.locale = size.locale; await r.fulfill({ response: res, json: b }); });
  const page = await ctx.newPage();
  page.on('pageerror', (e) => check(false, `${size.name}/${scheme}: page error ${String(e).slice(0, 160)}`));
  await passkey(ctx, page, base);
  await door(base, { history: TALK, ...set });
  await page.goto(`${base}/`);
  await page.locator('[data-novie-tab="open"]').waitFor({ timeout: 20000 });
  return { page, ctx, base, done: async () => { await ctx.close().catch(() => {}); child.kill(); } };
}
const word = '.nt-box [data-control="model"] button', slider = '[data-step-slider]', menu = '[data-model-picker]', row = '[data-effort-column] .model-picker-options-row', words = (t) => t.replace(/\s+/g, ' ').trim();
const said = (page) => page.evaluate(async () => { const r = await fetch('/api/novie-tab/choices'); return (await r.json()).thinking.now; });

async function walk(browser, size, scheme) {
  const at = `${size.name}/${scheme}`, de = !!size.locale;
  const { page, base, done } = await open(browser, size, scheme);
  const shot = (name) => page.screenshot({ path: path.join(OUT, `${size.name}-${scheme}-t${name}.png`) });
  const fits = async (what) => {
    const l = await page.evaluate(() => {
      const row = [...document.querySelectorAll('.nt-box .comp-row > *')].filter((e) => e.getClientRects().length && e.tagName !== 'INPUT').map((e) => e.getBoundingClientRect());
      const box = document.querySelector('.nt-box .composer').getBoundingClientRect();
      return { over: document.documentElement.scrollWidth - innerWidth, rows: new Set(row.map((r) => Math.round((r.top + r.bottom) / 2))).size, out: row.some((r) => r.left < box.left || r.right > box.right + 0.5),
        level: (() => { const e = document.querySelector('.nt-box [data-control="model"] .text-fg-subtle'); return e.scrollWidth <= e.clientWidth + 1; })(),
        small: [...document.querySelectorAll('.nt-box .comp-row button, [data-open] [role="slider"]')].filter((e) => e.getClientRects().length).map((e) => Math.round(e.getBoundingClientRect().height)).filter((h) => h < 44) };
    });
    check(l.over <= 0 && l.rows === 1 && !l.out && l.level, `${at}: ${what}: one row, the level is whole`, l);
    if (size.phone) check(!l.small.length, `${at}: ${what}: big enough for a thumb`, l.small);
  };
  try {
    await page.locator(word).waitFor({ timeout: 8000 });
    check(words(await page.locator(word).innerText()) === `Made-up 35B ${de ? 'Niedrig' : 'Low'}`, `${at}: what is set stands in the box`, await page.locator(word).innerText());
    await fits('closed'); await shot('1-closed');
    // While she works, two more buttons with words come into this row (Queue and Steer).
    for (const [what, words] of [['two words', de ? ['Einreihen', 'Lenken'] : ['Queue', 'Steer']], ['a long one', de ? ['Einreihen', 'Stoppen und neu beginnen'] : ['Queue', 'Stop and start again']]]) {
      const l = await page.evaluate((names) => {
        const acts = document.querySelector('.nt-row-end');
        const added = names.map((n) => { const b = document.createElement('button'); b.type = 'button'; b.textContent = n; b.style.cssText = 'min-height:44px;padding:0 10px;font-size:14px;white-space:nowrap'; acts.prepend(b); return b; });
        const box = document.querySelector('.nt-box .composer').getBoundingClientRect(), all = [...document.querySelectorAll('.nt-box .comp-row button, .nt-box [data-control="model"] .text-fg-subtle')].filter((e) => e.getClientRects().length), at = all.map((e) => e.getBoundingClientRect());
        const res = { out: at.some((r) => r.left < box.left || r.right > box.right + 0.5), lines: new Set(at.map((r) => Math.round((r.top + r.bottom) / 2 / 8))).size, over: document.documentElement.scrollWidth - innerWidth, level: (document.querySelector('.nt-box [data-control="model"] .text-fg-subtle').getClientRects()[0]?.width ?? 0) > 10,
          meet: at.some((a, i) => at.some((b, k) => k > i && !all[i].contains(all[k]) && !all[k].contains(all[i]) && Math.min(a.right, b.right) - Math.max(a.left, b.left) > 1 && Math.min(a.bottom, b.bottom) - Math.max(a.top, b.top) > 1)) };
        window.qaAdded = added; return res;
      }, words);
      check(!l.out && !l.meet && l.over <= 0 && l.level && l.lines <= (what === 'two words' && size.width >= 390 ? 1 : 3), `${at}: room for ${what} beside it`, l);
      await shot(what === 'two words' ? '6-two-more' : '7-long-more');
      await page.evaluate(() => { for (const b of window.qaAdded) b.remove(); });
    }
    const box = page.locator('[data-novie-box]');
    await box.fill('And the basil?'); await box.focus();
    await page.locator(word).click(); await page.locator(slider).waitFor(); await page.waitForTimeout(700);
    check(await page.locator(`${menu}[data-model-picker="${size.phone ? 'mobile' : 'desktop'}"] ${slider}`).count() === 1 && await page.locator(`.nt-box ${slider}`).count() === 0, `${at}: the usual model menu opens, ${size.phone ? 'as a sheet' : 'as a menu'}`);
    check(await page.locator(`${menu} :is([data-provider-rail], input, [data-star-toggle])`).count() === 0 && words(await page.locator('[data-offered-model]').innerText()) === 'Made-up 35B', `${at}: her one model, no rail and nothing to search`);
    check(await page.evaluate(() => { const m = document.querySelector('[data-model-picker]').getBoundingClientRect(), n = document.querySelector('.nt-think-note'), r = n.getBoundingClientRect(); return m.left >= 0 && m.right <= innerWidth && m.bottom <= innerHeight + 1 && r.bottom <= m.bottom && n.scrollWidth <= n.clientWidth + 1; }), `${at}: all of it is in sight`);
    if (size.phone) check((await page.locator(slider).boundingBox()).height >= 44, `${at}: the slider is big enough for a thumb`);
    await shot('2-open');
    const r = await page.locator(slider).boundingBox(), y = r.y + r.height / 2, x = (p) => r.x + 24 + p * (r.width - 48);
    await page.mouse.move(x(0.5), y); await page.mouse.down(); await page.mouse.move(x(0.7), y, { steps: 4 }); await page.mouse.move(x(0.86), y, { steps: 4 });
    check(await said(page) === 'low', `${at}: nothing is chosen while it slides`);
    check(new RegExp(de ? 'Hoch' : 'High').test(await page.locator(row).innerText()), `${at}: the line says where it would rest`);
    await page.mouse.up(); await page.waitForTimeout(400);
    check(await said(page) === 'high' && new RegExp(de ? 'Hoch' : 'High').test(await page.locator(word).innerText()), `${at}: let go, it rests on the nearest step, and that is set`);
    const knob = await page.locator('.step-knob').boundingBox();
    check(Math.abs(knob.x + knob.width / 2 - x(1)) <= 1.5, `${at}: the knob stands on the last dot`, knob.x + knob.width / 2 - x(1));
    await shot('3-high');
    await page.mouse.click(x(0), y); await page.waitForTimeout(350);
    check(await said(page) === 'off', `${at}: a press on a dot goes there`);
    await shot('4-off');
    await page.locator(slider).focus(); await page.keyboard.press('ArrowRight'); await page.keyboard.press('ArrowRight'); await page.waitForTimeout(800);
    check(await said(page) === 'high', `${at}: arrow keys`);
    await page.keyboard.press('Home'); await page.waitForTimeout(800);
    check(await said(page) === 'off' && await page.locator(slider).getAttribute('aria-valuetext') === (de ? 'Aus' : 'Off'), `${at}: Home, and a screen reader hears the level by name`);
    await door(base, { levels: ['off', 'low'] });
    await page.mouse.click(x(1), y); await page.locator('.nt-think-note[data-refused]').waitFor({ timeout: 5000 }); await page.waitForTimeout(300);
    check(new RegExp(de ? 'Aus' : 'Off').test(await page.locator(word).innerText()) && Math.abs((await page.locator('.step-knob').boundingBox()).x + 20 - x(0)) <= 1.5 && await page.locator('.step-dot').count() === 2, `${at}: no longer offered: said so, the knob is back at what is set, and that dot is gone`);
    await shot('5-refused');
    await page.keyboard.press('Escape'); await page.waitForTimeout(700);
    check(await page.locator(slider).count() === 0 && await box.inputValue() === 'And the basil?', `${at}: Escape closes it, and what he wrote is still there`);
    await page.locator(word).click(); await page.locator(slider).waitFor(); await page.waitForTimeout(600); await page.mouse.click(size.width - 8, 90); await page.waitForTimeout(700);
    check(await page.locator(slider).count() === 0, `${at}: a press outside closes it`);
    await door(base, { older: 'choices' }); await page.reload(); await page.locator('[data-novie-tab="open"]').waitFor({ timeout: 20000 }); await page.waitForTimeout(600);
    check(await page.locator(`${word}, ${slider}`).count() === 0, `${at}: a door that says nothing of it: the box is as it was`);
  } catch (e) { check(false, `${at}: ${String(e).split('\n')[0]}`); await shot('broken').catch(() => {}); } finally { await done(); }
}

/** Open, slide, snap, close: on her page, and in the ordinary Chat's menu, where only the thinking setting is another one. The dot is the finger; only this script draws it. */
async function film(browser, name) {
  const size = { name: 'film', width: 393, height: 852, phone: true };
  const { page, ctx, base, done } = await open(browser, size, 'dark', {}, 'no-preference');
  const dir = path.join(OUT, `film-${name}`); fs.rmSync(dir, { recursive: true, force: true }); fs.mkdirSync(dir, { recursive: true });
  const button = name === 'chat' ? 'button[aria-label^="Model "]' : word;
  try {
    if (name === 'chat') {
      await page.route('**/api/features*', async (r) => { const res = await r.fetch(); const b = await res.json(); b.flags = { ...b.flags, perChatModel: true }; await r.fulfill({ response: res, json: b }); });
      await page.goto(`${base}/ui-v2.html#/chat`); await page.reload(); }
    await page.locator(button).first().waitFor({ timeout: 15000 }); await page.waitForTimeout(500);
    if (name !== 'chat') await page.locator('[data-novie-box]').fill('And the basil?');
    await page.evaluate(() => { const f = document.createElement('i'); f.id = 'finger'; f.style.cssText = 'position:fixed;left:-22px;top:-22px;width:44px;height:44px;border-radius:50%;background:#fff;opacity:0;pointer-events:none;z-index:99999;transition:opacity .15s'; document.documentElement.append(f);
      addEventListener('pointermove', (e) => { f.style.transform = `translate(${e.clientX}px,${e.clientY}px)`; }, true); addEventListener('pointerdown', () => { f.style.opacity = '.35'; }, true); addEventListener('pointerup', () => { f.style.opacity = '0'; }, true); });
    const cdp = await ctx.newCDPSession(page), frames = [];
    cdp.on('Page.screencastFrame', ({ data, metadata, sessionId }) => { frames.push({ at: metadata.timestamp, data }); void cdp.send('Page.screencastFrameAck', { sessionId }).catch(() => {}); });
    await cdp.send('Page.startScreencast', { format: 'jpeg', quality: 92, everyNthFrame: 1 });
    const rest = (ms) => page.waitForTimeout(ms);
    const w = await page.locator(button).first().boundingBox();
    await rest(500); await page.mouse.move(w.x + w.width / 2, w.y + w.height / 2); await page.mouse.down(); await rest(110); await page.mouse.up();
    await page.locator(slider).waitFor({ timeout: 5000 }); await rest(1100);
    const r = await page.locator(slider).boundingBox(), y = r.y + r.height / 2, x = (p) => r.x + 24 + p * (r.width - 48);
    const slide = async (from, to, ms) => { const n = Math.round(ms / 16); for (let i = 1; i <= n; i += 1) { const k = i / n, e = k * k * (3 - 2 * k); await page.mouse.move(x(from + (to - from) * e), y); await rest(12); } };
    await page.mouse.move(x(0.5), y); await page.mouse.down(); await rest(140); await slide(0.5, 0.84, 700); await rest(60); await page.mouse.up(); await rest(750);
    await page.screenshot({ path: path.join(OUT, `still-${name}.png`) });
    await page.mouse.move(x(1), y); await page.mouse.down(); await rest(80); await slide(1, 0.12, 800); await page.mouse.up(); await rest(700);
    await page.mouse.move(190, 60); await page.mouse.down(); await rest(80); await page.mouse.up(); await rest(1000);
    check(await page.locator(slider).count() === 0, `film ${name}: closed at the end`);
    await cdp.send('Page.stopScreencast');
    const list = [];
    frames.forEach((f, i) => { const file = `${String(i).padStart(4, '0')}.jpg`; fs.writeFileSync(path.join(dir, file), Buffer.from(f.data, 'base64')); list.push(`file '${file}'`, `duration ${Math.max(0.001, (frames[i + 1]?.at ?? f.at + 0.6) - f.at).toFixed(4)}`); });
    list.push(`file '${String(frames.length - 1).padStart(4, '0')}.jpg'`);
    fs.writeFileSync(path.join(dir, 'frames.txt'), `${list.join('\n')}\n`);
    check(frames.length > 60, `film ${name}: ${frames.length} pictures in ${(frames.at(-1).at - frames[0].at).toFixed(1)} s`);
  } catch (e) { check(false, `film ${name}: ${String(e).split('\n')[0]}`); await page.screenshot({ path: path.join(OUT, `broken-${name}.png`) }).catch(() => {}); } finally { await done(); }
}

(async () => {
  fs.mkdirSync(OUT, { recursive: true });
  const browser = await chromium.launch({ executablePath: process.env.QA_CHROME_PATH || undefined });
  try {
    if (process.env.QA_FILM === '1') for (const name of ['novie', 'chat']) await film(browser, name);
    else await Promise.all(SIZES.map(async (size) => { for (const scheme of size.schemes) await walk(browser, size, scheme); }));
  } finally { await browser.close(); }
  console.log(`${passed} passed, ${failed} failed`);
  process.exit(failed ? 1 : 0);
})();
