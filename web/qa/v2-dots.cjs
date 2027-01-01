#!/usr/bin/env node
// Browser check and pictures of the moving background behind Novie's talk (src/v2/surfaces/NovieDots.tsx), on the stub server with the made-up Novie.
// - each step has its picture, within two seconds of the words; it lies behind the talk, without a box or an edge, and behind every word the dots are as faint as they have to be
// - the picture moves only while she works: a minute without one drawing is counted in every state, and on a hidden page
// - her question: one yellow light with a short tail, and the sky turns slowly: how often it is drawn, and what that costs; Allow and Deny are in reach exactly as without the dots, also with the keyboard open and with large letters
// - ten quick changes of the page, reduced motion, and "Count the dots": 2,400 and 2,400
// - switched off, nothing of it is on the page and nothing of it is fetched
// - switched on or off in Settings it comes and goes without a reload; without a canvas, with an error or without its file her page works as without it
// - QA_DIST_MAIN=<build of main>: switched off, her page is the one of main, word for word and point for point
//   npm run build && QA_SHOTS=<dir> node qa/v2-dots.cjs        QA_ENGINE=webkit for the engine of an iPhone        QA_REST_MS=60000
'use strict';
const crypto = require('node:crypto');
const fs = require('node:fs');
const path = require('node:path');
const { spawn } = require('node:child_process');
const { takePort } = require('./ports.cjs');
const OUT = path.resolve(process.env.QA_SHOTS || path.join(__dirname, '..', 'qa-out', 'v2-dots')), DIST = path.resolve(process.env.QA_DIST || path.join(__dirname, '..', 'dist'));
const pw = require(process.env.PLAYWRIGHT_MODULE || 'playwright'), WEBKIT = process.env.QA_ENGINE === 'webkit', REST_MS = Number(process.env.QA_REST_MS || 60_000);
let passed = 0, failed = 0;
const check = (ok, what, seen) => { if (ok) passed += 1; else failed += 1; console.log(`${ok ? 'PASS' : 'FAIL'} ${what}${ok || seen === undefined ? '' : ` ${JSON.stringify(seen)}`}`); };
const wait = (ms) => new Promise((r) => setTimeout(r, ms));

const START = Date.now() - 5000;
/** The same random numbers in the made-up server of both sides, so that two pages differ only where they do. */
const SAME = `const c = require('node:crypto'); let n = 0; const real = c.randomBytes; c.randomBytes = (size, done) => { const out = Buffer.concat(Array.from({ length: Math.ceil(size / 32) }, () => c.createHash('sha256').update('same' + (n += 1)).digest())).subarray(0, size); return done ? process.nextTick(done, null, out) : out; };`;
const INPAGE = () => { let n = 0; window.crypto.randomUUID = () => `00000000-0000-4000-8000-${String(n += 1).padStart(12, '0')}`; };
async function stub(dist = DIST, same = false) {
  if (same) { fs.mkdirSync(OUT, { recursive: true }); fs.writeFileSync(path.join(OUT, 'same.cjs'), SAME); }
  const port = takePort(), child = spawn(process.execPath, [...(same ? ['--require', path.join(OUT, 'same.cjs')] : []), path.join(__dirname, 'v2-stub-server.cjs'), String(port)], { env: { ...process.env, QA_DIST: dist, AGENTS_BACKEND: '1', QA_AGENT_STATES: '1', QA_NOVIE_TAB: '1' }, stdio: 'ignore' }), base = `http://localhost:${port}`;
  for (let i = 0; i < 150; i += 1) { try { if ((await fetch(`${base}/api/ready`)).status < 500) return { base, stop: () => child.kill(), door: async (set) => (await fetch(`${base}/api/qa-novie-tab`, { method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify(set ? { set } : {}) })).json() }; } catch { /* not up yet */ } await wait(100); }
  child.kill(); throw new Error('stub server did not start');
}
/** The door is opened from here with its made-up passkey, in every engine the same way. */
async function unlock(ctx, { base, door }) {
  const sha = (v) => crypto.createHash('sha256').update(v).digest(), { key } = await door(), ask = (data) => ctx.request.post(`${base}/api/novie-tab/unlock`, { data }), { challenge_id, options } = await (await ask({ step: 'begin' })).json();
  const said = Buffer.from(JSON.stringify({ type: 'webauthn.get', challenge: options.challenge, origin: base, crossOrigin: false })), data = Buffer.concat([sha(options.rpId), Buffer.from([5, 0, 0, 0, 0])]);
  const signature = crypto.sign('sha256', Buffer.concat([data, sha(said)]), crypto.createPrivateKey({ key: Buffer.from(key.privateKey, 'base64'), format: 'der', type: 'pkcs8' }));
  const res = await ask({ step: 'answer', challenge_id, credential: { id: key.id, rawId: key.id, type: 'public-key', response: { clientDataJSON: said.toString('base64url'), authenticatorData: data.toString('base64url'), signature: signature.toString('base64url'), userHandle: null } } });
  const value = /noevia_novie_pass=([^;]+)/.exec(res.headersArray().find((h) => /^set-cookie$/i.test(h.name)).value)[1];
  await ctx.addCookies([{ name: 'noevia_novie_pass', value, domain: 'localhost', path: '/api/novie-tab', httpOnly: true }]);
}
/** Counts the pictures of dots. */
const COUNT = () => {
  window.qa = { pictures: 0 };
  const clear = CanvasRenderingContext2D.prototype.clearRect;
  CanvasRenderingContext2D.prototype.clearRect = function counted(...a) { if (this.canvas.dataset.dots === 'back') { window.qa.pictures += 1; if (window.qa.log) window.qa.log.push([performance.now(), document.querySelector('.nt-scroll')?.scrollTop]); } return clear.apply(this, a); };
};
/** Every listener for touch and pointer, and whether it could hold something back. */
const HEARS = () => { window.hears = []; const add = EventTarget.prototype.addEventListener; EventTarget.prototype.addEventListener = function (type, f, o) { if (/^(touch|pointer|gesture|wheel)/.test(type) && !(o && typeof o === 'object' && o.passive)) window.hears.push(`${type} on ${this === window ? 'window' : this === document ? 'document' : this.className || this.tagName}`); return add.call(this, type, f, o); }; };
/** What the page says about panning and zooming, from her talk up to the root. */
const PANS = () => { const out = []; for (let e = document.querySelector('.nt-col'); e; e = e.parentElement) out.push(getComputedStyle(e).touchAction); return JSON.stringify([out, document.querySelector('meta[name="viewport"]').content]); };
/** The picture, and how strong the dots are right behind the words: every line on the bare ground is found here another way than the page does it. */
const LOOK = () => {
  const here = document.querySelector('[data-moving-background]'), c = document.querySelector('[data-dots="back"]');
  if (!here || !c) return null;
  const nt = here.parentElement, scroll = nt.querySelector('.nt-scroll'), out = { picture: here.dataset.movingBackground, works: here.hasAttribute('data-works'), free: Math.max(0, Math.round((parseFloat(getComputedStyle(nt).getPropertyValue('--dots-top')) || 0) - 40)), gap: Math.round(scroll.getBoundingClientRect().top - (nt.querySelector('.nt-up') ?? nt.querySelector('header.nt-bar') ?? document.querySelector('.top')).getBoundingClientRect().bottom), room: Math.round(here.getBoundingClientRect().height), drawn: !!c.getClientRects().length, over: document.documentElement.scrollWidth - innerWidth, lines: 0, strong: [], inside: 0, bright: 0, yellow: 0 };
  if (!out.drawn) return out;
  const at = c.getBoundingClientRect(), dpr = c.width / at.width, W = c.width, d = c.getContext('2d', { willReadFrequently: true }).getImageData(0, 0, c.width, c.height).data;
  for (let i = 0; i < d.length; i += 4) { const a = d[i + 3]; if (!a) continue; out.inside += 1; if (a > 90) out.bright += 1; if (a > 130 && d[i] - d[i + 2] > 60 && d[i + 1] - d[i + 2] > 30) out.yellow += 1; }
  const ground = (e) => { for (let x = e; x && x !== nt; x = x.parentElement) { const s = getComputedStyle(x); if (!/rgba\(.*, 0\)|transparent/.test(s.backgroundColor)) return false; } return true; };
  // Match words.ts and v2-next.cjs: visually hidden 1x1 overflow:hidden/clip nodes (e.g. closed .nt-row) paint nothing on screen.
  const hidden = (el) => { for (let x = el; x && x !== nt; x = x.parentElement) { if (x.classList?.contains('sr-only')) return true; const r = x.getBoundingClientRect(); if (r.width <= 1 && r.height <= 1 && /^(hidden|clip)$/.test(getComputedStyle(x).overflow)) return true; } return false; };
  const walk = document.createTreeWalker(nt, NodeFilter.SHOW_TEXT), range = document.createRange(), foot = nt.querySelector('.nt-foot-run').getBoundingClientRect(), view = scroll.getBoundingClientRect();
  while (walk.nextNode()) {
    const n = walk.currentNode, e = n.parentElement; if (!n.nodeValue.trim() || e.closest('.sr-only, .nt-foot-run') || hidden(e) || !ground(e)) continue;
    const scrolls = scroll.contains(e); range.selectNodeContents(n);
    for (const w of range.getClientRects()) {
      const top = scrolls ? Math.max(w.top, view.top) : w.top, bottom = scrolls ? Math.min(w.bottom, foot.top) : w.bottom; if (w.width < 2 || bottom - top < 3) continue; out.lines += 1;
      let most = 0; for (let y = Math.ceil((top - at.top) * dpr); y < Math.floor((bottom - at.top) * dpr); y += 1) for (let x = Math.ceil((w.left - at.left) * dpr); x < Math.floor((w.right - at.left) * dpr); x += 1) most = Math.max(most, d[(y * W + x) * 4 + 3] || 0);
      if (most > 32) out.strong.push([n.nodeValue.trim().slice(0, 24), most]); // 12 % of 255, and one for rounding
    }
  }
  return out;
};
/** A phone's keyboard, as an iPhone has it: it only takes room from what he sees (as in qa/v2-novie-tab.cjs). */
const openKeyboard = (page, px) => page.evaluate((left) => {
  const real = window.qaViewport ??= window.visualViewport, put = CSSStyleDeclaration.prototype.setProperty;
  window.qaLeft = left;
  if (!window.qaPut) { window.qaPut = put; CSSStyleDeclaration.prototype.setProperty = function (n, v, p) { return put.call(this, n, n === '--visible-viewport-height' && window.qaLeft ? `${window.qaLeft}px` : v, p); }; const mark = Element.prototype.toggleAttribute; Element.prototype.toggleAttribute = function (n, on) { return mark.call(this, n, n === 'data-short-viewport' && window.qaLeft ? window.qaLeft <= 550 : on); }; }
  Object.defineProperty(window, 'visualViewport', { configurable: true, get: () => (window.qaLeft ? new Proxy(real, { get: (o, x) => (x === 'height' ? window.qaLeft : typeof o[x] === 'function' ? o[x].bind(o) : o[x]) }) : real) });
  document.documentElement.style.setProperty('--visible-viewport-height', `${left || innerHeight}px`);
  document.documentElement.toggleAttribute('data-short-viewport', (left || innerHeight) <= 550);
  real.dispatchEvent(new Event('resize')); window.dispatchEvent(new Event('resize')); window.dispatchEvent(new Event('noevia:viewport'));
}, px);
const settled = async (page, most = 15_000) => { for (let last = -1, same = 0, t = 0; t < most; t += 250) { const n = await page.evaluate(() => window.qa.pictures); same = n === last ? same + 1 : 0; last = n; if (same >= 4) return true; await wait(250); } return false; };

