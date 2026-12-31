#!/usr/bin/env node
'use strict';
// A new talk with Novie and the way back to older ones: browser check on the stub server's made-up door. A phone of 320 px in German and one of 393 px, a computer. What he wrote
// stays with its talk, he comes back to the line where he was, an answer in another talk shows as new there, and nothing of his Diary is in the list.
const fs = require('node:fs');
const path = require('node:path');
const { spawn } = require('node:child_process');
const { takePort } = require('./ports.cjs');

const DIST = path.resolve(process.env.QA_DIST || path.join(__dirname, '..', 'dist'));
const OUT = path.resolve(process.env.QA_SHOTS || path.join(__dirname, '..', 'qa-out', 'v2-novie-talks'));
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
const ago = (m) => `${new Date(Date.now() - m * 60000).toISOString().slice(0, 19)}Z`, DAY = 1440, NOW = new Date();
/** Minutes since noon of yesterday: also a run around midnight has a talk from yesterday. */
const NOON = Math.round((NOW - new Date(NOW.getFullYear(), NOW.getMonth(), NOW.getDate() - 1, 12)) / 60000);
const talk = (id, from, ...texts) => texts.map((text, i) => ({ message: `m_${id}_${i}`, at: ago(from - i / 10), who: i % 2 ? 'novie' : 'him', text, cut: false, pictures: 0 }));
const LONG = talk('now', 90, ...Array.from({ length: 24 }, (_, i) => (i % 2 ? `Answer ${i}. ${'The ferns like the corner by the wall, and the drip from the gutter does the rest. '.repeat(3)}` : `Question ${i} about the balcony`)));
const TALKS = [
  { chat: 't_garden', began: ago(NOON + 10), history: talk('garden', NOON, 'What’s my lemon tree called?', 'Bertha, of course.') },
  { chat: 't_trip', began: ago(5 * DAY), history: talk('trip', 5 * DAY - 9, 'Could you help me to put together a very small list for a long weekend by the sea with only one bag?', 'Gladly. One bag, two pairs of shoes.') },
  { chat: 't_diary', began: ago(20), diary: true, history: talk('diary', 10, 'DIARYWORD of mine', 'DIARYWORD of hers') },
];

