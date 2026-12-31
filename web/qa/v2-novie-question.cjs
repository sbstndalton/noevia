#!/usr/bin/env node
'use strict';
// Her question above the message box, one surface with it (hub plan of 29 Dec 2026 and Security's conditions A to F). A real browser and the made-up door, with a real passkey ceremony.
// - it grows upwards: the box, its words and the cursor stay; the talk gives way; he reads the whole command in its own scrolling, and "Deny" is in reach from the first moment, at every size
// - every state in which "Allow" is off is left again: too little room, the keyboard, something over it, another question; at the end of each he reads and allows
// - nothing sent from the box answers; a question that ends by itself moves nothing under his finger
const fs = require('node:fs');
const path = require('node:path');
const crypto = require('node:crypto');
const { spawn } = require('node:child_process');
const { takePort } = require('./ports.cjs');

const ROOT = path.join(__dirname, '..');
const DIST = path.resolve(process.env.QA_DIST || path.join(ROOT, 'dist'));
const OUT = path.resolve(process.env.QA_SHOTS || path.join(ROOT, 'qa-out', 'v2-novie-question'));
const pw = require(process.env.PLAYWRIGHT_MODULE || 'playwright'), ENGINE = process.env.QA_ENGINE || 'chromium', CHROME = ENGINE === 'chromium';

