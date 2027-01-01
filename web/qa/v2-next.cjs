#!/usr/bin/env node
// The next front end's frame (src/v2/next/Frame.tsx, HerMenu.tsx) at its own address, /next, on the stub server with Novie's made-up door: the bar, the header, her menu, every line's page,
// reload, Back and a link into a page, locked, and the way there and back. With pictures. The pages themselves have their own checks.
'use strict';
const fs = require('node:fs');
const path = require('node:path');
const { spawn } = require('node:child_process');
const { takePort } = require('./ports.cjs');

const DIST = path.resolve(process.env.QA_DIST || path.join(__dirname, '..', 'dist'));
const OUT = path.resolve(process.env.QA_SHOTS || path.join(__dirname, '..', '..', 'reports', 'next'));
const { chromium } = require(process.env.PLAYWRIGHT_MODULE || 'playwright-core');
const SIZES = [
  { name: '390', width: 390, height: 844, phone: true }, { name: '390-light', width: 390, height: 844, phone: true, scheme: 'light' }, { name: '320-de', width: 320, height: 640, phone: true, locale: 'de-DE' },
  { name: '390-de-200', width: 390, height: 844, phone: true, locale: 'de-DE', letters: 200 }, { name: 'side', width: 740, height: 340, phone: true },
  { name: '820', width: 820, height: 1180 }, { name: '1280', width: 1280, height: 800 }, { name: '1280-light', width: 1280, height: 800, scheme: 'light' }, { name: '1440-de', width: 1440, height: 900, locale: 'de-DE' },
];
/** Each part ends well within the time a script has in scripts/qa-ci. By itself this file does the phones; v2-next-small.cjs and v2-next-wide.cjs the rest. QA_SIZES=all: every one, by hand. */
const PARTS = { phones: '390,390-light,320-de', small: '390-de-200,side,820', wide: '1280,1280-light,1440-de' };
let failed = 0, passed = 0;
const check = (ok, what, seen) => { if (ok) passed += 1; else failed += 1; console.log(`${ok ? 'PASS' : 'FAIL'}: ${what}${ok || seen === undefined ? '' : ` ${JSON.stringify(seen)}`}`); return ok; };

