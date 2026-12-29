#!/usr/bin/env node
// Browser check, pictures and measurements of the living background (src/v2/dust), on the stub server. The app doesn't have it yet: qa/alive-dist.cjs adds it to a copy.
// - at rest not one frame: 60 s are counted, on a phone and on a computer
// - what a picture costs with the processor slowed down four times, and how much memory the canvas takes
// - true black where nothing is drawn; under words every pixel leaves the quietest text at 4.5:1 or more, in every theme, by night and by day
// - the Diary: tonight's moon, still, and never a line of it looked at; from Chat to there the same grains travel
// - Novie: a light only when her door says how she is; it moves only while she answers
// - after midnight a window, after ten quiet minutes a moon on the writing box, and only then
// - never in the way of a finger; steps back while something waits; goes and comes with the page; still with "reduce motion" and when he wants it so; off is off
// - with the keyboard open one dim picture; her question keeps its own ground, and Allow and Deny are in reach
//   npm run build && QA_SHOTS=<dir> node qa/v2-alive.cjs
'use strict';
const fs = require('node:fs');
const net = require('node:net');
const path = require('node:path');
const { execFileSync, spawn } = require('node:child_process');
const GIVEN = path.resolve(process.env.QA_DIST || path.join(__dirname, '..', 'dist')), DIST = fs.existsSync(path.join(GIVEN, 'alive.js')) ? GIVEN : `${GIVEN}-alive`;
if (DIST !== GIVEN) execFileSync(process.execPath, [path.join(__dirname, 'alive-dist.cjs'), DIST], { stdio: 'inherit' });
const OUT = path.resolve(process.env.QA_SHOTS || path.join(__dirname, '..', '..', 'reports', 'dust'));
const { chromium } = require(process.env.PLAYWRIGHT_MODULE || 'playwright');
const REST_MS = Number(process.env.QA_REST_MS || 60_000);
const PRESETS = ['burgundy', 'cobalt', 'terracotta', 'pine', 'slate', 'violet', 'espresso', 'rose', 'graphite', 'matcha'];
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
/** What is on the canvas: how much of it, and under the words how far the quietest text still stands out from the brightest pixel. */
const LOOK = () => {
  const c = document.querySelector('canvas.dust'), g = c.getContext('2d'), k = c.width / c.clientWidth, main = c.parentElement.getBoundingClientRect();
  const one = document.createElement('canvas').getContext('2d', { willReadFrequently: true });
  const rgb = (v) => { one.clearRect(0, 0, 1, 1); one.fillStyle = v; one.fillRect(0, 0, 1, 1); return [...one.getImageData(0, 0, 1, 1).data].slice(0, 3); };
  const css = getComputedStyle(document.documentElement);
  const [bg, quiet] = ['--bg', '--text-subtle'].map((n) => rgb(css.getPropertyValue(n).trim()));
  const lum = (p) => { const [r, h, b] = p.map((v) => v / 255).map((v) => (v <= 0.03928 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4)); return 0.2126 * r + 0.7152 * h + 0.0722 * b; };
  const ratio = (a, b) => { const [x, y] = [lum(a), lum(b)].sort((p, q) => q - p); return (x + 0.05) / (y + 0.05); };
  // Every line of text there is, found another way than the page does it. What stands in a bubble has the bubble behind it.
  const marks = new Uint8Array(c.width * c.height), range = document.createRange();
  for (const root of [document.querySelector('main')]) {
    const walk = document.createTreeWalker(root, NodeFilter.SHOW_TEXT);
    while (walk.nextNode()) {
      const n = walk.currentNode;
      if (!n.nodeValue.trim() || n.parentElement.closest('.top, .msg-u, .composer, .nv-approval, .sr-only')) continue;
      range.selectNodeContents(n);
      for (const r of range.getClientRects()) for (let y = Math.max(0, Math.floor((r.top - main.top) * k)); y < Math.min(c.height, (r.bottom - main.top) * k); y += 1) for (let x = Math.max(0, Math.floor((r.left - main.left) * k)); x < Math.min(c.width, (r.right - main.left) * k); x += 1) marks[y * c.width + x] = 1;
    }
  }
  const d = g.getImageData(0, 0, c.width, c.height).data;
  let drawn = 0, free = 0, worst = 99, under = 0;
  for (let y = 0; y < c.height; y += 1) for (let x = 0; x < c.width; x += 1) {
    const o = (y * c.width + x) * 4, a = d[o + 3] / 255;
    if (!a) continue;
    drawn += 1;
    const p = [0, 1, 2].map((i) => d[o + i] * a + bg[i] * (1 - a));
    if (marks[y * c.width + x]) { under += 1; worst = Math.min(worst, ratio(quiet, p)); } else free = Math.max(free, Math.abs(lum(p) - lum(bg)));
  }
  return { share: drawn / (c.width * c.height), under, worst: Math.round(worst * 100) / 100, plain: Math.round(ratio(quiet, bg) * 100) / 100, free, bg: bg.join(), megabytes: Math.round((c.width * c.height * 4) / 1e5) / 10, on: 'on' in c.dataset };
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
    await ctx.addInitScript((s) => { try { localStorage.setItem('noevia.v2.theme', JSON.stringify(s)); } catch { /* none */ } }, scheme);
    await ctx.addInitScript(COUNT);
    const page = await ctx.newPage();
    const wrong = [];
    page.on('pageerror', (e) => wrong.push(String(e)));
    const to = async (hash) => { await page.evaluate((h) => { window.location.hash = h; }, hash); };
    return { ctx, page, wrong, to };
  };
  const phone = { name: 'phone', width: 393, height: 852, phone: true }, computer = { name: 'computer', width: 1440, height: 900 };

  const pictures = async (size, scheme) => {
    const on = await stub(), at = `${size.name}/${scheme}`;
    try {
      const { ctx, page, wrong, to } = await open(on, size, scheme);
      const shot = (name) => page.screenshot({ path: path.join(OUT, `${size.name}-${scheme}-${name}.png`) });
      await page.goto(`${on.base}/ui-v2.html#/chat`);
      await page.locator('canvas.dust[data-on]').waitFor({ state: 'attached', timeout: 20_000 });
      check(await settled(page), `${at}: a new chat settles`);
      await shot('1-new');
      const first = await page.evaluate(LOOK);
      check(scheme === 'light' || first.bg === '0,0,0', `${at}: the page is true black`, first.bg);
      check(first.share > 0.0005 && first.share < 0.04, `${at}: most of it is nothing at all`, first);
      // The first words of a new chat: it rises.
      const home = page.locator('.home-box textarea');
      await home.fill('Ferns it is.');
      await home.press(size.phone ? 'Control+Enter' : 'Enter');
      if (await home.count() && await home.inputValue().catch(() => '')) await page.getByRole('button', { name: /^Send/ }).first().click();
      await page.locator('.thread').waitFor();
      await page.waitForTimeout(3000);
      check(await settled(page), `${at}: a first answer settles`);
      await shot('2a-first');
      const begun = await page.evaluate(LOOK);
      check(begun.free > (scheme === 'light' ? 0.3 : 0.3) && begun.worst >= 4.5, `${at}: beside the words the planet can be seen, on them they read`, begun);
      await to('#/chat/qa-c1');
      await page.locator('.thread').waitFor();
      await page.waitForTimeout(600);
      check(await settled(page), `${at}: an open chat settles`);
      await shot('2-chat');
      const chat = await page.evaluate(LOOK);
      check(chat.worst >= 4.5, `${at}: text under dust reads at 4.5:1 or more`, chat);
      const hit = await page.evaluate(() => { const c = document.querySelector('canvas.dust').getBoundingClientRect(); const seen = []; for (let y = 0.1; y < 1; y += 0.1) for (let x = 0.1; x < 1; x += 0.1) { const e = document.elementFromPoint(c.left + c.width * x, c.top + c.height * y); if (e?.classList.contains('dust')) seen.push([x, y]); } return seen; });
      check(hit.length === 0, `${at}: nothing can touch it`, hit);
      await to('#/chat/qa-c2');
      await page.locator('[data-approval="open"]').first().waitFor({ timeout: 10_000 });
      await settled(page);
      await shot('3-waiting');
      const waits = await page.evaluate(LOOK);
      await to('#/chat/qa-c1');
      await page.waitForTimeout(600);
      await settled(page);
      check(waits.on && waits.free < (scheme === 'light' ? 0.3 : 0.035) && chat.free > waits.free * 1.5, `${at}: it steps back while something waits`, { waits, chat });
      const box = page.locator('.dock textarea');
      for (let i = 0; i < 5; i += 1) {
        await box.fill(`QA synthetic message ${i}: ${'a balcony wants ferns, ivy and a little patience. '.repeat(size.phone ? 7 : 22)}`);
        await box.press(size.phone ? 'Control+Enter' : 'Enter');
        if (await box.inputValue()) await page.getByRole('button', { name: /^Send/ }).first().click();
        await page.waitForTimeout(500);
        await page.waitForFunction(() => !document.querySelector('[aria-label^="Stop"]'), null, { timeout: 30_000 }).catch(() => {});
      }
      await page.waitForTimeout(800);
      check(await settled(page), `${at}: a long chat settles`);
      await shot('4-long');
      const long = await page.evaluate(LOOK);
      check(long.under > 0 && long.worst >= 4.5, `${at}: a long chat over the planet reads at 4.5:1 or more`, long);
      if (size.phone) for (const preset of PRESETS) {
        await page.evaluate((id) => { const d = document.documentElement.dataset; if (id === 'burgundy') delete d.preset; else d.preset = id; }, preset);
        await page.waitForTimeout(250);
        const p = await page.evaluate(LOOK);
        check(p.under > 50 && p.worst >= 4.5, `${at}: ${preset}: ${p.worst}:1 under words (${p.plain}:1 without)`, p);
      }
      await page.evaluate(() => { delete document.documentElement.dataset.preset; });
      // Scrolled up and down again, it is as before and still again.
      await page.locator('.thread').evaluate((e) => { let s = e; while (s && s.scrollHeight <= s.clientHeight + 1) s = s.parentElement; s.scrollTop = 0; });
      await page.waitForTimeout(300);
      check((await page.evaluate(LOOK)).worst >= 4.5 && await settled(page), `${at}: scrolled up it reads as well, and stops`);
      // To another page and back: it goes, and comes again.
      await to('#/projects');
      await page.waitForTimeout(1500);
      check(await page.locator('canvas.dust[data-on]').count() === 0 && await settled(page, 3000), `${at}: gone with the page, and nothing runs`);
      await to('#/chat');
      for (const [i, ms] of [500, 500, 600].entries()) { await page.waitForTimeout(ms); await shot(`5-coming-${i + 1}`); }
      check(await settled(page), `${at}: it has gathered again`);
      await page.waitForTimeout(300);
      const again = await page.evaluate(LOOK);
      check(again.free > 0.3, `${at}: and stands above the writing box as before`, again);
      await shot('5-coming-4');
      check(wrong.length === 0, `${at}: no errors`, wrong);
      await ctx.close();
    } finally { on.child.kill(); }
  };

  const diary = async (size, scheme) => {
    const on = await stub(), at = `diary/${size.name}/${scheme}`;
    try {
      const { ctx, page, wrong, to } = await open(on, size, scheme);
      // Every line that is asked for its place, from inside the Diary.
      await page.addInitScript(() => { const was = Range.prototype.getClientRects; window.lines = 0; Range.prototype.getClientRects = function counted() { if (this.commonAncestorContainer.parentElement?.closest?.('.journal-column')) window.lines += 1; return was.call(this); }; });
      await page.goto(`${on.base}/ui-v2.html#/chat/qa-c1`);
      await page.locator('.thread').waitFor({ timeout: 20_000 });
      await page.waitForTimeout(3500);
      await to('#/diary');
      for (const [i, ms] of [350, 350, 450].entries()) { await page.waitForTimeout(ms); await page.screenshot({ path: path.join(OUT, `${size.name}-${scheme}-7-travel-${i + 1}.png`) }); }
      check(await settled(page), `${at}: it settles`);
      const asked = await page.evaluate(() => window.lines);
      const n = await page.evaluate(() => window.qa.pictures);
      await page.waitForTimeout(5000);
      check(await page.evaluate(() => window.qa.pictures) === n, `${at}: and is still`);
      await page.screenshot({ path: path.join(OUT, `${size.name}-${scheme}-8-diary.png`) });
      const l = await page.evaluate(LOOK);
      check(asked === 0, `${at}: no line of the Diary was looked at`, asked);
      check(l.on && l.share > 0.0002 && l.worst >= 4.5, `${at}: the moon is there, and what stands over it reads at 4.5:1 or more`, l);
      await to('#/chat');
      await page.waitForTimeout(500);
      check(await settled(page) && (await page.evaluate(LOOK)).free > 0.3, `${at}: and back to the planet`);
      check(wrong.length === 0, `${at}: no errors`, wrong);
      await ctx.close();
    } finally { on.child.kill(); }
  };

  // The moon must never seem to mark a day, a word or a button: at three widths, in a month of six weeks, in the list, scrolled, and with the longest titles.
  const nowhere = async (size, locale) => {
    const on = await stub(), at = `moon/${size.width}/${locale}`;
    try {
      const { ctx, page, wrong } = await open(on, size, 'dark', { locale });
      await page.goto(`${on.base}/ui-v2.html#/diary`);
      await page.locator('.journal-days button').first().waitFor({ timeout: 20_000 });
      const weeks = () => page.evaluate(() => new Set([...document.querySelectorAll('.journal-days button')].map((b) => Math.round(b.getBoundingClientRect().top))).size);
      for (let i = 0; i < 14 && await weeks() < 6; i += 1) { await page.locator('.journal-main .journal-toolbar button').first().click(); await page.waitForTimeout(120); }
      check(await weeks() === 6, `${at}: a month of six weeks`);
      /** Dust in its place, and dust on anything that says or does something. */
      const look = () => page.evaluate(() => {
        const c = document.querySelector('canvas.dust'), main = c.parentElement.getBoundingClientRect(), k = c.width / c.clientWidth, d = c.getContext('2d').getImageData(0, 0, c.width, c.height).data;
        const dots = (r, more = 0) => { let n = 0; for (let y = Math.max(0, Math.floor((r.top - main.top - more) * k)); y < Math.min(c.height, (r.bottom - main.top + more) * k); y += 1) for (let x = Math.max(0, Math.floor((r.left - main.left - more) * k)); x < Math.min(c.width, (r.right - main.left + more) * k); x += 1) if (d[(y * c.width + x) * 4 + 3] > 25) n += 1; return n; };
        const on = [], range = document.createRange(), root = document.querySelector('.journal-column');
        for (const e of root.querySelectorAll('button, a, input, textarea, [role="note"], [role="status"]')) { const n = dots(e.getBoundingClientRect(), 3); if (n) on.push([e.tagName, e.className.toString().slice(0, 30), n]); }
        const walk = document.createTreeWalker(root, NodeFilter.SHOW_TEXT);
        while (walk.nextNode()) { if (!walk.currentNode.nodeValue.trim()) continue; range.selectNodeContents(walk.currentNode); for (const r of range.getClientRects()) { const n = dots(r, 3); if (n) on.push([walk.currentNode.parentElement.tagName, walk.currentNode.nodeValue.slice(0, 20), n]); } }
        const all = dots(main), place = document.querySelector('.diary-sky').getBoundingClientRect();
        return { on, all, own: dots(place), visible: place.bottom > main.top + 80, over: document.documentElement.scrollWidth - innerWidth };
      });
      // Going through the months has moved a small page down to the calendar.
      await page.evaluate(() => { for (let e = document.querySelector('.journal-column'); e; e = e.parentElement) e.scrollTop = 0; });
      await page.waitForTimeout(400);
      await settled(page);
      const month = await look();
      check(month.on.length === 0 && month.own > 150 && month.all === month.own, `${at}: it stands in its own place, behind no day, word or button`, month);
      check(month.over <= 0, `${at}: nothing sticks out`, month.over);
      await page.screenshot({ path: path.join(OUT, `moon-${size.width}-${locale}.png`) });
      await page.locator('.journal-view button').nth(1).click();
      await page.waitForTimeout(600);
      await settled(page);
      const list = await look();
      check(list.on.length === 0 && list.all === list.own, `${at}: nor in the list`, list);
      await page.locator('.journal-view button').first().click();
      await page.waitForTimeout(400);
      for (const by of [30, 60, 200]) {
        await page.evaluate((n) => { let s = document.querySelector('.journal-column'); while (s && s.scrollHeight <= s.clientHeight + 1) s = s.parentElement; if (s) s.scrollTop = n; }, by);
        await page.waitForTimeout(200);
        const away = await look();
        check(away.on.length === 0 && away.all <= away.own, `${at}: nor when the page is moved by ${by}`, away);
      }
      check(wrong.length === 0, `${at}: no errors`, wrong);
      await ctx.close();
    } finally { on.child.kill(); }
  };

  // The other place for the moon, for him to choose: large and dim at the lower edge. The same rule: behind no day, word or button, wherever the page has been moved to.
  const low = async (size, scheme, locale = 'en-US') => {
    const on = await stub(), at = `low moon/${size.name}/${size.width}/${scheme}`;
    try {
      const { ctx, page, wrong } = await open(on, size, scheme, { locale });
      await page.addInitScript(() => { window.qaMoon = 'low'; });
      const shot = (what) => page.screenshot({ path: path.join(OUT, `low-${size.width}-${scheme}-${what}.png`) });
      const look = () => page.evaluate(() => {
        const c = document.querySelector('canvas.dust'), main = c.parentElement.getBoundingClientRect(), k = c.width / c.clientWidth, d = c.getContext('2d').getImageData(0, 0, c.width, c.height).data;
        const dots = (r, more = 0) => { let n = 0; for (let y = Math.max(0, Math.floor((r.top - main.top - more) * k)); y < Math.min(c.height, (r.bottom - main.top + more) * k); y += 1) for (let x = Math.max(0, Math.floor((r.left - main.left - more) * k)); x < Math.min(c.width, (r.right - main.left + more) * k); x += 1) if (d[(y * c.width + x) * 4 + 3] > 25) n += 1; return n; };
        const hit = [], range = document.createRange(), root = document.querySelector('.journal-column');
        for (const e of root.querySelectorAll('button, a, input, textarea, [role="note"], [role="status"]')) { const n = dots(e.getBoundingClientRect(), 3); if (n) hit.push([e.tagName, e.className.toString().slice(0, 30), n]); }
        const walk = document.createTreeWalker(root, NodeFilter.SHOW_TEXT);
        while (walk.nextNode()) { if (!walk.currentNode.nodeValue.trim()) continue; range.selectNodeContents(walk.currentNode); for (const r of range.getClientRects()) { const n = dots(r, 3); if (n) hit.push([walk.currentNode.parentElement.tagName, n]); } }
        return { hit, all: dots(main) };
      });
      const move = (n) => page.evaluate((y) => { let s = document.querySelector('.journal-column'); while (s && s.scrollHeight <= s.clientHeight + 1) s = s.parentElement; if (s) s.scrollTop = y; }, n);
      await page.goto(`${on.base}/ui-v2.html#/diary`);
      await page.locator('.journal-days button').first().waitFor({ timeout: 20_000 });
      await page.waitForTimeout(1500); await settled(page); await shot('1-calendar');
      const seen = [];
      for (const by of [0, 120, 400, 99_999]) { await move(by); await page.waitForTimeout(300); await settled(page); const l = await look(); seen.push(l.all); check(l.hit.length === 0, `${at}: moved by ${by}: behind no day, word or button`, l); }
      await shot('2-end'); console.log(`     ${at}: points of it to be seen, from the top to the end: ${seen.join(', ')}`);
      await move(0); await page.locator('.journal-view button').nth(1).click(); await page.waitForTimeout(700); await settled(page); await shot('3-list');
      const list = await look(); check(list.hit.length === 0, `${at}: nor in the list`, list);
      check(wrong.length === 0, `${at}: no errors`, wrong);
      await ctx.close();
    } finally { on.child.kill(); }
  };

  // The person's own colours: another palette, and true black off, where the page has a dark ground of its own.
  const looks = async (name, appearance, black, size = phone) => {
    const on = await stub(), at = `look/${size.name}/${name}`;
    try {
      const { ctx, page, wrong, to } = await open(on, size, 'dark');
      await page.addInitScript((a) => { localStorage.setItem('noevia.v2.appearance', JSON.stringify(a)); }, appearance);
      for (const [room, hash, ready] of [['chat', '#/chat/qa-c1', '.thread'], ['diary', '#/diary', '.journal-days button']]) {
        if (room === 'chat') await page.goto(`${on.base}/ui-v2.html${hash}`); else await to(hash);
        await page.locator(ready).first().waitFor({ timeout: 20_000 });
        await page.waitForTimeout(3000);
        await settled(page);
        await page.screenshot({ path: path.join(OUT, `look-${size.name}-${name}-${room}.png`) });
        const l = await page.evaluate(LOOK);
        check((l.bg === '0,0,0') === black, `${at}/${room}: ${black ? 'true black' : 'a dark ground of its own'}`, l.bg);
        check(l.on && l.free > 0.1 && l.worst >= 4.5, `${at}/${room}: it can be seen, and words over it read at 4.5:1 or more`, l);
      }
      check(wrong.length === 0, `${at}: no errors`, wrong);
      await ctx.close();
    } finally { on.child.kill(); }
  };

  const surprises = async (size) => {
    const on = await stub(), at = `surprises/${size.name}`;
    try {
      // A place on earth where it is two at night just now, and one where it is noon.
      const zone = (hour) => { const off = (((hour - new Date().getUTCHours()) % 24) + 36) % 24 - 12; return off === 0 ? 'Etc/GMT' : `Etc/GMT${off > 0 ? '-' : '+'}${Math.abs(off)}`; };
      const talk = async (timezoneId) => {
        const o = await open(on, size, 'dark', { timezoneId });
        await o.page.goto(`${on.base}/ui-v2.html#/chat`);
        const home = o.page.locator('.home-box textarea');
        await home.fill('Ferns it is.');
        await home.press(size.phone ? 'Control+Enter' : 'Enter');
        if (await home.count() && await home.inputValue().catch(() => '')) await o.page.getByRole('button', { name: /^Send/ }).first().click();
        await o.page.locator('.thread').waitFor();
        await o.page.waitForTimeout(4000);
        await settled(o.page);
        return o;
      };
      const night = await talk(zone(2)), noon = await talk(zone(12));
      // The window is the one bright grain on the dark side.
      const bright = (page) => page.evaluate(() => { const c = document.querySelector('canvas.dust'), d = c.getContext('2d').getImageData(0, 0, c.width, c.height).data; let n = 0; for (let i = 0; i < d.length; i += 4) if (d[i] > 235 && d[i + 1] > 235 && d[i + 3] > 200) n += 1; return n; });
      const [lit, dark] = [await bright(night.page), await bright(noon.page)];
      check(lit > dark, `${at}: at two at night a window is lit, at noon none`, { lit, dark });
      await night.page.screenshot({ path: path.join(OUT, `${size.name}-dark-9-window.png`) });
      const on2 = (page) => page.evaluate(() => { const c = document.querySelector('canvas.dust'), k = c.width / c.clientWidth, m = c.parentElement.getBoundingClientRect(), b = document.querySelector('.dock .composer').getBoundingClientRect(); const d = c.getContext('2d').getImageData(Math.round((b.left - m.left + 20) * k), Math.round((b.top - m.top - 32) * k), Math.round(110 * k), Math.round(32 * k)).data; let n = 0; for (let i = 3; i < d.length; i += 4) if (d[i] > 30) n += 1; return n; });
      const before = await on2(noon.page);
      await noon.page.evaluate(() => { window.qa.later = 601_000; document.dispatchEvent(new Event('visibilitychange')); });
      await noon.page.waitForTimeout(700);
      await noon.page.screenshot({ path: path.join(OUT, `${size.name}-dark-9-seat-way.png`) });
      check(await settled(noon.page), `${at}: the moon sits, and all is still`);
      const sat = await on2(noon.page);
      check(sat > before + 80, `${at}: after ten quiet minutes it sits on the writing box`, { before, sat });
      await noon.page.screenshot({ path: path.join(OUT, `${size.name}-dark-9-seat.png`) });
      const box = noon.page.locator('.dock textarea');
      await box.fill('And the ivy?');
      await box.press(size.phone ? 'Control+Enter' : 'Enter');
      if (await box.inputValue()) await noon.page.getByRole('button', { name: /^Send/ }).first().click();
      await noon.page.waitForTimeout(3000);
      await settled(noon.page);
      check(await on2(noon.page) < sat - 80, `${at}: with the next message it gets up`);
      check(night.wrong.length + noon.wrong.length === 0, `${at}: no errors`, [night.wrong, noon.wrong]);
      await night.ctx.close(); await noon.ctx.close();
    } finally { on.child.kill(); }
  };

  const novie = async (size, scheme, [name, appearance] = []) => {
    const on = await stub({ AGENTS_BACKEND: '1', QA_AGENT_STATES: '1', QA_NOVIE_TAB: '1' }), at = `novie/${size.name}/${name ?? scheme}`;
    const door = async (set) => (await fetch(`${on.base}/api/qa-novie-tab`, { method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify({ set }) })).json();
    try {
      const { ctx, page, wrong, to } = await open(on, size, scheme);
      if (name) await page.addInitScript((a) => { localStorage.setItem('noevia.v2.appearance', JSON.stringify(a)); }, appearance);
      // The page asks by itself only with the focus; here the button is pressed.
      await page.addInitScript(() => { Document.prototype.hasFocus = () => false; });
      const shot = (what) => page.screenshot({ path: path.join(OUT, name ? `look-${name}-${what}.png` : `${size.name}-${scheme}-${what}.png`) });
      // How much colour there is above the edge: her light is the only thing on this page's canvas that has any.
      const rose = () => page.evaluate(() => { const c = document.querySelector('canvas.dust'), d = c.getContext('2d').getImageData(0, 0, c.width, c.height).data; let n = 0, x = 0; for (let i = 0; i < d.length; i += 4) if (d[i + 3] > 40 && Math.abs(d[i] - d[i + 1]) > 40) { n += 1; x += (i / 4) % c.width; } return { n, x: n ? x / n / c.width : 0 }; });
      await page.goto(`${on.base}/ui-v2.html#/agents`);
      await page.locator('[data-novie-tab="locked"]').waitFor({ timeout: 20_000 });
      check(await settled(page), `${at}: locked, it settles`);
      await shot('10-locked');
      check((await rose()).n < 20, `${at}: locked: the grey edge, no light`, await rose());
      const { key } = await door();
      const cdp = await ctx.newCDPSession(page);
      await cdp.send('WebAuthn.enable');
      const { authenticatorId } = await cdp.send('WebAuthn.addVirtualAuthenticator', { options: { protocol: 'ctap2', transport: 'internal', hasResidentKey: true, hasUserVerification: true, isUserVerified: true, automaticPresenceSimulation: true } });
      await cdp.send('WebAuthn.addCredential', { authenticatorId, credential: { credentialId: Buffer.from(key.id, 'base64url').toString('base64'), isResidentCredential: false, rpId: 'localhost', privateKey: key.privateKey, signCount: 0 } });
      await page.locator('[data-novie-unlock]').click();
      await page.locator('[data-novie-tab="open"]').waitFor({ timeout: 15_000 });
      await page.waitForTimeout(1500);
      check(await settled(page), `${at}: awake, it is still`);
      await shot('11-awake');
      const awake = await rose(), l = await page.evaluate(LOOK);
      check(awake.n > 300, `${at}: awake: her light`, awake);
      check(l.worst >= 4.5, `${at}: words there read at 4.5:1 or more`, l);
      const n = await page.evaluate(() => window.qa.pictures);
      await page.locator('[data-novie-box]').fill('Good morning');
      if (size.phone) await page.locator('[data-novie-send]').tap(); else await page.locator('[data-novie-box]').press('Enter');
      await page.locator('[data-novie-live]').waitFor({ timeout: 8000 }).catch(() => {});
      await page.waitForTimeout(500);
      await shot('12-answering');
      await page.waitForFunction(() => !document.querySelector('[data-novie-live]'), null, { timeout: 30_000 });
      check(await page.evaluate(() => window.qa.pictures) > n + 5, `${at}: it moves while she answers`);
      check(await settled(page), `${at}: and stops when she has`);
      // What she is at elsewhere stands under her name, right where the edge and her light are.
      await door({ doing: { kind: 'elsewhere', where: 't3', words: 'Reading through the long settings page and putting down what is missing', step: 'reading', done: 3, of: 8, since: Date.now() - 240_000, thread: null } });
      await page.evaluate(() => { document.dispatchEvent(new Event('visibilitychange')); window.dispatchEvent(new Event('focus')); });
      const line = page.locator('[data-novie-doing]');
      await line.waitFor({ timeout: 20_000 }).catch(() => {});
      check(await line.count() === 1, `${at}: what she is doing is there`);
      await settled(page);
      await shot('14-doing');
      const busy = await page.evaluate(LOOK);
      check((await rose()).n > 100, `${at}: and it can still be seen`, await rose());
      check(busy.worst >= 4.5, `${at}: her light behind that line leaves it at 4.5:1 or more`, busy);
      await door({ doing: null });
      await door({ novie: 'asleep', wakes: Date.now() + 3_600_000 });
      await page.evaluate(() => { document.dispatchEvent(new Event('visibilitychange')); window.dispatchEvent(new Event('focus')); });
      await page.reload();
      await page.locator('[data-novie-tab]').waitFor({ timeout: 20_000 });
      if (await page.locator('[data-novie-tab="locked"]').count()) await page.locator('[data-novie-unlock]').click();
      await page.locator('[data-novie-tab="open"]').waitFor({ timeout: 15_000 });
      await page.waitForTimeout(1500);
      await settled(page);
      await shot('13-asleep');
      const asleep = await rose();
      check(asleep.n < awake.n / 2, `${at}: asleep: a trace at most`, { asleep, awake });
      await to('#/chat');
      await page.waitForTimeout(500);
      check(await settled(page) && (await page.evaluate(LOOK)).free > 0.3, `${at}: and on to the planet of Chat`);
      check(wrong.length === 0, `${at}: no errors`, wrong);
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

  // The lines that stand on the page by themselves, right where the planet is: each measured in its own colour, in three palettes.
  const alone = async (scheme) => {
    const run = async (name, env, before, line) => {
      const on = await stub(env), at = `line/${scheme}/${name}`;
      try {
        const { ctx, page, to, wrong } = await open(on, phone, scheme);
        await before(page, on, to);
        await page.locator(line).first().waitFor({ timeout: 30_000 });
        await page.waitForTimeout(1500);
        await settled(page);
        for (const preset of ['burgundy', 'cobalt', 'graphite']) {
          await page.evaluate((id) => { const d = document.documentElement.dataset; if (id === 'burgundy') delete d.preset; else d.preset = id; }, preset);
          await page.waitForTimeout(400);
          const l = await page.evaluate((sel) => {
            const c = document.querySelector('canvas.dust'), k = c.width / c.clientWidth, main = c.parentElement.getBoundingClientRect(), one = document.createElement('canvas').getContext('2d', { willReadFrequently: true });
            const rgb = (v) => { one.clearRect(0, 0, 1, 1); one.fillStyle = v; one.fillRect(0, 0, 1, 1); return [...one.getImageData(0, 0, 1, 1).data].slice(0, 3); };
            const lum = (p) => { const [r, h, b] = p.map((v) => v / 255).map((v) => (v <= 0.03928 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4)); return 0.2126 * r + 0.7152 * h + 0.0722 * b; };
            const ratio = (a, b) => { const [x, y] = [lum(a), lum(b)].sort((p, q) => q - p); return (x + 0.05) / (y + 0.05); };
            const bg = rgb(getComputedStyle(document.documentElement).getPropertyValue('--bg').trim()), d = c.getContext('2d').getImageData(0, 0, c.width, c.height).data, range = document.createRange();
            let under = 0, worst = 99, plain = 99;
            for (const e of document.querySelectorAll(sel)) {
              const walk = document.createTreeWalker(e, NodeFilter.SHOW_TEXT);
              while (walk.nextNode()) {
                const n = walk.currentNode;
                if (!n.nodeValue.trim() || n.parentElement.closest('button.bg-surface, [data-variant="secondary"]')) continue;
                const ink = rgb(getComputedStyle(n.parentElement).color);
                plain = Math.min(plain, ratio(ink, bg));
                range.selectNodeContents(n);
                for (const r of range.getClientRects()) for (let y = Math.floor((r.top - main.top) * k); y < (r.bottom - main.top) * k; y += 1) for (let x = Math.floor((r.left - main.left) * k); x < (r.right - main.left) * k; x += 1) {
                  const o = (y * c.width + x) * 4, a = d[o + 3] / 255;
                  if (!a) continue;
                  under += 1;
                  worst = Math.min(worst, ratio(ink, [0, 1, 2].map((i) => d[o + i] * a + bg[i] * (1 - a))));
                }
              }
            }
            return { under, worst: Math.round(worst * 100) / 100, plain: Math.round(plain * 100) / 100 };
          }, line);
          check(l.worst >= 4.5, `${at}/${preset}: ${l.under} points of dust under it, ${l.worst}:1 (${l.plain}:1 without)`, l);
          if (preset === 'burgundy') await page.screenshot({ path: path.join(OUT, `line-${name}-${scheme}.png`) });
        }
        check((await page.evaluate(LOOK)).worst >= 4.5, `${at}: and so does everything else there`);
        check(wrong.length === 0, `${at}: no errors`, wrong);
        await ctx.close();
      } finally { on.child.kill(); }
    };
    const say = async (page) => { const box = page.locator('.dock textarea'); await box.fill('A balcony wants ferns.'); await box.press('Control+Enter'); if (await box.inputValue()) await page.getByRole('button', { name: /^Send/ }).first().click(); };
    await run('no-model', { QA_NOMODEL: '1' }, async (page, on) => { await page.goto(`${on.base}/ui-v2.html#/chat`); }, '.chat-home-body > p[role="status"]');
    await run('not-saved', {}, async (page, on) => {
      await page.route('**/api/chats/*/history', (route) => (route.request().method() === 'GET' ? route.fallback() : route.fulfill({ status: 500, json: { error: 'QA' } })));
      await page.goto(`${on.base}/ui-v2.html#/chat/qa-c1`);
      await page.locator('.thread').waitFor({ timeout: 20_000 });
      await page.waitForTimeout(3500);
      await say(page);
    }, 'main p.text-danger[role="status"]');
    await run('too-long', { QA_TOO_LONG: '1' }, async (page, on) => {
      await page.goto(`${on.base}/ui-v2.html#/chat/qa-too-long`);
      await page.locator('.thread').waitFor({ timeout: 20_000 });
      await page.waitForTimeout(3500);
      await say(page);
    }, 'main div.text-fg-muted[role="status"]:has(button)');
  };

  // What the layer adds to scrolling a chat of 300 messages, with the processor four times slower. Without: the canvas gives no pen, so nothing of it runs.
  const scrolls = async (size) => {
    const on = await stub(), much = {};
    try {
      const say = 'A balcony wants ferns, ivy and a little patience; the light comes round at about four and goes again before the kettle is done. ';
      const history = Array.from({ length: 300 }, (_, i) => (i % 2 ? { role: 'assistant', model: 'Synthetic-27B', content: `${say.repeat(2 + (i % 5))}\n\n- one **fern**\n- two \`pots\`\n- a third thing\n\n${i % 12 === 5 ? `\`\`\`js\n${'const pot = water(fern, 3);\n'.repeat(60)}\`\`\`\n\n` : ''}${say}` } : { role: 'user', content: `QA ${i}: ${say}` }));
      for (const way of ['without', 'with', 'without', 'with', 'without', 'with']) {
        const { ctx, page } = await open(on, size, 'dark');
        if (way === 'without') await page.addInitScript(() => { const was = HTMLCanvasElement.prototype.getContext; HTMLCanvasElement.prototype.getContext = function none(...a) { return this.classList.contains('dust') ? null : was.apply(this, a); }; });
        await page.route('**/api/chats/qa-c1/history', (route) => (route.request().method() === 'GET' ? route.fulfill({ json: { history, revision: 'r0' } }) : route.fallback()));
        await page.goto(`${on.base}/ui-v2.html#/chat/qa-c1`);
        await page.locator('.thread').waitFor({ timeout: 20_000 });
        await page.waitForTimeout(5000);
        const cdp = await ctx.newCDPSession(page);
        await cdp.send('Performance.enable');
        await cdp.send('Emulation.setCPUThrottlingRate', { rate: 4 });
        const read = async () => Object.fromEntries((await cdp.send('Performance.getMetrics')).metrics.map((m) => [m.name, m.value]));
        const go = (ms) => page.evaluate((time) => new Promise((done) => {
          let s = document.querySelector('.thread');
          while (s && s.scrollHeight <= s.clientHeight + 1) s = s.parentElement;
          const from = performance.now(); let n = 0;
          const step = (t) => { s.scrollTop -= 20; n += 1; if (t - from < time) requestAnimationFrame(step); else done({ frames: n, messages: document.querySelectorAll('.thread > *').length }); };
          requestAnimationFrame(step);
        }), ms);
        const going = go(1500);
        await page.waitForTimeout(800);
        const during = way === 'with' ? await page.evaluate(LOOK) : null;
        await going;
        if (during) check(during.under > 0 && during.worst >= 4.5, `scroll/${size.name}: in the middle of it words read at 4.5:1 or more`, during);
        // Measured in the middle of one long scroll: beginning and stopping draw a few pictures each, once.
        const count = () => page.evaluate(() => window.qa.pictures), long = go(6600);
        await page.waitForTimeout(900);
        const pictures = await count(), a = await read();
        await page.waitForTimeout(5000);
        const b = await read(), drawn = await count() - pictures, ran = await long, over = b.Timestamp - a.Timestamp;
        const script = ((b.ScriptDuration - a.ScriptDuration) * 1000) / over, all = ((b.TaskDuration - a.TaskDuration) * 1000) / over;
        (much[way] ??= []).push({ script, all, frames: ran.frames / 6.6, pictures: drawn / over, messages: ran.messages });
        if (way === 'with') { await page.waitForTimeout(3000); await page.screenshot({ path: path.join(OUT, `scroll-${size.name}.png`) }); const l = await page.evaluate(LOOK); check(l.worst >= 4.5 && l.free > during.free, `scroll/${size.name}: stopped, it is bright again, and words read at 4.5:1 or more`, l); }
        await ctx.close();
      }
      const mid = (way, k) => much[way].map((x) => x[k]).sort((x, y) => x - y)[1], round = (v) => Math.round(v * 100) / 100;
      const more = mid('with', 'script') - mid('without', 'script'), whole = mid('with', 'all') - mid('without', 'all'), frames = mid('with', 'frames');
      check(mid('with', 'messages') >= 300 && mid('with', 'pictures') < 1, `scroll/${size.name}: ${mid('with', 'messages')} messages, ${round(mid('with', 'pictures'))} pictures a second`, much);
      check(more / frames <= 1, `scroll/${size.name}, processor 4x slower: scripts ${round(mid('without', 'script'))} ms a second without the layer, ${round(mid('with', 'script'))} with it: ${round(more / frames)} ms more a frame at ${round(frames)} frames a second (all work of the page: ${round(whole / frames)} ms more a frame)`, much);
    } finally { on.child.kill(); }
  };

  const cost = async (size) => {
    const on = await stub();
    try {
      const { ctx, page, to } = await open(on, size, 'dark');
      const cdp = await ctx.newCDPSession(page);
      await page.goto(`${on.base}/ui-v2.html#/projects`);
      await page.waitForTimeout(2500);
      await cdp.send('Emulation.setCPUThrottlingRate', { rate: 4 });
      await page.evaluate(() => { window.qa.cost = []; });
      await to('#/chat/qa-c1');
      await page.waitForTimeout(6000);
      const all = await page.evaluate(() => window.qa.cost), sorted = all.slice(1).sort((a, b) => a - b), q = (p) => Math.round((sorted[Math.floor((sorted.length - 1) * p)] ?? 0) * 10) / 10;
      const m = await page.evaluate(LOOK);
      check(all.length > 20 && q(0.95) < 16, `cost/${size.name}, processor 4x slower: first picture ${Math.round(all[0])} ms (the shapes are made then), after it half within ${q(0.5)} ms, 95 of 100 within ${q(0.95)} ms, ${all.length} pictures; canvas ${m.megabytes} MB`);
      await ctx.close();
    } finally { on.child.kill(); }
  };

  const still = async () => {
    const on = await stub();
    try {
      for (const [name, more, motion] of [['reduce motion', { reducedMotion: 'reduce' }], ['calm', {}, 'calm'], ['off', {}, 'off']]) {
        const { ctx, page, to } = await open(on, phone, 'dark', more);
        await page.addInitScript((m) => { window.qaMotion = m; }, motion);
        await page.goto(`${on.base}/ui-v2.html#/projects`);
        await page.waitForTimeout(1500);
        const n = await page.evaluate(() => window.qa.pictures);
        await to('#/chat/qa-c1');
        await page.locator('.thread').waitFor();
        await page.waitForTimeout(3500);
        const drawn = await page.evaluate(() => window.qa.pictures) - n;
        if (motion === 'off') check(await page.locator('canvas.dust').count() === 0 && drawn === 0, `${name}: nothing at all`);
        else check(drawn >= 1 && drawn <= 12 && (await page.evaluate(LOOK)).on, `${name}: a still picture, ${drawn} drawn while the page was put together`);
        await ctx.close();
      }
      const { ctx, page } = await open(on, phone, 'dark', { forcedColors: 'active' });
      await page.goto(`${on.base}/ui-v2.html#/chat/qa-c1`);
      await page.locator('.thread').waitFor();
      check(!(await page.locator('canvas.dust').isVisible()), 'forced colours: nothing behind the words');
      await ctx.close();
    } finally { on.child.kill(); }
  };
  // Her question over it: with the keyboard open as on an iPhone, two narrow phones, letters of 100 and 200 %, and the background moving, still and off.
  const question = async (width, big, motion) => {
    const on = await stub({ AGENTS_BACKEND: '1', QA_AGENT_STATES: '1', QA_NOVIE_TAB: '1' }), at = `question/${width}/${big ? '200' : '100'} %/${motion}`;
    const own = big ? await chromium.launch({ ...(process.env.QA_CHROME_PATH ? { executablePath: process.env.QA_CHROME_PATH } : {}), args: ['--blink-settings=defaultFontSize=32'] }) : browser;
    try {
      const { ctx, page, wrong } = await open(on, { width, height: width === 320 ? 568 : 852, phone: true }, 'dark', {}, own);
      await page.addInitScript((m) => { window.qaMotion = m; Document.prototype.hasFocus = () => false; }, motion);
      await page.goto(`${on.base}/ui-v2.html#/agents`);
      await page.locator('[data-novie-tab="locked"]').waitFor({ timeout: 20_000 });
      const { key } = await (await fetch(`${on.base}/api/qa-novie-tab`, { method: 'POST', headers: { 'content-type': 'application/json' }, body: '{"set":{}}' })).json(), cdp = await ctx.newCDPSession(page);
      await cdp.send('WebAuthn.enable');
      const { authenticatorId } = await cdp.send('WebAuthn.addVirtualAuthenticator', { options: { protocol: 'ctap2', transport: 'internal', hasResidentKey: true, hasUserVerification: true, isUserVerified: true, automaticPresenceSimulation: true } });
      await cdp.send('WebAuthn.addCredential', { authenticatorId, credential: { credentialId: Buffer.from(key.id, 'base64url').toString('base64'), isResidentCredential: false, rpId: 'localhost', privateKey: key.privateKey, signCount: 0 } });
      await page.locator('[data-novie-unlock]').click();
      await page.locator('[data-novie-tab="open"]').waitFor({ timeout: 15_000 });
      await page.locator('[data-novie-box]').fill('#command'); await page.locator('[data-novie-send]').tap();
      await page.locator('[data-novie-ask]').waitFor({ timeout: 10_000 }); await page.waitForTimeout(1800);
      // The card's own ground: solid, and what lies behind it is not to be seen.
      const ground = await page.evaluate(() => { const c = document.querySelector('[data-novie-ask]'); for (let e = c; e; e = e.parentElement) { const v = getComputedStyle(e).backgroundColor, a = /rgba\([^)]*,\s*([\d.]+)\)/.exec(v); if (!a || Number(a[1]) === 1) return { solid: c === e || c.contains(e), at: e.className.toString().slice(0, 40) }; if (e === c.closest('.nt-scroll')) break; } return { solid: false }; });
      check(ground.solid, `${at}: the card has a ground of its own`, ground);
      const reach = () => page.evaluate(() => ['[data-novie-allow]', '[data-novie-deny]'].map((s) => { const b = document.querySelector(s); if (!b) return `${s}: gone`; b.scrollIntoView({ block: 'nearest' }); const r = b.getBoundingClientRect(), v = window.visualViewport, x = (r.left + r.right) / 2, y = (r.top + r.bottom) / 2; return r.bottom <= v.offsetTop + v.height + 1 && r.top >= v.offsetTop - 1 && b.contains(document.elementFromPoint(x, y)) ? null : `${s}: ${Math.round(r.top)} to ${Math.round(r.bottom)} of ${Math.round(v.height)}`; }).filter(Boolean));
      const open1 = await reach(); check(!open1.length, `${at}: Allow and Deny are in reach`, open1);
      await page.screenshot({ path: path.join(OUT, `question-${width}-${big ? 200 : 100}-${motion}.png`) });
      await page.locator('[data-novie-box]').focus();
      await openKeyboard(page, width === 320 ? 315 : 516);
      await page.waitForTimeout(900);
      const typing = await reach(); check(!typing.length, `${at}: with the keyboard open too`, typing);
      await page.screenshot({ path: path.join(OUT, `question-${width}-${big ? 200 : 100}-${motion}-keyboard.png`) });
      if (motion === 'soft') { const n = await page.evaluate(() => window.qa.pictures); await page.locator('[data-novie-box]').fill('a longer line that he types while the keyboard is open'); await page.waitForTimeout(1200); check(await page.evaluate(() => window.qa.pictures) === n, `${at}: and nothing is drawn while he types`); }
      check(wrong.length === 0, `${at}: no errors`, wrong);
      await ctx.close();
    } finally { on.child.kill(); if (own !== browser) await own.close(); }
  };
  try {
    // Six pages at a time: more of them wait for each other, and the pictures come late.
    const all = await few(6, [() => pictures(phone, 'dark'), () => pictures(phone, 'light'), () => pictures(computer, 'dark'), () => pictures(computer, 'light'), () => unblurred(phone), () => unblurred(computer), () => still(), () => low(phone, 'dark'), () => low(phone, 'light'), () => low({ name: 'phone', width: 320, height: 640, phone: true }, 'dark', 'de-DE'), () => low(computer, 'dark'), () => low(computer, 'light'), ...[320, 393].flatMap((w) => [false, true].flatMap((big) => ['soft', 'calm', 'off'].map((m) => () => question(w, big, m)))), () => alone('dark'), () => alone('light'), () => diary(phone, 'dark'), () => diary(phone, 'light'), () => diary(computer, 'dark'), () => diary(computer, 'light'), () => surprises(phone), () => surprises(computer), () => novie(phone, 'dark'), () => novie(phone, 'light'), () => novie(computer, 'dark'), () => novie(computer, 'light'), () => novie(phone, 'dark', ['cobalt', { preset: 'cobalt' }]), () => novie(phone, 'dark', ['not-black', { trueBlack: false }]), () => looks('cobalt', { preset: 'cobalt' }, true), () => looks('burgundy', {}, true, computer), () => looks('cobalt', { preset: 'cobalt' }, true, computer), () => looks('not-black', { trueBlack: false }, false, computer), () => looks('cobalt-not-black', { preset: 'cobalt', trueBlack: false }, false, computer), () => looks('not-black', { trueBlack: false }, false), () => looks('cobalt-not-black', { preset: 'cobalt', trueBlack: false }, false), ...[[{ name: 'small', width: 320, height: 640, phone: true }, 'en-GB'], [{ name: 'small', width: 320, height: 640, phone: true }, 'de-DE'], [phone, 'en-GB'], [phone, 'fr-FR'], [{ name: 'laptop', width: 1280, height: 800 }, 'en-GB']].map(([s, l]) => () => nowhere(s, l))]);
    // The minutes: nothing else runs beside them but each other.
    all.push(...await few(6, [phone, computer].flatMap((size) => ['soft', 'calm', 'lively'].map((m) => () => rest(size, m)))));
    // Alone, so nothing else takes the processor.
    for (const size of [phone, computer]) all.push(...await Promise.allSettled([cost(size)]), ...await Promise.allSettled([scrolls(size)]));
    for (const r of all) if (r.status === 'rejected') check(false, `stopped: ${String(r.reason).slice(0, 400)}`);
  } finally { await browser.close(); }
  console.log(`${passed} passed, ${failed} failed`);
  process.exit(failed ? 1 : 0);
})();
