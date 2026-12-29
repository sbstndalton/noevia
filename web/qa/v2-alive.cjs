#!/usr/bin/env node
// Browser check, pictures and measurements of the living background (src/v2/dust), on the stub server. The app doesn't have it yet: qa/alive-dist.cjs adds it to a copy.
// - it stands in a band of sky above the words: the canvas is exactly that band, no word is in it, and every page's picture stands on one horizon
// - from page to page the same grains travel; six seconds later nothing is drawn any more: a minute is counted in every state and every setting
// - her question, an open keyboard, a low screen and large letters take the room, before the question stands; Allow and Deny are in reach
// - true black between the grains; nothing over it is blurred while it moves; what a picture costs with the processor slowed down four times
//   npm run build && QA_SHOTS=<dir> node qa/v2-alive.cjs
'use strict';
const fs = require('node:fs');
const net = require('node:net');
const path = require('node:path');
const { execFileSync, spawn } = require('node:child_process');
const GIVEN = path.resolve(process.env.QA_DIST || path.join(__dirname, '..', 'dist')), DIST = fs.existsSync(path.join(GIVEN, 'alive.js')) ? GIVEN : `${GIVEN}-alive`;
if (DIST !== GIVEN) execFileSync(process.execPath, [path.join(__dirname, 'alive-dist.cjs'), DIST], { stdio: 'inherit' });
const OUT = path.resolve(process.env.QA_SHOTS || path.join(__dirname, '..', 'qa-out', 'v2-alive'));
const { chromium } = require(process.env.PLAYWRIGHT_MODULE || 'playwright');
const REST_MS = Number(process.env.QA_REST_MS || 60_000);
let passed = 0, failed = 0;
const check = (ok, what, seen) => { if (ok) passed += 1; else failed += 1; console.log(`${ok ? 'PASS' : 'FAIL'} ${what}${ok || seen === undefined ? '' : ` ${JSON.stringify(seen)}`}`); };