async function stub(env) {
  const port = takePort();
  const child = spawn(process.execPath, [path.join(__dirname, 'v2-stub-server.cjs'), String(port)], { env: { ...process.env, QA_DIST: DIST, AGENTS_BACKEND: '1', QA_AGENT_STATES: '1', QA_CODE: '1', QA_TRY_NEW: '1', QA_NEXT: '1', ...env }, stdio: 'ignore' });
  const base = `http://localhost:${port}`;
  for (let i = 0; i < 300; i += 1) { try { if ((await fetch(`${base}/api/ready`)).status < 500) return { child, base }; } catch { /* not up yet */ } await new Promise((r) => setTimeout(r, 100)); }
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
async function open(browser, base, size, focus = true) {
  await fetch(`${base}/api/auth/login/password`, { method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify({ username: 'qa-v2', password: 'qa-v2-password' }) });
  const ctx = await browser.newContext({ viewport: { width: size.width, height: size.height }, colorScheme: size.scheme || 'dark', isMobile: !!size.phone, deviceScaleFactor: size.phone ? 2 : 1, hasTouch: !!size.phone, reducedMotion: 'reduce', locale: size.locale || 'en-US' });
  await ctx.addInitScript(({ s, f, l }) => {
    try { localStorage.setItem('noevia.v2.themeNext', JSON.stringify(s)); } catch { /* none */ }
    Document.prototype.hasFocus = () => f;
    if (l) document.addEventListener('DOMContentLoaded', () => { document.documentElement.style.fontSize = `${l}%`; });
  }, { s: size.scheme || 'dark', f: focus, l: size.letters });
  if (size.locale === 'de-DE') await ctx.route('**/api/auth/session', async (r) => { const res = await r.fetch(); const b = await res.json(); if (b.user) b.user.locale = 'de-DE'; await r.fulfill({ response: res, json: b }); });
  const page = await ctx.newPage();
  page.on('pageerror', (e) => check(false, `${size.name}: page error ${String(e).slice(0, 160)}`));
  return { ctx, page };
}

/** The lights of tasks that need him, as anybody sees them: yellow in the dots, each with its tail as one. */
const yellows = (page) => page.evaluate(() => {
  const c = document.querySelector('canvas[data-dots="back"]'); if (!c || !c.width) return null;
  const k = c.width / c.getBoundingClientRect().width, d = c.getContext('2d').getImageData(0, 0, c.width, c.height).data, at = [];
  for (let i = 0; i < d.length; i += 4) if (d[i + 3] > 130 && d[i] - d[i + 2] > 60 && d[i + 1] - d[i + 2] > 30) at.push([(i / 4 % c.width) / k, Math.floor(i / 4 / c.width) / k]);
  const groups = [];
  for (const p of at) { const near = groups.filter((g) => g.some((q) => Math.hypot(p[0] - q[0], p[1] - q[1]) < 14)); const one = [p, ...near.flat()]; for (const g of near) groups.splice(groups.indexOf(g), 1); groups.push(one); }
  return groups.map((g) => ({ x: Math.round(g.reduce((s, p) => s + p[0], 0) / g.length), y: Math.round(g.reduce((s, p) => s + p[1], 0) / g.length), n: g.length }));
});

/** She asks to allow something, and in a task she asks a question, with everything joined: the page stays, here and on another page, and he can answer both. */
async function sheAsks(page, base, at, size, shot) {
  const hit = (l) => (size.phone ? l.tap({ timeout: 15000 }) : l.click({ timeout: 15000 })), go = async (hash) => { await page.evaluate((h) => { location.hash = h; }, hash); await page.waitForTimeout(1200); };
  const frame = () => page.evaluate(() => { const seen = (e) => !!e && e.getClientRects().length > 0; return { bar: seen(document.querySelector('[data-next-bar]:not([data-next-bar="kept"]), [data-next-side]')), name: seen(document.querySelector('main .nx-word')), her: document.querySelector('main [data-next-her]')?.dataset.nextHer ?? null, lit: [...document.querySelectorAll('.nx-logo')].filter(seen).map((e) => e.dataset.lit ?? '') }; });
  const stands = async (what, her) => { const f = await frame(); check(f.bar && f.name && f.lit.length > 0 && f.lit.every((x) => x.includes('needs')) && (!her || f.her === her), `${at}: ${what}: the page stays, and the logo has its light`, f); };
  await go('#/agents'); await page.locator('[data-novie-box]').fill('#command'); await hit(page.locator('[data-novie-send]'));
  const card = page.locator('[data-novie-ask]').first(); await card.waitFor({ timeout: 15000 }); await page.waitForTimeout(900);
  const request = await card.getAttribute('data-novie-ask'); await stands('she asks for an Allow', 'next.her.asks'); await shot(page, '9-asks-allow');
  await go('#/diary'); await stands('she asks, and he is in the Diary'); await go('#/agents/our-tasks'); await stands('she asks, and he is at Tasks', 'next.her.asks');
  await go('#/agents'); await card.waitFor({ timeout: 8000 }); const allow = page.locator('[data-novie-allow]:visible').first();
  check(await page.locator('[data-novie-deny]:visible').first().isEnabled(), `${at}: "Deny" can be pressed`);
  // He reads it to its end; then "Allow" is there for him. It is earned as ever: nothing here helps it along.
  for (let i = 0; i < 12 && !(await allow.isEnabled().catch(() => false)); i += 1) { await card.evaluate((e) => { for (const x of [e, ...e.querySelectorAll('*')]) if (x.scrollHeight > x.clientHeight + 1 && /auto|scroll/.test(getComputedStyle(x).overflowY)) x.scrollBy(0, x.clientHeight * 0.8); }); await page.waitForTimeout(700); }
  const from = (await door(base)).heard.length; await page.waitForTimeout(800); await hit(allow);
  const gone = await card.waitFor({ state: 'detached', timeout: 8000 }).then(() => true, () => false), said = (await door(base)).heard.slice(from).filter((x) => x.do === 'approval').map((x) => `${x.step} ${x.choice} ${x.request}`);
  check(gone && said.join() === `begin once ${request},answer once ${request}`, `${at}: he allows it once, and she hears it once`, { gone, said }); await page.waitForTimeout(900); await stands('allowed');
  // A question of hers in a task.
  await go('#/agents/our-tasks'); await hit(page.locator('[data-task]', { hasText: 'Frost plan' }).first()); await page.locator('[data-task-question]').waitFor({ timeout: 8000 }); await page.waitForTimeout(700);
  const f = await frame(); check(f.bar && f.lit.every((x) => x.includes('needs')), `${at}: she asks in a task: the page stays`, f); await shot(page, '9-asks-question');
  await hit(page.locator('[data-task-choice="0"]')); const over = await page.locator('[data-task-question]').waitFor({ state: 'detached', timeout: 8000 }).then(() => true, () => false);
  check(over && (await page.locator('[data-next-task="here"]').getAttribute('data-state')) === 'working', `${at}: he answers it, and she works on it`); check((await frame()).bar, `${at}: answered: the page stays`); await shot(page, '9-asks-answered');
  // She works at it, and he is in Chat: the picture and the line under her name say the same, and neither says "nothing for you". Stopped, both are as before.
  const both = () => page.evaluate(() => { const p = document.querySelector('.nt [data-moving-background]'); return `${p?.dataset.movingBackground} ${p?.hasAttribute('data-works') ? 'moves' : 'still'}, ${document.querySelector('main [data-next-her]')?.dataset.nextHer}`; });
  const becomes = async (want) => { let is = ''; for (let i = 0; i < 70; i += 1) { /* On a phone in Chat the page asks for the tasks every 20 seconds. */ is = await both(); if (is === want) break; await page.waitForTimeout(500); } return is; };
  await go('#/agents'); const works = await becomes('planet moves, next.her.onTask'); check(works === 'planet moves, next.her.onTask', `${at}: she works at a task and he is in Chat: planet and line say so`, works); await shot(page, '9-works-at-a-task');
  // On /next (c64a374ae), quiet awake state with a stopped task keeps Saturn turning (never the flat grey half sun).
  await door(base, { tasks: [['is', 'Frost plan', 'stopped']] }); const rests = await becomes('planet moves, next.her.awake'); check(rests === 'planet moves, next.her.awake', `${at}: stopped: living Saturn, and "Here"`, rests);
}

/** The button that unlocks her, before anybody has scrolled: whole between the header and the bar, large enough for a finger, and a press on it lands there. Empty: all well. */
const unlockInView = (page) => page.evaluate(() => {
  const b = [...document.querySelectorAll('main [data-novie-unlock]')].filter((e) => e.getClientRects().length); if (b.length !== 1) return `there ${b.length} times`;
  const r = b[0].getBoundingClientRect(), top = Math.max(0, ...[...document.querySelectorAll('main .top')].filter((e) => e.getClientRects().length).map((e) => e.getBoundingClientRect().bottom)), bar = [...document.querySelectorAll('[data-next-bar]:not([data-next-bar="kept"])')].find((e) => e.getClientRects().length), low = bar ? bar.getBoundingClientRect().top : innerHeight;
  const moved = [...document.querySelectorAll('main *')].some((e) => e.scrollTop > 0), hits = [r.left + 12, (r.left + r.right) / 2, r.right - 12].every((x) => b[0].contains(document.elementFromPoint(x, (r.top + r.bottom) / 2)));
  return [moved && 'scrolled', (r.top < top - 1 || r.bottom > low + 1) && `at ${Math.round(r.top)} to ${Math.round(r.bottom)}, room ${Math.round(top)} to ${Math.round(low)}`, r.height < 43.5 && `${Math.round(r.height)} high`, !hits && 'under something'].filter(Boolean).join(', ');
});

/** The number on Tasks lies on no word, at any size of letters. */
const covered = (page) => page.evaluate(() => [...document.querySelectorAll('.nx-place em')].filter((e) => e.getClientRects().length).flatMap((em) => {
  const a = em.getBoundingClientRect(), w = [...em.closest('.nx-place').querySelectorAll('span:not(.sr-only)')].flatMap((e) => { const r = document.createRange(); r.selectNodeContents(e); return e.children.length ? [] : [r.getBoundingClientRect()]; });
  return w.filter((b) => Math.min(a.right, b.right) - Math.max(a.left, b.left) > 1 && Math.min(a.bottom, b.bottom) - Math.max(a.top, b.top) > 3).map((b) => [a, b].map((x) => [x.left, x.top, x.right, x.bottom].map(Math.round)));
}));

/** What anybody can see of the frame as it stands. */
const look = (page) => page.evaluate(() => {
  const seen = (e) => e && e.getClientRects().length > 0 && getComputedStyle(e).visibility !== 'hidden' && !e.closest('[inert]');
  const rect = (e) => e.getBoundingClientRect(), text = (e) => (e.getAttribute('aria-label') || e.textContent).trim().slice(0, 30);
  const parts = [...document.querySelectorAll('[data-next-place], [data-next-line], [data-menu-button]')].filter(seen);
  // How wide the words want to be: a word half a pixel too wide is cut already.
  const wide = (e) => { const was = e.style.cssText; e.style.cssText += ';max-width:none;width:max-content;justify-self:start'; const w = e.getBoundingClientRect().width; e.style.cssText = was; return w; };
  const scrolls = (e) => !!e.closest('.nx-menu-panel, .nx-side');
  const words = [...document.querySelectorAll('[data-next-place] > span:not(.sr-only, .nx-face), .nx-face:not([data-turns="out"]) > span:not(.sr-only, .nx-place-logo), .nx-word')].filter(seen);
  const bar = document.querySelector('[data-next-bar], [data-next-side]'), name = document.querySelector('main .nx-name');
  const box = (e) => { const r = rect(e); return { x: Math.round(r.x), y: Math.round(r.y), w: Math.round(r.width), h: Math.round(r.height), bottom: Math.round(innerHeight - r.bottom) }; };
  return {
    over: document.documentElement.scrollWidth - innerWidth,
    cut: words.filter((e) => (e.scrollWidth > e.clientWidth + 1 || (e.closest('[data-next-place]') && wide(e) > e.getBoundingClientRect().width + 0.05)) && !(e.matches('.nx-word') && parseFloat(document.documentElement.style.fontSize) > 100)).map((e) => e.textContent),
    small: parts.filter((e) => rect(e).width < 43.5 || rect(e).height < 43.5).map((e) => `${text(e)} ${Math.round(rect(e).width)}x${Math.round(rect(e).height)}`),
    out: parts.filter((e) => { const r = rect(e); return r.left < -0.5 || r.right > innerWidth + 0.5 || (!scrolls(e) && r.bottom > innerHeight + 0.5); }).map(text),
    places: [...document.querySelectorAll('[data-next-place]')].filter(seen).map((e) => e.dataset.nextPlace), lit: [...document.querySelectorAll('[data-next-place][aria-current]')].map((e) => e.dataset.nextPlace),
    // The one light at the place he is at: there, on it, and on none of the buttons.
    mark: (() => { const b = document.querySelector('[data-next-bar=""]'); if (!b) return null; const c = getComputedStyle(b, '::before'), at = b.querySelector('[aria-current]'), x = at && new DOMMatrixReadOnly(c.transform).m41 + parseFloat(c.left) + rect(b).left; return { shown: c.display !== 'none' && c.opacity !== '0', wants: !!at, off: at ? Math.round(x - rect(at).left) : 0, own: at ? getComputedStyle(at).backgroundColor : '' }; })(),
    turns: document.querySelector('[data-next-bar]') ? document.querySelectorAll('[data-turns]').length : null,
    slots: [...document.querySelectorAll('[data-next-bar] > button')].map((e) => Math.round(rect(e).left)), bar: bar && box(bar), name: name && { ...box(name), back: !!name.closest('.top').querySelector('.back-btn'), starts: [...name.querySelectorAll('.nx-word, p')].map((e) => { const r = document.createRange(); r.selectNodeContents(e); const first = [...r.getClientRects()].find((q) => q.width > 0); return first ? Math.round(first.left) : null; }).filter((x) => x !== null), text: name.querySelector('.nx-word').textContent, her: name.querySelector('[data-next-her]')?.dataset.nextHer ?? null },
    // The mode switch sits above four stacked places. The list scrolls clear of the pinned account and utilities row.
    side: (() => {
      const s = document.querySelector('[data-next-side]');
      if (!s) return null;
      const modes = [...s.querySelectorAll('[data-side-mode]')].filter(seen);
      const places = [...s.querySelectorAll('.nx-side-nav [data-next-place]')].filter(seen).map(rect);
      const body = [...s.querySelectorAll('.nx-side-body [data-next-line]')].filter(seen).map(rect);
      const foot = [...s.querySelectorAll('.nx-side-foot [data-next-line]')].filter(seen).map(rect);
      const scroller = s.querySelector('.nx-side-scroll'), footEl = s.querySelector('.nx-side-foot');
      const row = (arr) => arr.every((r, i) => i === 0 || (Math.abs(r.top - arr[0].top) <= 2 && r.left >= arr[i - 1].right - 1));
      const stacked = (arr) => arr.every((r, i) => i === 0 || r.top >= arr[i - 1].bottom - 1);
      const placesOk = modes.map((e) => e.dataset.sideMode).join() === 'novie,code' && row(modes.map(rect))
        && places.length === 4 && stacked(places) && modes.every((e) => rect(e).bottom <= places[0].top + 1);
      const bodyOk = stacked(body), footOk = foot.length === 3 && row(foot);
      const noOverlap = !!scroller && !!footEl && rect(scroller).bottom <= rect(footEl).top + 1;
      return { ok: placesOk && bodyOk && footOk && noOverlap, placesOk, bodyOk, footOk, noOverlap, share: rect(s).width / innerWidth };
    })(),
    band: (() => { const h = document.querySelector('main .top:not([hidden] *)'); if (!h) return ''; const c = getComputedStyle(h); return c.backgroundImage === 'none' && /, 0\)$|transparent/.test(c.backgroundColor) && c.boxShadow === 'none' ? '' : `${c.backgroundColor} ${c.backgroundImage.slice(0, 40)} ${c.boxShadow.slice(0, 40)}`; })(),
    // The page fades before the bar; the talk under the header as well.
    fades: [...document.querySelectorAll('main .run [data-slot="scroll-area-viewport"], main .run .run-scroll')].filter(seen).map((e) => { const c = getComputedStyle(e); return { on: c.maskImage.startsWith('linear-gradient'), is: c.maskImage.slice(0, 60), bottom: c.getPropertyValue('--bar-bottom'), bar: getComputedStyle(document.querySelector('.phone-page') ?? document.body).getPropertyValue('--nx-bar'), asks: !!e.querySelector('[data-approval="open"], [data-action-end], [data-novie-ask], [data-asks]') || /* The box of a new chat stands in what scrolls, at its end, and covers it itself. */ e.matches('[data-home-docked]') }; }),
    glass: document.documentElement.dataset.transparency, old: document.querySelectorAll('[data-slim-menu], .second-menu, .tabbar, .phone-menu, .one-side').length,
    stands: location.pathname,
  };
});