async function walk(browser, size, scheme) {
  const at = `${size.name}/${scheme}`, de = !!size.locale, { child, base } = await stub();
  const ctx = await browser.newContext({ viewport: { width: size.width, height: size.height }, colorScheme: scheme, isMobile: !!size.phone, deviceScaleFactor: size.phone ? 2 : 1, hasTouch: !!size.phone, reducedMotion: 'reduce', locale: size.locale || 'en-US' });
  const page = await ctx.newPage(), shot = (name) => page.screenshot({ path: path.join(OUT, `${size.name}-${scheme}-${name}.png`) });
  const box = page.locator('[data-novie-box]'), sheet = page.locator('[data-novie-talks]'), list = size.phone ? sheet : page.locator('[data-novie-talks-rail]');
  /** On a phone the list is behind its button. */
  const show = async () => { if (!size.phone || await sheet.count()) return; await page.locator('[data-novie-talks-open]').click(); await sheet.waitFor(); await page.waitForTimeout(400); };
  const hide = async () => { if (!size.phone || !(await sheet.count())) return; await page.keyboard.press('Escape'); await sheet.waitFor({ state: 'detached', timeout: 5000 }); };
  const row = (chat) => list.locator(`[data-novie-talk="${chat}"]`);
  const opened = async (words) => { await page.waitForFunction((w) => document.querySelector('.nt-col')?.innerText.includes(w), words, { timeout: 8000 }); if (size.phone) await sheet.waitFor({ state: 'detached', timeout: 5000 }); await page.waitForTimeout(150); };
  const rows = () => list.locator('[data-novie-talk]').evaluateAll((els) => els.map((e) => e.dataset.novieTalk));
  /** The line at the top of the view, and where. */
  const place = () => page.evaluate(() => { const el = document.querySelector('.nt-scroll'), top = el.getBoundingClientRect().top, n = [...el.querySelectorAll('[data-line]')].find((x) => x.getBoundingClientRect().bottom > top); return { line: n?.dataset.line, at: Math.round((n?.getBoundingClientRect().top ?? 0) - top), below: Math.round(el.scrollHeight - el.scrollTop - el.clientHeight) }; });
  const fits = async (what) => {
    const l = await list.evaluate((el) => { const box = el.getBoundingClientRect(), all = [...el.querySelectorAll('button')].filter((b) => b.getClientRects().length), at = all.map((b) => b.getBoundingClientRect()); return { over: document.documentElement.scrollWidth - innerWidth, out: at.some((r) => r.left < box.left - 0.5 || r.right > box.right + 0.5), low: Math.min(...at.map((r) => Math.round(r.height))), words: [...el.querySelectorAll('.nt-talk-day, .nt-talks-keeps, .nt-talks-why, [data-novie-talk-begin]')].some((e) => e.scrollWidth > e.clientWidth + 1) }; });
    check(l.over <= 0 && !l.out && !l.words && (!size.phone || l.low >= 44), `${at}: ${what}: it fits, big enough, no word is cut`, l);
  };
  try {
    await ctx.request.post(`${base}/api/auth/login/password`, { data: { username: 'qa-v2', password: 'qa-v2-password' } });
    await ctx.addInitScript((s) => { try { localStorage.setItem('noevia.v2.theme', JSON.stringify(s)); } catch { /* none */ } Document.prototype.hasFocus = () => true; }, scheme);
    if (size.locale) await ctx.request.put(`${base}/api/account/preferences`, { data: { locale: size.locale } });
    page.on('pageerror', (e) => check(false, `${at}: page error ${String(e).slice(0, 160)}`));
    await passkey(ctx, page, base);
    await door(base, { chat: 't_now', history: LONG, talks: TALKS });
    await page.goto(`${base}/#/agents`);
    await page.locator('[data-novie-tab="open"]').waitFor({ timeout: 20000 });
    await page.locator(size.phone ? '[data-novie-talks-open]' : '[data-novie-talks-rail]').waitFor({ timeout: 8000 });
    if (size.phone) {
      const head = await page.evaluate(() => { const b = document.querySelector('[data-novie-talks-open]').getBoundingClientRect(), n = document.querySelector('.nt-bar b').getBoundingClientRect(); return { w: b.width, h: b.height, right: innerWidth - b.right, middle: Math.abs((n.left + n.right) / 2 - innerWidth / 2) }; });
      check(head.w >= 44 && head.h >= 44 && head.right >= 0 && head.middle <= 2, `${at}: one button in her head, and her name stays in the middle`, head);
      await shot('1-page');
    }
    await show();
    await page.waitForFunction(() => /Bertha|lemon/.test(document.querySelector('[data-novie-talk="t_garden"] .nt-talk-name')?.textContent ?? '') && /weekend/.test(document.querySelector('[data-novie-talk="t_trip"] .nt-talk-name')?.textContent ?? ''), undefined, { timeout: 8000 }).catch(() => {});
    check(JSON.stringify(await rows()) === '["t_garden","t_trip"]' && /lemon tree/.test(await row('t_garden').innerText()), `${at}: the other talks, the newest first, called by his first words`, await rows());
    check(!(await page.content()).includes('DIARYWORD') && await row('t_diary').count() === 0, `${at}: nothing of his Diary`);
    check(new RegExp(de ? 'Gestern' : 'Yesterday').test(await row('t_garden').innerText()), `${at}: with its day`, await row('t_garden').innerText());
    if (size.phone) check(new RegExp(de ? 'behält ihr Gedächtnis\\. Nur das Gespräch fängt neu an' : 'keeps her memory\\. Only the talk starts fresh').test(await sheet.innerText()), `${at}: said before the press: she keeps her memory`);
    await fits('the list'); await shot('2-list');
    await hide();

    // His place, and what he has typed.
    await page.locator('.nt-scroll').evaluate((el) => { el.scrollTop = el.scrollHeight * 0.4; }); await page.waitForTimeout(250);
    const was = await place();
    await box.fill('half a thought about the ferns'); await page.waitForTimeout(150);
    await show(); await row('t_garden').click(); await opened('Bertha, of course.');
    check(await box.inputValue() === '' && !(await page.locator('.nt-col').innerText()).includes('Question 0'), `${at}: the older talk is open, with an empty box`);
    await box.fill('one for Bertha');
    await show();
    check(await row('t_now').locator('[data-novie-talk-draft]').count() === 1, `${at}: the list says where something stands that he hasn't sent`);
    await fits('with a draft'); await shot('3-draft');
    await row('t_now').click(); await opened('Question 0');
    const now = await place();
    check(now.line === was.line && Math.abs(now.at - was.at) <= 2 && was.below > 100, `${at}: back on the same line, as far from the top`, { was, now });
    check(await box.inputValue() === 'half a thought about the ferns', `${at}: and what he had typed`);
    await page.reload(); await page.locator('[data-novie-tab="open"]').waitFor({ timeout: 20000 }); await box.waitFor();
    check(await box.inputValue() === 'half a thought about the ferns', `${at}: also after a reload`);
    await page.locator(size.phone ? '[data-novie-talks-open]' : '[data-novie-talks-rail]').waitFor();
    await show(); await row('t_garden').click(); await opened('Bertha, of course.');
    check(await box.inputValue() === 'one for Bertha', `${at}: in the other talk too`);

    // While she answers, and while she asks: nothing is stopped for another talk.
    await box.fill('#tillstop'); await page.keyboard.press('Enter');
    await page.locator('[data-novie-stop]:not([disabled])').waitFor({ timeout: 8000 });
    await box.fill('And the lime?'); await page.locator('[data-novie-send="later"]').click(); await page.locator('[data-novie-waits="there"]').waitFor({ timeout: 8000 });
    await show(); await list.locator('[data-novie-talk-begin]').click();
    await list.locator('[data-novie-talks-why="answers"]').waitFor({ timeout: 6000 });
    await fits('why not now'); await shot('4-busy');
    await hide();
    check(await page.locator('[data-novie-waits="there"]').count() === 1 && await page.locator('[data-novie-stop]').count() === 1, `${at}: she goes on, and his message still waits`);
    await page.locator('[data-novie-stop]').click();
    await page.waitForFunction(() => !document.querySelector('[data-novie-stop]') && !document.querySelector('[data-novie-waits="there"]'), undefined, { timeout: 15000 });

    if (size.phone) {
      // She asks something while the list lies over the page.
      await show();
      await page.evaluate((id) => fetch('/api/novie-tab/send', { method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify({ message_id: id, text: '#command' }) }).then((r) => r.text()).catch(() => {}) && undefined, require('node:crypto').randomUUID());
      await page.waitForTimeout(900); await page.evaluate(() => document.dispatchEvent(new Event('visibilitychange')));
      await sheet.locator('[data-novie-behind="question"]').waitFor({ timeout: 8000 });
      await shot('4b-she-asks'); await sheet.locator('[data-novie-behind]').click(); await sheet.waitFor({ state: 'detached', timeout: 5000 });
      check(await page.waitForFunction(() => document.activeElement?.matches('[data-novie-ask]'), undefined, { timeout: 4000 }).then(() => true, () => false), `${at}: her question behind the list: it says so, and one press leads there`);
      await page.waitForTimeout(700); await page.locator('[data-novie-deny]').click(); await page.waitForFunction(() => !document.querySelector('[data-novie-ask]') && !document.querySelector('[data-novie-stop]'), undefined, { timeout: 15000 });
    }
    // A new one.
    await show(); await list.locator('[data-novie-talk-begin]').click();
    await page.locator('[data-novie-fresh]').waitFor({ timeout: 8000 });
    if (size.phone) await sheet.waitFor({ state: 'detached', timeout: 5000 });
    check(new RegExp(de ? 'Novie behält ihr Gedächtnis' : 'Novie keeps her memory').test(await page.locator('.nt-col').innerText()) && !(await page.locator('.nt-col').innerText()).includes('Bertha'), `${at}: a new talk, and it says that she keeps her memory`);
    await shot('5-new');
    await show();
    check(JSON.stringify([...await rows()].sort()) === '["t_garden","t_now","t_trip"]', `${at}: nothing is gone`, await rows());
    check(await list.locator('[data-novie-talk-new]').count() === 0, `${at}: what he has seen is not new`);
    await hide();
    // Hers comes into another talk. Her door's times are whole seconds: not in the very second of the last line there.
    await page.waitForTimeout(1100);
    await door(base, { later: { chat: 't_garden', text: 'The bud opened after all.' } });
    if (size.phone) await show(); else { await page.reload(); await page.locator('[data-novie-tab="open"]').waitFor({ timeout: 20000 }); }
    await row('t_garden').locator('[data-novie-talk-new]').waitFor({ timeout: 8000 });
    check(await list.locator('[data-novie-talk-new]').count() === 1 && (await rows())[0] === 't_garden', `${at}: an answer in another talk is shown as new there, at the top`, await rows());
    await page.waitForFunction(() => /lemon/.test(document.querySelector('[data-novie-talk="t_garden"] .nt-talk-name')?.textContent ?? ''), undefined, { timeout: 6000 }).catch(() => {});
    await fits('with something new'); await shot('6-something-new');
    await hide();
    if (size.phone) { check(await page.locator('[data-novie-talks-open][data-new]').count() === 1, `${at}: with a dot on the button`); await shot('7-dot'); }
    await show(); await row('t_garden').click(); await opened('The bud opened after all.');
    check(await page.evaluate(() => { const r = [...document.querySelectorAll('[data-novie-said]')].at(-1).getBoundingClientRect(), v = document.querySelector('.nt-scroll').getBoundingClientRect(); return r.top < v.bottom && r.bottom > v.top; }), `${at}: he sees it there`);

    // Another device.
    await box.fill('not sent yet');
    await door(base, { goTo: 't_trip' });
    // He sends before the page has noticed: nothing goes into the talk he doesn't see.
    await box.press('Enter');
    await page.locator('[data-novie-talk-moved="moved"]').waitFor({ timeout: 8000 });
    const other = (await door(base)).history.map((m) => m.text);
    check(!other.includes('not sent yet'), `${at}: what he sends goes into the talk he saw, or nowhere`, other.slice(-2));
    check(new RegExp(de ? 'steht in dem davor' : 'stands in the one before').test(await page.locator('[data-novie-talk-moved]').innerText()), `${at}: and it says where his words are`, await page.locator('[data-novie-talk-moved]').innerText());
    check(await page.locator('[data-novie-talk-moved]').evaluate((e) => { const r = [...e.querySelectorAll('p, button')].map((x) => x.getBoundingClientRect()); return r.every((b) => b.left >= 0 && b.right <= innerWidth) && document.documentElement.scrollWidth <= innerWidth; }), `${at}: that line fits`);
    check(await box.inputValue() === '' && (await page.locator('.nt-col').innerText()).includes('One bag, two pairs'), `${at}: another device opened a talk: this page goes along and says so`);
    await shot('8-moved');

    await page.locator('[data-novie-talk-back]').click(); await opened('The bud opened after all.');
    check(await box.inputValue() === 'not sent yet', `${at}: one press leads back to them`);
    await door(base, { goTo: 't_trip' }); await box.press('Enter'); await page.locator('[data-novie-talk-moved="moved"]').waitFor({ timeout: 8000 });

    // The keyboard alone.
    if (!size.phone) {
      await page.locator('[data-novie-talk-begin]').focus(); await page.keyboard.press('Tab');
      check(await page.evaluate(() => !!document.activeElement?.dataset.novieTalk), `${at}: from the new talk one step further is the first of the others`);
      await page.keyboard.press('Enter'); await opened('The bud opened after all.');
      check(await box.inputValue() === 'not sent yet', `${at}: Enter opens it, and his words are there`);
    }
    for (const older of ['chats', 'days', true]) {
      await door(base, { older }); await page.reload(); await page.locator('[data-novie-tab="open"]').waitFor({ timeout: 20000 }); await box.waitFor(); await page.waitForTimeout(500);
      check(await page.locator('[data-novie-talks-open], [data-novie-talks-rail]').count() === 0, `${at}: an older door (${older}): nothing of it is there`);
    }
    const kept = await page.evaluate(() => JSON.stringify(localStorage) + JSON.stringify(sessionStorage));
    check(!/lemon|Bertha|weekend|bud opened/.test(kept), `${at}: no title and none of her words is written down in the browser`);
  } catch (e) { check(false, `${at}: ${String(e).split('\n').slice(0, 2).join(' ')}`); await shot('broken').catch(() => {}); } finally { await ctx.close().catch(() => {}); child.kill(); }
}