async function stub(more = {}) {
  const port = await new Promise((r) => { const s = net.createServer(); s.listen(0, '127.0.0.1', () => { const p = s.address().port; s.close(() => r(p)); }); });
  const child = spawn(process.execPath, [path.join(__dirname, 'v2-stub-server.cjs'), String(port)], { env: { ...process.env, QA_DIST: DIST, ...more }, stdio: 'ignore' });
  const base = `http://localhost:${port}`; // a passkey needs a name
  for (let i = 0; i < 100; i += 1) { try { if ((await fetch(`${base}/api/ready`)).status < 500) return { child, base }; } catch { /* not up yet */ } await new Promise((r) => setTimeout(r, 100)); }
  throw new Error('stub server did not start');
}
/** Counts the dust's pictures and everybody's frames, and times the frames that drew dust. */
const COUNT = () => {
  window.qa = { pictures: 0, frames: 0, cost: [], later: 0 };
  const clock = Date.now.bind(Date);
  Date.now = () => clock() + window.qa.later;
  const clear = CanvasRenderingContext2D.prototype.clearRect;
  CanvasRenderingContext2D.prototype.clearRect = function counted(...a) { if (this.canvas.classList.contains('dust')) window.qa.pictures += 1; return clear.apply(this, a); };
  const raf = window.requestAnimationFrame.bind(window);
  window.requestAnimationFrame = (f) => { window.qa.frames += 1; return raf((t) => { const n = window.qa.pictures, from = performance.now(); f(t); if (window.qa.pictures > n) window.qa.cost.push(performance.now() - from); }); };
};
/** The band, the canvas, and what is on it. */
const LOOK = () => {
  const c = document.querySelector('canvas.dust'), sky = document.querySelector('[data-sky]'), main = document.querySelector('main'), on = !!c && c.hasAttribute('data-on');
  const box = (e) => { const r = e.getBoundingClientRect(); return [r.left, r.top, r.right, r.bottom].map(Math.round); };
  const out = { on, sky: sky ? box(sky) : null, canvas: c ? box(c) : null, over: document.documentElement.scrollWidth - innerWidth, bg: getComputedStyle(document.body).backgroundColor, drawn: 0, brightest: 0, colour: 0, inside: [] };
  if (!on) return out;
  const g = c.getContext('2d', { willReadFrequently: true }), d = g.getImageData(0, 0, c.width, c.height).data;
  for (let i = 0; i < d.length; i += 4) { if (d[i + 3] < 12) continue; out.drawn += 1; const v = (0.2126 * d[i] + 0.7152 * d[i + 1] + 0.0722 * d[i + 2]) * (d[i + 3] / 255); out.brightest = Math.max(out.brightest, Math.round(v)); if (d[i + 3] > 40 && Math.abs(d[i] - d[i + 1]) > 40) out.colour += 1; }
  out.share = Math.round((out.drawn / (c.width * c.height)) * 1000) / 1000; out.megabytes = Math.round((c.width * c.height * 4) / 1e5) / 10;
  // Every line of text there is, found another way than the page does it.
  const walk = document.createTreeWalker(main, NodeFilter.SHOW_TEXT), range = document.createRange(), [l, t, r, b] = out.canvas;
  while (walk.nextNode()) { const n = walk.currentNode; if (!n.nodeValue.trim() || n.parentElement.closest('.sr-only')) continue; range.selectNodeContents(n); for (const w of range.getClientRects()) if (w.width > 1 && w.height > 1 && w.right > l && w.left < r && w.bottom > t + 1 && w.top < b - 1) { let e = n.parentElement, seen = true; for (; e && e !== main; e = e.parentElement) { const o = e.getBoundingClientRect(), v = getComputedStyle(e); if (/auto|scroll|hidden|clip/.test(v.overflowY) && (w.bottom <= o.top + 1 || w.top >= o.bottom - 1)) { seen = false; break; } } if (seen) out.inside.push(n.parentElement.className.toString().slice(0, 30)); } }
  return out;
};
/** A phone's keyboard, as an iPhone has it: it only takes room from what he sees (as in qa/v2-novie-tab.cjs). */
const openKeyboard = (page, px) => page.evaluate((left) => {
  const real = window.qaViewport ??= window.visualViewport, put = CSSStyleDeclaration.prototype.setProperty;
  window.qaLeft = left;
  if (!window.qaPut) { window.qaPut = put; CSSStyleDeclaration.prototype.setProperty = function (n, v, p) { return put.call(this, n, n === '--visible-viewport-height' && window.qaLeft ? `${window.qaLeft}px` : v, p); }; const mark = Element.prototype.toggleAttribute; /* the page's own script holds on to the real viewport, and would take the mark of a low one away again */ Element.prototype.toggleAttribute = function (n, on) { return mark.call(this, n, n === 'data-short-viewport' && window.qaLeft ? window.qaLeft <= 550 : on); }; }
  Object.defineProperty(window, 'visualViewport', { configurable: true, get: () => (window.qaLeft ? new Proxy(real, { get: (o, x) => (x === 'height' ? window.qaLeft : typeof o[x] === 'function' ? o[x].bind(o) : o[x]) }) : real) });
  document.documentElement.style.setProperty('--visible-viewport-height', `${left || innerHeight}px`);
  document.documentElement.toggleAttribute('data-short-viewport', (left || innerHeight) <= 550);
  real.dispatchEvent(new Event('resize')); window.dispatchEvent(new Event('resize')); window.dispatchEvent(new Event('noevia:viewport'));
}, px);
const settled = async (page, most = 15_000) => { for (let last = -1, same = 0, t = 0; t < most; t += 250) { const n = await page.evaluate(() => window.qa.pictures); same = n === last ? same + 1 : 0; last = n; if (same >= 4) return true; await page.waitForTimeout(250); } return false; };

async function few(n, jobs) {
  const out = [], left = jobs.entries();
  await Promise.all(Array.from({ length: n }, async () => { for (const [i, job] of left) [out[i]] = await Promise.allSettled([job()]); }));
  return out;
}

