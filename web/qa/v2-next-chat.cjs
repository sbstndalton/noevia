#!/usr/bin/env node
'use strict';
// Chat in the new front end, in a real browser and with the made-up door: the box with + , "Talk" and Send; under it, while she answers, "Tell her now", "After this" and "Stop"; what waits stands in the
// talk; a tap on a message opens Copy, Quote and "Make it a task". Every button can be reached and is as large as a finger needs, nothing runs sideways, and today's page shows nothing of it.
const fs = require('node:fs');
const path = require('node:path');
const crypto = require('node:crypto');
const { spawn } = require('node:child_process');
const { takePort } = require('./ports.cjs');

const ROOT = path.join(__dirname, '..');
const DIST = path.resolve(process.env.QA_DIST || path.join(ROOT, 'dist'));
const OUT = path.resolve(process.env.QA_SHOTS || path.join(ROOT, 'qa-out', 'v2-next-chat'));
const pw = require(process.env.PLAYWRIGHT_MODULE || 'playwright'), ENGINE = process.env.QA_ENGINE || 'chromium', CHROME = ENGINE === 'chromium';

let passed = 0, failed = 0;
const check = (ok, label, detail = '') => { if (ok) passed += 1; else failed += 1; console.log(`${ok ? 'PASS' : 'FAIL'} ${label}${detail ? `: ${detail}` : ''}`); };
const wait = (ms) => new Promise((r) => setTimeout(r, ms));
async function waitUp(base) {
  for (let i = 0; i < 120; i += 1) { try { if ((await fetch(`${base}/api/ready`)).status < 500) return; } catch { /* not yet */ } await wait(100); }
  throw new Error('stub server did not start');
}
const PH = { phone: true }, EN = 'en-GB', GER = 'de-DE';
const SIZES = { '393-en': { w: 393, h: 852, locale: EN, ...PH, kb: 516 }, '320-de': { w: 320, h: 568, locale: GER, ...PH, kb: 260 }, '320-de-125': { w: 320, h: 640, locale: GER, ...PH, letters: 125, kb: 330 }, '320-de-200': { w: 320, h: 640, locale: GER, ...PH, letters: 200, kb: 330 }, '393-de-250': { w: 393, h: 852, locale: GER, ...PH, letters: 250, kb: 516 }, 'sideways-de': { w: 568, h: 320, locale: GER, ...PH }, 1280: { w: 1280, h: 800, locale: EN }, '820-touch': { w: 820, h: 1180, locale: EN, ...PH } };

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
    await ctx.addInitScript((l) => { try { localStorage.setItem('noevia.v2.themeNext', JSON.stringify(l ? 'light' : 'dark')); } catch { /* no storage */ } }, how.light);
    if (how.letters) await ctx.addInitScript((n) => { const set = () => { document.documentElement.style.fontSize = `${n}%`; }; if (document.documentElement) set(); else document.addEventListener('DOMContentLoaded', set); }, how.letters);
    page = await ctx.newPage(); page.setDefaultTimeout(8000); const errors = []; page.on('pageerror', (e) => errors.push(e.message));
    if (CHROME) {
    const cdp = await ctx.newCDPSession(page), { key } = await door();
    await cdp.send('WebAuthn.enable');
    const { authenticatorId } = await cdp.send('WebAuthn.addVirtualAuthenticator', { options: { protocol: 'ctap2', transport: 'internal', hasResidentKey: true, hasUserVerification: true, isUserVerified: true, automaticPresenceSimulation: true } });
    await cdp.send('WebAuthn.addCredential', { authenticatorId, credential: { credentialId: Buffer.from(key.id, 'base64url').toString('base64'), isResidentCredential: false, rpId: 'localhost', privateKey: key.privateKey, signCount: 0 } });
    } else await byHand({ page, ctx, door, base });
    await page.goto(`${base}/${how.today ? 'ui-v2' : 'ui-next'}.html#/agents`);
    await page.locator('[data-novie-tab="open"], [data-novie-unlock]').first().waitFor({ timeout: 15000 });
    if (await page.locator('[data-novie-unlock]').count()) await page.locator('[data-novie-unlock]').click({ timeout: 3000 }).catch(() => {});
    await page.locator('[data-novie-tab="open"]').waitFor({ timeout: 10000 });
    const say = async (words) => { await page.locator('[data-novie-box]').fill(words); await page.locator('[data-novie-send]').click(); };
    await run({ page, door, say, shot });
    check(!errors.length, `${name}: no page error`, errors.join(' | '));
  } catch (e) { check(false, `${name}: ${String(e.message).split('\n')[0]}`); if (page) await shot('broken').catch(() => {}); } finally { await ctx?.close().catch(() => {}); child.kill(); }
}