/** His browser's text size at 200 %: every letter is twice as large, nothing runs off or lies on something else, and each talk can be reached and opened. */
async function large(browser, size) {
  // A computer comes with #4948: until then the frame of the whole app doesn't stand at 200 % there.
  const at = `${size.name}/200 %`, { child, base } = await stub();
  const ctx = await browser.newContext({ viewport: { width: size.width, height: size.height }, colorScheme: 'dark', isMobile: !!size.phone, deviceScaleFactor: size.phone ? 2 : 1, hasTouch: !!size.phone, reducedMotion: 'reduce', locale: size.locale || 'en-US' });
  const page = await ctx.newPage(), shot = (name) => page.screenshot({ path: path.join(OUT, `${size.name}-200-${name}.png`) }), at200 = size.phone ? '[data-novie-talks]' : '[data-novie-talks-rail]';
  try {
    await ctx.request.post(`${base}/api/auth/login/password`, { data: { username: 'qa-v2', password: 'qa-v2-password' } });
    await ctx.addInitScript(() => { try { localStorage.setItem('noevia.v2.theme', '"dark"'); } catch { /* none */ } Document.prototype.hasFocus = () => true; });
    if (size.locale) await ctx.request.put(`${base}/api/account/preferences`, { data: { locale: size.locale } });
    await passkey(ctx, page, base);
    await door(base, { chat: 't_now', history: LONG, talks: TALKS });
    await page.goto(`${base}/#/agents`); await page.locator('[data-novie-tab="open"]').waitFor({ timeout: 20000 }); await page.waitForTimeout(500); await shot('1-page');
    const show = async () => { if (size.phone) { await page.locator('[data-novie-talks-open]').click(); } await page.locator(at200).waitFor({ timeout: 8000 }); await page.waitForTimeout(500); };
    await show(); await shot('2-list');
    const seen = await page.evaluate((s) => {
      const list = document.querySelector(s), els = [...list.querySelectorAll('button, .nt-talks-keeps, .nt-talks-label')].filter((e) => e.getClientRects().length), r = els.map((e) => e.getBoundingClientRect());
      return { letters: ['.nt-talk-name', '.nt-talk-day', '.nt-talks-label'].map((q) => parseFloat(getComputedStyle(list.querySelector(q)).fontSize)), over: document.documentElement.scrollWidth - innerWidth, out: r.some((b) => b.left < -0.5 || b.right > innerWidth + 0.5),
        meet: r.some((a, i) => r.some((b, k) => k > i && Math.min(a.right, b.right) - Math.max(a.left, b.left) > 1 && Math.min(a.bottom, b.bottom) - Math.max(a.top, b.top) > 1)), cut: [...list.querySelectorAll('.nt-talk-day, .nt-talks-keeps, .nt-talks-begin, .nt-talks-label')].filter((e) => e.scrollWidth > e.clientWidth + 1).map((e) => e.className) };
    }, at200);
    check(JSON.stringify(seen.letters) === JSON.stringify([size.phone ? 30 : 28, 26, 26]) && seen.over <= 0 && !seen.out && !seen.meet && !seen.cut.length, `${at}: the letters are twice as large, and nothing is cut or lies on something else`, seen);
    const last = page.locator(`${at200} [data-novie-talk]`).last();
    await last.scrollIntoViewIfNeeded(); await page.waitForTimeout(200); await shot('3-last');
    check(await last.evaluate((e) => { const r = e.getBoundingClientRect(); return r.bottom <= innerHeight + 1 && r.top >= 0 && e.contains(document.elementFromPoint((r.left + r.right) / 2, (r.top + r.bottom) / 2)); }), `${at}: the last talk can be brought whole into view`);
    await last.click(); await page.waitForFunction(() => document.querySelector('.nt-col')?.innerText.includes('One bag, two pairs'), undefined, { timeout: 8000 });
    await page.locator('[data-novie-box]').fill('not sent yet'); await door(base, { goTo: 't_garden' }); await page.evaluate(() => document.dispatchEvent(new Event('visibilitychange')));
    await page.locator('[data-novie-talk-moved="moved"]').waitFor({ timeout: 8000 }); await page.waitForTimeout(200); await shot('4-moved');
    check(await page.evaluate(() => { const r = [...document.querySelectorAll('[data-novie-talk-moved] p, [data-novie-talk-moved] button, .nt-box .composer button, .nt-box .composer textarea')].filter((e) => e.getClientRects().length).map((e) => e.getBoundingClientRect()); return r.every((b) => b.left >= -0.5 && b.right <= innerWidth + 0.5 && b.bottom <= innerHeight + 0.5) && !r.some((a, i) => r.some((b, k) => k > i && Math.min(a.right, b.right) - Math.max(a.left, b.left) > 1 && Math.min(a.bottom, b.bottom) - Math.max(a.top, b.top) > 1)); }), `${at}: the line about another device and her box stand clear of each other`);
  } catch (e) { check(false, `${at}: ${String(e).split('\n').slice(0, 2).join(' ')}`); await shot('broken').catch(() => {}); } finally { await ctx.close().catch(() => {}); child.kill(); }
}