const PHONE = { name: '393', w: 393, h: 852, phone: true }, SMALL = { name: '320-de', w: 320, h: 640, phone: true, locale: 'de-DE' }, COMPUTER = { name: '1440', w: 1440, h: 900 };
const TALK = (de) => { const at = (m) => new Date(START - m * 60_000).toISOString(), m = (id, who, text, ago) => ({ message: id, at: at(ago), who, text, cut: false, pictures: 0 });
  return de ? [m('m1', 'him', 'Was brauche ich für den Balkon?', 95), m('m2', 'novie', 'Erde, zwei Töpfe und eine Gießkanne. Der Zitronenbaum möchte es hell, aber nicht mittags in der Sonne.', 94), m('m3', 'him', 'Und wie oft gieße ich ihn?', 6), m('m4', 'novie', 'Im Winter einmal die Woche. Steck den Finger in die Erde: Ist sie oben trocken, dann gießen. [Mehr dazu](https://example.org)', 5)]
    : [m('m1', 'him', 'What do I need for the balcony?', 95), m('m2', 'novie', 'Soil, two pots and a watering can. The lemon tree wants light, but no sun at noon.', 94), m('m3', 'him', 'And how often do I water it?', 6), m('m4', 'novie', 'Once a week in winter. Put a finger into the soil: when it is dry on top, water it. [More about that](https://example.org)', 5)]; };