const until = async (page, fn, ms = 8000, arg) => { for (const end = Date.now() + ms; Date.now() < end;) { if (await page.evaluate(fn, arg)) return true; await page.waitForTimeout(60); } return false; };
/** What of these he can't press, or what is too small for a finger. */
const bad = async (page, sel, touch) => {
  // In the talk each one is looked at where he would scroll it to: with very large letters they don't all stand in view at once.
  const out = []; for (const b of await page.locator(sel).all()) { if (!await b.isVisible()) continue; await b.evaluate((e) => { if (e.closest('.nt-scroll')) e.scrollIntoView({ block: 'center' }); }); await page.waitForTimeout(60); out.push(...await b.evaluate((e, finger) => {
    const r = e.getBoundingClientRect(), low = Math.min(visualViewport.height, document.querySelector('.tabbar, .nx-bar[data-next-bar]')?.getBoundingClientRect().top || Infinity), name = (e.getAttribute('aria-label') || e.textContent).trim().slice(0, 30), hit = document.elementFromPoint((r.left + r.right) / 2, (r.top + r.bottom) / 2), no = [];
    if (r.left < -0.5 || r.right > innerWidth + 0.5 || r.top < 0 || r.bottom > low + 1) no.push(`${name}: outside`); if (finger && r.height < 43.5) no.push(`${name}: ${Math.round(r.height)} high`); if (e.scrollWidth > e.clientWidth + 1) no.push(`${name}: cut`); if (!e.disabled && hit && !e.contains(hit)) no.push(`${name}: under something`); return no;
  }, touch)); }
  return out;
};
const wide = (page) => page.evaluate(() => document.documentElement.scrollWidth - innerWidth);

