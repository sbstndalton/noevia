#!/usr/bin/env node
// Browser check and pictures of the moving background behind Novie's talk (src/v2/surfaces/NovieDots.tsx), on the stub server with the made-up Novie.
// - each step has its picture, within two seconds of the words, in a box no word ever stands in; the dust behind the words is as faint as it has to be
// - the picture moves only while she works: a minute without one drawing is counted in every state, and on a hidden page
// - her question: a small yellow star where there is room, and the sky turns slowly: how often it is drawn, and what that costs; Allow and Deny are in reach exactly as without the dots, also with the keyboard open and with large letters
// - ten quick changes of the page, reduced motion, and "Count the dots": 2,400 and 2,400
// - switched off, nothing of it is on the page and nothing of it is fetched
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

async function stub() {
  const port = takePort(), child = spawn(process.execPath, [path.join(__dirname, 'v2-stub-server.cjs'), String(port)], { env: { ...process.env, QA_DIST: DIST, AGENTS_BACKEND: '1', QA_AGENT_STATES: '1', QA_NOVIE_TAB: '1' }, stdio: 'ignore' }), base = `http://localhost:${port}`;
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
  CanvasRenderingContext2D.prototype.clearRect = function counted(...a) { if (this.canvas.dataset.dots === 'back') window.qa.pictures += 1; return clear.apply(this, a); };
};
/** The box, whether a word stands in it, and how strong the dots are outside of it. */
const LOOK = () => {
  const box = document.querySelector('[data-moving-background]'), c = document.querySelector('[data-dots="back"]');
  if (!box || !c) return null;
  const b = box.getBoundingClientRect(), out = { picture: box.dataset.movingBackground, works: box.hasAttribute('data-works'), height: Math.round(b.height), drawn: !!c.getClientRects().length, over: document.documentElement.scrollWidth - innerWidth, words: [], strong: 0, inside: 0, yellow: 0 };
  if (!out.drawn) return out;
  const nt = box.parentElement, walk = document.createTreeWalker(nt, NodeFilter.SHOW_TEXT), range = document.createRange();
  while (walk.nextNode()) {
    const n = walk.currentNode, e = n.parentElement; if (!n.nodeValue.trim() || e.closest('.sr-only')) continue;
    const view = e.closest('.nt-scroll')?.getBoundingClientRect(); range.selectNodeContents(n);
    for (const w of range.getClientRects()) { const top = Math.max(w.top, view?.top ?? -1e9); if (w.width > 1 && w.bottom > top && top < b.bottom - 1 && w.bottom > b.top + 1) out.words.push(n.nodeValue.trim().slice(0, 30)); }
  }
  const g = c.getContext('2d', { willReadFrequently: true }), d = g.getImageData(0, 0, c.width, c.height).data, at = c.getBoundingClientRect(), dpr = c.width / at.width, from = (b.top - at.top) * dpr, to = (b.bottom - at.top) * dpr;
  for (let i = 0; i < d.length; i += 4) { const a = d[i + 3]; if (!a) continue; const y = Math.floor(i / 4 / c.width); if (y < from - 2 || y > to + 2) { if (a > 34) out.strong += 1; } else out.inside += 1; if (a > 130 && d[i] > 150 && d[i] - d[i + 2] > 60 && d[i + 1] - d[i + 2] > 30) out.yellow += 1; }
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
const TALK = (de) => { const at = (m) => new Date(Date.now() - m * 60_000).toISOString(), m = (id, who, text, ago) => ({ message: id, at: at(ago), who, text, cut: false, pictures: 0 });
  return de ? [m('m1', 'him', 'Was brauche ich für den Balkon?', 95), m('m2', 'novie', 'Erde, zwei Töpfe und eine Gießkanne. Der Zitronenbaum möchte es hell, aber nicht mittags in der Sonne.', 94), m('m3', 'him', 'Und wie oft gieße ich ihn?', 6), m('m4', 'novie', 'Im Winter einmal die Woche. Steck den Finger in die Erde: Ist sie oben trocken, dann gießen. [Mehr dazu](https://example.org)', 5)]
    : [m('m1', 'him', 'What do I need for the balcony?', 95), m('m2', 'novie', 'Soil, two pots and a watering can. The lemon tree wants light, but no sun at noon.', 94), m('m3', 'him', 'And how often do I water it?', 6), m('m4', 'novie', 'Once a week in winter. Put a finger into the soil: when it is dry on top, water it. [More about that](https://example.org)', 5)]; };

(async () => {
  fs.mkdirSync(OUT, { recursive: true });
  const launch = (args = []) => (WEBKIT ? pw.webkit.launch() : pw.chromium.launch({ ...(process.env.QA_CHROME_PATH ? { executablePath: process.env.QA_CHROME_PATH } : {}), args }));
  const browser = await launch();
  /** Her page, open. `on` is the switch. */
  const open = async (size, { on = true, scheme = 'dark', from = browser, reduced = false, look = {}, set = {} } = {}) => {
    const server = await stub(); await server.door({ history: TALK(size.locale === 'de-DE'), byTap: true, ...set });
    const ctx = await from.newContext({ viewport: { width: size.w, height: size.h }, deviceScaleFactor: 2, colorScheme: scheme, isMobile: !!size.phone, hasTouch: !!size.phone, reducedMotion: reduced ? 'reduce' : 'no-preference', locale: size.locale ?? 'en-GB' });
    await ctx.request.post(`${server.base}/api/auth/login/password`, { data: { username: 'qa-v2', password: 'qa-v2-password' } });
    await ctx.request.put(`${server.base}/api/account/preferences`, { data: { locale: size.locale ?? 'en-GB' } }).catch(() => {});
    await ctx.addInitScript((s) => { try { localStorage.setItem('noevia.v2.theme', JSON.stringify(s.scheme)); localStorage.setItem('noevia.v2.appearance', JSON.stringify({ trueBlack: true, ...s.look })); if (s.on && localStorage.getItem('noevia.v2.movingBackground') === null) localStorage.setItem('noevia.v2.movingBackground', 'true'); } catch { /* none */ } Document.prototype.hasFocus = () => false; }, { scheme, on, look });
    await ctx.addInitScript(COUNT);
    await unlock(ctx, server);
    const page = await ctx.newPage(), wrong = [], fetched = []; page.on('pageerror', (e) => wrong.push(String(e))); page.on('request', (r) => fetched.push(new URL(r.url()).pathname));
    await page.goto(`${server.base}/ui-v2.html#/agents`); await page.locator('[data-novie-tab="open"]').waitFor({ timeout: 20_000 });
    if (on) await page.locator('[data-dots="back"]').waitFor({ state: 'attached', timeout: 10_000 });
    await wait(600);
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
        check(l?.picture === picture && l.drawn && l.height >= 112, `${at}: ${what}: the ${picture}`, l); check(!l.words.length && l.over <= 0, `${at}: ${what}: no word in its box, nothing sideways`, l.words);
        check(l.strong === 0, `${at}: ${what}: behind the words nothing is stronger than dust`, l.strong); return l;
      };
      check(await settled(page), `${at}: at rest it stops`); const rest = await good('nothing is running', 'rest'); check(!rest.works, `${at}: and it is still`); await it.shot('1-sun');
      let n = 2;
      for (const [step, picture] of [['reading', 'read'], ['searching', 'look'], ['planning', 'weigh'], ['writing', 'write'], ['terminal', 'code'], ['listening', 'voice']]) {
        const before = await page.locator('[data-novie-doing]').innerText().catch(() => '');
        await it.says(doing(step)); await page.waitForFunction((was) => { const e = document.querySelector('[data-novie-doing]'); return e && e.innerText !== was; }, before, { timeout: 20_000 }); const from = Date.now();
        await page.locator(`[data-moving-background="${picture}"][data-works]`).waitFor({ state: 'attached', timeout: 5000 }).catch(() => {}); const took = Date.now() - from; check(took < 2000, `${at}: ${step}: ${took} ms after the words`, took);
        await wait(1700); const a = await page.evaluate(() => window.qa.pictures); await good(step, picture); await wait(700); check(await page.evaluate(() => window.qa.pictures) > a + 5, `${at}: ${step}: it moves`); await it.shot(`${n++}-${picture}`);
      }
      // Up and down through the talk.
      if (size.phone) for (const y of [0, 60, 200, 9999, 30]) { await page.evaluate((to) => { document.querySelector('.nt-scroll').scrollTop = to; }, y); await wait(80); const l = await it.look(); if (l.words.length) check(false, `${at}: scrolled to ${y}: a word in the picture`, l.words); }
      await it.says(doing(null)); await page.locator('[data-moving-background="rest"]').waitFor({ state: 'attached', timeout: 25_000 }); check(await settled(page), `${at}: she is done: the sun, and it stands still`);
      await it.says({ novie: 'asleep', wakes: Date.now() + 3_600_000 }); await page.locator('[data-moving-background="sleep"]').waitFor({ state: 'attached', timeout: 25_000 }); check(await settled(page), `${at}: asleep, the boat lies still`); await good('asleep', 'sleep'); await it.shot('8-boat');
      check(!it.wrong.length, `${at}: no errors`, it.wrong);
    } finally { await it.end(); }
  };

  // Her question, with and without the dots: the same reach. Low screens, the keyboard, letters of 100 and 200 %.
  const REACH = () => ['[data-novie-allow]', '[data-novie-deny]'].map((s) => { const b = document.querySelector(s); if (!b) return [s, 'gone']; const r = b.getBoundingClientRect(), v = window.visualViewport, x = (r.left + r.right) / 2, y = (r.top + r.bottom) / 2; return [s, r.top >= v.offsetTop - 1 && r.bottom <= v.offsetTop + v.height + 1 && b.contains(document.elementFromPoint(x, y)) ? 'in reach' : 'not', Math.round(r.top)]; });
  const question = (size, big, words) => async () => {
    const from = big ? await launch(['--blink-settings=defaultFontSize=32']) : browser, seen = {};
    try {
      for (const on of [false, true]) {
        const it = await open(size, { on, from }), { page } = it, at = `question/${size.name}/${big ? 200 : 100} %/${words.split(' ')[0]}`, got = seen[on] = {};
        try {
          await page.evaluate(() => { window.seen = []; const step = () => { const a = document.querySelector('[data-novie-deny]'); if (a) window.seen.push([Math.round(document.querySelector('[data-moving-background]')?.getBoundingClientRect().height ?? 0), Math.round(a.getBoundingClientRect().top)]); if (window.seen.length < 90) requestAnimationFrame(step); }; requestAnimationFrame(step); });
          await it.say(words); await page.locator('[data-novie-ask]').waitFor({ timeout: 15_000 }); await wait(2600);
          got.reach = await page.evaluate(REACH); got.top = await page.evaluate(() => { const a = document.querySelector('[data-novie-ask]').getBoundingClientRect(); return [Math.round(a.top), Math.round(a.height)]; });
          if (on) {
            const l = await it.look(), frames = await page.evaluate(() => window.seen), heights = [...new Set(frames.map((x) => x[0]))], tops = [...new Set(frames.slice(3).map((x) => x[1]))];
            check(heights.length === 1, `${at}: the room is decided before the question stands`, heights); check(tops.length <= 1 || Math.max(...tops) - Math.min(...tops) <= 1, `${at}: and it doesn't move under his finger`, tops);
            check(l.height === 0 ? !l.drawn : l.yellow > 8 && l.yellow < 60, `${at}: ${l.height ? 'a small yellow star' : 'no room, so nothing is drawn'}`, l); check(!l.works, `${at}: she waits, so the picture stands still`); console.log(`     ${at}: the picture has ${l.height} px, the question stands at ${got.top}`);
            await it.shot(`question-${big ? 200 : 100}-${words.split(' ')[0].slice(1)}`);
          }
          if (size.phone) {
            await page.locator('[data-novie-box]').focus().catch(() => {}); await openKeyboard(page, size.h <= 640 ? 315 : 516); await wait(900); got.typing = await page.evaluate(REACH);
            if (on) await it.shot(`question-${big ? 200 : 100}-${words.split(' ')[0].slice(1)}-keyboard`);
            await openKeyboard(page, 0); await wait(600);
          }
          await page.locator('[data-novie-deny]').scrollIntoViewIfNeeded(); await wait(700); await page.locator('[data-novie-deny]').click(); await page.waitForFunction(() => !document.querySelector('[data-novie-ask]'), null, { timeout: 15_000 });
          if (on) { await wait(500); const l = await it.look(); check(!l.yellow, `${at}: denied: no yellow any more`, l); if (l.height) await it.shot(`answered-${big ? 200 : 100}-${words.split(' ')[0].slice(1)}`); await wait(5000); if (size.h > 640 && !big) check((await it.look()).height > 112, `${at}: and its room is back`); }
          check(!it.wrong.length, `${at}: no errors`, it.wrong);
        } finally { await it.end(); }
      }
      const at = `question/${size.name}/${big ? 200 : 100} %/${words.split(' ')[0]}`, plain = (x) => x?.map(([s, r]) => `${s} ${r}`).join();
      check(plain(seen[true].reach) === plain(seen[false].reach) && !/not|gone/.test(plain(seen[true].reach)), `${at}: Allow and Deny are in reach, as without the dots`, seen); if (size.phone) check(plain(seen[true].typing) === plain(seen[false].typing), `${at}: with the keyboard open too`, [seen[true].typing, seen[false].typing]);
    } finally { if (from !== browser) await from.close(); }
  };

  // Where there is less room without a question: the keyboard, a phone on its side, a small one.
  const low = async () => {
    const it = await open(PHONE), { page } = it, h = async () => (await it.look()).height;
    try {
      check(await h() === 230, 'low: upright it has all its room', await h());
      await page.locator('[data-novie-box]').focus(); await openKeyboard(page, 516); await wait(900); check([0, 112].includes(await h()), 'low: with the keyboard a strip or nothing', await h()); await it.shot('low-keyboard');
      await openKeyboard(page, 0); await wait(3500); check(await h() === 230, 'low: it is back when the keyboard is gone', await h());
      await page.setViewportSize({ width: 852, height: 393 }); await wait(900); const l = await it.look(); check(l.height === 0 && !l.drawn, 'low: on its side there is none', l); await it.shot('low-side');
      check(!it.wrong.length, 'low: no errors', it.wrong);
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
      check(tops.size === 1, `${at}: Allow and Deny stand where they stood, to the pixel`, [...tops]); const b = await star(); check(a && b && Math.hypot(a[0] - b[0], a[1] - b[1]) > 1, `${at}: the star has wandered from ${a} to ${b}`); await it.shot('sky-2');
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
      await page.locator('[data-novie-deny]').click(); await wait(2500);
      await page.evaluate(() => { window.location.hash = '#/settings/appearance'; }); const row = page.locator('[data-ap-dots]'); await row.waitFor({ timeout: 15_000 });
      await row.locator('[data-count-dots]').click(); const says = await row.locator('[data-dots-counted]').innerText(); check(/2,400.*2,400/.test(says), `${at}: ${says}`); await row.scrollIntoViewIfNeeded(); await it.shot(`count${reduced ? '-reduced' : ''}`);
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
        shapes.push(await it.page.evaluate(() => { const c = document.querySelector('.nt').cloneNode(true); c.querySelector('[data-moving-background]')?.remove(); c.style.removeProperty('--foot-h'); return c.outerHTML.replace(/ (id|aria-controls|aria-labelledby|aria-describedby|for|style)="[^"]*"/g, '').replace(/\d+:\d\d/g, ''); }));
      } finally { await it.end(); }
    }
    check(shapes[0] === shapes[1], 'off: the rest of the page is the same with and without it', shapes.map((s) => s.length));
  };
  const themes = (scheme, black) => async () => {
    const it = await open(PHONE, { scheme, look: { trueBlack: black } }), { page } = it;
    try {
      for (const id of ['burgundy', 'cobalt', 'terracotta', 'pine', 'slate', 'violet', 'espresso', 'rose', 'graphite', 'matcha']) {
        await page.evaluate((p) => { const d = document.documentElement.dataset; if (p === 'burgundy') delete d.preset; else d.preset = p; }, id); await wait(500);
        const l = await it.look(); check(l.drawn && l.inside > 500 && l.strong === 0, `theme/${scheme}${black ? ' black' : ''}/${id}: the picture is there, and behind the words only dust`, l); await page.screenshot({ path: path.join(OUT, `theme-${scheme}${black ? '-black' : ''}-${id}.png`) });
      }
    } finally { await it.end(); }
  };

  const jobs = WEBKIT
    ? [pictures(PHONE, 'dark'), question(PHONE, false, '#command'), question(SMALL, false, '#command'), sky(PHONE), low, counting(false), off]
    : [pictures(PHONE, 'dark'), pictures(SMALL, 'dark'), pictures(COMPUTER, 'dark'), pictures(PHONE, 'light'),
      ...[PHONE, SMALL].flatMap((s) => [false, true].flatMap((big) => [question(s, big, '#command'), question(s, big, '#long #command')])), question(COMPUTER, false, '#command'), question({ name: '568', w: 568, h: 320, phone: true, locale: 'de-DE' }, false, '#command'), low,
      rest('nothing is running', async () => {}), rest('asleep', (it) => it.says({ novie: 'asleep', wakes: Date.now() + 3_600_000 })), rest('away, with a time', (it) => it.says({ novie: 'away', wakes: Date.now() + 3_600_000 })), rest('her question, with reduced motion', async (it) => { await it.say('#command'); await it.page.locator('[data-novie-ask]').waitFor({ timeout: 15_000 }); }, { reduced: true }), sky(PHONE), sky(SMALL), rest('after an answer', async (it) => { await it.say('#search the balcony'); await it.page.locator('[data-novie-stop]').waitFor({ state: 'detached', timeout: 30_000 }).catch(() => {}); }),
      hidden, counting(false), counting(true), off, themes('dark', true), themes('dark', false), themes('light', false)];
  const left = jobs.entries();
  await Promise.all(Array.from({ length: Number(process.env.QA_AT_ONCE || 4) }, async () => { for (const [i, job] of left) await job().catch((e) => check(false, `job ${i}: ${String(e).split('\n')[0]}`)); }));
  await browser.close();
  console.log(`${passed} passed, ${failed} failed`); process.exit(failed ? 1 : 0);
})();