async function walk(browser, size) {
  const at = size.name, de = size.locale === 'de-DE';
  const { child, base } = await stub({ QA_NOVIE_TAB: '1', QA_NOVIE_SCREEN: 'live', QA_WORKSPACES: 'novies-place' });
  const shot = (page, name) => page.screenshot({ path: path.join(OUT, `${at}-${name}.png`) });
  const fits = async (page, what) => {
    await page.waitForTimeout(350);
    const l = await look(page);
    check(l.over <= 0 && l.cut.length === 0 && l.out.length === 0, `${at}: ${what}: nothing is cut or wider than the window`, { over: l.over, cut: l.cut, out: l.out });
    if (size.phone) check(l.small.length === 0, `${at}: ${what}: big enough for a thumb`, l.small);
    if (l.name && l.name.starts.length) {
      check(l.name.starts.every((x) => Math.abs(x - l.name.starts[0]) <= 2), `${at}: ${what}: the name and what she is doing stand one under the other`, l.name.starts);
      if (size.phone && !l.name.back) { first ??= l.name.starts[0]; check(Math.abs(l.name.starts[0] - first) <= 2, `${at}: ${what}: at the same place as on every page`, { here: l.name.starts[0], first }); }
    }
    if (l.side) check(l.side.ok && l.side.share < 0.34, `${at}: ${what}: sidebar modes, stacked navigation, list and footer fit without overlap`, l.side);
    if (size.phone && l.fades.length) check(l.fades.every((f) => f.on !== f.asks && (!l.bar || /^\d+px$/.test(f.bar))), `${at}: ${what}: it fades out before the bar`, l.fades);
    if (l.mark) check(l.mark.shown === l.mark.wants && Math.abs(l.mark.off) <= 1 && /^$|, 0\)$|transparent/.test(l.mark.own), `${at}: ${what}: one light, at the place he is at`, l.mark);
    if (l.turns !== null) check(l.turns === 0, `${at}: ${what}: the bar has finished turning`, l.turns);
    check(l.band === '', `${at}: ${what}: the header has no ground of its own`, l.band);
    check(l.old === 0, `${at}: ${what}: nothing of today's navigation`, l.old);
    check(l.stands === '/next', `${at}: ${what}: still at /next`, l.stands);
    return l;
  };
  const press = async (page, sel) => { const b = page.locator(sel).first(); if (size.phone) await b.tap(); else await b.click(); await page.waitForTimeout(650); };
  const menu = async (page) => { if (size.phone) { await press(page, 'main [data-menu-button]:visible'); await page.locator('[role="dialog"].nx-menu-panel').waitFor({ timeout: 5000 }); } };
  let one = null, first = null;
  try {
    // Locked, and without the focus nothing opens her.
    one = await open(browser, base, size, false);
    await passkey(one.ctx, one.page, base);
    await one.page.goto(`${base}/next`);
    await one.page.locator('[data-nav="next"]').waitFor({ timeout: 20000 }); await one.page.waitForTimeout(1200);
    let l = await fits(one.page, 'locked');
    check(l.places.join() === (size.phone ? 'back,made,agent,tasks,screen' : 'code,diary,classic,agent,tasks'), `${at}: her own bar, or Code followed by the four sidebar places`, l.places);
    check(l.name?.her === 'next.her.locked', `${at}: locked, and it says so`, l.name);
    await shot(one.page, '1-locked');
    check(!size.phone || l.name.w >= size.width * 0.28, `${at}: the page's name has room beside what waits`, l.name);
    { const no = await unlockInView(one.page); check(!no, `${at}: the first page he sees: the unlock button is in view without scrolling`, no); }
    // The four pages of hers are covered, and the lock stands in their middle; Code isn't.
    for (const id of ['tasks', 'made', 'diary', 'code']) {
      if (size.phone && id === 'diary') await press(one.page, '[data-next-place="back"]');
      if (!size.phone && id === 'made') {
        await press(one.page, '[data-next-place="agent"]');
        await press(one.page, '[data-next-line="made"]');
      } else {
        await press(one.page, `[data-next-place="${id}"]`);
      }
      await one.page.waitForTimeout(500);
      const lock = await one.page.evaluate(() => { const e = [...document.querySelectorAll('main [data-nx-locked]')].find((x) => x.getClientRects().length); if (!e) return null; const b = document.querySelector('main [data-novie-unlock]').getBoundingClientRect(); return { top: Math.round(b.top), bottom: Math.round(innerHeight - b.bottom), own: document.querySelectorAll('main textarea').length }; });
      check(id === 'code' ? !lock : !!lock && lock.own === 0 && (size.height < 700 || size.letters || Math.min(lock.top, lock.bottom) > size.height * 0.25), `${at}: ${id}, locked: ${id === 'code' ? 'open' : 'covered, with the lock in the middle'}`, lock);
      if (id !== 'code') { const no = await unlockInView(one.page); check(!no, `${at}: ${id}, locked: the unlock button is in view without scrolling`, no); await fits(one.page, `${id}, locked`); await shot(one.page, `1-locked-${id}`); }
    }
    check(l.glass === 'tinted', `${at}: Tinted without a choice`, l.glass);
    await one.ctx.close();

    one = await open(browser, base, size);
    const { ctx, page } = one;
    await passkey(ctx, page, base);
    const ago = (h) => new Date(Date.now() - h * 3600000).toISOString();
    const talk = [[5, 'him', 'Did the seed shop answer?'], [5, 'novie', 'Not yet. They open again tomorrow at nine.'], [4, 'him', 'The seeds are ordered, finally.'], [4, 'novie', 'Good. Basil goes first, in March. Tomatoes a little later, on the window sill.']];
    await door(base, { history: talk.map(([h, who, text], i) => ({ message: `m_${i}`, at: ago(h), who, text, cut: false, pictures: 0 })) });
    await page.goto(`${base}/next`);
    await page.locator('[data-novie-said]').first().waitFor({ timeout: 20000 });
    l = await fits(page, 'Chat'); check(l.lit.join() === 'agent', `${at}: Chat is lit`, l.lit);
    check(!!l.name && ['next.her.awake', 'next.her.asleep', 'next.her.working'].includes(l.name.her), `${at}: open, and what she is doing stands under the name`, l.name);
    await shot(page, '2-chat');
    // The tasks beside the talk begin at the top of the window, and the header ends where they begin.
    const col = await page.evaluate(() => { const r = (e) => { const b = e?.getBoundingClientRect(); return b && b.width > 0 ? { x: Math.round(b.left), y: Math.round(b.top), end: Math.round(b.right) } : null; }; return { side: r(document.querySelector('.nxc-side')), name: r(document.querySelector('.nxt-beside-name')), top: r(document.querySelector('main .top')), chip: r(document.querySelector('main .top [data-next-waiting-chip], main .top > :last-child')) }; });
    if (col.side) check(col.side.y <= 1 && col.name?.y >= 16 && col.name.y <= 44 && col.top.end <= col.side.x + 1, `${at}: the tasks stand beside the talk from the very top, and the header is as wide as the talk`, col); else check(size.width < 900, `${at}: no tasks beside the talk where there is no room`, col);
    const where = () => page.evaluate(() => location.hash);
    const CODE = '#/agents/more/code'; // its small first page; today's Code stays at #/code
    for (const [id, hash] of [['tasks', '#/agents/our-tasks'], ['made', '#/agents/more/made'], ['screen', '#/workspace/novie-computer'], ['day', '#/diary'], ['classic', '#/chat'], ['code', CODE], ['novie', '#/agents'], ['day', CODE], ['diary', '#/diary']]) {
      if (!size.phone && (id === 'day' || id === 'novie')) {
        if (id === 'novie') continue;
        await press(page, `[data-next-place="${hash === CODE ? 'code' : 'diary'}"]`);
      } else if (!size.phone && (id === 'made' || id === 'screen')) {
        await press(page, '[data-next-place="agent"]');
        await press(page, `[data-next-line="${id}"]`);
      } else {
        await press(page, `[data-next-place="${id === 'day' ? 'back' : id}"]`);
      }
      check(await where() === hash, `${at}: ${id} leads to ${hash}`, await where());
      l = await fits(page, id);
      const lit = id === 'day' ? (hash === CODE ? 'code' : 'diary') : id === 'novie' ? 'agent' : (!size.phone && (id === 'made' || id === 'screen')) ? 'agent' : id;
      check(l.lit.join() === lit, `${at}: ${id}: ${lit} is lit`, l.lit); await shot(page, `3-${id}`);
      // With large letters her screen's page scrolls: scrolled to, both ways on are there, whole and above the message box. What she is at stands below them.
      if (id === 'screen') {
        const end = await page.evaluate(() => { const e = document.querySelector('.nx-screen-scroll'); if (!e || e.scrollHeight <= e.clientHeight + 4 || getComputedStyle(e).overflowY !== 'auto') return null; [...document.querySelectorAll('.her-screen-act > *')].pop()?.scrollIntoView({ block: 'end' }); const foot = document.querySelector('.nx-foot')?.getBoundingClientRect(); return { foot: foot?.height ? foot.top : innerHeight, ways: [...document.querySelectorAll('.her-screen-act > *')].map((b) => { const r = b.getBoundingClientRect(); return [Math.round(r.top), Math.round(r.bottom), b.scrollWidth - b.clientWidth]; }) }; });
        if (end) { await shot(page, '3-screen-end'); check(end.ways.length > 0 && end.ways.every(([top, bottom, over]) => top >= 0 && bottom <= end.foot + 1 && over <= 1), `${at}: screen: scrolled to, the ways on are whole and above the box`, end); await page.evaluate(() => { document.querySelector('.nx-screen-scroll').scrollTop = 0; }); }
      }
      if (size.phone) check(l.slots.length === 5 && l.slots.every((x, i) => Math.abs(x - (l.bar.x + 4 + i * (l.bar.w - 8) / 5)) <= 1), `${at}: ${id}: five equal places, the same in both bars`, l.slots);
      if (size.phone) check(l.places.join() === (['tasks', 'made', 'screen', 'novie'].includes(id) ? 'back,made,agent,tasks,screen' : 'diary,classic,novie,tasks,code'), `${at}: ${id}: the bar that belongs there`, l.places);
    }
    await page.goBack(); await page.waitForTimeout(500);
    check(await page.evaluate(() => location.hash) === CODE && (await look(page)).stands === '/next', `${at}: Back goes to the page before, still here`);
    await press(page, '[data-next-place="diary"]'); await page.reload(); await page.locator('[data-nav="next"]').waitFor({ timeout: 20000 }); await page.waitForTimeout(700);
    check(await page.evaluate(() => location.pathname + location.hash) === '/next#/diary', `${at}: reloaded, it is where it was`, await page.evaluate(() => location.pathname + location.hash));

    // Per-place side bar / phone sheet order: Diary (current page), then Novie.
    await menu(page);
    const readIds = () => page.evaluate(() => [...document.querySelectorAll('[data-next-line]')].map((e) => ({ id: e.dataset.nextLine, to: e.getAttribute('href') })));
    const lines = await readIds();
    const diaryIds = lines.map((x) => x.id).filter((x) => !/^diary-day:/.test(x));
    check(diaryIds.join() === 'diary-today,diary-calendar,diary-on-this-day,diary-files,account,search,settings', `${at}: Diary menu, in order`, lines.map((x) => x.id));
    await fits(page, 'her menu'); await shot(page, '4-menu');
    if (size.phone) {
      await page.keyboard.press('Escape'); await page.waitForTimeout(300); check(await page.locator('[data-next-menu][data-open="true"]').count() === 0, `${at}: Escape closes her menu`);
      await menu(page);
      const sheetFull = await page.locator('.nx-menu-panel').evaluate((e) => { const r = e.getBoundingClientRect(); return Math.round(r.left) === 0 && Math.round(r.right) === innerWidth; });
      check(sheetFull, `${at}: phone sheet covers the whole screen`);
      await page.locator('[data-side-logo]').tap(); await page.waitForTimeout(400); check(await page.locator('[data-next-menu][data-open="true"]').count() === 0, `${at}: tapping the logo closes it`);
    }
    // Every Diary link leads somewhere, and somewhere says its name.
    for (const { id, to } of lines.filter((x) => x.to && x.id !== 'today')) {
      if (id === 'search') {
        await menu(page); await page.locator('[data-next-line="search"]').first().scrollIntoViewIfNeeded(); await press(page, '[data-next-line="search"]'); await page.waitForTimeout(500);
        const now = await page.evaluate(() => ({ hash: location.hash, words: (document.querySelector('main')?.innerText ?? '').trim().length, menu: !!document.querySelector('[data-next-menu][data-open="true"]') }));
        check(now.hash === to && now.words > 0 && !now.menu, `${at}: ${id} leads to its page`, now);
        await fits(page, id); await shot(page, `5-${id.replace(':', '-')}`);
        continue;
      }
      await page.evaluate(() => { location.hash = '#/diary'; }); await page.waitForTimeout(350);
      await menu(page); await page.locator(`[data-next-line="${id}"]`).first().scrollIntoViewIfNeeded(); await press(page, `[data-next-line="${id}"]`); await page.waitForTimeout(500);
      const now = await page.evaluate(() => ({ hash: location.hash, words: (document.querySelector('main')?.innerText ?? '').trim().length, menu: !!document.querySelector('[data-next-menu][data-open="true"]') }));
      const same = now.hash === to;
      check(same && now.words > 0 && !now.menu, `${at}: ${id} leads to its page`, now);
      await fits(page, id); await shot(page, `5-${id.replace(':', '-')}`);
    }
    // Also verify Novie's own side-bar list order strictly.
    await page.evaluate(() => { location.hash = '#/agents'; }); await page.waitForTimeout(450);
    await menu(page);
    const novieLines = (await readIds()).map((x) => x.id).filter((x) => !/^(channel|talk):/.test(x));
    check(novieLines.join() === 'our-talk,earlier,channels-new,channels,made,screen,place,opens,account,search,settings', `${at}: Novie menu, in order`, novieLines);
    if (size.phone) { await page.keyboard.press('Escape'); await page.waitForTimeout(300); }
    await menu(page); await page.locator('[data-next-line="settings"]').scrollIntoViewIfNeeded(); await press(page, '[data-next-line="settings"]'); await page.waitForTimeout(500);
    check((await page.evaluate(() => location.hash)).startsWith('#/settings'), `${at}: Settings open`); await fits(page, 'Settings'); await shot(page, '6-settings');
    check(await page.locator('[data-try-next]').count() === 0, `${at}: no way to the new page on the new page`);
    if (!size.phone) { await page.locator('[data-next-line="settings-back"]').click(); await page.waitForTimeout(300); }
    // A link into a page, in a new tab.
    const two = await ctx.newPage(); await two.goto(`${base}/next#/agents/more/earlier`); await two.locator('main .nx-word').waitFor({ timeout: 15000 }); await two.waitForTimeout(700);
    check(await two.evaluate(() => location.pathname + location.hash) === '/next#/agents/more/earlier', `${at}: a link into a page opens that page`, await two.evaluate(() => location.pathname + location.hash)); await two.close();
    // Straight to her screen by a link: the way back is there all the same, the bar's and the phone's.
    if (size.phone) for (const how of ['bar', 'phone']) {
      const three = await ctx.newPage(); await three.goto(`${base}/next#/workspace/novie-computer`); await three.locator('[data-next-place="back"]').waitFor({ timeout: 15000 }); await three.waitForTimeout(900);
      if (how === 'bar') await three.locator('[data-next-place="back"]').tap(); else await three.goBack(); await three.waitForTimeout(900);
      check(await three.evaluate(() => location.pathname + location.hash) === '/next#/diary', `${at}: straight to her screen, and ${how === 'bar' ? 'Back' : 'the phone\'s back'} leads to the Diary`, await three.evaluate(() => location.pathname + location.hash)); await three.close();
    }
    // Two tasks need him: two yellow lights on Chat, though nobody has opened Tasks in this tab, and on what her menu opens. None in the Diary.
    await door(base, { tasks: [['add', 'Frost plan'], ['asks', 'Frost plan', 'Which plant comes in first?', ['The lemon', 'The fig']], ['add', 'Old photos'], ['asks', 'Old photos', 'By year or by place?', ['By year', 'By place']]] });
    await page.goto('about:blank'); await page.goto(`${base}/next#/agents`); await page.locator('[data-novie-said]').first().waitFor({ timeout: 20000 });
    for (const [id, hash, n] of [['Chat', '#/agents', 2], ['What she made', '#/agents/more/made', 2], ['the Diary', '#/diary', 0], ['Chat again', '#/agents', 2], ['the Diary from Chat', '#/diary', 0], ['Search', '#/agents/more/search', 2], ['the Diary from Search', '#/diary', 0]]) {
      await page.evaluate((h) => { location.hash = h; }, hash); await page.waitForTimeout(2600);
      // With very large letters and on a phone on its side the picture has no room, and then there is none of it, nor a light.
      const seen = await yellows(page), wants = size.letters || size.height <= 480 ? 0 : n;
      const on = await covered(page); check(on.length === 0, `${at}: the number on Tasks covers no word: ${id}`, on);
      check((seen?.length ?? 0) === wants, `${at}: two tasks need him, ${wants} yellow lights: ${id}`, seen);
      // Apart from each other, in the page's own column and so not under the menu, and behind no word.
      if (wants === 2 && seen?.length === 2) {
        const at2 = await page.evaluate((two) => {
          const e = [...document.querySelectorAll('main [data-sky-scroll], main .nt-scroll')].find((x) => x.getClientRects().length), c = e.getBoundingClientRect(), words = [], w = document.createTreeWalker(document.querySelector('main'), NodeFilter.SHOW_TEXT);
          const hidden = (el) => { for (let cur = el; cur && cur !== document.body; cur = cur.parentElement) { if (cur.classList?.contains('sr-only')) return true; const r = cur.getBoundingClientRect(); if (r.width <= 1 && r.height <= 1 && /^(hidden|clip)$/.test(getComputedStyle(cur).overflow)) return true; } return false; };
          while (w.nextNode()) { if (!w.currentNode.data.trim() || hidden(w.currentNode.parentElement)) continue; const r = document.createRange(); r.selectNodeContents(w.currentNode); words.push(...r.getClientRects()); }
          return { apart: Math.round(Math.hypot(two[0].x - two[1].x, two[0].y - two[1].y)), col: [Math.round(c.left), Math.round(c.right)], under: two.filter((p) => words.some((b) => p.x > b.left && p.x < b.right && p.y > b.top && p.y < b.bottom)).length };
        }, seen);
        check(at2.apart >= 24 && seen.every((p) => p.x >= at2.col[0] && p.x <= at2.col[1]) && at2.under === 0, `${at}: the two lights stand apart, in the page's column and behind no word: ${id}`, { seen, ...at2 });
      } await shot(page, `9-lights-${id.replaceAll(' ', '-')}`);
    }
    try { await sheAsks(page, base, at, size, shot); } catch (e) { check(false, `${at}: she asks: stopped: ${String(e.message).split('\n')[0]}`); await shot(page, '9-asks-stopped').catch(() => {}); }
    // The dots lie behind the whole app, on its root, down to the bottom; switched off, nothing of them is left.
    const sky = () => page.evaluate(() => { const all = [...document.querySelectorAll('[data-sky-canvas]')], c = all[0], r = c?.getBoundingClientRect(); return { n: all.length, root: !!c && c.parentElement?.closest('[data-sky-ground]') === document.querySelector('[data-shell]'), bottom: c ? Math.round(innerHeight - r.bottom) : null, wide: c ? Math.round(innerWidth - r.width) : null }; });
    await page.evaluate(() => { location.hash = '#/agents/our-tasks'; }); await page.waitForTimeout(1500);
    const lies = await sky(); const none = size.letters || size.height <= 480; if (lies.n) check(lies.n === 1 && lies.root && (none ? !(await page.locator('[data-sky-canvas]').isVisible()) : Math.abs(lies.bottom) <= 1), `${at}: one sky, on the app's root, down to the bottom`, lies); else console.log(`     ${at}: no [data-sky-canvas] on this head`);
    await page.evaluate(() => { localStorage.setItem('noevia.v2.movingBackgroundNext', 'false'); window.dispatchEvent(new StorageEvent('storage', { key: 'noevia.v2.movingBackgroundNext' })); }); await page.waitForTimeout(2600);
    check((await sky()).n === 0, `${at}: switched off, nothing of the dots is left`, await sky());
    // And no empty room is left where the picture was.
    const room = await page.evaluate(() => Math.max(0, ...[...document.querySelectorAll('[data-sky-stage]')].filter((e) => e.getClientRects().length).map((e) => Math.round(e.getBoundingClientRect().height)))); check(room === 0, `${at}: nor an empty room for the picture`, room); await shot(page, '9-tasks-no-dots');
    await page.evaluate(() => { localStorage.removeItem('noevia.v2.movingBackgroundNext'); window.dispatchEvent(new StorageEvent('storage', { key: 'noevia.v2.movingBackgroundNext' })); });
    // Back to today's (now inside Settings), and here again.
    await menu(page); await page.locator('[data-next-line="settings"]').scrollIntoViewIfNeeded(); await press(page, '[data-next-line="settings"]'); await page.waitForTimeout(450);
    await menu(page); await page.locator('[data-next-line="today"]').scrollIntoViewIfNeeded(); await press(page, '[data-next-line="today"]');
    await page.locator(size.phone ? 'nav.tabbar' : '[data-slim-menu]').first().waitFor({ timeout: 15000 });
    check(await page.evaluate(() => location.pathname === '/' && !document.documentElement.dataset.front && !document.querySelector('.nx-bar, .nx-name, [data-nav="next"]')), `${at}: today's Noevia is today's`); await page.waitForTimeout(700); await shot(page, '7-today');
    if (size.phone) await press(page, 'main [data-menu-button]:visible'); else if (!(await page.locator('.second-menu[data-open]').count())) await press(page, '[data-slim-menu] [aria-expanded]');
    const way = page.locator('[data-try-next]').first(); check(await page.locator('[data-try-next]:visible').count() === 1, `${at}: one plain row leads to the new one`);
    if (!size.phone) { const [a, b] = await Promise.all([way.boundingBox(), page.locator('[data-profile-button]').boundingBox()]); check(a && b && a.y + a.height <= b.y + 1 && b.width > 150, `${at}: it stands above his name and takes nothing from it`, { a, b }); } await shot(page, '8-way');
    if (size.phone) await way.tap(); else await way.click();
    await page.locator('[data-nav="next"]').waitFor({ timeout: 15000 }); check(await page.evaluate(() => location.pathname) === '/next', `${at}: and does`);
    if (de && size.phone) check((await look(page)).cut.length === 0, `${at}: German words fit`);
  } catch (e) { check(false, `${at}: stopped: ${String(e.message).split('\n')[0]}`); if (one) await shot(one.page, 'stopped').catch(() => {}); } finally { child.kill(); await one?.ctx.close().catch(() => {}); }
}

(async () => {
  fs.mkdirSync(OUT, { recursive: true });
  const browser = await chromium.launch(process.env.QA_CHROME_PATH ? { executablePath: process.env.QA_CHROME_PATH } : {});
  const only = (process.env.QA_SIZES || PARTS[process.env.QA_PART || 'phones']).split(','), sizes = SIZES.filter((s) => only.includes('all') || only.includes(s.name));
  if (!sizes.length) throw new Error(`no such size: ${only}`);
  try { while (sizes.length) await Promise.all(sizes.splice(0, 3).map((s) => walk(browser, s))); } finally { await browser.close(); }
  console.log(`${passed} passed, ${failed} failed`); process.exit(failed ? 1 : 0);
})();
