#!/usr/bin/env node
// The one navigation (shell/OneNav.tsx), browser check and pictures on the stub server, with Novie's made-up door, her made-up screen and Code:
// the bar with the round Code button, Settings at the header's end, the menu, Code with its one way back, locked, the wide screen, and somebody without Novie.
// Measured on every page: nothing cut or wider than the window, everything big enough for a thumb, the header's end always at the same place, nothing under the bar.
'use strict';
const fs = require('node:fs');
const path = require('node:path');
const { spawn } = require('node:child_process');
const { takePort } = require('./ports.cjs');

const DIST = path.resolve(process.env.QA_DIST || path.join(__dirname, '..', 'dist'));
const OUT = path.resolve(process.env.QA_SHOTS || path.join(__dirname, '..', '..', 'reports', 'one-nav'));
const { chromium } = require(process.env.PLAYWRIGHT_MODULE || 'playwright-core');
const SIZES = [
  { name: '393', width: 393, height: 852, phone: true }, { name: '393-light', width: 393, height: 852, phone: true, scheme: 'light' }, { name: '320-de', width: 320, height: 640, phone: true, locale: 'de-DE' },
  { name: '320-de-200', width: 320, height: 640, phone: true, locale: 'de-DE', letters: 200 }, { name: '393-de-200', width: 393, height: 852, phone: true, locale: 'de-DE', letters: 200 },
  { name: 'side', width: 740, height: 340, phone: true }, { name: '820', width: 820, height: 1180 }, { name: '1280', width: 1280, height: 800 }, { name: '1280-light', width: 1280, height: 800, scheme: 'light' }, { name: '1440-de', width: 1440, height: 900, locale: 'de-DE' },
];
let failed = 0, passed = 0;
const check = (ok, what, seen) => { if (ok) passed += 1; else failed += 1; console.log(`${ok ? 'PASS' : 'FAIL'}: ${what}${ok || seen === undefined ? '' : ` ${JSON.stringify(seen)}`}`); return ok; };