let passed = 0, failed = 0;
const check = (ok, label, detail = '') => { if (ok) passed += 1; else failed += 1; console.log(`${ok ? 'PASS' : 'FAIL'} ${label}${detail ? `: ${detail}` : ''}`); };
const wait = (ms) => new Promise((r) => setTimeout(r, ms));
async function waitUp(base) {
  for (let i = 0; i < 120; i += 1) { try { if ((await fetch(`${base}/api/ready`)).status < 500) return; } catch { /* not yet */ } await wait(100); }
  throw new Error('stub server did not start');
}
const PH = { phone: true }, EN = 'en-GB', GER = 'de-DE';
const SIZES = { '393-en': { w: 393, h: 852, locale: EN, ...PH, kb: 516 }, '390-en': { w: 390, h: 844, locale: EN, ...PH, kb: 507 }, '320-de': { w: 320, h: 568, locale: GER, ...PH, kb: 260 }, '320-de-125': { w: 320, h: 640, locale: GER, ...PH, letters: 125, kb: 330 }, '320-de-200': { w: 320, h: 640, locale: GER, ...PH, letters: 200, kb: 330 }, '393-de-250': { w: 393, h: 852, locale: GER, ...PH, letters: 250, kb: 516 }, 'sideways-de': { w: 568, h: 320, locale: GER, ...PH }, 1280: { w: 1280, h: 800, locale: EN }, '820-touch': { w: 820, h: 1180, locale: EN, ...PH } };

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
/** Her passkey, signed here: WebKit has no virtual one. As in v2-allow-keyboard.cjs. */
async function byHand({ page, ctx, door, base }) {
    // The made-up passkey, signed here: WebKit has no virtual one.
    const { key } = await door(), own = crypto.createPrivateKey({ key: Buffer.from(key.privateKey, 'base64'), format: 'der', type: 'pkcs8' }), sha = (x) => crypto.createHash('sha256').update(x).digest();
    { // WebKit keeps no `Secure` cookie from plain http, not from localhost either: her unlock is put there by hand. The real address is https.
    await page.route(/\/api\/novie-tab\/unlock$/, async (route) => {
      const r = await route.fetch(); for (const h of r.headersArray()) if (h.name.toLowerCase() === 'set-cookie') { const [pair, ...rest] = h.value.split(';').map((x) => x.trim()), at = pair.indexOf('='), p = rest.find((x) => /^path=/i.test(x)); if (pair.slice(at + 1)) await ctx.addCookies([{ name: pair.slice(0, at), value: pair.slice(at + 1), domain: 'localhost', path: p ? p.slice(5) : '/', httpOnly: true, secure: false, sameSite: 'Strict' }]); }
      await route.fulfill({ response: r });
    });
    }
    await page.exposeFunction('qaSign', (challenge) => {
      const said = Buffer.from(JSON.stringify({ type: 'webauthn.get', challenge, origin: base, crossOrigin: false })), n = Buffer.alloc(4); n.writeUInt32BE(Math.floor(Date.now() / 1000));
      const data = Buffer.concat([sha('localhost'), Buffer.from([5]), n]);
      return [said, data, crypto.sign('sha256', Buffer.concat([data, sha(said)]), own)].map((b) => b.toString('base64'));
    });
    await page.addInitScript((id) => {
      const bytes = (s) => Uint8Array.from(atob(s.replace(/-/g, '+').replace(/_/g, '/')), (c) => c.charCodeAt(0)).buffer, text = (b) => btoa(String.fromCharCode(...new Uint8Array(b))).replace(/\+/g, '-').replace(/\//g, '_').replace(/=+$/, '');
      window.PublicKeyCredential ??= function PublicKeyCredential() {};
      const get = async (o) => { const [said, data, sig] = await window.qaSign(text(o.publicKey.challenge)); return { id, rawId: bytes(id), type: 'public-key', authenticatorAttachment: 'platform', getClientExtensionResults: () => ({}), response: { clientDataJSON: bytes(said), authenticatorData: bytes(data), signature: bytes(sig), userHandle: null } }; };
      Object.defineProperty(navigator, 'credentials', { configurable: true, value: { get } });
    }, key.id);
}
async function one(browser, name, how, run) {
  if (process.env.QA_ONLY && !name.startsWith(process.env.QA_ONLY)) return; // QA_ONLY=task: only those
  const port = takePort(), base = `http://localhost:${port}`;
  const child = spawn(process.execPath, [path.join(__dirname, 'v2-stub-server.cjs'), String(port)], { env: { ...process.env, QA_DIST: DIST, QA_NOVIE_TAB: '1', ...(how.task ? { QA_TRY_NEW: '1' } : {}) }, stdio: 'ignore' });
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
    if (how.task) { const { user } = await (await ctx.request.get(`${base}/api/auth/session`)).json(); await door({ withTasks: true, tasks: [['add', 'Water plan'], ['ends', 'Water plan', 'It is on the fridge.']] }); await ctx.addInitScript((id) => { try { localStorage.setItem(`noevia.v2.tryNew.tasks.${id}`, 'true'); } catch { /* no storage */ } }, user.id); }
    if (how.letters) await ctx.addInitScript((n) => { const set = () => { document.documentElement.style.fontSize = `${n}%`; }; if (document.documentElement) set(); else document.addEventListener('DOMContentLoaded', set); }, how.letters);
    page = await ctx.newPage(); page.setDefaultTimeout(8000); const errors = []; page.on('pageerror', (e) => errors.push(e.message));
    if (CHROME) {
    const cdp = await ctx.newCDPSession(page), { key } = await door();
    await cdp.send('WebAuthn.enable');
    const { authenticatorId } = await cdp.send('WebAuthn.addVirtualAuthenticator', { options: { protocol: 'ctap2', transport: 'internal', hasResidentKey: true, hasUserVerification: true, isUserVerified: true, automaticPresenceSimulation: true } });
    await cdp.send('WebAuthn.addCredential', { authenticatorId, credential: { credentialId: Buffer.from(key.id, 'base64url').toString('base64'), isResidentCredential: false, rpId: 'localhost', privateKey: key.privateKey, signCount: 0 } });
    } else await byHand({ page, ctx, door, base });
    await page.goto(`${base}/${how.today ? '' : 'ui-next.html'}#/agents`);
    await page.locator('[data-novie-tab="open"], [data-novie-unlock]').first().waitFor({ timeout: 15000 });
    if (await page.locator('[data-novie-unlock]').count()) await page.locator('[data-novie-unlock]').click({ timeout: 3000 }).catch(() => {});
    await page.locator('[data-novie-tab="open"]').waitFor({ timeout: 10000 });
    const say = async (words) => { await page.locator('[data-novie-box]').fill(words); await page.locator('[data-novie-send]').click(); };
    await run({ page, door, say, shot });
    check(!errors.length, `${name}: no page error`, errors.join(' | '));
  } catch (e) { check(false, `${name}: ${String(e.message).split('\n')[0]}`); if (page) await shot('broken').catch(() => {}); } finally { await ctx?.close().catch(() => {}); child.kill(); }
}


const ALLOW = '[data-novie-allow]', DENY = '[data-novie-deny]', ASK = '[data-novie-ask]';
const look = (page) => page.evaluate(() => {
  const r = (e) => e?.getClientRects().length ? e.getBoundingClientRect() : null, q = (s) => document.querySelector(s), ask = q('[data-novie-ask]'), text = q('[data-approval-reads]'), box = q('.nt-box'), foot = ask?.querySelector('.nt-acts'), low = window.visualViewport.height;
  const a = r(ask), b = r(box), t = r(text), f = r(foot);
  return { room: ask?.dataset.room, ask: a && [Math.round(a.top), Math.round(a.bottom)], box: b && [Math.round(b.top), Math.round(b.bottom)], text: t && [Math.round(t.top), Math.round(t.bottom)], acts: f && [Math.round(f.top), Math.round(f.bottom)], low, touch: a && b ? Math.round(b.top - a.bottom) : null, over: !!(t && f && t.bottom > f.top + 1), sideways: document.documentElement.scrollWidth - innerWidth, allow: q('[data-novie-allow]') ? !q('[data-novie-allow]').disabled : null, focus: document.activeElement?.matches('[data-novie-box]') ?? false, half: a ? a.height / low : 0 };
});
/** So long, and until ten pictures are drawn: the page counts the beginning and the end only once he has had them drawn before him, standing still. Without a graphics card WebKit draws two or three in
 *  the first second, and a reader who goes by the clock alone has scrolled on before anything was to be seen. Longer than `ms` only where drawing is slow. */