(async () => {
  fs.mkdirSync(OUT, { recursive: true });
  const browser = await chromium.launch(process.env.QA_CHROME_PATH ? { executablePath: process.env.QA_CHROME_PATH } : {});
  const open = async (on, size, scheme, more = {}, from = browser) => {
    const ctx = await from.newContext({ viewport: { width: size.width, height: size.height }, deviceScaleFactor: 2, colorScheme: scheme, isMobile: !!size.phone, hasTouch: !!size.phone, reducedMotion: 'no-preference', ...more });
    await ctx.request.post(`${on.base}/api/auth/login/password`, { data: { username: 'qa-v2', password: 'qa-v2-password' } });
    if (more.locale) await ctx.request.put(`${on.base}/api/account/preferences`, { data: { locale: more.locale } });
    await ctx.addInitScript((s) => { try { localStorage.setItem('noevia.v2.theme', JSON.stringify(s)); } catch { /* none */ } }, scheme);
    await ctx.addInitScript(COUNT);
    const page = await ctx.newPage(), wrong = [];
    page.on('pageerror', (e) => wrong.push(String(e)));
    const to = async (hash) => { await page.evaluate((h) => { window.location.hash = h; }, hash); };
    return { ctx, page, wrong, to };
  };
  const NOVIE = { AGENTS_BACKEND: '1', QA_AGENT_STATES: '1', QA_NOVIE_TAB: '1' };
  const doorOf = (on) => async (set) => (await fetch(`${on.base}/api/qa-novie-tab`, { method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify({ set }) })).json();
  const unlock = async (ctx, page, door) => {
    const { key } = await door(), cdp = await ctx.newCDPSession(page);
    await cdp.send('WebAuthn.enable');
    const { authenticatorId } = await cdp.send('WebAuthn.addVirtualAuthenticator', { options: { protocol: 'ctap2', transport: 'internal', hasResidentKey: true, hasUserVerification: true, isUserVerified: true, automaticPresenceSimulation: true } });
    await cdp.send('WebAuthn.addCredential', { authenticatorId, credential: { credentialId: Buffer.from(key.id, 'base64url').toString('base64'), isResidentCredential: false, rpId: 'localhost', privateKey: key.privateKey, signCount: 0 } });
    await page.locator('[data-novie-unlock]').click(); await page.locator('[data-novie-tab="open"]').waitFor({ timeout: 15_000 });
  };
  const phone = { name: '393', width: 393, height: 852, phone: true }, small = { name: '320', width: 320, height: 640, phone: true }, computer = { name: '1440', width: 1440, height: 900 }, wide = { name: '2560', width: 2560, height: 1300 };
  const ready = { diary: '.journal-column', chat: '.thread' };

  // Her page, the Diary and a chat, one after the other, as he would go.
  const pictures = async (size, scheme, locale) => {
    const on = await stub(NOVIE), at = `${size.name}/${scheme}`, door = doorOf(on), horizons = [];
    try {
      const { ctx, page, wrong, to } = await open(on, size, scheme, locale ? { locale } : {});
      await page.addInitScript(() => { Document.prototype.hasFocus = () => false; });
      const shot = (name) => page.screenshot({ path: path.join(OUT, `${size.name}-${scheme}-${name}.png`) });
      const good = async (what, least = 250) => {
        check(await settled(page), `${at}: ${what}: it settles`);
        const l = await page.evaluate(LOOK);
        check(l.on && JSON.stringify(l.canvas) === JSON.stringify(l.sky) && l.canvas[3] - l.canvas[1] >= 120, `${at}: ${what}: the canvas is exactly the band`, { sky: l.sky, canvas: l.canvas });
        check(l.inside.length === 0 && l.over <= 0, `${at}: ${what}: no word is in it, and nothing sticks out`, { inside: l.inside, over: l.over });
        check(l.drawn > least && l.share < 0.25, `${at}: ${what}: there is something to see, and most of it is nothing`, { drawn: l.drawn, share: l.share });
        horizons.push([l.canvas[1], l.canvas[3]].join(' to ')); return l;
      };
      await page.goto(`${on.base}/ui-v2.html#/agents`); await page.locator('[data-novie-tab="locked"]').waitFor({ timeout: 20_000 }); await page.waitForTimeout(1500);
      const locked = await good('her page, locked'); check(locked.colour < 20, `${at}: locked: the grey edge, no light`, locked.colour); await shot('1-locked');
      if (scheme === 'dark') check(/^rgb\(0, 0, 0\)$/.test(locked.bg), `${at}: true black`, locked.bg);
      await unlock(ctx, page, door); await page.waitForTimeout(1500);
      const awake = await good('awake'); if (scheme === 'dark') check(awake.colour > 200, `${at}: awake: her light`, awake.colour); await shot('2-awake');
      await door({ doing: { kind: 'elsewhere', where: 't3', words: 'Reading through the long settings page and putting down what is missing', step: 'reading', done: 3, of: 8, since: Date.now() - 240_000, thread: null } });
      await page.evaluate(() => { document.dispatchEvent(new Event('visibilitychange')); window.dispatchEvent(new Event('focus')); });
      await page.locator('[data-novie-doing]').waitFor({ timeout: 20_000 }).catch(() => {}); await page.waitForTimeout(500); await good('what she is doing stands below it'); await shot('3-doing');
      await door({ doing: null });
      await to('#/diary');
      for (const [i, ms] of [350, 350, 450].entries()) { await page.waitForTimeout(ms); await shot(`4-travel-${i + 1}`); }
      await page.locator(ready.diary).first().waitFor({ timeout: 20_000 }); await good('the Diary'); await shot('5-diary');
      await page.mouse.move(size.width / 2, size.height * 0.7); await page.mouse.wheel(0, 260).catch(() => {}); await page.evaluate(() => { for (let e = document.querySelector('.journal-column'); e; e = e.parentElement) e.scrollTop = 260; }); await page.waitForTimeout(400);
      await good('the Diary, scrolled'); await shot('6-diary-scrolled');
      await to('#/chat/qa-c1'); await page.locator(ready.chat).waitFor({ timeout: 20_000 }); await page.waitForTimeout(1500); await good('a chat'); await shot('7-chat');
      check(new Set(horizons).size === 1, `${at}: one horizon on every page`, horizons);
      await to('#/projects'); await page.waitForTimeout(400); check(!(await page.evaluate(LOOK)).on, `${at}: a page without a sky has not one grain`);
      await door({ novie: 'asleep', wakes: Date.now() + 3_600_000 }); await page.goto('about:blank'); await page.goto(`${on.base}/ui-v2.html#/agents`); await page.locator('[data-novie-tab]').waitFor({ timeout: 20_000 });
      if (await page.locator('[data-novie-tab="locked"]').count()) await page.locator('[data-novie-unlock]').click(); await page.locator('[data-novie-tab="open"]').waitFor({ timeout: 15_000 }); await page.waitForTimeout(1500);
      const asleep = await good('asleep'); if (scheme === 'dark') check(asleep.colour < awake.colour / 2, `${at}: asleep: a trace at most`, { asleep: asleep.colour, awake: awake.colour }); await shot('8-asleep');
      check(wrong.length === 0, `${at}: no errors`, wrong);
      await ctx.close();
    } finally { on.child.kill(); }
  };

  // Her question takes the room before it stands. With the keyboard open as on an iPhone, letters of 100 and 200 %, soft, calm and off.
  const question = async (size, big, motion) => {
    const on = await stub(NOVIE), at = `question/${size.name}/${big ? '200' : '100'} %/${motion}`, door = doorOf(on);
    const own = big ? await chromium.launch({ ...(process.env.QA_CHROME_PATH ? { executablePath: process.env.QA_CHROME_PATH } : {}), args: ['--blink-settings=defaultFontSize=32'] }) : browser;
    try {
      const { ctx, page, wrong } = await open(on, size, 'dark', {}, own);
      await page.addInitScript((m) => { window.qaMotion = m; Document.prototype.hasFocus = () => false; }, motion);
      await page.goto(`${on.base}/ui-v2.html#/agents`); await page.locator('[data-novie-tab="locked"]').waitFor({ timeout: 20_000 });
      await unlock(ctx, page, door); await page.waitForTimeout(3500);
      const before = await page.evaluate(LOOK);
      if (motion !== 'off') check(big ? !before.on : before.on, `${at}: ${big ? 'with large letters there is no sky, the words have the room' : 'before it the sky is there'}`, before.sky);
      // From the first picture in which the question can be seen: how high the sky is, and where Allow stands.
      await page.evaluate(() => { window.seen = []; const step = () => { const a = document.querySelector('[data-novie-allow]'), s = document.querySelector('[data-sky]'); if (a) window.seen.push([s ? Math.round(s.getBoundingClientRect().height) : 0, Math.round(a.getBoundingClientRect().top), !!document.querySelector('canvas.dust[data-on]')]); if (window.seen.length < 90) requestAnimationFrame(step); }; requestAnimationFrame(step); });
      await page.locator('[data-novie-box]').fill('#command'); if (size.phone) await page.locator('[data-novie-send]').tap(); else await page.locator('[data-novie-send]').click();
      await page.locator('[data-novie-ask]').waitFor({ timeout: 10_000 }); await page.waitForTimeout(2600);
      const seen = await page.evaluate(() => window.seen), tops = seen.map((x) => x[1]);
      check(seen.length > 20 && seen.every((x) => x[0] === 0), `${at}: no sky from its first picture on`, seen.slice(0, 3));
      check(seen.slice(2).every((x) => !x[2]), `${at}: and no grain`, seen.slice(0, 5));
      console.log(`     ${at}: Allow stood at ${[...new Set(tops)].slice(0, 12).join(', ')}`);
      const reach = () => page.evaluate(() => ['[data-novie-allow]', '[data-novie-deny]'].map((s) => { const b = document.querySelector(s); if (!b) return `${s}: gone`; b.scrollIntoView({ block: 'nearest' }); const r = b.getBoundingClientRect(), v = window.visualViewport, x = (r.left + r.right) / 2, y = (r.top + r.bottom) / 2; return r.bottom <= v.offsetTop + v.height + 1 && r.top >= v.offsetTop - 1 && b.contains(document.elementFromPoint(x, y)) ? null : `${s}: ${Math.round(r.top)} to ${Math.round(r.bottom)} of ${Math.round(v.height)}`; }).filter(Boolean));
      const now = await reach(); check(!now.length, `${at}: Allow and Deny are in reach`, now);
      await page.screenshot({ path: path.join(OUT, `question-${size.name}-${big ? 200 : 100}-${motion}.png`) });
      if (size.phone) {
        await page.locator('[data-novie-box]').focus(); await openKeyboard(page, size.width === 320 ? 315 : 516); await page.waitForTimeout(900);
        const typing = await reach(); check(!typing.length, `${at}: with the keyboard open too`, typing);
        await page.screenshot({ path: path.join(OUT, `question-${size.name}-${big ? 200 : 100}-${motion}-keyboard.png`) });
        await openKeyboard(page, 0); await page.waitForTimeout(600);
      }
      await page.locator('[data-novie-deny]').scrollIntoViewIfNeeded(); await page.waitForTimeout(700); await page.locator('[data-novie-deny]').click(); await page.waitForFunction(() => !document.querySelector('[data-novie-ask]'), null, { timeout: 15_000 }); await page.waitForTimeout(4500);
      if (motion !== 'off' && !big) check((await page.evaluate(LOOK)).on, `${at}: answered, the sky is there again`);
      check(wrong.length === 0, `${at}: no errors`, wrong);
      await ctx.close();
    } finally { on.child.kill(); if (own !== browser) await own.close(); }
  };

  // Where it gives its room away without a question: the keyboard, a phone on its side, a low window.
  const low = async () => {
    const on = await stub(NOVIE), door = doorOf(on);
    try {
      const { ctx, page } = await open(on, phone, 'dark'); await page.addInitScript(() => { Document.prototype.hasFocus = () => false; });
      await page.goto(`${on.base}/ui-v2.html#/agents`); await page.locator('[data-novie-tab="locked"]').waitFor({ timeout: 20_000 }); await unlock(ctx, page, door); await page.waitForTimeout(3500);
      const sky = async () => { const l = await page.evaluate(LOOK); return [l.on, l.sky[3] - l.sky[1]]; };
      check((await sky())[0], 'low: upright there is a sky', await sky());
      await page.locator('[data-novie-box]').focus(); await openKeyboard(page, 516); await page.waitForTimeout(500); check(JSON.stringify(await sky()) === '[false,0]', 'low: the keyboard takes it', await sky()); await page.screenshot({ path: path.join(OUT, 'low-keyboard.png') });
      const n = await page.evaluate(() => window.qa.pictures); await page.locator('[data-novie-box]').fill('a longer line that he types while the keyboard is open'); await page.waitForTimeout(1200); check(await page.evaluate(() => window.qa.pictures) === n, 'low: and nothing is drawn while he types');
      await openKeyboard(page, 0); await page.waitForTimeout(4500); check((await sky())[0], 'low: it is back when the keyboard is gone', await sky());
      for (const [w, h] of [[852, 393], [320, 568], [1280, 560]]) { await page.setViewportSize({ width: w, height: h }); await page.waitForTimeout(700); check(JSON.stringify(await sky()) === '[false,0]', `low: ${w}x${h}: none`, await sky()); }
      await ctx.close();
    } finally { on.child.kill(); }
  };

  const themes = async () => {
    const on = await stub(NOVIE), door = doorOf(on);
    try {
      const { ctx, page } = await open(on, phone, 'dark'); await page.addInitScript(() => { Document.prototype.hasFocus = () => false; });
      await page.goto(`${on.base}/ui-v2.html#/agents`); await page.locator('[data-novie-tab="locked"]').waitFor({ timeout: 20_000 }); await unlock(ctx, page, door); await page.waitForTimeout(3500);
      for (const id of ['burgundy', 'cobalt', 'terracotta', 'pine', 'slate', 'violet', 'espresso', 'rose', 'graphite', 'matcha']) {
        await page.evaluate((p) => { const d = document.documentElement.dataset; if (p === 'burgundy') delete d.preset; else d.preset = p; }, id); await page.waitForTimeout(500);
        const l = await page.evaluate(LOOK); check(l.on && l.brightest > 60, `theme/${id}: it can be seen`, l.brightest);
        await page.screenshot({ path: path.join(OUT, `theme-${id}.png`), clip: { x: 0, y: 0, width: 393, height: 260 } });
      }
      await ctx.close();
    } finally { on.child.kill(); }
  };

  // The most important one: settled, nothing is drawn. Counted for a minute in every state and every setting, six seconds after the last change; on her page also while an answer
  // is being written and new lines come. Only "Lively" draws then, for as long as she answers.
  const rest = async (size, movement) => {
    const on = await stub({ AGENTS_BACKEND: '1', QA_AGENT_STATES: '1', QA_NOVIE_TAB: '1' }), at = `rest/${size.name}/${movement}`;
    const door = async (set) => (await fetch(`${on.base}/api/qa-novie-tab`, { method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify({ set }) })).json();
    try {
      const { ctx, page, to } = await open(on, size, 'dark');
      await page.addInitScript((m) => { window.qaMotion = m; Document.prototype.hasFocus = () => false; }, movement);
      const minute = async (state, whole = true) => {
        await page.waitForTimeout(6500);
        const read = () => page.evaluate(() => ({ pictures: window.qa.pictures, frames: window.qa.frames })), from = await read();
        await page.waitForTimeout(REST_MS);
        const till = await read(), n = till.pictures - from.pictures, frames = till.frames - from.frames, lively = movement === 'lively' && state === 'she answers';
        check(lively ? n > 0 && n <= (REST_MS / 1000) * 17 : n === 0, `${at}/${state}: ${n} pictures of dust in ${REST_MS / 1000} s${whole ? `, ${frames} frames asked for by the whole page` : ''}`);
        if (whole && !lively) check(frames === 0, `${at}/${state}: and the page asks for no frame`, frames);
      };
      await page.goto(`${on.base}/ui-v2.html#/chat/qa-c1`);
      await page.locator('.thread').waitFor({ timeout: 20_000 }); await minute('a chat');
      await to('#/diary'); await page.locator('.journal-days button').first().waitFor({ timeout: 20_000 }); await minute('the Diary');
      await to('#/agents'); await page.locator('[data-novie-tab="locked"]').waitFor({ timeout: 20_000 }); await minute('her page, locked', false);
      const { key } = await door(), cdp = await ctx.newCDPSession(page);
      await cdp.send('WebAuthn.enable');
      const { authenticatorId } = await cdp.send('WebAuthn.addVirtualAuthenticator', { options: { protocol: 'ctap2', transport: 'internal', hasResidentKey: true, hasUserVerification: true, isUserVerified: true, automaticPresenceSimulation: true } });
      await cdp.send('WebAuthn.addCredential', { authenticatorId, credential: { credentialId: Buffer.from(key.id, 'base64url').toString('base64'), isResidentCredential: false, rpId: 'localhost', privateKey: key.privateKey, signCount: 0 } });
      await page.locator('[data-novie-unlock]').click(); await page.locator('[data-novie-tab="open"]').waitFor({ timeout: 15_000 });
      await minute('awake', false);
      const say = async (words) => { await page.locator('[data-novie-box]').fill(words); await page.locator('[data-novie-send]').click(); };
      await say('#tillstop please'); await page.locator('[data-novie-stop]:not([disabled])').waitFor({ timeout: 8000 }); await minute('she answers', false);
      await page.locator('[data-novie-stop]').click(); await page.locator('[data-novie-stop]').waitFor({ state: 'detached', timeout: 15_000 });
      await say('#command'); await page.locator('[data-novie-ask]').waitFor({ timeout: 10_000 }); await minute('her question waits', false);
      await ctx.close();
    } finally { on.child.kill(); }
  };

  // Nothing over it is blurred while it moves: with Transparency on, every element is asked in the middle of a journey, and once more when it has settled.
  const unblurred = async (size) => {
    const on = await stub(), at = `blur/${size.name}`;
    try {
      const { ctx, page, to } = await open(on, size, 'dark');
      await page.addInitScript(() => { localStorage.setItem('noevia.v2.appearance', JSON.stringify({ glass: 'more' })); });
      const blurs = () => page.evaluate(() => [...document.querySelectorAll('body *')].filter((e) => e.getClientRects().length && /blur/.test(getComputedStyle(e).backdropFilter || '') && !e.classList.contains('glass-mini')).map((e) => e.className.toString().slice(0, 50)));
      await page.goto(`${on.base}/ui-v2.html#/chat/qa-c1`); await page.locator('.thread').waitFor({ timeout: 20_000 }); await page.waitForTimeout(4000); await settled(page);
      const before = await blurs();
      await to('#/diary'); await page.waitForFunction(() => document.documentElement.hasAttribute('data-dust-moves'), null, { timeout: 5000 });
      const during = await blurs(), going = await page.evaluate(() => document.documentElement.hasAttribute('data-dust-moves'));
      check(going && during.length === 0, `${at}: on the way nothing is blurred`, { going, during });
      await page.waitForTimeout(6500); check(!(await page.evaluate(() => document.documentElement.hasAttribute('data-dust-moves'))), `${at}: settled, it says so`);
      await to('#/chat/qa-c1'); await page.waitForTimeout(6800); const after = await blurs(); check(after.length === before.length, `${at}: and what was blurred is again`, { before: before.length, after: after.length });
      await ctx.close();
    } finally { on.child.kill(); }
  };

  const cost = async (size) => {
    const on = await stub();
    try {
      const { ctx, page, to } = await open(on, size, 'dark');
      const cdp = await ctx.newCDPSession(page);
      await page.goto(`${on.base}/ui-v2.html#/diary`); await page.waitForTimeout(3500);
      await cdp.send('Emulation.setCPUThrottlingRate', { rate: 4 });
      await page.evaluate(() => { window.qa.cost = []; });
      await to('#/chat/qa-c1'); await page.waitForTimeout(7000);
      const all = await page.evaluate(() => window.qa.cost), sorted = all.slice(1).sort((a, b) => a - b), q = (p) => Math.round((sorted[Math.floor((sorted.length - 1) * p)] ?? 0) * 10) / 10, m = await page.evaluate(LOOK);
      check(all.length > 20 && q(0.95) < 16, `cost/${size.name}, processor 4x slower: first picture ${Math.round(all[0])} ms (the shape is made then), after it half within ${q(0.5)} ms, 95 of 100 within ${q(0.95)} ms, ${all.length} pictures; canvas ${m.megabytes} MB`, all.length);
      await ctx.close();
    } finally { on.child.kill(); }
  };

  const still = async () => {
    const on = await stub();
    try {
      for (const [name, more, motion] of [['reduce motion', { reducedMotion: 'reduce' }], ['calm', {}, 'calm'], ['off', {}, 'off']]) {
        const { ctx, page, to } = await open(on, phone, 'dark', more);
        await page.addInitScript((m) => { window.qaMotion = m; }, motion);
        await page.goto(`${on.base}/ui-v2.html#/projects`); await page.waitForTimeout(1500);
        const n = await page.evaluate(() => window.qa.pictures);
        await to('#/chat/qa-c1'); await page.locator('.thread').waitFor(); await page.waitForTimeout(3500);
        const drawn = await page.evaluate(() => window.qa.pictures) - n, l = await page.evaluate(LOOK);
        if (motion === 'off') check(!l.canvas && drawn === 0, `${name}: nothing at all`); else check(drawn >= 1 && drawn <= 6 && l.on, `${name}: a still picture, ${drawn} drawn while the page was put together`, drawn);
        await ctx.close();
      }
      const { ctx, page } = await open(on, phone, 'dark', { forcedColors: 'active' });
      await page.goto(`${on.base}/ui-v2.html#/chat/qa-c1`); await page.locator('.thread').waitFor();
      check(!(await page.locator('canvas.dust').isVisible()), 'forced colours: none');
      await ctx.close();
    } finally { on.child.kill(); }
  };
  try {
    const all = await few(6, [() => pictures(phone, 'dark'), () => pictures(phone, 'light'), () => pictures(small, 'dark', 'de-DE'), () => pictures(computer, 'dark'), () => pictures(computer, 'light'), () => pictures(wide, 'dark'), () => low(), () => themes(), () => still(), () => unblurred(phone), () => unblurred(computer),
      ...[{ ...small, height: 640 }, phone].flatMap((s) => [false, true].flatMap((big) => ['soft', 'calm', 'off'].map((m) => () => question(s, big, m)))), () => question(computer, false, 'soft')]);
    // The minutes: nothing else runs beside them but each other.
    all.push(...await few(6, [phone, computer].flatMap((size) => ['soft', 'calm', 'lively'].map((m) => () => rest(size, m)))));
    // Alone, so nothing else takes the processor.
    for (const size of [phone, computer]) all.push(...await Promise.allSettled([cost(size)]));
    for (const r of all) if (r.status === 'rejected') check(false, `stopped: ${String(r.reason).slice(0, 400)}`);
  } finally { await browser.close(); }
  console.log(`${passed} passed, ${failed} failed`);
  process.exit(failed ? 1 : 0);
})();