async function stub(env) {
  const port = takePort();
  const child = spawn(process.execPath, [path.join(__dirname, 'v2-stub-server.cjs'), String(port)], { env: { ...process.env, QA_DIST: DIST, AGENTS_BACKEND: '1', QA_AGENT_STATES: '1', QA_CODE: '1', QA_TRY_NEW: '1', ...env }, stdio: 'ignore' });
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

async function open(browser, base, size, { focus = true, one = true } = {}) {
  await fetch(`${base}/api/auth/login/password`, { method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify({ username: 'qa-v2', password: 'qa-v2-password' }) });
  const ctx = await browser.newContext({ viewport: { width: size.width, height: size.height }, colorScheme: size.scheme || 'dark', isMobile: !!size.phone, deviceScaleFactor: size.phone ? 2 : 1, hasTouch: !!size.phone, reducedMotion: 'reduce', locale: size.locale || 'en-US' });
  const { user } = await (await ctx.request.get(`${base}/api/auth/session`)).json();
  await ctx.addInitScript(({ s, f, id, o, l }) => {
    try { localStorage.setItem('noevia.v2.theme', JSON.stringify(s)); if (o && !localStorage.getItem(`noevia.v2.tryNew.nav.${id}`)) localStorage.setItem(`noevia.v2.tryNew.nav.${id}`, 'true'); } catch { /* none */ }
    Document.prototype.hasFocus = () => f;
    if (l) document.addEventListener('DOMContentLoaded', () => { document.documentElement.style.fontSize = `${l}%`; });
  }, { s: size.scheme || 'dark', f: focus, id: user.id, o: one, l: size.letters });
  if (size.locale === 'de-DE') await ctx.route('**/api/auth/session', async (r) => { const res = await r.fetch(); const b = await res.json(); if (b.user) b.user.locale = 'de-DE'; await r.fulfill({ response: res, json: b }); });
  const page = await ctx.newPage();
  page.on('pageerror', (e) => check(false, `${size.name}: page error ${String(e).slice(0, 160)}`));
  return { ctx, page };
}

/** What anybody can see of the navigation as it stands. */
const look = (page) => page.evaluate(() => {
  const seen = (e) => e && e.getClientRects().length > 0 && getComputedStyle(e).visibility !== 'hidden';
  const box = (e) => { const r = e.getBoundingClientRect(); return { x: Math.round(r.x), y: Math.round(r.y), w: Math.round(r.width), h: Math.round(r.height), r: Math.round(innerWidth - r.right) }; };
  // While the phone's menu is out, the page beside it is only a picture.
  const parts = [...document.querySelectorAll('[data-one-bar] button, [data-one-settings], [data-one-back], [data-one-place], main [data-menu-button]')].filter((e) => seen(e) && !e.closest('[inert]'));
  const words = [...document.querySelectorAll('.one-word, .one-row > span:not(.sr-only)')].filter(seen);
  const bar = document.querySelector('[data-one-bar]'), end = [...document.querySelectorAll('main :is([data-one-settings], [data-one-back])')].filter((e) => seen(e) && !e.closest('[inert]'));
  // A heading is as wide as the page: what counts is where its words stand.
  const rect = (e) => { if (e.tagName !== 'H1') return e.getBoundingClientRect(); const w = document.createRange(); w.selectNodeContents(e); return w.getBoundingClientRect(); }, hit = (a, b) => { const x = rect(a), y = rect(b); return Math.min(x.right, y.right) - Math.max(x.left, y.left) > 1 && Math.min(x.bottom, y.bottom) - Math.max(x.top, y.top) > 1; };
  // Anything to press or to read as a heading that lies under the header's end.
  const under = end.flatMap((e) => [...document.querySelectorAll('main :is(button, a, h1, input, textarea)')].filter((x) => seen(x) && x !== e && !e.contains(x) && !x.contains(e) && hit(e, x)).map((x) => (x.getAttribute('aria-label') || x.textContent || x.tagName).trim().slice(0, 40)));
  return {
    over: document.documentElement.scrollWidth - innerWidth,
    cut: words.filter((e) => e.scrollWidth > e.clientWidth + 1 && getComputedStyle(e).position !== 'absolute').map((e) => e.textContent),
    overlap: [...document.querySelectorAll('[data-one-bar] button')].some((a, i, all) => i > 0 && rect(a).left < rect(all[i - 1]).right - 0.5),
    small: parts.filter((e) => { const r = rect(e); return r.width < 44 - 0.5 || r.height < 44 - 0.5; }).map((e) => ({ t: (e.getAttribute('aria-label') || e.textContent).slice(0, 20), ...box(e) })),
    out: parts.filter((e) => { const r = rect(e); return r.left < -0.5 || r.right > innerWidth + 0.5 || r.bottom > innerHeight + 0.5; }).map((e) => (e.getAttribute('aria-label') || e.textContent).slice(0, 20)),
    bar: bar && { ids: [...bar.querySelectorAll('[data-phone-tab]')].map((b) => b.dataset.phoneTab), lit: [...bar.querySelectorAll('[aria-current]')].map((b) => b.dataset.phoneTab), box: box(bar), text: [...bar.querySelectorAll('.one-word')].map((e) => e.textContent) },
    end: end.map(box), under,
    // No outlines: a border with a width and a colour, or a shadow that is a ring, on anything that is the navigation's.
    lines: [...document.querySelectorAll('[data-one-bar], [data-one-bar] button, .hb, .one-side, .one-side > *, [data-one-place], [data-one-places], [data-one-line], [data-phone-menu], .phone-page, main .top')].filter(seen).filter((e) => {
      const c = getComputedStyle(e), clear = (x) => x === 'transparent' || /,\s*0\)$|\/\s*0\)$/.test(x);
      return ['Top', 'Right', 'Bottom', 'Left'].some((s) => parseFloat(c[`border${s}Width`]) > 0 && c[`border${s}Style`] !== 'none' && !clear(c[`border${s}Color`])) || c.boxShadow.split(/,(?![^(]*\))/).some((x) => { const n = x.replace(/[\w-]+\([^)]*\)/g, '').match(/-?[\d.]+px/g) ?? []; return n.length === 4 && parseFloat(n[2]) === 0 && parseFloat(n[3]) > 0; });
    }).map((e) => `${e.tagName}.${String(e.className).slice(0, 40)}`),
    old: document.querySelectorAll('[data-slim-menu], .second-menu, nav.tabbar:not(.one-bar)').length,
  };
});