const looks = (page, ms) => page.evaluate((least) => Promise.all([new Promise((r) => { setTimeout(r, least); }), new Promise((r) => { let n = 0; const drawn = () => { n += 1; if (n < 10) requestAnimationFrame(drawn); else r(); }; requestAnimationFrame(drawn); })]).then(() => undefined), ms);
/** He reads the command to its end, by the finger's way: scrolling inside the surface, a little at a time. Where the end stands before him he stays as long as at the beginning: the page looks every
 *  0.1 s and wants 0.15 s of standing still, so after a scroll it can take 0.35 s, and on a phone on its side the end is there for one or two steps only. */
const reads = async (page) => { await page.evaluate(() => { for (const q of ['[data-novie-ask]', '[data-approval-reads]']) document.querySelector(q).scrollTop = 0; }); await looks(page, 600); for (let i = 0; i < 260; i += 1) { if (await page.locator(`${ALLOW}:enabled`).count()) return true; const end = await page.evaluate(() => { const a = document.querySelector('[data-novie-ask]'), t = a?.dataset.room === 'low' ? a : document.querySelector('[data-approval-reads]'); if (t) t.scrollTop = t.scrollTop + t.clientHeight >= t.scrollHeight - 2 ? t.scrollTop : t.scrollTop + Math.max(24, t.clientHeight * 0.35); const b = t?.getBoundingClientRect(); const ends = [...document.querySelectorAll('[data-novie-ask] [data-novie-end]')]; if (a && !ends.length) throw new Error('the end of her question has lost its mark'); return !!b && ends.some((e) => { const y = e.getBoundingClientRect().top; return y > b.top && y < b.bottom; }); }); await looks(page, end ? 600 : 260); } return false; };
/** His Stop, in words or as a sign: once, whole, 44 px, in reach, and a screen reader hears its word. */
const stopSign = async (page, at) => {
  const no = await inReach(page, '[data-novie-stop]'), is = await page.evaluate(() => { const b = [...document.querySelectorAll('[data-novie-stop]')].find((e) => e.getClientRects().length), r = b?.getBoundingClientRect(), c = document.querySelector('.nt-foot-run').getBoundingClientRect(), cut = [...document.querySelectorAll('[data-novie-ask] button, .nt-box button')].filter((e) => e !== b && e.getClientRects().length && !(e.matches('[data-novie-allow], [data-novie-more]') && document.querySelector('[data-novie-ask]').dataset.room === 'low') /* they scroll under the strip there: looked at below */).some((e) => { const o = e.getBoundingClientRect(); return o.left < r.right - 1 && o.right > r.left + 1 && o.top < r.bottom - 1 && o.bottom > r.top + 1; }); return b && { w: r.width, h: r.height, word: (b.getAttribute('aria-label') ?? b.textContent).trim(), off: b.disabled, inside: r.left >= c.left && r.right <= c.right + 0.5, cut }; });
  check(!no && !!is && is.w >= 43.5 && is.h >= 43.5 && /^(Stop|Stopp|Anhalten)/.test(is.word) && !is.off && is.inside && !is.cut, `${at}: Stop is in reach`, no || JSON.stringify(is));
  // Where everything scrolls together "Deny" and Stop are one strip: as high as each other, and nothing of what scrolls under it can be pressed through it.
  const strip = await page.evaluate(() => { const ask = document.querySelector('[data-novie-ask]'); if (ask?.dataset.room !== 'low') return null; const d = ask.querySelector('[data-novie-deny]'), s = ask.querySelector('[data-novie-stop]'), a = d.getBoundingClientRect(), b = s.getBoundingClientRect(), through = []; for (const y of [0.3, 0.5, 0.7]) for (let x = a.left + 2; x < b.right - 2; x += 2) { const h = document.elementFromPoint(x, a.top + a.height * y); if (!h || !(d.contains(h) || s.contains(h))) through.push(`${Math.round(x)} ${y} ${h?.className ?? h}`); } return { even: Math.abs(a.top - b.top) <= 1 && Math.abs(a.bottom - b.bottom) <= 1, through: through.slice(0, 3), a: [a.top, a.bottom], b: [b.top, b.bottom] }; });
  if (strip) check(strip.even && !strip.through.length, `${at}: "Deny" and Stop are one strip, and nothing under it can be pressed`, JSON.stringify(strip));
};
const until = async (page, fn, ms = 8000, arg) => { for (const end = Date.now() + ms; Date.now() < end;) { if (await page.evaluate(fn, arg)) return true; await page.waitForTimeout(60); } return false; };

