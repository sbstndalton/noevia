#!/usr/bin/env node
'use strict';
// He is writing to Novie, the keyboard is open, and she asks. A press on an answer must leave the focus in his box: or the keyboard goes, the page moves, and the button isn't where his
// finger is (use-armed.ts). What he was writing stays; the keyboard's own way, a screen reader's click and a finger that scrolls from the button on work as before. The phone's keyboard is
// imitated: it takes room as long as his box has the focus. What a real one does, and when, only a real phone shows. Chromium, or QA_ENGINE=webkit. The made-up door only.
//   npm run build && node qa/v2-allow-keyboard.cjs
const path = require('node:path'), crypto = require('node:crypto');
const { spawn } = require('node:child_process');
const { takePort } = require('./ports.cjs');
const DIST = path.resolve(process.env.QA_DIST || path.join(__dirname, '..', 'dist')), ENGINE = process.env.QA_ENGINE || 'chromium', CHROME = ENGINE === 'chromium';
const pw = require(process.env.PLAYWRIGHT_MODULE || 'playwright');
let failed = 0;
const check = (ok, label, seen) => { if (!ok) failed += 1; console.log(`${ok ? 'PASS' : 'FAIL'} ${ENGINE}, ${label}${ok || seen === undefined ? '' : `: ${JSON.stringify(seen)}`}`); };
const wait = (ms) => new Promise((r) => setTimeout(r, ms));
const DRAFT = 'Half a thought';