/** A page the password has opened may do less (docs/novie-tab.md, "What needs a passkey"), but his talks and how much she thinks are not among that. */
async function byPassword(browser) {
  const at = 'with the password', { child, base } = await stub(), WORD = 'made-up words that are long';
  const ctx = await browser.newContext({ viewport: { width: 1440, height: 900 }, colorScheme: 'dark', reducedMotion: 'reduce', locale: 'en-US' }), page = await ctx.newPage(), rail = page.locator('[data-novie-talks-rail]');
  try {
    await ctx.request.post(`${base}/api/auth/login/password`, { data: { username: 'qa-v2', password: 'qa-v2-password' } });
    await ctx.addInitScript(() => { delete window.PublicKeyCredential; try { Object.defineProperty(navigator, 'credentials', { value: undefined }); } catch { /* as it is */ } Document.prototype.hasFocus = () => true; });
    await door(base, { password: WORD, chat: 't_now', history: LONG, talks: TALKS });
    await page.goto(`${base}/#/agents`); await page.locator('[data-novie-word="open"]').waitFor({ timeout: 20000 });
    check(await rail.count() === 0, `${at}: before it is open nothing of his talks is there`);
    await page.locator('[data-novie-word="open"]').fill(WORD); await page.locator('[data-novie-password-open]').click();
    await page.locator('[data-novie-tab="open"]').waitFor({ timeout: 10000 }); await rail.waitFor({ timeout: 8000 });
    await rail.locator('[data-novie-talk="t_garden"]').click(); await page.waitForFunction(() => document.querySelector('.nt-col')?.innerText.includes('Bertha, of course.'), undefined, { timeout: 8000 });
    check(true, `${at}: an older talk opens`);
    await page.locator('[data-novie-level] button').click(); await page.locator('[data-step-slider]').focus(); await page.keyboard.press('End');
    check(await page.waitForFunction(() => document.querySelector('.nt-box [data-novie-level] button')?.textContent === 'High', undefined, { timeout: 6000 }).then(() => true, () => false) && await page.locator('[data-novie-level-why]').count() === 0, `${at}: another level is set`);
    await page.keyboard.press('Escape');
    await rail.locator('[data-novie-talk-begin]').click(); await page.locator('[data-novie-fresh]').waitFor({ timeout: 8000 });
    check(await rail.locator('[data-novie-talks-why]').count() === 0, `${at}: a new talk begins`);
    await page.locator('[data-novie-box]').fill('Hello'); await page.keyboard.press('Enter');
    await page.waitForFunction(() => document.querySelectorAll('[data-novie-said]').length > 0, undefined, { timeout: 10000 });
    const { heard } = await door(base);
    check(['open_chat', 'choose', 'new_chat', 'send'].every((what) => heard.some((h) => h.do === what)) && !(await page.content()).includes('DIARYWORD'), `${at}: her door did all of it, and nothing of his Diary is there`);
  } catch (e) { check(false, `${at}: ${String(e).split('\n').slice(0, 2).join(' ')}`); await page.screenshot({ path: path.join(OUT, 'password-broken.png') }).catch(() => {}); } finally { await ctx.close().catch(() => {}); child.kill(); }
}

(async () => {
  fs.mkdirSync(OUT, { recursive: true });
  const executablePath = process.env.QA_CHROME_PATH || undefined, browser = await chromium.launch({ executablePath }), big = await chromium.launch({ executablePath, args: ['--blink-settings=defaultFontSize=32'] });
  try { await Promise.all([...SIZES.flatMap((size) => size.schemes.map((scheme) => walk(browser, size, scheme))), byPassword(browser), ...SIZES.filter((size) => size.phone).map((size) => large(big, size))]); } finally { await browser.close(); await big.close(); }
  console.log(`${passed} passed, ${failed} failed`);
  process.exit(failed ? 1 : 0);
})();