const CASES = Object.entries(SIZES).flatMap(([name, how]) => [['short', '#command'], ['long', '#long']].map(([what, word]) => (b) => one(b, `${name} ${what}`, how, async ({ page, door, say, shot }) => {
  const at = `${name} ${what}`, box = page.locator('[data-novie-box]'); await box.fill('Half a thought'); let before = await look(page);
  // She asks while his words stand in the box.
  await box.fill(word);
  // He writes on at once: with very large letters her question takes the whole room, and a test that types later finds no box.
  await page.locator('[data-novie-send]:enabled').waitFor({ timeout: 5000 }); await page.evaluate(async () => { const b = document.querySelector('[data-novie-box]'), frame = () => new Promise(requestAnimationFrame); document.querySelector('[data-novie-send]').click(); for (let i = 0; i < 300 && b.value; i += 1) await frame(); Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype, 'value').set.call(b, 'Half a thought'); b.dispatchEvent(new Event('input', { bubbles: true })); });
  await page.locator(ASK).waitFor({ timeout: 15000 }); await page.waitForTimeout(500); let s = await look(page); await shot('1-asks');
  check(await box.inputValue() === 'Half a thought', `${at}: his words stay`); if (s.box) check(Math.abs(s.box[1] - before.box[1]) <= 1 && s.touch >= -1 && s.touch <= 1, `${at}: the box doesn't move, and the question stands on it`, JSON.stringify(s)); else check(s.room === 'alone', `${at}: no room for both: the box waits`, JSON.stringify(s));
  check(!s.over && s.sideways <= 0 && (s.room !== 'normal' || s.half <= 0.51), `${at}: no answer over the command, nothing sideways, at most half of what he sees`, JSON.stringify(s));
  let no = await inReach(page, DENY); check(!no, `${at}: "Deny" is in reach at once`, no); await stopSign(page, `${at}, room ${s.room}`); if (what === 'long') check(s.allow !== true, `${at}: "Allow" is off before he has read it`);
  if (how.kb) {
    await page.evaluate(() => { const r = document.querySelector('[data-novie-ask]'); r.dataset.seenBefore = '1'; });
    if (!s.box) { /* the box waits: he can't write now, so no keyboard */ } else {
      await box.click(); await openKeyboard(page, how.kb); await page.waitForTimeout(500); s = await look(page); await shot('2-writes');
      check(s.focus && !!s.box && s.box[1] <= s.low + 1, `${at}: he writes: the box, his cursor and the keyboard stay`, JSON.stringify(s)); no = await inReach(page, DENY); check(!no, `${at}: he writes: "Deny" is in reach`, no); await stopSign(page, `${at}: he writes, room ${s.room}`); check(!s.over && (s.touch === null || Math.abs(s.touch) <= 1), `${at}: he writes: nothing over the command`); if (s.room === 'compact') check(await page.evaluate(() => { const a = document.querySelector('[data-novie-ask]').getBoundingClientRect(), n = document.querySelector('[data-approval-reads] p').getBoundingClientRect(); return n.height > 10 && n.top >= a.top && [...document.querySelectorAll('[data-novie-ask] button')].every((b) => b.getBoundingClientRect().bottom <= a.bottom + 1); }), `${at}: he writes: what it is stands there, and nothing runs out of it`);
      if (s.room === 'compact') { check(await page.locator(ALLOW).count() === 0, `${at}: too little room: no "Allow"`); no = await inReach(page, '[data-novie-read]'); check(!no, `${at}: and a way to read it`, no); await page.locator('[data-novie-read]').click(); check(!(await look(page)).focus, `${at}: which closes the keyboard`); }
      await openKeyboard(page, 0); await page.evaluate(() => document.activeElement?.blur()); await page.waitForTimeout(400);
    }
  }
  // Where he writes and there is no room to read: "Read it" gives it the room.
  if ((await look(page)).room === 'compact') { no = await inReach(page, '[data-novie-read]'); check(!no && await page.locator(ALLOW).count() === 0, `${at}: too little room while he writes: "Read it", and no "Allow"`, no); await page.locator('[data-novie-read]').click(); await page.waitForTimeout(500); no = await inReach(page, DENY); check(!no, `${at}: room to read: "Deny" is in reach`, no); await stopSign(page, `${at}: room to read`); await shot('2-room-to-read'); }
  s = await look(page); check(s.ask[1] <= s.low && s.sideways <= 0, `${at}: all of it stands inside the page`, JSON.stringify(s));
  // Something lies over it, and goes away again.
  await page.evaluate(() => { const t = document.querySelector('[data-approval-reads]').getBoundingClientRect(), e = document.createElement('div'); e.id = 'qa-over'; e.style.cssText = `position:fixed;z-index:99999;left:0;right:0;top:${t.top}px;height:${t.height}px;background:#345`; document.body.append(e); });
  check(await until(page, () => document.querySelector('[data-novie-allow]')?.disabled !== false && !!document.querySelector('[data-novie-ask-shut="covered"]')), `${at}: covered: "Allow" is off, and it says why`); await page.evaluate(() => document.getElementById('qa-over').remove());
  check(await reads(page), `${at}: he reads it to the end and can allow`, JSON.stringify(await look(page))); await shot('3-read'); await stopSign(page, `${at}: read`); await page.waitForTimeout(700); await page.locator(ASK).evaluate((a) => { if (a.dataset.room === 'low') a.scrollTop = a.scrollHeight; }); /* there "Allow" stands above "Deny", at the end of all */ await page.waitForTimeout(700);
  const said = await page.locator('[data-novie-answered]').count(); await page.locator(ALLOW).click(); check(await until(page, (n) => document.querySelectorAll('[data-novie-answered="once"]').length > n, 12000, said), `${at}: allowed, by a press on it`);
  await page.locator(ASK).waitFor({ state: 'detached', timeout: 8000 }); check(await box.isVisible() && await box.inputValue() === 'Half a thought', `${at}: and the box is there with his words`); await shot('4-after');
})));