async function one(browser, touch) {
  const at = touch ? 'a finger' : 'the mouse', port = takePort(), base = `http://localhost:${port}`;
  const child = spawn(process.execPath, [path.join(__dirname, 'v2-stub-server.cjs'), String(port)], { env: { ...process.env, QA_DIST: DIST, QA_NOVIE_TAB: '1' }, stdio: 'ignore' });
  const door = async () => (await fetch(`${base}/api/qa-novie-tab`, { method: 'POST', headers: { 'content-type': 'application/json' }, body: '{}' })).json();
  let ctx;
  try {
    for (let i = 0; i < 150; i += 1) { try { if ((await fetch(`${base}/api/ready`)).status < 500) break; } catch { /* not yet */ } await wait(100); }
    ctx = await browser.newContext({ viewport: { width: 393, height: 852 }, isMobile: touch, hasTouch: touch, colorScheme: 'dark', locale: 'en-GB', reducedMotion: 'no-preference' });
    if (!(await ctx.request.post(`${base}/api/auth/login/password`, { data: { username: 'qa-v2', password: 'qa-v2-password' } })).ok()) throw new Error('login failed');
    const page = await ctx.newPage(), cdp = CHROME ? await ctx.newCDPSession(page) : null; page.on('pageerror', (e) => check(false, `${at}: page error ${e.message}`));
    // The made-up passkey, signed here: WebKit has no virtual one.
    const { key } = await door(), own = crypto.createPrivateKey({ key: Buffer.from(key.privateKey, 'base64'), format: 'der', type: 'pkcs8' }), sha = (x) => crypto.createHash('sha256').update(x).digest();
    if (!CHROME) { // WebKit keeps no `Secure` cookie from plain http, not from localhost either: her unlock is put there by hand. The real address is https.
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
      // The keyboard: there while the box has the focus.
      const real = window.visualViewport; let left = 0;
      Object.defineProperty(window, 'visualViewport', { configurable: true, get: () => (left ? new Proxy(real, { get: (v, k) => (k === 'height' ? left : typeof v[k] === 'function' ? v[k].bind(v) : v[k]) }) : real) });
      const keys = (px) => { left = px; document.documentElement.toggleAttribute('data-short-viewport', (px || innerHeight) <= 550); real.dispatchEvent(new Event('resize')); window.dispatchEvent(new Event('noevia:viewport')); };
      document.addEventListener('focusin', (e) => { if (e.target.matches('[data-novie-box]')) keys(520); }); document.addEventListener('focusout', (e) => { if (e.target.matches('[data-novie-box]')) keys(0); });
      // Where the button stood when the finger came down, and when the click came.
      window.qaPress = []; for (const type of ['pointerdown', 'click']) document.addEventListener(type, (e) => { const b = e.target.closest?.('[data-novie-allow], [data-novie-deny]'); window.qaPress.push([type, b && Math.round(b.getBoundingClientRect().y), document.activeElement?.matches('[data-novie-box]') ?? false]); }, true);
    }, key.id);
    await page.goto(`${base}/#/agents`); await page.locator('[data-novie-tab="open"], [data-novie-unlock]').first().waitFor({ timeout: 20000 }); await wait(300);
    if (await page.locator('[data-novie-unlock]').count()) await page.locator('[data-novie-unlock]').click({ timeout: 3000 }).catch(() => {});
    await page.locator('[data-novie-tab="open"]').waitFor({ timeout: 10000 });
    const box = page.locator('[data-novie-box]'), allow = page.locator('[data-novie-allow]'), deny = page.locator('[data-novie-deny]'), card = page.locator('[data-novie-ask]');
    const answers = async (from) => (await door()).heard.slice(from).filter((x) => x.do === 'approval' && x.step === 'answer').map((x) => x.choice).join();
    const gone = () => card.waitFor({ state: 'detached', timeout: 5000 }).then(() => true, () => false);
    const show = async (mark) => { await page.locator(mark).evaluate((e) => e.scrollIntoView({ block: 'center' })); await wait(450); };
    const asks = async (word, writing = true) => {
      await page.locator('[data-novie-stop]').waitFor({ state: 'detached', timeout: 15000 });
      await box.fill(word); await page.locator('[data-novie-send]').click(); await card.waitFor({ timeout: 15000 });
      if (writing) { await box.focus(); await box.fill(DRAFT); await wait(400); }
      if (word === '#command') { await show('[data-request-start]'); await show('[data-novie-end]'); await page.waitForFunction(() => !document.querySelector('[data-novie-allow]').disabled, null, { timeout: 8000 }); await wait(800); }
      return (await door()).heard.length;
    };
    const press = async (button) => {
      await page.evaluate(() => { window.qaPress.length = 0; }); const b = await button.boundingBox(), x = b.x + b.width / 2, y = b.y + b.height / 2;
      if (!touch) { await page.mouse.move(x, y); await page.mouse.down(); await wait(120); await page.mouse.up(); }
      else if (cdp) { await cdp.send('Input.dispatchTouchEvent', { type: 'touchStart', touchPoints: [{ x, y }] }); await wait(120); await cdp.send('Input.dispatchTouchEvent', { type: 'touchEnd', touchPoints: [] }); }
      else await page.touchscreen.tap(x, y);
      await wait(150); return page.evaluate(() => window.qaPress.slice());
    };
    const his = () => page.evaluate(() => { const b = document.querySelector('[data-novie-box]'); return { focus: document.activeElement === b, draft: b.value }; });

    for (const [name, button, choice] of [['Allow once', allow, 'once'], ['Deny', deny, 'deny']]) {
      const from = await asks('#command'), did = await press(button), away = await gone(), got = await answers(from), now = await his(), [down, click] = [did.find((d) => d[0] === 'pointerdown'), did.find((d) => d[0] === 'click')];
      check(!!down && !!click && down[1] !== null && down[1] === click[1], `${at}: the keyboard is open, "${name}" stands where it stood when the finger came down`, did);
      check(away && got === choice, `${at}: and one press on "${name}" is one answer`, { away, got, did });
      check(now.focus && now.draft === DRAFT, `${at}: he goes on writing, with what he had written`, now);
      if (!away) { await wait(800); await deny.click(); await gone(); }
    }
    // Without a pointer: by keyboard, and the click a screen reader makes.
    for (const [name, go] of [['Enter', async () => { await allow.focus(); await page.keyboard.press('Enter'); }], ['the space bar', async () => { await allow.focus(); await page.keyboard.press('Space'); }], ['a screen reader’s click', () => allow.evaluate((b) => b.click())]]) {
      if (touch && name !== 'a screen reader’s click') continue;
      const from = await asks('#command', false); await go(); const away = await gone();
      check(away && await answers(from) === 'once', `${at}: ${name} answers, once`, { away, got: await answers(from) });
      if (!away) { await deny.click(); await gone(); }
    }
    // A finger that comes down on an answer and scrolls.
    if (touch && cdp) {
      const from = await asks('#long'), top = () => card.evaluate((e) => { let p = e.parentElement; while (p && !/(auto|scroll)/.test(getComputedStyle(p).overflowY)) p = p.parentElement; return p.scrollTop; });
      const was = await top(), b = await deny.boundingBox(), x = b.x + b.width / 2, y = b.y + b.height / 2, up = was < 200 ? -1 : 1;
      await cdp.send('Input.dispatchTouchEvent', { type: 'touchStart', touchPoints: [{ x, y }] });
      for (let i = 1; i <= 12; i += 1) { await cdp.send('Input.dispatchTouchEvent', { type: 'touchMove', touchPoints: [{ x, y: y + up * i * 12 }] }); await wait(16); }
      await cdp.send('Input.dispatchTouchEvent', { type: 'touchEnd', touchPoints: [] }); await wait(500);
      const now = await top();
      check(Math.abs(now - was) > 60 && await card.count() === 1 && await answers(from) === '', 'a finger: scrolling that begins on an answer scrolls, and answers nothing', { was, now, got: await answers(from) });
      check((await his()).focus, 'a finger: and he can go on writing', await his());
    } else if (touch) console.log(`NOTE ${ENGINE}: a finger that scrolls can't be imitated here`);
  } catch (e) { check(false, `${at}: ${String(e.message).split('\n')[0]}`); } finally { await ctx?.close().catch(() => {}); child.kill(); }
}
(async () => {
  const browser = await pw[ENGINE].launch(CHROME && process.env.QA_CHROME_PATH ? { executablePath: process.env.QA_CHROME_PATH } : {});
  try { await Promise.all([one(browser, true), one(browser, false)]); } finally { await browser.close(); }
  console.log(failed ? `${failed} check(s) failed` : 'v2-allow-keyboard: all checks passed');
  process.exit(failed ? 1 : 0);
})();