(async () => {
  fs.mkdirSync(OUT, { recursive: true });
  const launch = (args = []) => (WEBKIT ? pw.webkit.launch() : pw.chromium.launch({ ...(process.env.QA_CHROME_PATH ? { executablePath: process.env.QA_CHROME_PATH } : {}), args }));
  const browser = await launch();
  /** Her page, open. `on` is the switch. */
  const open = async (size, { on = true, scheme = 'dark', from = browser, reduced = false, look = {}, set = {}, dist, same = false, before = async () => {} } = {}) => {
    const server = await stub(dist, same); await server.door({ history: TALK(size.locale === 'de-DE'), byTap: true, ...set });
    const ctx = await from.newContext({ viewport: { width: size.w, height: size.h }, deviceScaleFactor: size.dpr ?? 2, colorScheme: scheme, isMobile: !!size.phone, hasTouch: !!size.phone, reducedMotion: reduced ? 'reduce' : 'no-preference', locale: size.locale ?? 'en-GB' });
    await ctx.request.post(`${server.base}/api/auth/login/password`, { data: { username: 'qa-v2', password: 'qa-v2-password' } });
    await ctx.request.put(`${server.base}/api/account/preferences`, { data: { locale: size.locale ?? 'en-GB' } }).catch(() => {});
    await ctx.addInitScript((s) => { try { localStorage.setItem('noevia.v2.theme', JSON.stringify(s.scheme)); localStorage.setItem('noevia.v2.appearance', JSON.stringify({ trueBlack: true, ...s.look })); if (s.on && localStorage.getItem('noevia.v2.movingBackground') === null) localStorage.setItem('noevia.v2.movingBackground', 'true'); } catch { /* none */ } Document.prototype.hasFocus = () => false; }, { scheme, on, look });
    await ctx.addInitScript(COUNT); await ctx.addInitScript(HEARS); if (same) await ctx.addInitScript(INPAGE);
    await unlock(ctx, server); await before(ctx);
    const page = await ctx.newPage(), wrong = [], fetched = []; page.on('pageerror', (e) => wrong.push(String(e))); page.on('request', (r) => fetched.push(new URL(r.url()).pathname));
    await page.goto(`${server.base}/ui-v2.html#/agents`); await page.locator('[data-novie-tab="open"]').waitFor({ timeout: 20_000 });
    if (on === true) await page.locator('[data-dots="back"]').waitFor({ state: 'attached', timeout: 10_000 });
    await wait(600);
    await page.evaluate(() => { window.hearsFirst = window.hears.slice(); });
    /** What her door says of her comes with the next look; coming back to the page is one. */
    const says = async (more) => { await server.door(more); await page.evaluate(() => { document.dispatchEvent(new Event('visibilitychange')); window.dispatchEvent(new Event('focus')); window.dispatchEvent(new Event('online')); }); };
    const say = async (words) => { await page.locator('[data-novie-box]').fill(words); const send = page.locator('[data-novie-send]'); if (size.phone) await send.tap(); else await send.click(); };
    return { ...server, ctx, page, wrong, fetched, says, say, look: () => page.evaluate(LOOK), shot: (n) => page.screenshot({ path: path.join(OUT, `${size.name}-${scheme}-${n}.png`) }), end: async () => { await ctx.close(); server.stop(); } };
  };
  const doing = (step) => ({ doing: step && { kind: 'elsewhere', where: 't3', words: null, step, done: null, of: null, since: Date.now() - 60_000, thread: null } });

  // Every picture, and the words that belong to it.
  const pictures = (size, scheme) => async () => {
    const at = `${size.name}/${scheme}`, it = await open(size, { scheme }), { page } = it;
    try {
      const good = async (what, picture) => {
        const l = await it.look();
        check(l?.picture === picture && l.drawn && l.bright > 100, `${at}: ${what}: the ${picture}`, l); check(l.over <= 0 && l.room === 0, `${at}: ${what}: it takes no room, and nothing sticks out`, l); check(l.gap >= -1 && l.gap <= 4, `${at}: ${what}: the talk begins right under the lines above it, ${l.gap} px`, l);
        check(l.lines > 1 && !l.strong.length, `${at}: ${what}: right behind ${l.lines} lines nothing is stronger than 12 %`, l.strong); return l;
      };
      check(await settled(page), `${at}: at rest it stops`); const rest = await good('nothing is running', 'rest'); check(!rest.works, `${at}: and it is still`); await it.shot('1-sun');
      let n = 2;
      for (const [step, picture] of [['reading', 'read'], ['searching', 'look'], ['planning', 'weigh'], ['writing', 'write'], ['terminal', 'code'], ['listening', 'voice']]) {
        const before = await page.locator('[data-novie-doing]').innerText().catch(() => '');
        await it.says(doing(step)); await page.waitForFunction((was) => { const e = document.querySelector('[data-novie-doing]'); return e && e.innerText !== was; }, before, { timeout: 20_000 }); const from = Date.now();
        await page.locator(`[data-moving-background="${picture}"][data-works]`).waitFor({ state: 'attached', timeout: 5000 }).catch(() => {}); const took = Date.now() - from; check(took < 2000, `${at}: ${step}: ${took} ms after the words`, took);
        await wait(1700); const a = await page.evaluate(() => window.qa.pictures); await good(step, picture); check(await page.waitForFunction((n) => window.qa.pictures > n + 8, a, { timeout: 5000 }).then(() => true, () => false), `${at}: ${step}: it moves`); await it.shot(`${n++}-${picture}`);
      }
      // Up and down through the talk, while the picture moves and in the very moment after.
      await page.evaluate(() => { document.querySelector('.nt-scroll').style.scrollBehavior = 'auto'; });
      for (const y of [0, 60, 200, 9999, 30, 9999]) { await page.evaluate((to) => { document.querySelector('.nt-scroll').scrollTop = to; }, y); await page.evaluate(() => new Promise((ok) => { requestAnimationFrame(() => requestAnimationFrame(ok)); })); const l = await it.look(); check(!l.strong.length, `${at}: scrolled to ${y}: every word can be read`, l.strong); }
      await it.says(doing(null)); await page.locator('[data-moving-background="rest"]').waitFor({ state: 'attached', timeout: 25_000 }); check(await settled(page), `${at}: she is done: the sun, and it stands still`);
      await it.says({ novie: 'asleep', wakes: Date.now() + 3_600_000 }); await page.locator('[data-moving-background="sleep"]').waitFor({ state: 'attached', timeout: 25_000 }); check(await settled(page), `${at}: asleep, the boat lies still`); await good('asleep', 'sleep'); await it.shot('8-boat');
      // Away without a time: nobody can tell, so the last picture stays, and stands still.
      await it.says({ ...doing('reading'), novie: 'awake', wakes: null }); await page.locator('[data-moving-background="read"][data-works]').waitFor({ state: 'attached', timeout: 25_000 }); await it.says({ ...doing(null), novie: 'away', wakes: null });
      await page.locator('[data-moving-background="read"]:not([data-works])').waitFor({ state: 'attached', timeout: 25_000 }).catch(() => {}); await wait(2500); check((await it.look()).picture === 'read' && await settled(page), `${at}: away, and nobody knows until when: the last picture, still`, (await it.look()).picture);
      check(!it.wrong.length, `${at}: no errors`, it.wrong);
    } finally { await it.end(); }
  };

  // Her question, with and without the dots: the same reach. Low screens, the keyboard, letters of 100 and 200 %.
  const REACH = () => ['[data-novie-allow]', '[data-novie-deny]'].map((s) => { const b = document.querySelector(s); if (!b) return [s, 'gone']; if (b.matches('[aria-disabled="true"], :disabled')) return [s, 'waits until it is read', Math.round(b.getBoundingClientRect().top)]; const r = b.getBoundingClientRect(), v = window.visualViewport, x = (r.left + r.right) / 2, y = (r.top + r.bottom) / 2; return [s, r.top >= v.offsetTop - 1 && r.bottom <= v.offsetTop + v.height + 1 && b.contains(document.elementFromPoint(x, y)) ? 'in reach' : 'not', Math.round(r.top)]; });
  const question = (size, big, words) => async () => {
    const from = big ? await launch(['--blink-settings=defaultFontSize=32']) : browser, seen = {};
    try {
      for (const on of [false, true]) {
        const it = await open(size, { on, from }), { page } = it, at = `question/${size.name}/${big ? 200 : 100} %/${words.split(' ')[0]}`, got = seen[on] = {};
        try {
          await page.evaluate(() => { window.seen = []; const step = () => { const a = document.querySelector('[data-novie-deny]'); if (a) window.seen.push(['deny', 'allow'].map((n) => Math.round(document.querySelector(`[data-novie-${n}]`)?.getBoundingClientRect().top ?? 0)).join()); if (window.seen.length < 90) requestAnimationFrame(step); }; requestAnimationFrame(step); });
          await it.say(words); await page.locator('[data-novie-ask]').waitFor({ timeout: 15_000 }); await wait(2600);
          got.moves = [...new Set((await page.evaluate(() => window.seen)).slice(3))]; got.reach = await page.evaluate(REACH); got.top = await page.evaluate(() => { const a = document.querySelector('[data-novie-ask]').getBoundingClientRect(); return [Math.round(a.top), Math.round(a.height)]; });
          if (on) {
            const l = await it.look(), tops = [...new Set((await page.evaluate(() => window.seen)).slice(3))];
            got.moves = tops; check(l.free === 0 && l.drawn, `${at}: nothing is kept free for the picture, and it is there`, l);
            check(l.yellow > 30 && l.yellow < 1200, `${at}: one yellow light`, l); check(!l.works && !l.strong.length, `${at}: she waits, so the picture stands still, and every word can be read`, l);
            const solid = await page.locator('[data-novie-ask]').evaluate((e) => getComputedStyle(e).backgroundColor); check(/^rgb\(/.test(solid), `${at}: her card has a solid ground`, solid);
            await it.shot(`question-${big ? 200 : 100}-${words.split(' ')[0].slice(1)}`);
          }
          if (size.phone) {
            await page.locator('[data-novie-box]').focus().catch(() => {}); await openKeyboard(page, size.h <= 640 ? 315 : 516); await wait(900); got.typing = await page.evaluate(REACH);
            await it.shot(`question-${big ? 200 : 100}-${words.split(' ')[0].slice(1)}-keyboard${on ? '' : '-without'}`);
            await openKeyboard(page, 0); await wait(600);
          }
          await page.locator('[data-novie-deny]').scrollIntoViewIfNeeded(); await wait(700); await page.locator('[data-novie-deny]').click(); await page.waitForFunction(() => !document.querySelector('[data-novie-ask]'), null, { timeout: 15_000 });
          if (on) { await wait(1300); const l = await it.look(); check(!l.yellow, `${at}: denied: no yellow any more`, l); await it.shot(`answered-${big ? 200 : 100}-${words.split(' ')[0].slice(1)}`); await wait(5000); if (size.h > 640 && !big) check((await it.look()).free > 100, `${at}: and the top is free again`); }
          check(!it.wrong.length, `${at}: no errors`, it.wrong);
        } finally { await it.end(); }
      }
      const at = `question/${size.name}/${big ? 200 : 100} %/${words.split(' ')[0]}`, plain = (x) => x?.map((v) => v.join(' ')).join();
      check(seen[true].moves.join('|') === seen[false].moves.join('|') || seen[true].moves.length === 1, `${at}: nothing moves under his finger that doesn't without the dots`, [seen[true].moves, seen[false].moves]);
      check(plain(seen[true].reach) === plain(seen[false].reach), `${at}: Allow and Deny are to the pixel where they are without the dots, and in reach as there`, seen); if (size.phone) check(plain(seen[true].typing) === plain(seen[false].typing), `${at}: with the keyboard open too`, [seen[true].typing, seen[false].typing]);
    } finally { if (from !== browser) await from.close(); }
  };

  // Where there is less room without a question: the keyboard, a phone on its side, a small one.
  const low = async () => {
    const it = await open(PHONE), { page } = it, free = async () => (await it.look()).free, plain = async (what) => { const l = await it.look(); check(l.free === 0 && l.drawn && !l.strong.length, `low: ${what}: nothing is kept free, the picture is there, every word can be read`, l); };
    try {
      check(await free() === 243, 'low: upright the talk leaves its top free', await free());
      await page.locator('[data-novie-box]').focus(); await openKeyboard(page, 516); await wait(1500); await plain('the keyboard'); await it.shot('low-keyboard');
      await openKeyboard(page, 0); await wait(3500); check(await free() === 243, 'low: it is free again when the keyboard is gone', await free());
      await page.setViewportSize({ width: 852, height: 393 }); await wait(1500); await plain('on its side'); await it.shot('low-side');
      check(!it.wrong.length, 'low: no errors', it.wrong);
    } finally { await it.end(); }
  };
  /** For him to look at: a long talk at its top, in its middle, and its end with her question. */
  const long = (scheme) => async () => {
    const many = Array.from({ length: 9 }, (_, i) => TALK(false).map((m) => ({ ...m, message: `${m.message}-${i}`, at: new Date(Date.parse(m.at) - (8 - i) * 7200_000).toISOString() }))).flat();
    const it = await open({ name: '390-look', w: 390, h: 844, phone: true }, { scheme, set: { history: many, ...doing('reading') } }), { page } = it, to = (y) => page.evaluate((v) => { const e = document.querySelector('.nt-scroll'); e.scrollTop = v < 0 ? e.scrollHeight : e.scrollHeight * v; }, y);
    try {
      await page.locator('[data-moving-background="read"]').waitFor({ state: 'attached', timeout: 25_000 }); await wait(2500); await it.shot('end');
      await to(0); await wait(700); await it.shot('top'); await to(0.4); await wait(700); await it.shot('middle'); const l = await it.look(); check(!l.strong.length && l.lines > 3, `look/${scheme}: in the middle every word can be read`, l);
      // No jump: from one drawing to the next the picture under the words goes with the finger or a little at a time.
      const n = await page.evaluate(async () => { const e = document.querySelector('.nt-scroll'), from = window.qa.pictures; for (let i = 0; i < 60; i += 1) { e.scrollTop += 7; await new Promise((ok) => { requestAnimationFrame(ok); }); } return window.qa.pictures - from; }); check(n <= 62, `look/${scheme}: sixty steps of the finger, ${n} drawings`, n);
      await to(-1); await it.says(doing(null)); await wait(500); await it.say('#command'); await page.locator('[data-novie-ask]').waitFor({ timeout: 15_000 }); await wait(3000); await it.shot('question'); check(!(await it.look()).strong.length, `look/${scheme}: her question, and every word can be read`); check(!it.wrong.length, `look/${scheme}: no errors`, it.wrong);
    } finally { await it.end(); }
  };

  /** The free top goes when her question comes. At the end of the talk nothing moves by that; at its top the words stay under his finger; and a press where "Allow" has just come allows nothing. */
  const goes = (where) => async () => {
    const it = await open(PHONE, { set: { history: where === 'a short talk' ? TALK(false).slice(0, 2) : Array.from({ length: 9 }, (_, i) => TALK(false).map((m) => ({ ...m, message: `${m.message}-${i}` }))).flat() } }), { page } = it, at = `goes/${where}`;
    try {
      check((await it.look()).free === 243, `${at}: before it the top is free`); await it.say('#long #command'); await page.evaluate((top) => { if (top) document.querySelector('.nt-scroll').scrollTop = 0; window.line = [...document.querySelectorAll('.nt-col [data-line]')].find((e) => { const r = e.getBoundingClientRect(); return top ? r.top > 100 : r.bottom > 200; }); window.tops = []; const step = () => { if (window.line?.isConnected) window.tops.push([!!document.querySelector('[data-novie-ask]'), Math.round(window.line.getBoundingClientRect().top)]); if (window.tops.length < 400) requestAnimationFrame(step); }; step(); }, where === 'its top');
      await page.waitForFunction(() => document.querySelector('[data-novie-allow]'), null, { polling: 'raf', timeout: 15_000 });
      const spot = await page.evaluate(() => { const b = document.querySelector('[data-novie-allow]').getBoundingClientRect(); return [b.left + b.width / 2, b.top + b.height / 2]; });
      if (where !== 'its top') await page.touchscreen.tap(...spot); else await page.touchscreen.tap(196, 420);
      await wait(1500); check(await page.locator('[data-novie-ask]').count() === 1 && await page.locator('[data-novie-answered]').count() === 0, `${at}: a press in that moment answers nothing`);
      if (where === 'its top') { const after = await page.evaluate(() => [...new Set(window.tops.map((x) => x[1]))]); check(after.length === 1, `${at}: the words stay where he reads them`, after); await page.evaluate(() => { document.querySelector('.nt-scroll').scrollTop = 400; }); await wait(300); check((await it.look()).free === 0, `${at}: further down the free top has gone`); }
      else check((await it.look()).free === 0, `${at}: and it has gone`);
      if (where === 'a long talk') { // answered, she goes on, and the free top comes back by itself: the end stays the end, and the dots know where the words stand
        await page.locator('[data-novie-deny]').scrollIntoViewIfNeeded(); await wait(700); await page.locator('[data-novie-deny]').click(); await page.locator('[data-novie-live]').waitFor({ state: 'detached', timeout: 20_000 }); await wait(600);
        const end = () => page.evaluate(() => { const e = document.querySelector('.nt-scroll'), l = [...document.querySelectorAll('.nt-col [data-line]')].at(-1); return [Math.round(e.scrollHeight - e.scrollTop - e.clientHeight), Math.round(l.getBoundingClientRect().bottom)]; }), was = await end(), before = (await it.look()).free;
        await wait(3500); const is = await end(), l = await it.look(); check(before === 0 && l.free === 243 && is[0] < 2 && Math.abs(is[1] - was[1]) <= 1, `${at}: the free top comes back, and the newest words stay where they are`, { before, free: l.free, was, is }); check(!l.strong.length, `${at}: and the dots behind them are faint`, l.strong);
      }
      check(!it.wrong.length, `${at}: no errors`, it.wrong);
    } finally { await it.end(); }
  };
  /** After a fast scroll: how long until the dots are drawn for the place where it has stopped. */
  const swipe = async () => {
    const many = Array.from({ length: 12 }, (_, i) => TALK(false).map((m) => ({ ...m, message: `${m.message}-${i}` }))).flat(), it = await open({ name: '390-swipe', w: 390, h: 844 }, { set: { history: many, ...doing('reading') } }), { page } = it, late = [];
    try {
      await page.locator('[data-moving-background="read"]').waitFor({ state: 'attached', timeout: 25_000 }); await page.mouse.move(195, 420);
      for (let i = 0; i < 12; i += 1) {
        await page.evaluate(() => { window.qa.log = []; window.moves = []; const e = document.querySelector('.nt-scroll'); e.onscroll = () => window.moves.push([performance.now(), e.scrollTop]); });
        for (let k = 0; k < 6; k += 1) await page.mouse.wheel(0, i % 2 ? 180 : -180); await wait(700);
        late.push(await page.evaluate(() => { const last = window.moves.at(-1); if (!last) return null; const right = window.qa.log.find(([t, y]) => t >= last[0] && Math.abs(y - last[1]) < 1); return right ? Math.round(right[0] - last[0]) : -1; }));
      }
      const ms = late.filter((x) => x !== null); check(ms.length > 6 && ms.every((x) => x >= 0 && x <= 100), `swipe: the dots are drawn for the last place after ${ms.join(', ')} ms`, late);
    } finally { await it.end(); }
  };

  /** The keyboard comes and goes: he finds the same words at the same height, wherever he was. */
  const returns = async () => {
    const it = await open(PHONE, { set: { history: Array.from({ length: 9 }, (_, i) => TALK(false).map((m) => ({ ...m, message: `${m.message}-${i}` }))).flat() } }), { page } = it;
    try {
      for (const place of [0, 100, 260, 700]) {
        await page.evaluate((y) => { document.querySelector('.nt-scroll').scrollTop = y; }, place); await wait(500);
        const where = () => page.evaluate(() => { const s = document.querySelector('.nt-scroll'); return [Math.round(s.scrollTop), Math.round(document.querySelector('.nt-col [data-line]').getBoundingClientRect().top)]; }), was = await where();
        for (let twice = 0; twice < 2; twice += 1) { await page.locator('[data-novie-box]').focus(); await openKeyboard(page, 516); await wait(900); await page.evaluate(() => document.activeElement.blur()); await openKeyboard(page, 0); await wait(3200); }
        const is = await where(); check(Math.abs(is[0] - was[0]) <= 1 && Math.abs(is[1] - was[1]) <= 1, `returns/${place}: the same words at the same height after the keyboard`, [was, is]);
      }
      check(!it.wrong.length, 'returns: no errors', it.wrong);
    } finally { await it.end(); }
  };
  /** He scrolls while the keyboard is open: then that is his place, with the dots as without them. */
  const stays = async () => {
    const went = {}, seen = {};
    for (const on of [false, true]) {
      const it = await open(PHONE, { on, set: { history: Array.from({ length: 9 }, (_, i) => TALK(false).map((m) => ({ ...m, message: `${m.message}-${i}` }))).flat() } }), { page } = it;
      try {
        const line = () => page.evaluate(() => { const l = window.line ??= [...document.querySelectorAll('.nt-col [data-line]')].find((e) => e.getBoundingClientRect().top > 100); return [Math.round(l.getBoundingClientRect().top), Math.round(document.querySelector('.nt-scroll').getBoundingClientRect().top)]; });
        await page.evaluate(() => { document.querySelector('.nt-scroll').scrollTop = 260; }); await wait(400); await page.locator('[data-novie-box]').focus(); await openKeyboard(page, 516); await wait(900); await page.evaluate(() => { document.querySelector('.nt-scroll').scrollTop += 500; }); await wait(400);
        const was = await line(); await page.evaluate(() => document.activeElement.blur()); await openKeyboard(page, 0); await wait(3200); const is = await line(); went[on] = is[0] - was[0]; seen[on] = { was, is };
      } finally { await it.end(); }
    }
    console.log(`     stays: ${went[true]} px with the dots, ${went[false]} without`); check(Math.abs(went[true] - went[false]) <= 1, 'returns: scrolled while the keyboard was open, he stays there as he does without the dots', seen);
  };
  /** The talk still scrolls by itself (a swipe, or the way to the end) when the free top is due: it waits until that is over, and stops nothing. */
  const drifts = async () => {
    const it = await open(PHONE, { set: { history: Array.from({ length: 12 }, (_, i) => TALK(false).map((m) => ({ ...m, message: `${m.message}-${i}` }))).flat() } }), { page } = it;
    try {
      await page.evaluate(() => { document.querySelector('.nt-scroll').scrollTop = 700; }); await wait(400); await page.locator('[data-novie-box]').focus(); await openKeyboard(page, 516); await wait(900); await page.evaluate(() => document.activeElement.blur()); await openKeyboard(page, 0); await wait(300);
      const said = await page.evaluate(() => new Promise((ok) => { const e = document.querySelector('.nt-scroll'), from = performance.now(); let was = e.scrollTop, most = 0, n = 0; const step = () => { most = Math.max(most, Math.abs(e.scrollTop - was)); if (performance.now() - from > 3400) { ok([n, Math.round(most)]); return; } e.scrollTop += 2; was = e.scrollTop; n += 1; requestAnimationFrame(step); }; step(); }));
      check(said[0] > 40 && said[1] <= 3, `drifts: ${said[0]} steps of the talk, and nothing jumps while it goes on`, said); await wait(3200); check((await it.look()).free === 243, 'drifts: and once it is quiet the top is free again'); check(!it.wrong.length, 'drifts: no errors', it.wrong);
    } finally { await it.end(); }
  };
  /** What stands in the fade at the top doesn't count as seen. And the planted fault: with the strip over the fade taken away it does, or this check would prove nothing. */
  const fades = (size) => async () => {
    const said = {};
    for (const on of [false, true]) {
      const it = await open(size), { page } = it;
      try {
        if (!on) await page.evaluate(() => { document.querySelector('[data-dots-fade]').style.display = 'none'; });
        await it.say('#long #command'); await page.locator('[data-novie-ask]').waitFor({ timeout: 15_000 }); await wait(1200);
        const put = (y) => page.evaluate((to) => { const e = document.querySelector('.nt-scroll'), m = document.querySelector('[data-novie-ask] [data-request-start]'); e.scrollTop += m.getBoundingClientRect().top - e.getBoundingClientRect().top - to; return Math.round(m.getBoundingClientRect().top - e.getBoundingClientRect().top); }, y);
        const waits = () => page.locator('[data-novie-allow]').evaluate((b) => b.matches('[aria-disabled="true"], :disabled'));
        // Another width: nothing of it counts as seen any more. Its beginning stands in the fade then, and nowhere else until the end was seen.
        await put(12); await page.setViewportSize({ width: size.w - 20, height: size.h }); for (let i = 0; i < 8; i += 1) { await put(12); await wait(40); } const y = await put(12); await wait(700); if (on) await it.shot('fade-start');
        await page.evaluate(() => document.querySelector('[data-novie-end]').scrollIntoView({ block: 'center' })); await wait(700); said[on] = [y, await waits()];
        if (on) { await put(30); await wait(700); check(!(await waits()), `fade/${size.name}: below the fade it counts, and Allow is there`); }
        check(!it.wrong.length, `fade/${size.name}: no errors`, it.wrong);
      } finally { await it.end(); }
    }
    check(said[true][1] === true, `fade/${size.name}: its beginning ${said[true][0]} px below the edge, in the fade: Allow still waits`, said); check(said[false][1] === false, `fade/${size.name}: the planted fault, no strip: it counts there, so the strip is what keeps Allow waiting`, said);
  };
  /** "It begins further up": pressed, the beginning stands at the top of the talk, as without the dots or right below the strip, and it counts. */
  const begins = (size) => async () => {
    const at = `begins/${size.name}`, seen = {};
    for (const on of [false, true]) {
      const it = await open(size, { on }), { page } = it;
      try {
        await it.say('#long #command'); await page.locator('[data-novie-ask]').waitFor({ timeout: 15_000 }); await wait(1000);
        // Another width while its middle is in view: neither end counts any more. Then its end, and the line that leads up.
        await page.evaluate(() => { const e = document.querySelector('.nt-scroll'); e.scrollTop += 1500; }); await wait(200); await page.setViewportSize({ width: size.w - 20, height: size.h }); await wait(500);
        await page.evaluate(() => document.querySelector('[data-novie-end]').scrollIntoView({ block: 'center' })); await page.locator('[data-novie-more="above"]').waitFor({ timeout: 8000 }); await wait(700); await page.locator('[data-novie-more="above"]').click(); await wait(900);
        seen[on] = await page.evaluate(() => [Math.round(document.querySelector('[data-novie-ask] [data-request-start]').getBoundingClientRect().top - (document.querySelector('.nt-up') ?? document.querySelector('header.nt-bar') ?? document.querySelector('.top')).getBoundingClientRect().bottom), !document.querySelector('[data-novie-allow]').matches('[aria-disabled="true"], :disabled')]);
        if (on) await it.shot('begins'); check(!it.wrong.length, `${at}: no errors`, it.wrong);
      } finally { await it.end(); }
    }
    check(seen[true][0] >= 20 && seen[true][0] <= Math.max(60, seen[false][0]) && seen[true][1], `${at}: its beginning is ${seen[true][0]} px below the header, ${seen[false][0]} without the dots, and Allow is there`, seen);
  };
  /** They come while her question stands already: a slow line, or switched on in Settings. Nothing of it moves. */
  const late = (how) => async () => {
    const slow = how === 'a slow line', it = await open(PHONE, { on: slow ? 'later' : false, before: slow ? (ctx) => ctx.route(/NovieDots[^/]*\.js/, async (route) => { await wait(6000); await route.continue(); }) : undefined }), { page } = it, at = `late/${how}`;
    const places = () => page.evaluate(() => ['allow', 'deny'].map((n) => { const x = document.querySelector(`[data-novie-${n}]`).getBoundingClientRect(); return [x.left, x.top, x.width, x.height].join(); }).join(' '));
    try {
      await it.say('#command'); await page.locator('[data-novie-ask]').waitFor({ timeout: 15_000 }); await wait(1200); const was = await places(); check(await page.locator('[data-dots]').count() === 0, `${at}: the question is there first`);
      // From Settings her page is opened anew, and her question comes to its place in a moment or two: the same way first without touching the switch.
      const visit = async (turns) => {
        await page.evaluate(() => { window.location.hash = '#/settings/appearance'; }); const sw = page.locator('[data-testid="settings-moving-background"]'); await sw.waitFor({ timeout: 15_000 }); await sw.scrollIntoViewIfNeeded(); if (turns) await sw.tap();
        await page.evaluate(() => { window.location.hash = '#/agents'; }); await page.locator('[data-novie-ask]').waitFor({ timeout: 15_000 }); const all = []; for (let i = 0; i < 30; i += 1) { all.push(await places()); await wait(80); } return all;
      };
      const plain = slow ? [was] : await visit(false), all = slow ? [] : await visit(true);
      await page.locator('[data-dots="back"]').waitFor({ state: 'attached', timeout: 15_000 }); for (let i = 0; i < 25; i += 1) { all.push(await places()); await wait(100); }
      const tops = (list) => list.flatMap((x) => x.split(' ').map((b) => Number(b.split(',')[1]))), near = [Math.min(...tops(plain)) - 0.5, Math.max(...tops(plain)) + 0.5]; // her page glides in by a few px, with the dots and without
      check(tops(all).every((y) => y >= near[0] && y <= near[1]) && all.at(-1) === plain.at(-1), `${at}: Allow and Deny stay on the pixel`, { was, plain: [...new Set(plain)], all: [...new Set(all)] }); check((await it.look()).yellow > 4, `${at}: and the dots are there`); check(!it.wrong.length, `${at}: no errors`, it.wrong);
    } finally { await it.end(); }
  };
  /** A long answer comes in, on a processor slowed down four times: what the page's own frames cost with the dots and without. */
  const writes = async () => {
    const cost = {};
    for (const on of [false, true]) {
      const it = await open(PHONE, { on, set: { history: Array.from({ length: 9 }, (_, i) => TALK(false).map((m) => ({ ...m, message: `${m.message}-${i}` }))).flat() } }), { page } = it;
      try {
        if (!WEBKIT) await (await it.ctx.newCDPSession(page)).send('Emulation.setCPUThrottlingRate', { rate: 4 });
        await page.evaluate(() => { window.frames2 = []; window.words2 = []; let reads = 0; const rects = Range.prototype.getClientRects; Range.prototype.getClientRects = function (...a) { reads += 1; return rects.apply(this, a); }; const raf = window.requestAnimationFrame.bind(window); window.requestAnimationFrame = (f) => raf((t) => { const from = performance.now(), n = reads; f(t); const ms = performance.now() - from; window.frames2.push(ms); if (reads > n) window.words2.push(ms); }); });
        await it.say('#slow please'); await page.locator('[data-novie-live] [data-novie-words]').waitFor({ timeout: 15_000 }); await wait(1500);
        cost[on] = await page.evaluate(async () => { window.frames2 = []; window.words2 = []; const from = performance.now(), n = document.querySelector('[data-novie-live]')?.innerText.length ?? 0; await new Promise((ok) => { setTimeout(ok, 5000); }); const f = window.frames2.sort((a, b) => a - b), s = (performance.now() - from) / 1000; return { ms: Math.round(f.reduce((a, b) => a + b, 0) / s), most: Math.round(f.at(-1) ?? 0), words: window.words2.sort((a, b) => a - b)[window.words2.length >> 1] ?? 0, times: Math.round(window.words2.length / s), letters: (document.querySelector('[data-novie-live]')?.innerText.length ?? 0) - n }; });
      } finally { await it.end(); }
    }
    console.log(`     writes: in each second ${cost[true].ms} ms of frames with the dots, ${cost[false].ms} without; the longest ${cost[true].most} ms; ${cost[true].letters} and ${cost[false].letters} letters came in`); console.log(`     writes: where the words stand is measured ${cost[true].times} times a second, ${cost[true].words.toFixed(1)} ms each in the middle`); check(cost[true].words <= 4, 'writes: measuring the words takes no more than 4 ms', cost[true].words); check(cost[true].letters > 20 && cost[true].ms < 300, 'writes: the dots leave most of the processor to the answer', cost);
  };
  /** His finger: the dots make way where there is only ground. It presses nothing, holds nothing back, and two fingers zoom as ever. */
  const finger = (size) => async () => {
    const it = await open(size, { set: { history: Array.from({ length: 9 }, (_, i) => TALK(false).map((m) => ({ ...m, message: `${m.message}-${i}` }))).flat() } }), { page } = it, at = `finger/${size.name}`;
    // What is drawn in a circle around a place.
    const near = (x, y) => page.evaluate(([px, py]) => { const c = document.querySelector('[data-dots="back"]'), b = c.getBoundingClientRect(), k = c.width / b.width, d = c.getContext('2d').getImageData(Math.round((px - b.left - 18) * k), Math.round((py - b.top - 18) * k), Math.round(36 * k), Math.round(36 * k)).data; let n = 0; for (let i = 3; i < d.length; i += 4) n += d[i]; return Math.round(n / 255); }, [x, y]);
    // A touch as the page hears it, in every engine; what a real one does on the glass comes below, in Chromium.
    const touch = (type, points, x, y) => page.evaluate(([t, ps, cx, cy]) => { const on = document.elementFromPoint(cx, cy), e = new Event(t, { bubbles: true, cancelable: true }), make = ([a, b]) => ({ clientX: a, clientY: b, identifier: 0, target: on }); Object.defineProperty(e, 'touches', { value: ps.map(make) }); Object.defineProperty(e, 'changedTouches', { value: [make([cx, cy])] }); on.dispatchEvent(e); return e.defaultPrevented; }, [type, points, x, y]);
    try {
      await page.evaluate(() => { document.querySelector('.nt-scroll').scrollTop = 0; window.pressed = 0; document.addEventListener('click', () => { window.pressed += 1; }, true); }); await wait(1500); await settled(page);
      // The fullest place of the picture that is only ground.
      const spot = await page.evaluate(() => { const c = document.querySelector('[data-dots="back"]'), b = c.getBoundingClientRect(), k = c.width / b.width, g = c.getContext('2d'), s = document.querySelector('.nt-scroll').getBoundingClientRect(); let best = null, most = 0; for (let py = s.top + 50; py < s.bottom - 120; py += 14) for (let px = b.left + 40; px < b.right - 40; px += 14) { const e = document.elementFromPoint(px, py); if (!e || !e.closest('.nt') || e.closest('button, a, .msg-u, .nt-foot-run, .nt-bar')) continue; const d = g.getImageData(Math.round((px - b.left - 18) * k), Math.round((py - b.top - 18) * k), Math.round(36 * k), Math.round(36 * k)).data; let n = 0; for (let i = 3; i < d.length; i += 4) n += d[i]; if (n > most) { most = n; best = [Math.round(px), Math.round(py)]; } } return best; }), [x, y] = spot, before = await near(x, y);
      let held = await touch('touchstart', [[x, y]], x, y); for (let i = 0; i < 14; i += 1) { held = await touch('touchmove', [[x + (i % 3), y]], x, y) || held; await wait(40); }
      const under = await near(x, y); check(before > 60 && under < before / 2, `${at}: the dots make way, ${before} then ${under}`); check(!held, `${at}: nothing is held back`); await it.shot('finger'); await touch('touchend', [], x, y); check(await settled(page), `${at}: they come back and it stops`); const after = await near(x, y); check(Math.abs(after - before) < before * 0.2, `${at}: as before, ${after}`);
      // On a message of his, a link and the strip at the top: nothing.
      const count = () => page.evaluate(() => window.qa.pictures); await page.evaluate(() => { document.querySelector('.nt-scroll').scrollTop = 0; }); await settled(page);
      for (const [what, q] of [['a message of his', '.nt-col .msg-u'], ['a link', '.nt-col a'], ['the message box', '.nt-box textarea'], ['a button', '.nt-foot-run button']]) {
        const on = await page.evaluate((sel) => { for (const e of document.querySelectorAll(sel)) { e.scrollIntoView({ block: 'center' }); const b = e.getClientRects()[0]; if (!b) continue; const p = [b.left + b.width / 2, b.top + b.height / 2]; if (e.contains(document.elementFromPoint(...p))) return p; } return null; }, q);
        await wait(300); await settled(page); if (!on) { check(false, `${at}: ${what} is there`); continue; } const n = await count(); await touch('touchstart', [on], ...on); await wait(400); check(await count() === n, `${at}: on ${what} nothing stirs`); await touch('touchend', [], ...on); await wait(100);
      }
      await page.evaluate(() => { document.querySelector('.nt-scroll').scrollTop = 0; }); await wait(300); await settled(page);
      const top = await page.evaluate(() => document.querySelector('.nt-scroll').getBoundingClientRect().top + 10), n = await count(); await touch('touchstart', [[x, top]], x, top); await wait(400); check(await count() === n, `${at}: in the fade nothing stirs`); await touch('touchend', [], x, top); await wait(100);
      const two = await count(); await touch('touchstart', [[x, y], [x + 60, y + 60]], x, y); await wait(400); check(await count() === two, `${at}: two fingers move no dots`); await touch('touchend', [], x, y); await wait(400);
      if (!WEBKIT && size.phone) {
        const cdp = await it.ctx.newCDPSession(page), send = (type, points) => cdp.send('Input.dispatchTouchEvent', { type, touchPoints: points.map(([px, py]) => ({ x: px, y: py })) });
        // On the glass, sideways from free ground over a button and off it again.
        await page.evaluate(() => { document.querySelector('.nt-scroll').scrollTop = 900; }); await page.locator('[data-novie-jump="end"]').waitFor({ timeout: 8000 }); await wait(500); const b = await page.locator('[data-novie-jump="end"]').boundingBox(), by = b.y + b.height / 2; await page.evaluate(() => { window.pressed = 0; }); const was = await page.evaluate(() => document.querySelector('.nt-scroll').scrollTop);
        await send('touchStart', [[20, by]]); for (let px = 20; px <= size.w - 8; px += 14) { await send('touchMove', [[px, by]]); await wait(12); } await send('touchMove', [[b.x + b.width / 2, by]]); await send('touchEnd', []); await wait(700);
        check(await page.evaluate(() => window.pressed) === 0 && Math.abs(await page.evaluate(() => document.querySelector('.nt-scroll').scrollTop) - was) < 3, `${at}: a stroke from free ground over a button presses nothing`);
        // Up and down it scrolls, as ever, and the dots go along.
        const [from, startY] = await page.evaluate(() => { const f = document.querySelector('.nt-foot-run')?.getBoundingClientRect().top ?? innerHeight, j = document.querySelector('[data-novie-ways][data-up]')?.getBoundingClientRect().top ?? f; return [document.querySelector('.nt-scroll').scrollTop, Math.min(500, Math.floor(Math.min(f, j) - 16))]; });
        await send('touchStart', [[x, startY]]); for (let py = startY; py >= startY - 240; py -= 16) { await send('touchMove', [[x, py]]); await wait(12); } await send('touchEnd', []); await wait(900); const moved = await page.evaluate(() => document.querySelector('.nt-scroll').scrollTop) - from; check(moved > 150, `${at}: scrolling goes on under it, ${moved} px`);
        const wide = () => page.evaluate(() => window.visualViewport.scale); const pinch = async (p, c) => { const put = (type, half) => c.send('Input.dispatchTouchEvent', { type, touchPoints: half === null ? [] : [{ x: size.w / 2 - half, y: 400, id: 1 }, { x: size.w / 2 + half, y: 400, id: 2 }] }); await put('touchStart', 30); for (let half = 30; half <= 140; half += 10) { await put('touchMove', half); await wait(16); } await put('touchEnd', null); await wait(700); return p.evaluate(() => window.visualViewport.scale); };
        const with60 = await pinch(page, cdp); let without = null; const plain = await open(size, { on: false }); try { check(await page.evaluate(PANS) === await plain.page.evaluate(PANS), `${at}: the page says the same about panning and zooming as without the dots`); /* As the page is opened: what a touch brings along later is the page's own, with the dots and without. */ const more = await page.evaluate(() => window.hearsFirst), had = await plain.page.evaluate(() => window.hearsFirst.slice()), extra = more.filter((x) => { const i = had.indexOf(x); if (i < 0) return true; had.splice(i, 1); return false; }); check(!extra.some((x) => /^(touch|gesture|wheel)/.test(x)), `${at}: no listener of the dots could hold a touch back`, extra); without = await pinch(plain.page, await plain.ctx.newCDPSession(plain.page)); } finally { await plain.end(); }
        check(with60 > 1.3 && Math.abs(with60 - without) < 0.05, `${at}: two fingers zoom as without the dots, ${with60.toFixed(2)} and ${without.toFixed(2)}`); await cdp.send('Emulation.setPageScaleFactor', { pageScaleFactor: 1 }).catch(() => {}); await wait(500);
      }
      check(await settled(page), `${at}: no loop is left`);
      if (!size.phone) { // a mouse moves them without a press; at rest it lets them stop
        const n = await count(); await page.mouse.move(x - 40, y); await page.mouse.move(x, y, { steps: 6 }); await wait(300); check(await count() > n + 3, `${at}: a mouse moves the dots`); await wait(4500); const m = await count(); await wait(3000); check(await count() === m, `${at}: a mouse that rests there lets them stop`);
      }
      // While her question stands there is no finger, not even beside the card.
      await page.evaluate(() => { const e = document.querySelector('.nt-scroll'); e.scrollTop = e.scrollHeight; }); await it.say('#command'); await page.locator('[data-novie-ask]').waitFor({ timeout: 15_000 }); await wait(3500);
      const free = await page.evaluate(() => { const s = document.querySelector('.nt-scroll').getBoundingClientRect(); for (let py = s.top + 60; py < s.bottom - 40; py += 12) for (let px = 60; px < s.right - 60; px += 20) { const e = document.elementFromPoint(px, py); if (e && e.closest('.nt') && !e.closest('button, a, .msg-u, [data-approval], .nt-foot-run')) return [px, py]; } return null; });
      if (free) { const a = await near(...free); await touch('touchstart', [free], ...free); for (let i = 0; i < 12; i += 1) { await touch('touchmove', [[free[0] + i % 2, free[1]]], ...free); await wait(50); } const z = await near(...free); check(z >= a * 0.7 - 6, `${at}: beside her question the dots stay where they are, ${a} then ${z}`); await touch('touchend', [], ...free); }
      check(await page.locator('[data-novie-ask]').count() === 1 && await page.locator('[data-novie-answered]').count() === 0, `${at}: and nothing is answered`); check(!it.wrong.length, `${at}: no errors`, it.wrong);
    } finally { await it.end(); }
  };
  /** What a finger costs while he scrolls, on a processor slowed down four times: without the dots, with them and no finger on them (it begins on a message of his), and with one. */
  const strokes = async () => {
    const said = {};
    for (const [how, on] of [['no dots', false], ['dots', true], ['a finger on them', true]]) {
      const it = await open(PHONE, { on, set: { history: Array.from({ length: 12 }, (_, i) => TALK(false).map((m) => ({ ...m, message: `${m.message}-${i}` }))).flat() } }), { page } = it;
      try {
        const cdp = await it.ctx.newCDPSession(page); await cdp.send('Emulation.setCPUThrottlingRate', { rate: 4 }); await wait(1500);
        await page.evaluate(() => { window.gaps = []; window.cost = []; let was = 0; const raf = window.requestAnimationFrame.bind(window), tick = (t) => { if (window.goes && was) window.gaps.push(t - was); was = t; raf(tick); }; raf(tick); window.requestAnimationFrame = (f) => raf((t) => { const n = window.qa.pictures, from = performance.now(); f(t); if (window.goes && window.qa.pictures > n) window.cost.push(performance.now() - from); }); });
        const n = await page.evaluate(() => window.qa.pictures), top = () => page.evaluate(() => document.querySelector('.nt-scroll').scrollTop), from = await top(); let way = 0;
        for (let k = 0; k < 5; k += 1) {
          const x = await page.evaluate((hold) => { for (let y = 600; y > 420; y -= 6) for (let px = 30; px < 380; px += 12) { const e = document.elementFromPoint(px, y); if (!e?.closest('.nt-scroll') || e.closest('a, button')) continue; if (hold ? !!e.closest('.msg-u') : !e.closest('.msg-u')) return [px, y]; } return null; }, how === 'dots'), [px, py] = x ?? [196, 600], send = (type, y) => cdp.send('Input.dispatchTouchEvent', { type, touchPoints: y === null ? [] : [{ x: px, y }] }), was = await top();
          await page.evaluate(() => { window.goes = true; }); await send('touchStart', py); for (let i = 1; i <= 40; i += 1) { await send('touchMove', py - i * (k % 2 ? 6 : -6)); await wait(8); } await send('touchEnd', null); await page.evaluate(() => { window.goes = false; }); await wait(500); way += Math.abs(await top() - was);
        }
        said[how] = await page.evaluate(() => { const at = (list, p) => { const s = [...list].sort((a, b) => a - b); return Math.round((s[Math.floor(s.length * p)] ?? 0) * 10) / 10; }; return { gap: at(window.gaps, 0.5), late: at(window.gaps, 0.95), cost: at(window.cost, 0.5), most: at(window.cost, 0.95), pictures: window.cost.length, frames: window.gaps.length }; }); said[how].way = Math.round(way); void n; void from;
      } finally { await it.end(); }
    }
    for (const [how, v] of Object.entries(said)) console.log(`     stroke, ${how}: ${v.gap} ms from frame to frame in the middle, ${v.late} at most for 95 of 100; ${v.pictures} pictures in ${v.frames} frames, ${v.cost} ms each, ${v.most} for 95 of 100; ${v.way} px scrolled`);
    check(said['a finger on them'].way > 600 && said['a finger on them'].gap <= said.dots.gap * 1.25 && said['a finger on them'].late <= Math.max(34, said.dots.late * 1.25), 'stroke: scrolling keeps its rhythm with a finger on the dots', said);
  };
  /** For him to look at: every picture, large, dark and light. And each ends above the first words, with none of its bright dots in or beside them. */
  const gallery = (scheme, size = { name: '390-v60', w: 390, h: 844, phone: true, dpr: 3 }) => async () => {
    const it = await open(size, { scheme }), { page } = it, shot = it.shot;
    it.shot = async (what) => {
      let most = 0; for (let i = 0; i < 8; i += 1) { most = Math.max(most, await page.evaluate(() => {
        const s = document.querySelector('.nt-scroll'), words = [...document.querySelectorAll('.nt-col .nt-day, .nt-col [data-line]')].map((e) => e.getBoundingClientRect().top), first = Math.min(...words), c = document.querySelector('[data-dots="back"]'), b = c.getBoundingClientRect(), k = c.width / b.width;
        if (s.scrollTop > 1) return -1; const d = c.getContext('2d').getImageData(0, Math.round((first - b.top - 2) * k), c.width, Math.round(90 * k)).data; let n = 0; for (let j = 3; j < d.length; j += 4) if (d[j] > 115) n += 1; return Math.round(n / k / k); })); await wait(150); }
      check(most >= 0 && most < 12, `gallery/${size.name}/${scheme}: the ${what} ends above the words, ${most} bright px among them`); await shot(what);
    };
    try {
      await page.evaluate(() => { document.querySelector('.nt-scroll').scrollTop = 0; }); await settled(page); await it.shot('sun');
      for (const [step, picture] of [['reading', 'read'], ['writing', 'write'], ['planning', 'weigh'], ['searching', 'look'], ['terminal', 'code'], ['listening', 'voice']]) { await it.says(doing(step)); await page.locator(`[data-moving-background="${picture}"]`).waitFor({ state: 'attached', timeout: 25_000 }); await wait(3200); await it.shot(picture); }
      await it.says({ doing: null, novie: 'asleep', wakes: Date.now() + 3_600_000 }); await page.locator('[data-moving-background="sleep"]').waitFor({ state: 'attached', timeout: 25_000 }); await wait(2500); await it.shot('boat'); check(!it.wrong.length, `gallery/${scheme}: no errors`, it.wrong);
    } finally { await it.end(); }
  };
  // The most important one: at rest nothing is drawn, for a whole minute, in every state.
  const rest = (what, before, more) => async () => {
    const it = await open(PHONE, more), { page } = it;
    try {
      await before(it); await wait(6000); const n = await page.evaluate(() => window.qa.pictures); await wait(REST_MS); const drawn = await page.evaluate(() => window.qa.pictures) - n;
      check(drawn === 0, `rest: ${what}: ${drawn} pictures in ${REST_MS / 1000} s`); check((await it.look()).drawn, `rest: ${what}: and it is there`);
    } finally { await it.end(); }
  };
  // While her question stands the sky turns, slowly. Its two answers don't move by a pixel. What it costs, on a processor slowed down four times.
  const sky = (size) => async () => {
    const it = await open(size), { page } = it, at = `sky/${size.name}`;
    try {
      await page.evaluate(() => { window.cost = []; const raf = window.requestAnimationFrame.bind(window); window.requestAnimationFrame = (f) => raf((t) => { const n = window.qa.pictures, from = performance.now(); f(t); if (window.qa.pictures > n) window.cost.push(performance.now() - from); }); });
      await it.say('#command'); await page.locator('[data-novie-ask]').waitFor({ timeout: 15_000 }); await wait(4000); await it.shot('sky-1');
      const star = () => page.evaluate(() => { const c = document.querySelector('[data-dots="back"]'), d = c.getContext('2d').getImageData(0, 0, c.width, c.height).data; let n = 0, x = 0, y = 0; for (let i = 0; i < d.length; i += 4) if (d[i + 3] > 130 && d[i] - d[i + 2] > 60 && d[i + 1] - d[i + 2] > 30) { n += 1; x += (i / 4) % c.width; y += Math.floor(i / 4 / c.width); } return n ? [x / n / 2, y / n / 2].map((v) => Math.round(v * 10) / 10) : null; });
      const tops = new Set(), a = await star();
      for (let i = 0; i < 40; i += 1) { tops.add(await page.evaluate(() => ['allow', 'deny'].map((n) => { const r = document.querySelector(`[data-novie-${n}]`).getBoundingClientRect(); return [r.left, r.top, r.width, r.height].join(); }).join(' '))); await wait(200); }
      check(tops.size === 1, `${at}: Allow and Deny stand where they stood, to the pixel`, [...tops]); const b = await star(); check(a && b && Math.hypot(a[0] - b[0], a[1] - b[1]) > 0.1, `${at}: the light has wandered from ${a} to ${b}`); await it.shot('sky-2');
      if (!WEBKIT) { const cdp = await it.ctx.newCDPSession(page); await cdp.send('Emulation.setCPUThrottlingRate', { rate: 4 }); }
      await wait(1000); const from = await page.evaluate(() => { window.cost = []; return window.qa.pictures; }); await wait(20_000); const [n, cost] = await page.evaluate(() => [window.qa.pictures, window.cost.sort((x, y) => x - y)]), per = (n - from) / 20;
      check(per > 5 && per <= 16, `${at}: ${per} pictures in a second`); console.log(`     ${at}: a picture takes ${cost[cost.length >> 1]?.toFixed(1)} ms in the middle, ${cost[Math.floor(cost.length * 0.95)]?.toFixed(1)} ms at most for 95 of 100${WEBKIT ? '' : ', processor slowed down four times'}`);
      check(!it.wrong.length, `${at}: no errors`, it.wrong);
    } finally { await it.end(); }
  };
  const hidden = async () => {
    const it = await open(PHONE), { page } = it;
    try {
      await it.say('#tillstop please'); await page.locator('[data-moving-background="code"][data-works]').waitFor({ state: 'attached', timeout: 15_000 }); await wait(1500);
      const count = () => page.evaluate(() => window.qa.pictures), a = await count(); await wait(2000); const b = await count(); check(b - a > 20 && b - a < 75, `hidden: before, she works and it moves, ${b - a} pictures in two seconds`);
      await page.evaluate(() => { for (const [k, v] of [['hidden', true], ['visibilityState', 'hidden']]) Object.defineProperty(document, k, { configurable: true, get: () => v }); document.dispatchEvent(new Event('visibilitychange')); });
      await wait(300); const c = await count(); await wait(Math.min(REST_MS, 20_000)); check(await count() === c, 'hidden: nothing is drawn');
    } finally { await it.end(); }
  };

  // Ten quick changes of the page, a real step of hers, reduced motion, and then the count in Settings.
  const counting = (reduced) => async () => {
    const it = await open(PHONE, { reduced }), { page } = it, at = `count${reduced ? '/reduced motion' : ''}`;
    try {
      for (let i = 0; i < 10; i += 1) { await page.evaluate((h) => { window.location.hash = h; }, i % 2 ? '#/agents' : '#/diary'); await wait(120 + (i % 3) * 130); }
      await page.locator('[data-moving-background]').waitFor({ state: 'attached', timeout: 10_000 }); await it.say('#search the balcony'); await wait(2500); await it.say('#command'); await page.locator('[data-novie-ask]').waitFor({ timeout: 20_000 }); await wait(1500);
      const settings = async () => { await page.evaluate(() => { window.location.hash = '#/settings/appearance'; }); const r = page.locator('[data-ap-dots]'); await r.waitFor({ timeout: 15_000 }); if (!(await r.locator('[data-dots-counted]').count())) await r.locator('[data-count-dots]').click(); return r.locator('[data-dots-counted]').innerText(); };
      const asked = await settings(); check(/2,400.*2,400/.test(asked) && !/yellow/.test(asked), `${at}: while she asks: ${asked}`); await page.evaluate(() => { window.location.hash = '#/agents'; }); await page.locator('[data-novie-deny]').waitFor({ timeout: 15_000 }); await wait(900);
      await page.locator('[data-novie-deny]').click(); await page.locator('[data-novie-ask]').waitFor({ state: 'detached', timeout: 15_000 }); await wait(2500);
      await page.evaluate(() => { window.location.hash = '#/settings/appearance'; }); const row = page.locator('[data-ap-dots]'); await row.waitFor({ timeout: 15_000 });
      await row.locator('[data-count-dots]').click(); const says = await row.locator('[data-dots-counted]').innerText(); check(/2,400.*2,400/.test(says) && !/yellow/.test(says), `${at}: ${says}`); await row.scrollIntoViewIfNeeded(); await it.shot(`count${reduced ? '-reduced' : ''}`);
      await row.locator('[data-testid="settings-moving-background"]').click(); check(await row.locator('[data-count-dots]').count() === 0, `${at}: switched off, the count goes`); await page.evaluate(() => { window.location.hash = '#/agents'; }); await page.locator('[data-novie-tab="open"]').waitFor({ timeout: 10_000 }); await wait(500);
      check(await page.locator('[data-moving-background], [data-dots]').count() === 0, `${at}: and her page is without it`); check(!it.wrong.length, `${at}: no errors`, it.wrong);
    } finally { await it.end(); }
  };
  const off = async () => {
    const shapes = [];
    for (const on of [false, true]) {
      const it = await open(PHONE, { on });
      try {
        if (!on) { check(await it.page.locator('[data-moving-background], [data-dots]').count() === 0, 'off: nothing of it is on the page'); check(!it.fetched.some((f) => /NovieDots/.test(f)), 'off: nothing of it is fetched', it.fetched.filter((f) => /NovieDots/.test(f))); await it.shot('off'); }
        else check(it.fetched.some((f) => /NovieDots/.test(f)), 'off: and that is seen when it is on, or this check would say nothing');
        shapes.push(await it.page.evaluate(() => { const c = document.querySelector('.nt').cloneNode(true); for (const x of c.querySelectorAll('[data-moving-background], [data-dots-fade]')) x.remove(); for (const a of ['data-dots-top', 'data-dots-on']) c.removeAttribute(a); return c.outerHTML.replace(/ (id|aria-controls|aria-labelledby|aria-describedby|for|style)="[^"]*"/g, '').replace(/\d+:\d\d/g, ''); }));
      } finally { await it.end(); }
    }
    check(shapes[0] === shapes[1], 'off: the rest of the page is the same with and without it', shapes.map((s) => s.length));
  };
  /** Two points drawn for one of the page, and three, on a screen that has three: the same picture at its true size, and what one costs on a processor slowed down four times. */
  const sharp = async () => {
    for (const points of [2, 3]) {
      let changed = 0;
      const it = await open({ name: `sharp-${points}`, w: 390, h: 844, phone: true, dpr: 3 }, { set: doing('reading'), before: (ctx) => ctx.route(/\.js$/, async (route) => { const res = await route.fetch(), body = (await res.text()).replace(/Math\.min\(this\.points,(?=[\w.]*devicePixelRatio)/g, () => { changed += 1; return `Math.min(${points},`; }); await route.fulfill({ response: res, body }); }) }), { page } = it;
      try {
        await page.locator('[data-moving-background="read"]').waitFor({ state: 'attached', timeout: 25_000 }); await wait(3000); await it.shot('book');
        const has = await page.evaluate(() => { const c = document.querySelector('[data-dots="back"]'); return [c.width / c.getBoundingClientRect().width, c.width * c.height * 4 / 1e6]; }); check(changed === 1 && Math.abs(has[0] - points) < 0.02, `sharp: ${points} points drawn for each`, [changed, has]);
        await page.evaluate(() => { window.cost = []; const raf = window.requestAnimationFrame.bind(window); window.requestAnimationFrame = (f) => raf((t) => { const n = window.qa.pictures, from = performance.now(); f(t); if (window.qa.pictures > n) window.cost.push(performance.now() - from); }); });
        if (!WEBKIT) await (await it.ctx.newCDPSession(page)).send('Emulation.setCPUThrottlingRate', { rate: 4 });
        await wait(1500); await page.evaluate(() => { window.cost = []; window.from = window.qa.pictures; }); await wait(15_000); const [cost, n] = await page.evaluate(() => [window.cost.sort((x, y) => x - y), window.qa.pictures - window.from]);
        console.log(`     sharp: ${points} points: ${(n / 15).toFixed(1)} pictures in a second, ${cost[cost.length >> 1]?.toFixed(1)} ms each in the middle, ${cost[Math.floor(cost.length * 0.95)]?.toFixed(1)} ms at most for 95 of 100, ${has[1].toFixed(1)} MB`);
      } finally { await it.end(); }
    }
  };
  /** Without a reload: this mark would be gone. */
  const switching = async () => {
    const it = await open(PHONE, { on: false }), { page } = it, there = () => page.locator('[data-moving-background]').count();
    try {
      await page.evaluate(() => { window.same = true; });
      const flip = async () => { await page.evaluate(() => { window.location.hash = '#/settings/appearance'; }); const s = page.locator('[data-testid="settings-moving-background"]'); await s.waitFor({ timeout: 15_000 }); await s.scrollIntoViewIfNeeded(); await s.tap(); await page.evaluate(() => { window.location.hash = '#/agents'; }); await page.locator('[data-novie-tab="open"]').waitFor({ timeout: 10_000 }); await page.locator('[data-novie-box]').waitFor({ timeout: 10_000 }); return Date.now(); };
      const from = await flip(); await page.waitForFunction(() => document.querySelector('[data-dots="back"]')?.getClientRects().length, null, { timeout: 8000 }).catch(() => {}); const l = await it.look();
      check(l?.drawn && l.inside > 500, `switch: on, and it is there, ${Date.now() - from} ms after her page`, l);
      await flip(); check(await there() === 0, 'switch: off, and it is gone at once'); await wait(1500); check(await there() === 0, 'switch: and stays away');
      await flip(); await wait(1500); check((await it.look())?.inside > 500, 'switch: on a second time'); check(await page.evaluate(() => window.same === true), 'switch: all without a reload'); check(!it.wrong.length, 'switch: no errors', it.wrong);
    } finally { await it.end(); }
  };
  const inARow = async () => {
    const it = await open(PHONE), { page } = it;
    try {
      await page.evaluate(() => { const e = document.querySelector('[data-moving-background]'); window.row = [[e.dataset.movingBackground, performance.now()]]; new MutationObserver(() => window.row.push([e.dataset.movingBackground, performance.now()])).observe(e, { attributes: true, attributeFilter: ['data-moving-background'] }); });
      const says = new Set(), row = () => page.evaluate(() => window.row);
      await it.say('#tool #steps #badstep #slow'); let unknown = false;
      for (let i = 0; i < 150; i += 1) { const w = await page.locator('[data-novie-now]').innerText().catch(() => ''); if (w) says.add(w.replace(/ · .*/, '')); const r = await row(); if (r.some((x) => x[0] === 'look') && r.at(-1)[0] === 'rest') { unknown = true; break; } await wait(150); }
      await wait(2000); const r = await row(), names = r.map((x) => x[0]), least = Math.min(...r.slice(1).map((x, i) => x[1] - r[i][1]).slice(1));
      check(names.join().startsWith('rest,read,look') && unknown && names.at(-1) === 'rest', `steps: memory, searching, and one nobody knows: ${names.join(', ')}`, [...says]); check(names.every((n) => ['rest', 'read', 'look'].includes(n)), 'steps: none that she didn\'t take', names);
      check(least >= 1150, `steps: each is there for ${Math.round(least)} ms at least`); check(!(await it.look()).works, 'steps: the unknown one stands still'); check(!it.wrong.length, 'steps: no errors', it.wrong);
    } finally { await it.end(); }
  };
  // Whatever breaks, he can talk with her, and her question can be answered.
  const breaks = (what, before) => async () => {
    const it = await open(PHONE, { on: 'broken', before }), { page } = it;
    try {
      await wait(2500); check(await page.locator('[data-moving-background], [data-dots]').count() === 0, `breaks: ${what}: nothing of it is left on the page, no empty box either`);
      await it.say('Hello'); await page.waitForFunction(() => document.querySelectorAll('[data-novie-said]').length > 2, null, { timeout: 15_000 }).then(() => check(true, `breaks: ${what}: she answers`), () => check(false, `breaks: ${what}: she answers`));
      await it.say('#command'); await page.locator('[data-novie-ask]').waitFor({ timeout: 15_000 }); await wait(900); const r = await page.evaluate(REACH); check(r.every((x) => x[1] === 'in reach'), `breaks: ${what}: Allow and Deny are in reach`, r);
      await page.locator('[data-novie-deny]').click(); await page.locator('[data-novie-ask]').waitFor({ state: 'detached', timeout: 15_000 }); check(true, `breaks: ${what}: and answered`); await it.shot(`broken-${what.replace(/\W+/g, '-')}`);
    } finally { await it.end(); }
  };
  // An iPhone, 390 by 844 with three points to each: the keyboard, back from the background, the picture and Allow.
  const iphone = async () => {
    const it = await open({ name: '390-iphone', w: 390, h: 844, phone: true, dpr: 3 }), { page } = it;
    try {
      await wait(1500); let l = await it.look(); check(l.drawn && l.inside > 500 && !l.strong.length, 'iphone: the sun', l); await it.shot('sun');
      const sharp = await page.evaluate(() => { const c = document.querySelector('[data-dots="back"]'); return [c.width / c.getBoundingClientRect().width, devicePixelRatio]; }); console.log(`     iphone: ${sharp[0]} points drawn for the ${sharp[1]} of the screen`);
      await it.says(doing('reading')); await page.locator('[data-moving-background="read"]').waitFor({ state: 'attached', timeout: 25_000 }); await wait(2000); await it.shot('book');
      const turn = (away) => page.evaluate((h) => { for (const [k, v] of [['hidden', h], ['visibilityState', h ? 'hidden' : 'visible']]) Object.defineProperty(document, k, { configurable: true, get: () => v }); document.dispatchEvent(new Event('visibilitychange')); }, away);
      await turn(true); await wait(500); await page.evaluate(() => { const c = document.querySelector('[data-dots="back"]'); c.getContext('2d').save(); c.getContext('2d').setTransform(1, 0, 0, 1, 0, 0); c.getContext('2d').fillStyle = 'black'; c.getContext('2d').globalCompositeOperation = 'copy'; c.getContext('2d').fillRect(0, 0, 0, 0); c.getContext('2d').restore(); }); await wait(500);
      await turn(false); await wait(800); l = await it.look(); check(l.drawn && l.inside > 500, 'iphone: back from the background it is there again', l);
      await it.says(doing(null)); await it.say('#command'); await page.locator('[data-novie-ask]').waitFor({ timeout: 15_000 }); await wait(2500); l = await it.look(); check(l.free === 0 && l.yellow > 4, 'iphone: picture and question together, with the star', l); let r = await page.evaluate(REACH); check(r.every((x) => x[1] === 'in reach'), 'iphone: Allow and Deny are in reach', r); await it.shot('question');
      await page.locator('[data-novie-box]').focus().catch(() => {}); await openKeyboard(page, 508); await wait(900); r = await page.evaluate(REACH); check(r.every((x) => x[1] === 'in reach'), 'iphone: and with the keyboard open', r); await it.shot('keyboard'); await openKeyboard(page, 0); await wait(600);
      await page.locator('[data-novie-allow]').tap(); await page.locator('[data-novie-ask]').waitFor({ state: 'detached', timeout: 15_000 }); check(await page.locator('[data-novie-answered="once"]').waitFor({ timeout: 10_000 }).then(() => true, () => false), 'iphone: allowed with one tap'); check(!it.wrong.length, 'iphone: no errors', it.wrong);
    } finally { await it.end(); }
  };
  /** Off, beside the build of main: the same words and boxes, the same points in the picture, and no file that main hasn't but the one with the switch. */
  const likeMain = (size, scheme) => async () => {
    const seen = [], at = `main/${size.name}/${scheme}`;
    for (const dist of [process.env.QA_DIST_MAIN, DIST]) {
      const it = await open(size, { on: false, scheme, same: true, dist: path.resolve(dist) }), { page } = it, html = () => page.evaluate(() => document.querySelector('.nt').outerHTML.replace(/ (id|aria-controls|aria-labelledby|aria-describedby|for)="[^"]*"/g, '').replace(/ datetime="[^"]*"/g, '').replace(/\d+:\d\d/g, '').replace(/--list-h: \d+px/g, 'list')), list = () => page.evaluate(() => document.querySelector('.nt-foot-run').style.getPropertyValue('--list-h'));
      try {
        await page.addStyleTag({ content: '*{caret-color:transparent!important;animation:none!important;transition:none!important}' }).catch(() => {}); await wait(1200); const one = { list: await list(), quiet: await html(), points: await page.screenshot(), files: [...new Set(it.fetched.filter((f) => /v2-assets.*\.(js|css)$/.test(f)).map((f) => path.basename(f).replace(/-[\w-]{8}\.(js|css)$/, '.$1')))].sort() };
        fs.writeFileSync(path.join(OUT, `like-${size.name}-${scheme}-${seen.length ? 'off' : 'main'}.png`), one.points);
        await it.say('#command'); await page.locator('[data-novie-ask]').waitFor({ timeout: 15_000 }); await wait(1800); one.asks = await html(); one.reach = JSON.stringify(await page.evaluate(REACH)); seen.push(one);
      } finally { await it.end(); }
    }
    // The room of a list that isn't open: a rounded number, one more or less from one opening to the next in main too.
    const px = seen.map((x) => parseInt(x.list, 10)); console.log(`     ${at}: --list-h ${px.join(' and ')}`); check(Math.abs(px[0] - px[1]) <= 1, `${at}: the room for the list is the same`, px);
    if (px[0] !== px[1]) { const again = []; for (let i = 0; i < 4; i += 1) { const it = await open(size, { on: false, scheme, same: true, dist: path.resolve(process.env.QA_DIST_MAIN) }); await wait(1200); again.push(parseInt(await it.page.evaluate(() => document.querySelector('.nt-foot-run').style.getPropertyValue('--list-h')), 10)); await it.end(); } check([...again, px[0]].includes(px[1]), `${at}: main alone has that number too: ${again.join(', ')}`); }
    const [m, o] = seen; for (const k of ['quiet', 'asks', 'reach']) check(m[k] === o[k], `${at}: switched off, ${k === 'reach' ? 'Allow and Deny stand where they stand in main' : `her page is the one of main (${k})`}`, k === 'reach' ? [m[k], o[k]] : (() => { const i = [...m[k]].findIndex((c, n) => c !== o[k][n]); return [m[k].slice(i - 60, i + 60), o[k].slice(i - 60, i + 60)]; })());
    check(m.points.equals(o.points), `${at}: point for point`); const more = o.files.filter((f) => !m.files.includes(f)); check(!more.some((f) => /dots|engine|pictures|moving-background/i.test(f) && !/^moving-background\.js$/.test(f)), `${at}: files that main doesn't fetch: ${more.join(', ') || 'none'}`, more);
  };
  const themes = (scheme, black) => async () => {
    const it = await open(PHONE, { scheme, look: { trueBlack: black } }), { page } = it;
    try {
      for (const id of ['burgundy', 'cobalt', 'terracotta', 'pine', 'slate', 'violet', 'espresso', 'rose', 'graphite', 'matcha']) {
        await page.evaluate((p) => { const d = document.documentElement.dataset; if (p === 'burgundy') delete d.preset; else d.preset = p; }, id); await wait(500);
        const l = await it.look(); check(l.drawn && l.inside > 500 && !l.strong.length, `theme/${scheme}${black ? ' black' : ''}/${id}: the picture is there, and behind the words only dust`, l); await page.screenshot({ path: path.join(OUT, `theme-${scheme}${black ? '-black' : ''}-${id}.png`) });
      }
    } finally { await it.end(); }
  };

  const BROKEN = () => [
    breaks('no canvas', (ctx) => ctx.addInitScript(() => { HTMLCanvasElement.prototype.getContext = () => null; })),
    breaks('an error while it draws', (ctx) => ctx.addInitScript(() => { CanvasRenderingContext2D.prototype.drawImage = () => { throw new Error('made up'); }; })),
    breaks('its file is missing', (ctx) => ctx.route(/NovieDots[^/]*\.js/, (r) => r.abort())),
  ];
  const jobs = WEBKIT
    ? [gallery('dark'), gallery('light'), gallery('dark', { name: '320-v60-de', w: 320, h: 640, phone: true, locale: 'de-DE', dpr: 3 }), long('dark'), long('light'), finger(PHONE), swipe, iphone, sharp, goes('a long talk'), goes('its top'), fades(PHONE), begins(PHONE), late('a slow line'), pictures(PHONE, 'dark'), question(PHONE, false, '#command'), question(SMALL, false, '#command'), sky(PHONE), low, returns, stays, drifts, counting(false), off, switching, inARow, ...BROKEN()]
    : [gallery('dark'), gallery('light'), gallery('dark', { name: '320-v60-de', w: 320, h: 640, phone: true, locale: 'de-DE', dpr: 3 }), gallery('dark', { name: '1440-v60', w: 1440, h: 900 }), long('dark'), long('light'), finger(PHONE), finger(SMALL), finger(COMPUTER), iphone, sharp, sky(PHONE), swipe, goes('a long talk'), goes('a short talk'), goes('its top'), returns, stays, drifts, fades(PHONE), fades(COMPUTER), begins(PHONE), begins(COMPUTER), late('a slow line'), late('switched on'), writes, pictures(PHONE, 'dark'), pictures(SMALL, 'dark'), pictures(COMPUTER, 'dark'), pictures(PHONE, 'light'),
      ...[PHONE, SMALL].flatMap((s) => [false, true].flatMap((big) => [question(s, big, '#command'), question(s, big, '#long #command')])), question(COMPUTER, false, '#command'), question({ name: '568', w: 568, h: 320, phone: true, locale: 'de-DE' }, false, '#command'), low,
      rest('nothing is running', async () => {}), rest('asleep', (it) => it.says({ novie: 'asleep', wakes: Date.now() + 3_600_000 })), rest('away, with a time', (it) => it.says({ novie: 'away', wakes: Date.now() + 3_600_000 })), rest('her question, with reduced motion', async (it) => { await it.say('#command'); await it.page.locator('[data-novie-ask]').waitFor({ timeout: 15_000 }); }, { reduced: true }), sky(SMALL), rest('after an answer', async (it) => { await it.say('#search the balcony'); await it.page.locator('[data-novie-stop]').waitFor({ state: 'detached', timeout: 30_000 }).catch(() => {}); }),
      hidden, counting(false), counting(true), off, switching, inARow, ...BROKEN(), ...(process.env.QA_DIST_MAIN ? [likeMain(PHONE, 'dark'), likeMain(SMALL, 'dark'), likeMain(PHONE, 'light'), likeMain(COMPUTER, 'dark')] : []), themes('dark', true), themes('dark', false), themes('light', false)];
  // QA_PART=keys: her question with the keyboard open, a minute before all the rest.
  if (process.env.QA_PART === 'keys') jobs.splice(0, Infinity, question(PHONE, true, '#command'), question(PHONE, true, '#long #command'), question(SMALL, false, '#long #command'), question(SMALL, true, '#command'), question(SMALL, true, '#long #command'));
  // QA_PART=still: only what doesn't depend on where the picture stands.
  if (process.env.QA_PART === 'still') jobs.splice(0, Infinity, off, switching, inARow, hidden, sky(PHONE), sharp, ...BROKEN(), rest('nothing is running', async () => {}), ...(process.env.QA_DIST_MAIN ? [likeMain(PHONE, 'dark'), likeMain(SMALL, 'dark'), likeMain(PHONE, 'light'), likeMain(COMPUTER, 'dark')] : []));
  if (process.env.QA_PART === 'returns') jobs.splice(0, Infinity, returns, stays, drifts, goes('a long talk'), long('dark'));
  // QA_PART=late: they come while her question stands already.
  if (process.env.QA_PART === 'late') jobs.splice(0, Infinity, late('a slow line'), late('switched on'));
  // How a stroke runs is measured alone: with other pages beside it, it would be their load. QA_PART=stroke: only that.
  const alone = !WEBKIT && (!process.env.QA_PART || process.env.QA_PART === 'stroke'); if (process.env.QA_PART === 'stroke') jobs.splice(0);
  const left = jobs.entries();
  await Promise.all(Array.from({ length: Number(process.env.QA_AT_ONCE || 4) }, async () => { for (const [i, job] of left) await job().catch((e) => check(false, `job ${i}: ${String(e).split('\n')[0]}`)); }));
  if (alone) await strokes().catch((e) => check(false, `stroke: ${String(e).split('\n')[0]}`));
  await browser.close();
  console.log(`${passed} passed, ${failed} failed`); process.exit(failed ? 1 : 0);
})();