CASES.push((b) => one(b, 'ends-by-itself', { w: 393, h: 852, locale: EN, ...PH }, async ({ page, door, say, shot }) => {
  await door({ approvalMs: 4000 }); await say('#command'); await page.locator(ASK).waitFor({ timeout: 15000 }); const was = await look(page);
  check(await until(page, () => document.querySelector('[data-novie-ask]')?.dataset.ended !== undefined || /time is over/i.test(document.querySelector('.nt-left')?.textContent ?? ''), 9000), 'its time is over: it says so'); await page.waitForTimeout(1500); const s = await look(page); await shot('1-over');
  check(!!s.ask && s.allow === false && await page.locator(`${DENY}:enabled`).count() === 0 && Math.abs(s.acts[0] - was.acts[0]) <= 24, 'it stays where it is, with both answers dead', JSON.stringify([was, s]));
  await page.mouse.click(200, 200); check(await until(page, () => !document.querySelector('[data-novie-ask]')), 'and goes with what he does next');
}));
CASES.push((b) => one(b, 'from-the-box', { w: 393, h: 852, locale: EN, ...PH }, async ({ page, say, shot }) => {
  await say('#command'); await page.locator(ASK).waitFor({ timeout: 15000 }); await page.waitForTimeout(900); const box = page.locator('[data-novie-box]'), posts = []; page.on('request', (r) => { if (/novie-tab\/approval/.test(r.url())) posts.push(r.url()); });
  for (const words of ['Allow once', 'yes', 'ok']) { await box.click(); await page.keyboard.insertText(words); await page.keyboard.press('Enter'); await page.waitForTimeout(150); if (await box.inputValue()) await page.locator('.nt-box [type=submit]').first().click(); await page.waitForTimeout(200); }
  check(posts.length === 0 && await page.locator(ASK).count() === 1, 'three messages from the box: she still asks, and nothing was answered', posts.join()); await shot('1-still-asks');
}));
// A command she wants to run inside a task: the same card, the same room and the same guard, on the page of that task.
for (const name of ['390-en', '320-de', '320-de-200', 'sideways-de', '1280']) for (const [what, word] of [['short', '#command'], ['long', '#long']]) CASES.push((b) => one(b, `task ${name} ${what}`, { ...SIZES[name], task: true }, async ({ page, door, shot }) => {
  const at = `task ${name} ${what}`, title = `${word} Tidy up`; await page.evaluate(() => { location.hash = '#/agents/our-tasks'; }); await page.locator('[data-task-box="new"] textarea').fill(title); await page.locator('[data-task-send]').click();
  let mine; for (let i = 0; i < 100 && !(mine = (await door()).tasks.find((x) => x.title === title && x.state === 'needs_you')?.task); i += 1) await wait(150); check(!!mine, `${at}: she asks in it`);
  await page.evaluate((id) => { location.hash = `#/agents/our-tasks/${id}`; }, mine); await page.locator(ASK).waitFor({ timeout: 15000 }); await page.waitForTimeout(900); let s = await look(page); await shot('1-asks');
  check(['normal', 'alone', 'low'].includes(s.room) && !s.over && s.sideways <= 0 && s.ask[1] <= s.low && s.text[1] - s.text[0] >= 24, `${at}: it has its room, nothing lies over the command, nothing sideways`, JSON.stringify(s)); if (what === 'long') check(s.allow === false, `${at}: "Allow" is off before he has read it`);
  if (what === 'short' && (s.room === 'normal' || name === '390-en')) check(await page.evaluate(() => { const c = document.querySelector('[data-novie-ask] .nt-command').getBoundingClientRect(), t = document.querySelector('[data-approval-reads]').getBoundingClientRect(); return c.height > 20 && c.top >= t.top - 1 && c.bottom <= t.bottom + 1; }), `${at}: the whole command is in view at once`);
  const no = await inReach(page, DENY); check(!no, `${at}: "Deny" is in reach at once`, no); await stopSign(page, at); check(await page.locator('[data-next-his], [data-task-choice], [data-task-box]').count() === 0, `${at}: nothing else here could answer it`);
  if (name === '390-en' || name === '1280') check(await page.evaluate(() => { const h = document.querySelector('.nxt-name').getBoundingClientRect(), a = document.querySelector('[data-novie-ask]').getBoundingClientRect(); return h.top >= 0 && h.bottom <= a.top; }), `${at}: which task it is stands above it`);
  const clothes = await page.evaluate(() => { const e = document.querySelector('[data-novie-ask]'), f = e.parentElement; return { card: getComputedStyle(e).backgroundColor, side: getComputedStyle(e).borderLeftWidth, foot: getComputedStyle(f).backgroundImage, light: getComputedStyle(f, '::before').backgroundImage }; }); check(/, 0\)$|transparent/.test(clothes.card) && clothes.side === '0px' && /gradient/.test(clothes.foot) && /gradient/.test(clothes.light), `${at}: it wears what it wears in the talk`, JSON.stringify(clothes));
  await page.evaluate(() => { const t = document.querySelector('[data-approval-reads]').getBoundingClientRect(), e = document.createElement('div'); e.id = 'qa-over'; e.style.cssText = `position:fixed;z-index:99999;left:0;right:0;top:${t.top}px;height:${t.height}px;background:#345`; document.body.append(e); });
  check(await until(page, () => document.querySelector('[data-novie-allow]')?.disabled !== false && !!document.querySelector('[data-novie-ask-shut="covered"]')), `${at}: covered: "Allow" is off, and it says why`); await page.evaluate(() => document.getElementById('qa-over').remove());
  check(await reads(page), `${at}: he reads it to the end and can allow`, JSON.stringify(await look(page))); await shot('2-read'); await stopSign(page, `${at}: read`); await page.waitForTimeout(700); await page.locator(ASK).evaluate((a) => { if (a.dataset.room === 'low') a.scrollTop = a.scrollHeight; }); await page.waitForTimeout(700);
  await page.locator(ALLOW).click(); await page.locator(ASK).waitFor({ state: 'detached', timeout: 12000 }); const heard = (await door()).heard.filter((h) => h.do === 'approval'); check(heard.length > 0 && heard.every((h) => h.choice === 'once' && h.own?.endsWith(mine)), `${at}: allowed by a press on it, in that task and nowhere else`, JSON.stringify(heard.map((h) => [h.own, h.choice]))); await shot('3-after');
}));
CASES.push((b) => one(b, 'task stop', { ...SIZES['390-en'], task: true }, async ({ page, door }) => {
  await page.evaluate(() => { location.hash = '#/agents/our-tasks'; }); await page.locator('[data-task-box="new"] textarea').fill('#command Tidy up'); await page.locator('[data-task-send]').click(); let mine; for (let i = 0; i < 100 && !(mine = (await door()).tasks.find((x) => /command/.test(x.title) && x.state === 'needs_you')?.task); i += 1) await wait(150);
  await page.evaluate((id) => { location.hash = `#/agents/our-tasks/${id}`; }, mine); await page.locator(ASK).waitFor({ timeout: 15000 }); await page.waitForTimeout(900); check(await reads(page), 'task stop: read, it can be allowed'); await page.waitForTimeout(800); let go; const hold = new Promise((r) => { go = r; }); await page.route(/novie-tab\/task$/, async (r) => { if (r.request().method() === 'POST') await hold; await r.continue(); });
  check(await page.evaluate(async () => { const a = () => document.querySelector('[data-novie-allow]'); document.querySelector('.nxc-stop').click(); await new Promise(requestAnimationFrame); const is = !a() || a().disabled; a()?.click(); return is; }) && await page.locator(`${DENY}:enabled`).count() === 1, 'task stop: "Allow" is off at once, "Deny" isn\u2019t'); await page.waitForTimeout(500); go(); await page.waitForTimeout(1500);
  const now = await door(); check(now.acts.some((a) => JSON.stringify(a).includes('stop')) && !now.heard.some((h) => h.do === 'approval'), 'task stop: the sign stops this task, and answers nothing', JSON.stringify(now.acts));
}));
// Read and ready to allow: a press on Stop, and "Allow" is off in the same moment, before any answer has come; in both front ends.
for (const [name, how] of [['390-en', SIZES['390-en']], ['1280', SIZES[1280]], ['today 1280', { ...SIZES[1280], today: true }]]) CASES.push((b) => one(b, `${name} stop-first`, how, async ({ page, say, shot }) => {
  await say('#command'); await page.locator(ASK).waitFor({ timeout: 15000 }); await page.waitForTimeout(900); if (how.today) await page.locator(`${ALLOW}:enabled`).waitFor({ timeout: 8000 }); else check(await reads(page), `${name}: read, it can be allowed`); await page.waitForTimeout(800);
  const posts = []; page.on('request', (r) => { if (r.method() === 'POST' && /novie-tab\//.test(r.url())) posts.push(r.url().split('/novie-tab/')[1]); }); let go; const hold = new Promise((r) => { go = r; }); await page.route(/novie-tab\/stop$/, async (r) => { await hold; await r.continue(); });
  const off = await page.evaluate(async () => { const s = [...document.querySelectorAll('[data-novie-stop]')].find((e) => e.getClientRects().length), a = () => document.querySelector('[data-novie-allow]'); s.click(); await new Promise(requestAnimationFrame); const is = !a() || a().disabled; a()?.click(); return is; });
  await page.waitForTimeout(900); check(off && posts.includes('stop') && !posts.some((x) => /approval/.test(x)) && await page.locator(`${ALLOW}:enabled`).count() === 0 && await page.locator(`${DENY}:enabled`).count() === 1, `${name}: Stop pressed: "Allow" is off at once, "Deny" isn't, and nothing is allowed`, JSON.stringify([off, posts])); await shot('1-off'); go();
}));
// Stop beside her question, large, in the smallest rooms and as words: it stops, and it answers nothing.
for (const name of ['390-en', '320-de', '320-de-200', 'sideways-de']) CASES.push((b) => one(b, `${name} stop`, SIZES[name], async ({ page, say, shot }) => {
  await say('#command'); await page.locator(ASK).waitFor({ timeout: 15000 }); await page.waitForTimeout(900); const posts = []; page.on('request', (r) => { if (r.method() === 'POST' && /novie-tab\//.test(r.url())) posts.push(r.url().split('/novie-tab/')[1]); });
  await page.locator('[data-novie-stop]:visible').tap(); check(await until(page, () => true) && await page.waitForTimeout(1200).then(() => posts.includes('stop') && !posts.some((x) => /approval/.test(x))), `${name}: Stop beside her question stops, and answers nothing`, posts.join()); await shot('1-stopped');
}));
CASES.push((b) => one(b, 'zoomed-in', { w: 320, h: 568, locale: GER, ...PH }, async ({ page, say, shot }) => {
  await say('#command'); await page.locator(ASK).waitFor({ timeout: 15000 }); check(await reads(page), 'zoom: read and on');
  const zoom = (n) => page.evaluate((scale) => { const real = window.qaReal ??= window.visualViewport; Object.defineProperty(window, 'visualViewport', { configurable: true, get: () => (scale === 1 ? real : new Proxy(real, { get: (o, x) => (x === 'scale' ? scale : x === 'height' || x === 'width' ? o[x] / scale : typeof o[x] === 'function' ? o[x].bind(o) : o[x]) })) }); real.dispatchEvent(new Event('resize')); }, n);
  await zoom(2); check(await until(page, () => document.querySelector('[data-novie-allow]')?.disabled && !!document.querySelector('[data-novie-ask-shut="zoom"]')?.textContent), 'zoomed in: "Allow" is off, and it says why'); await page.waitForTimeout(900); check((await look(page)).allow === false && await page.locator(`${DENY}:enabled`).count() === 1, 'and stays off, "Deny" works'); await shot('1-zoomed');
  await zoom(1); check(await reads(page), 'zoomed out: he reads it and can allow');
}));
// What else stands above the box: two files going along and two messages that wait. None of it lies over her question, and he can read and answer it.
for (const name of ['393-en', '320-de', 'sideways-de']) CASES.push((b) => one(b, `${name} with-files-and-waiting`, SIZES[name], async ({ page, say, shot }) => {
  const box = page.locator('[data-novie-box]'); await say('#slow'); await page.locator('[data-novie-stop]:not([disabled])').waitFor({ timeout: 8000 });
  for (const words of ['#long', 'And then the letters']) { await box.fill(words); await page.locator('[data-novie-send="later"]').evaluate((e) => e.click()); await page.waitForTimeout(300); }
  await page.locator('[data-novie-files]').setInputFiles([{ name: 'made-up-lemon.txt', mimeType: 'text/plain', buffer: Buffer.from('lemon') }, { name: 'a-made-up-list-with-a-long-name.txt', mimeType: 'text/plain', buffer: Buffer.from('soil') }]); await page.waitForTimeout(500);
  await page.locator(ASK).waitFor({ timeout: 25000 }); await page.waitForTimeout(700); await page.evaluate(() => document.activeElement?.blur()); await page.waitForTimeout(400); await shot('1-asks');
  const s = await look(page), no = await inReach(page, DENY); check(!no && s.allow === false && !s.over && s.ask[1] <= s.low, `${name}, files and waiting messages: "Deny" is in reach, unread "Allow" waits`, no || JSON.stringify(s));
  const over = await page.evaluate(() => { const a = document.querySelector('[data-novie-ask]').getBoundingClientRect(); return [...document.querySelectorAll('.nt-files, .nt-queue, .nt-box, .nt-below button, .nt-jump')].filter((e) => e.getClientRects().length).filter((e) => { const r = e.getBoundingClientRect(); return r.height > 1 && r.top < a.bottom - 1 && r.bottom > a.top + 1; }).map((e) => e.className); }); check(!over.length, `${name}, files and waiting messages: none of them lies over her question`, over.join());
  check(await reads(page), `${name}, files and waiting messages: read, it can be allowed`, JSON.stringify(await look(page))); await shot('2-read'); await page.locator(DENY).click(); await page.waitForTimeout(700); check(await page.locator('[data-novie-file]').count() === 2, `${name}, files and waiting messages: his files are still there`);
}));
// He answers it on another device: here it says so, both answers are dead at once, and a press sends nothing.
CASES.push((b) => one(b, 'two-devices', { w: 393, h: 852, locale: EN, ...PH }, async ({ page, say, shot }) => {
  await say('#command'); await page.locator(ASK).waitFor({ timeout: 15000 }); check(await reads(page), 'two devices: read here');
  const there = await page.context().newPage(); await there.goto(page.url()); await there.locator(ASK).waitFor({ timeout: 15000 }); await there.waitForTimeout(900); const posts = []; page.on('request', (r) => { if (/novie-tab\/approval/.test(r.url())) posts.push(r.url()); });
  await there.locator(DENY).click(); check(await until(page, () => document.querySelector('[data-novie-ask]')?.dataset.ended !== undefined, 15000), 'two devices: answered there, it stays here and is over'); await shot('1-answered-there');
  const s = await look(page), place = await page.locator('.nt-acts').first().boundingBox(); check(s.allow === false && await page.locator(`${DENY}:enabled`).count() === 0 && /This question is over/.test(await page.locator(`${ASK} .nt-left`).innerText()), 'two devices: both answers are dead, and it says so', JSON.stringify(s));
  await page.touchscreen.tap(place.x + 40, place.y + 22); await page.waitForTimeout(500); check(!posts.length && await page.locator(ASK).count() === 0, 'two devices: a press there sends nothing, and it goes', posts.join());
}));

(async () => {
  if (!fs.existsSync(path.join(DIST, 'ui-v2.html'))) { console.error('build first'); process.exit(2); }
  const browser = await pw[ENGINE].launch(CHROME ? { executablePath: process.env.QA_CHROME_PATH || undefined } : {});
  try { const list = [...CASES]; await Promise.all(Array.from({ length: 3 }, async () => { while (list.length) await list.shift()(browser); })); } finally { await browser.close(); }
  console.log(`SUMMARY: ${passed} passed, ${failed} failed`); process.exit(failed ? 1 : 0);
})();