async function walk(browser, size) {
  const at = size.name, de = size.locale === 'de-DE';
  const { child, base } = await stub({ QA_NOVIE_TAB: '1', QA_NOVIE_SCREEN: 'live', QA_WORKSPACES: 'novies-place' });
  const shot = (page, name) => page.screenshot({ path: path.join(OUT, `${at}-${name}.png`) });
  let one = null, ends = [];
  const fits = async (page, what, touch = !!size.phone) => {
    await page.waitForTimeout(350);
    const l = await look(page);
    check(l.over <= 0 && l.cut.length === 0 && l.out.length === 0 && !l.overlap, `${at}: ${what}: nothing is cut, on top of another or wider than the window`, { over: l.over, cut: l.cut, out: l.out, overlap: l.overlap });
    check(l.lines.length === 0, `${at}: ${what}: no outlines`, l.lines);
    if (touch) check(l.small.length === 0, `${at}: ${what}: big enough for a thumb`, l.small);
    check(l.under.length === 0, `${at}: ${what}: nothing lies under the header's end`, l.under);
    if (l.bar) check(l.bar.box.h === (size.height <= 480 ? 48 : 56), `${at}: ${what}: the bar is as high as today's`, l.bar.box);
    check(l.old === 0, `${at}: ${what}: nothing of the old navigation`, l.old);
    if (l.end.length) ends.push({ what, ...l.end[0] });
    return l;
  };
  try {
    one = await open(browser, base, size, { focus: false });
    await passkey(one.ctx, one.page, base);
    await one.page.goto(`${base}/`);
    await one.page.locator('[data-novie-tab="locked"]').waitFor({ timeout: 20000 });
    let l = await fits(one.page, 'locked');
    check(await one.page.locator('[data-phone-tab="agent"] .one-badge, [data-phone-tab="tasks"] .one-badge, [data-one-place="agent"] .badge, [data-one-place="tasks"] .badge').count() === 0, `${at}: locked: no number of hers`);
    await shot(one.page, '1-locked');
    if (size.phone) {
      await one.page.locator('main [data-menu-button]').tap(); await one.page.locator('[role="dialog"][data-phone-menu]').waitFor({ timeout: 5000 });
      check(await one.page.locator('[data-phone-menu] [data-rail-list]').count() === 0 && await one.page.locator('[data-phone-menu] [data-one-place="diary"]').isVisible(), `${at}: locked: the menu opens, with the Diary and without a list`);
      await fits(one.page, 'the menu, locked'); await shot(one.page, '2-locked-menu');
      await one.page.locator('[data-one-place="diary"]').tap(); await one.page.waitForTimeout(500);
    } else await one.page.locator('[data-one-place="diary"]').click();
    check(await one.page.evaluate(() => location.hash) === '#/diary', `${at}: locked: the Diary opens`);
    await fits(one.page, 'the Diary'); await shot(one.page, '3-diary');
    await one.page.goto('about:blank'); await one.page.goto(`${base}/`); await one.page.waitForTimeout(900);
    check(await one.page.evaluate(() => location.hash) === '#/diary', `${at}: locked: it opens on the last page`, await one.page.evaluate(() => location.hash));
    await one.ctx.close();

    one = await open(browser, base, size);
    const { ctx, page } = one;
    await passkey(ctx, page, base);
    const ago = (h) => new Date(Date.now() - h * 3600000).toISOString();
    const talk = [[5, 'him', 'Did the seed shop answer?'], [5, 'novie', 'Not yet. They open again tomorrow at nine.'], [4, 'him', 'The seeds are ordered, finally.'], [4, 'novie', 'Good. Basil goes first, in March. Tomatoes a little later, on the window sill.']];
    await door(base, { history: talk.map(([h, who, text], i) => ({ message: `m_${i}`, at: ago(h), who, text, cut: false, pictures: 0 })) });
    await page.goto(`${base}/`);
    await page.locator('[data-novie-tab="open"] [data-novie-said]').first().waitFor({ timeout: 20000 });
    const press = async (id) => { const b = page.locator(size.phone ? `[data-one-bar] [data-phone-tab="${id}"]` : `[data-one-side] [data-one-place="${id}"]`).first(); if (size.phone) await b.tap(); else await b.click(); await page.waitForTimeout(700); };
    l = await fits(page, 'her talk');
    if (size.phone) {
      check(l.bar.ids.join() === 'agent,screen,code' && l.bar.lit.join() === 'agent', `${at}: her bar, and Code beside it`, l.bar);
      check(l.bar.text.join() === (de ? 'Novie,Bildschirm,Code' : 'Novie,Screen,Code'), `${at}: its words`, l.bar.text);
      const free = await page.evaluate(() => { const box = document.querySelector('[data-novie-box]')?.getBoundingClientRect(), bar = document.querySelector('[data-one-bar]').getBoundingClientRect(); return box && Math.round(bar.top - box.bottom); });
      check(free !== undefined && free >= 0, `${at}: her box stands above the bar`, free);
      const off = await page.evaluate(() => { const r = document.createRange(); r.selectNodeContents(document.querySelector('.nt-bar b')); const b = r.getBoundingClientRect(); const page = document.querySelector('.top[data-mobile]').getBoundingClientRect(); return b.x + b.width / 2 - page.x - page.width / 2; });
      check(Math.abs(off) <= 1, `${at}: her name is in the middle`, off);
    }
    await shot(page, '4-talk');
    // The narrowest bar there will be: with her tasks and what she made beside the others. Made up here for the measure only.
    if (size.phone) {
      await page.evaluate((d) => { const pill = document.querySelector('[data-one-bar]'), screen = pill.querySelector('[data-phone-tab="screen"]'); for (const w of d ? ['Aufgaben', 'Gemachtes'] : ['Tasks', 'Made']) { const b = screen.cloneNode(true); b.removeAttribute('data-phone-tab'); b.dataset.madeUp = ''; b.querySelector('.one-word').textContent = w; pill.insertBefore(b, screen); if (w === 'Aufgaben' || w === 'Tasks') b.insertAdjacentHTML('beforeend', '<span class="one-badge">3</span>'); } }, de);
      const four = await look(page), gaps = await page.evaluate(() => [...document.querySelectorAll('[data-one-bar] button')].map((b) => { const w = b.querySelector('.one-word'); const r = document.createRange(); r.selectNodeContents(w); return `${w.textContent} ${Math.round(b.getBoundingClientRect().width)}/${Math.round(r.getBoundingClientRect().width)}`; }));
      check(four.over <= 0 && four.out.length === 0 && !four.overlap && four.small.length === 0, `${at}: four places and Code beside them`, { over: four.over, out: four.out, overlap: four.overlap, small: four.small, gaps });
      const covered = await page.evaluate(() => [...document.querySelectorAll('.one-badge')].filter((b) => { const w = b.parentElement.querySelector('.one-word'), x = b.getBoundingClientRect(), y = w.getBoundingClientRect(); return getComputedStyle(w).position !== 'absolute' && Math.min(x.right, y.right) - Math.max(x.left, y.left) > 0.5 && Math.min(x.bottom, y.bottom) - Math.max(x.top, y.top) > 0.5; }).length);
      check(covered === 0, `${at}: a number covers no word`, covered);
      console.log(`SEEN ${at}: place/word in px: ${gaps.join(', ')}`);
      await shot(page, '5-four-places');
      // An element of React's own was never touched: the made-up ones go again.
      await page.evaluate(() => { for (const b of document.querySelectorAll('[data-made-up]')) b.remove(); });
      await page.locator('main [data-menu-button]').tap(); await page.locator('[role="dialog"][data-phone-menu]').waitFor({ timeout: 5000 });
      await fits(page, 'her menu'); await shot(page, '6-menu');
      await page.locator('[data-one-line] [data-one-place="classic"]').tap(); await page.waitForTimeout(700);
    } else await press('classic');
    check((await page.evaluate(() => location.hash)).startsWith('#/chat'), `${at}: the line at the foot leads to Chat`);
    l = await fits(page, 'Chat'); await shot(page, '7-chat');
    if (size.phone) {
      check(l.bar.lit.length === 0 && l.bar.ids.includes('agent'), `${at}: Chat: the bar stays, nothing in it is lit`, l.bar);
      await page.locator('main [data-menu-button]').tap(); await page.waitForTimeout(500);
      check(await page.locator('[data-phone-menu] [data-rail-list="chat"]').count() === 1, `${at}: Chat: its own list is in the menu`);
      await fits(page, 'Chat\'s menu'); await shot(page, '8-chat-menu');
      await page.keyboard.press('Escape'); await page.waitForTimeout(400);
    }
    await press('screen'); await page.locator('[data-novie-computer]').waitFor({ timeout: 8000 }); await page.waitForTimeout(900);
    await fits(page, 'her screen'); await shot(page, '9-screen');
    // Code: no bar, one way back, at the same place on the list and deep in a task.
    await press('code');
    l = await fits(page, 'Code'); await shot(page, '10-code');
    check(l.bar === null, `${at}: Code: no bar`);
    if (size.phone) check(await page.locator('main [data-one-back]').count() === 1, `${at}: Code: one way back`);
    const row = page.locator(size.phone ? 'main [data-task-id]' : '[data-one-side] [data-task-id]').first(); if (size.phone) await row.tap(); else await row.click();
    await page.waitForFunction(() => /^#\/code\/[^/]+\/[^/]+/.test(location.hash), null, { timeout: 8000 }); await page.waitForTimeout(700);
    l = await fits(page, 'a task in Code'); await shot(page, '11-code-task');
    check(l.bar === null, `${at}: a task in Code: no bar`);
    const back = size.phone ? page.locator('main [data-one-back]') : page.locator('.one-first [data-one-place="agent"]');
    if (size.phone) await back.tap(); else await back.click();
    await page.locator('[data-novie-tab="open"]').waitFor({ timeout: 8000 });
    check(await page.evaluate(() => location.hash) === '#/agents', `${at}: and one press is back with her`);
    const s = page.locator('main [data-one-settings]').first();
    if (size.phone) await s.tap(); else await s.click();
    await page.waitForTimeout(900); await fits(page, 'Settings'); await shot(page, '12-settings');
    await page.evaluate(() => { location.hash = '#/settings/appearance'; }); await page.locator('[data-try-new="nav"]').waitFor({ timeout: 8000 });
    await page.locator('[data-try-new="nav"]').scrollIntoViewIfNeeded(); await page.waitForTimeout(300); await shot(page, '13-switch');
    if (!size.letters) { await page.locator('[data-try-new="nav"] [role="switch"]').click(); await page.waitForTimeout(500); check((await look(page)).old > 0 && await page.locator('[data-nav="one"]').count() === 0, `${at}: one press and today's navigation is back`); await shot(page, '14-back'); }
    // The end of the header is where it was on every page (the pages of a phone; a wide page has it at the corner).
    const settled = ends.filter((e) => !/menu|Settings/.test(e.what)), right = new Set(settled.map((e) => e.r)), mid = new Set(settled.map((e) => Math.round(e.y + e.h / 2)));
    check(settled.length >= 5 && right.size <= 2 && Math.max(...mid) - Math.min(...mid) <= (size.phone ? 12 : 20), `${at}: the header's end stands at one place`, settled);
  } catch (e) { check(false, `${at}: ${String(e.message || e).slice(0, 300)}`); if (one) await shot(one.page, 'error').catch(() => {}); } finally { if (one) await one.ctx.close().catch(() => {}); child.kill(); }
}

/** Somebody without Novie: Chat and the Diary in the bar, Code only for whoever has it. */
async function without(browser, size, code) {
  const at = `${size.name}, without Novie${code ? ', with Code' : ''}`;
  const { child, base } = await stub({ QA_CODE: code ? '1' : '', AGENTS_BACKEND: '', QA_AGENT_STATES: '' });
  const { ctx, page } = await open(browser, base, size);
  try {
    await page.goto(`${base}/`); await page.locator(size.phone ? '[data-one-bar] button' : '[data-one-side] a').first().waitFor({ timeout: 20000 }); await page.waitForTimeout(900);
    const l = await look(page), want = code ? 'classic,diary,code' : 'classic,diary';
    const ids = size.phone ? l.bar.ids : await page.locator('.one-first [data-one-place]').evaluateAll((a) => a.map((x) => x.dataset.onePlace));
    check(ids.join() === want, `${at}: the places`, ids);
    check(l.over <= 0 && l.cut.length === 0 && l.out.length === 0, `${at}: nothing is cut`, l);
    check(!/Novie/.test(await page.evaluate(() => document.body.innerText)), `${at}: her name stands nowhere`);
    await page.screenshot({ path: path.join(OUT, `${size.name}-without${code ? '-code' : ''}.png`) });
  } catch (e) { check(false, `${at}: ${String(e.message || e).slice(0, 300)}`); } finally { await ctx.close(); child.kill(); }
}

(async () => {
  fs.mkdirSync(OUT, { recursive: true });
  const browser = await chromium.launch({ executablePath: process.env.QA_CHROME_PATH || undefined });
  const only = (process.env.QA_ONLY || '').split(',').filter(Boolean), sizes = SIZES.filter((s) => !only.length || only.includes(s.name));
  const jobs = [...sizes.map((s) => () => walk(browser, s)), ...sizes.filter((s) => ['393', '1280'].includes(s.name)).flatMap((s) => [true, false].map((c) => () => without(browser, s, c)))];
  const next = async () => { while (jobs.length) await jobs.shift()(); };
  await Promise.all([next(), next(), next()]);
  await browser.close();
  console.log(`${passed} passed, ${failed} failed`);
  process.exit(failed ? 1 : 0);
})();
