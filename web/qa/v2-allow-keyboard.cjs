#!/usr/bin/env node
'use strict';
// He is writing to Novie, the keyboard is open, and she asks. A press on a button of her card must leave the focus in his box, or the keyboard goes (use-armed.ts). What he was writing stays; the
// keyboard's own way, a screen reader's click and a finger that scrolls from the button on work as before. The phone's keyboard is imitated: the visible part is smaller while his box has the focus,
// and 250 ms after it has lost it the page is told, through its own public/viewport.js. (Told in the same moment, the page moved under the finger and presses were lost that no phone would lose.)
// What a real keyboard does, and when, only a real phone shows. Chromium, or QA_ENGINE=webkit. The made-up door only.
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

/** For who hears the page: the empty line for a press is there and out of sight, it makes nothing scroll, and once all was seen the page says that he can allow. */
const HEARD = (card) => { const line = card.querySelector('[role="alert"]'), r = line.getBoundingClientRect(), root = document.documentElement; return { display: getComputedStyle(line).display, empty: !line.textContent, size: [Math.round(r.width), Math.round(r.height)], over: [root.scrollWidth - root.clientWidth, root.scrollHeight - root.clientHeight], says: card.querySelector('[data-can-allow]')?.textContent ?? null }; };
const hears = (h, says) => h.display !== 'none' && h.empty && h.size[0] <= 1 && h.size[1] <= 1 && h.over[0] <= 0 && h.over[1] <= 0 && (says ? /can allow it now/.test(h.says) : h.says === '');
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
      // The keyboard: there while the box has the focus, and gone a quarter of a second after.
      const real = window.visualViewport; let left = 0, going = 0;
      const seen = new Proxy(real, { get: (v, k) => (k === 'height' && left ? left : typeof v[k] === 'function' ? v[k].bind(v) : v[k]) });
      Object.defineProperty(window, 'visualViewport', { configurable: true, get: () => seen });
      const keys = (px) => { left = px; real.dispatchEvent(new Event('resize')); };
      document.addEventListener('focusin', (e) => { if (e.target.matches('[data-novie-box]')) { clearTimeout(going); keys(520); } }); document.addEventListener('focusout', (e) => { if (e.target.matches('[data-novie-box]')) going = setTimeout(() => keys(0), 250); });
      // Where the button stood when the finger came down, and when the click came.
      window.qaPress = []; for (const type of ['pointerdown', 'click']) document.addEventListener(type, (e) => { const b = e.target.closest?.('button'); window.qaPress.push([type, b && Math.round(b.getBoundingClientRect().y), document.activeElement?.matches('[data-novie-box]') ?? false]); }, true);
      // The passkey window stands open for as long as the test says.
      window.qaWait = null; const ask = navigator.credentials.get; navigator.credentials.get = async (o) => { if (window.qaWait) await window.qaWait; return ask(o); };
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
      await box.fill(word); await page.evaluate(() => { window.qaPress.length = 0; }); await page.locator('[data-novie-send]').click();
      // Was it lost, and where did the press go?
      await card.waitFor({ timeout: 15000 }).catch(async () => { throw new Error(`"${word}" was sent and no card came: ${JSON.stringify(await page.evaluate(() => ({ press: window.qaPress, box: document.querySelector('[data-novie-box]')?.value, his: [...document.querySelectorAll('[data-novie-him]')].map((e) => e.textContent).slice(-2), send: document.querySelector('[data-novie-send]')?.getBoundingClientRect().toJSON(), at: document.querySelector('[data-novie-tab]')?.dataset.novieTab })))}`); });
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

    // Send: with a finger the keyboard stays, and what he wrote has gone off, once.
    {
      await box.fill('Hello Novie'); await box.focus(); await wait(300); const send = page.locator('[data-novie-send]'), sent = async () => (await door()).heard.filter((x) => x.do === 'send').length, was = await sent(), did = await press(send); await wait(400);
      const now = await his(), many = (await sent()) - was;
      check(many === 1 && now.draft === '' && (now.focus || !touch), `${at}: Send sends once${touch ? ', and the keyboard stays' : ''}`, { many, now, did });
    }
    for (const [name, button, choice] of [['Allow once', allow, 'once'], ['Deny', deny, 'deny']]) {
      const from = await asks('#command'), did = await press(button), away = await gone(), got = await answers(from), now = await his(), [down, click] = [did.find((d) => d[0] === 'pointerdown'), did.find((d) => d[0] === 'click')];
      check(!!down && !!click && down[1] !== null && down[1] === click[1], `${at}: the keyboard is open, "${name}" stands where it stood when the finger came down`, did);
      check(away && got === choice, `${at}: and one press on "${name}" is one answer`, { away, got, did });
      check(now.focus && now.draft === DRAFT, `${at}: he goes on writing, with what he had written`, now);
      if (!away) { await wait(800); await deny.click(); await gone(); }
    }
    // The way to a working "Allow" while he writes: by the line that leads on, again and again, and then Allow.
    {
      const from = await asks('#long'), more = page.locator('[data-novie-more]'), lost = []; let times = 0, h = await card.evaluate(HEARD);
      check(hears(h, false), `${at}: her card, for who hears it: the empty line is there, out of sight, and nothing is said yet`, h);
      for (; times < 8 && await allow.isDisabled(); times += 1) {
        if (!(await more.count())) { await wait(300); continue; }
        const did = await press(more), [down, click] = [did.find((d) => d[0] === 'pointerdown'), did.find((d) => d[0] === 'click')]; await wait(450);
        if (!down || !click || down[1] === null || down[1] !== click[1] || !(await his()).focus) lost.push({ did, his: await his() });
      }
      check(times > 0 && !lost.length, `${at}: each press on the line that leads on lands there, and the keyboard stays`, { times, lost });
      check(await allow.isEnabled(), `${at}: and it leads to where he can allow, while he writes`, { times }); h = await card.evaluate(HEARD);
      check(hears(h, true), `${at}: and that he can allow now is said`, h);
      if (await allow.isEnabled()) { await wait(800); await press(allow); }
      const away = await gone(); check(away && await answers(from) === 'once' && (await his()).focus && (await his()).draft === DRAFT, `${at}: then one press allows it, once, and he goes on writing`, { away, got: await answers(from), his: await his() });
      if (!away) { await wait(800); await deny.click(); await gone(); }
    }
    // An answer is on its way: "Deny" is off, and a press on it takes nothing away from him.
    {
      const from = await asks('#command'); await page.evaluate(() => { window.qaWait = new Promise((go) => { window.qaGo = go; }); }); await press(allow); await wait(300);
      const off = await deny.isDisabled(); await box.focus(); await wait(300); await press(deny); const now = await his();
      check(off && now.focus && now.draft === DRAFT && await answers(from) === '', `${at}: a press on "Deny" while it is off leaves him writing`, { off, now });
      await page.evaluate(() => { window.qaGo(); window.qaWait = null; }); const away = await gone();
      check(away && await answers(from) === 'once', `${at}: and what was on its way arrives, once`, { away, got: await answers(from) });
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
/** A card in a chat with a text that is cut short: "Show all", then the line that leads on, then "Approve", while he writes in the chat's own box. */
async function chat(browser, touch) {
  const at = `${touch ? 'a finger' : 'the mouse'}, a card in a chat`, port = takePort(), base = `http://localhost:${port}`;
  const child = spawn(process.execPath, [path.join(__dirname, 'v2-stub-server.cjs'), String(port)], { env: { ...process.env, QA_DIST: DIST }, stdio: 'ignore' });
  let ctx;
  try {
    for (let i = 0; i < 150; i += 1) { try { if ((await fetch(`${base}/api/ready`)).status < 500) break; } catch { /* not yet */ } await wait(100); }
    ctx = await browser.newContext({ viewport: { width: 393, height: 852 }, isMobile: touch, hasTouch: touch, colorScheme: 'dark', locale: 'en-GB', reducedMotion: 'no-preference' });
    if (!(await ctx.request.post(`${base}/api/auth/login/password`, { data: { username: 'qa-v2', password: 'qa-v2-password' } })).ok()) throw new Error('login failed');
    const page = await ctx.newPage(), cdp = CHROME ? await ctx.newCDPSession(page) : null, answers = []; let pending = [{ id: 'qa-k', kind: 'write', card: { id: 'qa-k', name: 'write_file', targetKind: 'drive', target: 'Notes/long.md', args: JSON.stringify({ path: 'Notes/long.md', content: Array.from({ length: 120 }, (_, i) => `Line ${i + 1} of a long note`).join('\n') }) } }];
    page.on('pageerror', (e) => check(false, `${at}: page error ${e.message}`));
    await page.route(/\/api\/tool-approvals(\?|\/|$)/, (r) => { if (r.request().method() === 'POST') { answers.push(r.request().postDataJSON().decision); pending = []; return r.fulfill({ json: { ok: true } }); } return r.fulfill({ json: { pending } }); });
    await page.route(/\/api\/chats\/qa-c1\/history/, (r) => r.fulfill({ json: r.request().method() === 'GET' ? { history: [{ role: 'user', content: 'Save this for me, please.' }], revision: 'qa-r1' } : { ok: true, revision: 'qa-r1' } }));
    await page.addInitScript(() => { window.qaPress = []; for (const type of ['pointerdown', 'click']) document.addEventListener(type, (e) => { const b = e.target.closest?.('button'); window.qaPress.push([type, b && b.textContent.trim().slice(0, 30)]); }, true); });
    await page.goto(`${base}/ui-v2.html#/chat/qa-c1`);
    const card = page.locator('[data-approval="open"]').first(), box = page.locator('.composer textarea').first(), allow = card.locator('button', { hasText: /^(Approve|Allow once)$/ }), all = card.locator('[data-approval-show-all]'), more = card.locator('[data-question-more]');
    await all.waitFor({ timeout: 15000 }); await box.fill(DRAFT); await box.focus(); await all.evaluate((e) => e.scrollIntoView({ block: 'center' })); await wait(500);
    const his = () => box.evaluate((b) => ({ focus: document.activeElement === b, draft: b.value }));
    const press = async (button) => {
      await page.evaluate(() => { window.qaPress.length = 0; }); const b = await button.boundingBox(), x = b.x + b.width / 2, y = b.y + b.height / 2;
      if (!touch) { await page.mouse.move(x, y); await page.mouse.down(); await wait(120); await page.mouse.up(); }
      else if (cdp) { await cdp.send('Input.dispatchTouchEvent', { type: 'touchStart', touchPoints: [{ x, y }] }); await wait(120); await cdp.send('Input.dispatchTouchEvent', { type: 'touchEnd', touchPoints: [] }); }
      else await page.touchscreen.tap(x, y);
      await wait(500); return page.evaluate(() => window.qaPress.slice());
    };
    let did = await press(all), now = await his();
    check(!(await all.count()) && now.focus && now.draft === DRAFT, `${at}: "Show all" shows all, and he goes on writing`, { did, now });
    const lost = []; let times = 0;
    for (; times < 8 && await allow.isDisabled(); times += 1) { if (!(await more.count())) { await wait(300); continue; } await more.evaluate((e) => e.scrollIntoView({ block: 'nearest' })); await wait(200); did = await press(more); now = await his(); if (!now.focus) lost.push({ did, now }); }
    check(!lost.length && await allow.isEnabled(), `${at}: the line that leads on brings him to where he can allow, and he goes on writing`, { times, lost });
    const h = await card.evaluate(HEARD); check(hears(h, true), `${at}: for who hears it: the empty line is there, out of sight, and it says that he can allow now`, h);
    if (await allow.isEnabled()) { await allow.scrollIntoViewIfNeeded(); await wait(800); did = await press(allow); now = await his(); }
    check(answers.join() === 'approve' && now.focus && now.draft === DRAFT, `${at}: and one press is one answer`, { answers, did, now });
  } catch (e) { check(false, `${at}: ${String(e.message).split('\n')[0]}`); } finally { await ctx?.close().catch(() => {}); child.kill(); }
}
(async () => {
  const browser = await pw[ENGINE].launch(CHROME && process.env.QA_CHROME_PATH ? { executablePath: process.env.QA_CHROME_PATH } : {});
  try { await Promise.all([one(browser, true), one(browser, false), chat(browser, true), chat(browser, false)]); } finally { await browser.close(); }
  console.log(failed ? `${failed} check(s) failed` : 'v2-allow-keyboard: all checks passed');
  process.exit(failed ? 1 : 0);
})();