const CASES = Object.entries(SIZES).map(([name, how]) => (b) => one(b, name, how, async ({ page, door, say, shot }) => {
  const box = page.locator('[data-novie-box]'), press = async (l) => (how.phone ? l.tap() : l.click()); await page.waitForTimeout(400); await shot('1-open');
  let no = await bad(page, '.nt-box button', !!how.phone); check(!no.length && await wide(page) <= 0, `${name}: the box: every button in reach and large enough`, no.join('; ')); check(await page.locator('.nxc-tools').count() === 0, `${name}: nothing under it while she is quiet`);
  const like = await page.evaluate(() => { const p = getComputedStyle(document.querySelector('.nt-plus')), root = parseFloat(getComputedStyle(document.documentElement).fontSize), side = document.querySelector('.nxc-side .nxt-scroll'), s = side && getComputedStyle(side); return { plus: `${parseFloat(p.fontSize) / root}rem ${p.fontWeight}`, side: s ? s.maskImage : 'none', twice: !!side && /Loading/.test(side.textContent) && !!side.querySelector('[data-not-yet]') }; });
  check(like.plus === '1.5rem 400', `${name}: the plus is as large and as light as in the concept`, like.plus); check(like.side === 'none' && !like.twice, `${name}: the tasks beside the talk: no fade, and nothing said while they load but that`, JSON.stringify(like));
  // A tap on his message.
  const his = page.locator('[data-novie-message][data-who="him"]').first(); await press(his.locator('[data-novie-him]')); await page.waitForTimeout(200); await his.scrollIntoViewIfNeeded(); no = await bad(page, '[data-novie-message][data-open] .nxc-acts button', !!how.phone); check(await his.locator('.nxc-acts button').count() >= 2 && !no.length && await wide(page) <= 0, `${name}: a tap on his message opens what he can do`, no.join('; ')); await shot('2-his');
  await press(his.locator('[data-next-quote]')); check(/balcony/.test(await box.inputValue()), `${name}: quoted into the box`); await box.fill(''); await page.evaluate(() => document.activeElement?.blur());
  const hers = page.locator('[data-novie-message][data-who="novie"]').first(); await press(hers.locator('[data-novie-words]')); await page.waitForTimeout(200); check(await hers.locator('[data-next-task]').count() === 0 && await hers.locator('[data-novie-copy]').isVisible(), `${name}: hers has Copy, and is no task of his`);
  // She answers: what he writes waits, and then he tells her now.
  await say('#tillstop'); await page.locator('.nxc-tools [data-novie-stop]:not([disabled])').waitFor({ timeout: 8000 }); await page.waitForTimeout(300); no = await bad(page, '.nxc-tools button, .nt-box button', !!how.phone); check(!no.length && await wide(page) <= 0, `${name}: while she answers: the choice and Stop stand under the box`, no.join('; ')); await shot('3-answers');
  // At its end the last words stand above the box; what runs on beneath it has faded out, and nothing lies behind the box but the page.
  const foot = await page.evaluate(() => { const el = document.querySelector('.nt-scroll'); el.scrollTop = el.scrollHeight; const r = (q) => (typeof q === 'string' ? document.querySelector(q) : q).getBoundingClientRect(), look = (q) => getComputedStyle(document.querySelector(q)); return { words: r(el.querySelector('.nt-col').lastElementChild).bottom, box: r('.nx-box').top, ground: look('.nt-foot-run').backgroundColor, inside: look('.nx-box .composer').backgroundColor, mask: look('.nt-scroll').maskImage || look('.nt-scroll').webkitMaskImage, fades: look('.nt-scroll').getPropertyValue('--nx-fades').slice(0, 200), bar: look('.nt-scroll').getPropertyValue('--bar-bottom') }; });
  check(foot.words <= foot.box + 1 && /, 0\)$|transparent/.test(foot.ground) && /, 0\)$|transparent/.test(foot.inside) && /gradient/.test(foot.mask), `${name}: the last words stand above the box, which stands free: no band behind it, no second ground in it`, JSON.stringify(foot));
  await box.fill('And then the letters, when you are done with this one'); await page.locator('[data-novie-send]').click(); await page.locator('.nt-scroll [data-novie-waits="there"]').waitFor({ timeout: 8000 }); await page.waitForTimeout(300);
  await page.evaluate(() => { const el = document.querySelector('.nt-scroll'); el.scrollTop = el.scrollHeight; }); await page.waitForTimeout(300);
  no = await bad(page, '.nxc-waiting button', !!how.phone); check(!no.length && await wide(page) <= 0, `${name}: what waits stands in the talk, with Change and Take back`, no.join('; ')); await shot('4-waits');
  await page.locator('[data-novie-change]').click(); check(await until(page, () => /And then the letters/.test(document.querySelector('[data-novie-box]').value)), `${name}: changed: his words are in the box`); await box.fill('');
  const now = page.locator('[data-novie-when="now"]'); if (await now.isEnabled()) { await now.click(); await box.fill('Short, please'); await page.locator('[data-novie-send]').click(); await page.locator('[data-novie-told]').waitFor({ timeout: 8000 }); check((await door()).heard.some((h) => /steer|hint|add/.test(JSON.stringify(h))) || await page.locator('[data-novie-told]').count() === 1, `${name}: told now`); await shot('5-told'); } else check(false, `${name}: she can be told now`);
  await page.locator('.nxc-tools [data-novie-stop]').click(); await page.locator('.nxc-tools').waitFor({ state: 'detached', timeout: 15000 }); check(true, `${name}: Stop stops, and the row goes`);
  // Files above the box, each with its x.
  await page.locator('[data-novie-files]').setInputFiles([{ name: 'made-up-lemon.txt', mimeType: 'text/plain', buffer: Buffer.from('lemon') }, { name: 'a-made-up-list-with-a-long-name.txt', mimeType: 'text/plain', buffer: Buffer.from('soil') }]); await page.waitForTimeout(500); no = await bad(page, '.nt-files button, .nt-box button', !!how.phone); check(!no.length && await page.locator('[data-novie-file-remove]').count() === 2, `${name}: two files above the box, each can be left out`, no.join('; ')); await shot('6-files');
  await page.evaluate(() => { location.hash = '#/chat'; }); await page.waitForTimeout(500); await page.evaluate(() => { location.hash = '#/agents'; }); await page.locator('[data-novie-file]').first().waitFor({ timeout: 8000 }).catch(() => {}); check(await page.locator('[data-novie-file]').count() === 2, `${name}: he comes back, and they are where he added them`);
}));
CASES.push((b) => one(b, 'light', { ...SIZES['393-en'], light: true }, async ({ page, say, shot }) => { await say('#tillstop'); await page.locator('.nxc-tools').waitFor({ timeout: 8000 }); await page.waitForTimeout(400); check(await wide(page) <= 0, 'light: nothing sideways'); await shot('1-answers'); }));
CASES.push((b) => one(b, 'today', { ...SIZES['393-en'], today: true }, async ({ page, say, shot }) => {
  await say('#command'); await page.locator('[data-novie-ask]').waitFor({ timeout: 15000 }); await page.waitForTimeout(700); await shot('1-asks');
  const seen = await page.evaluate(() => ({ inTalk: document.querySelector('.nt-scroll').contains(document.querySelector('[data-novie-ask]')), own: document.querySelectorAll('[class*="nxc-"], .nt-docked, [data-tall], [class^="nx-"]').length })); check(seen.inTalk && !seen.own, 'today’s page: her question in the talk, and nothing of the new front end', JSON.stringify(seen));
}));

(async () => {
  if (!fs.existsSync(path.join(DIST, 'ui-v2.html'))) { console.error('build first'); process.exit(2); }
  const browser = await pw[ENGINE].launch(CHROME ? { executablePath: process.env.QA_CHROME_PATH || undefined } : {});
  try { const list = [...CASES]; await Promise.all(Array.from({ length: 3 }, async () => { while (list.length) await list.shift()(browser); })); } finally { await browser.close(); }
  console.log(`SUMMARY: ${passed} passed, ${failed} failed`); process.exit(failed ? 1 : 0);
})();
