#!/usr/bin/env node
'use strict';
// Every press on "Allow once" on Novie's card says something, also when it allows nothing: not read yet, the button moved, his passkey is being asked for, it didn't come, this browser
// has none, she is locked. And none of these reaches the made-up door as an answer. (That a press of a human length counts: v2-allow-press.cjs.) A real browser, made-up data only.
//   npm run build && QA_SHOTS=<dir> node qa/v2-allow-says.cjs
const fs = require('node:fs');
const path = require('node:path');
const { spawn } = require('node:child_process');
const { takePort } = require('./ports.cjs');
const { pressed } = require('./steady.cjs');
const DIST = path.resolve(process.env.QA_DIST || path.join(__dirname, '..', 'dist'));
const OUT = path.resolve(process.env.QA_SHOTS || path.join(__dirname, '..', 'qa-out', 'v2-allow-says'));
const pw = require(process.env.PLAYWRIGHT_MODULE || 'playwright');
let failed = 0;
const check = (ok, label, seen) => { if (!ok) failed += 1; console.log(`${ok ? 'PASS' : 'FAIL'} ${label}${ok || seen === undefined ? '' : `: ${JSON.stringify(seen)}`}`); };
const wait = (ms) => new Promise((r) => setTimeout(r, ms));
const VIEWS = [
  { at: '393 touch', w: 393, h: 852, touch: true, locale: 'en-GB' },
  { at: '1280 mouse', w: 1280, h: 800, locale: 'en-GB' },
  { at: '320 touch, German', w: 320, h: 568, touch: true, locale: 'de-DE' },
];
const WORDS = {
  'en-GB': { unread: 'Read it to the end first', moved: 'That press didn’t count', waits: 'Waiting for your passkey…', no: 'Nothing was allowed.', elsewhere: 'allow it on a device that has one', cannot: 'Passkeys don’t work in this browser', failed: 'This device couldn’t use your passkey', locked: 'To allow this, unlock Novie first' },
  'de-DE': { unread: 'Lies ihn erst bis zum Ende', moved: 'Dieser Druck zählte nicht', waits: 'Wartet auf deinen Passkey…', no: 'Nichts wurde erlaubt.', elsewhere: 'erlaube es auf einem Gerät, das einen hat', cannot: '', failed: 'Dieses Gerät konnte deinen Passkey nicht verwenden', locked: 'entsperre zuerst Novie' },
};

async function one(browser, view) {
  const port = takePort(), base = `http://localhost:${port}`, say = WORDS[view.locale], at = view.at, touch = !!view.touch;
  const child = spawn(process.execPath, [path.join(__dirname, 'v2-stub-server.cjs'), String(port)], { env: { ...process.env, QA_DIST: DIST, QA_NOVIE_TAB: '1' }, stdio: 'ignore' });
  const door = async (set) => (await fetch(`${base}/api/qa-novie-tab`, { method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify(set ? { set } : {}) })).json();
  let ctx, page;
  const shot = async (name) => { fs.mkdirSync(OUT, { recursive: true }); await page.screenshot({ path: path.join(OUT, `${view.w}-${name}.png`) }); };
  try {
    for (let i = 0; i < 150; i += 1) { try { if ((await fetch(`${base}/api/ready`)).status < 500) break; } catch { /* not yet */ } await wait(100); }
    ctx = await browser.newContext({ viewport: { width: view.w, height: view.h }, isMobile: touch, hasTouch: touch, colorScheme: 'dark', locale: view.locale, deviceScaleFactor: 2 });
    if (!(await ctx.request.post(`${base}/api/auth/login/password`, { data: { username: 'qa-v2', password: 'qa-v2-password' } })).ok()) throw new Error('login failed');
    await ctx.request.put(`${base}/api/account/preferences`, { data: { locale: view.locale } });
    // What the browser's passkey window does: `qaKey` = open (it waits), no (closed), broken; else the real one. What it was asked is kept.
    await ctx.addInitScript(() => {
      const real = navigator.credentials.get.bind(navigator.credentials); window.qaAsked = [];
      navigator.credentials.get = (o) => {
        window.qaAsked.push(o?.publicKey?.hints ?? []);
        const how = sessionStorage.getItem('qaKey');
        // The window stands open until he is let on.
        if (how === 'open') return new Promise((go) => { window.qaGo = go; }).then(() => real(o));
        return how ? Promise.reject(new DOMException('made up', how === 'no' ? 'NotAllowedError' : 'NotSupportedError')) : real(o);
      };
    });
    page = await ctx.newPage(); page.on('pageerror', (e) => check(false, `${at}: page error ${e.message}`));
    const cdp = await ctx.newCDPSession(page), { key } = await door();
    await cdp.send('WebAuthn.enable');
    const { authenticatorId } = await cdp.send('WebAuthn.addVirtualAuthenticator', { options: { protocol: 'ctap2', transport: 'internal', hasResidentKey: true, hasUserVerification: true, isUserVerified: true, automaticPresenceSimulation: true } });
    await cdp.send('WebAuthn.addCredential', { authenticatorId, credential: { credentialId: Buffer.from(key.id, 'base64url').toString('base64'), isResidentCredential: false, rpId: 'localhost', privateKey: key.privateKey, signCount: 0 } });
    const passkey = (how) => page.evaluate((h) => { if (h) sessionStorage.setItem('qaKey', h); else sessionStorage.removeItem('qaKey'); }, how);
    const unlocked = async () => {
      await page.locator('[data-novie-tab="open"], [data-novie-unlock]').first().waitFor({ timeout: 15000 });
      if (await page.locator('[data-novie-unlock]').count()) await page.locator('[data-novie-unlock]').click({ timeout: 3000 }).catch(() => {});
      await page.locator('[data-novie-tab="open"]').waitFor({ timeout: 10000 });
    };
    await page.goto(`${base}/#/agents`); await unlocked();
    const card = page.locator('[data-novie-ask]'), allow = page.locator('[data-novie-allow]'), deny = page.locator('[data-novie-deny]'), why = card.locator('[role="alert"].nt-why'), waits = page.locator('[data-novie-ask-waits]');
    const press = (button) => pressed(button, { touch, cdp });
    const answers = async () => (await door()).heard.filter((x) => x.do === 'approval' && x.step === 'answer').map((x) => `${x.choice} ${x.request}`);
    const on = async () => { await page.waitForFunction(() => { const b = document.querySelector('[data-novie-allow]'); return b && !b.disabled; }, null, { timeout: 8000 }); };
    /** Where it doesn't fit, by the line that leads there. */
    const read = async () => { const way = page.locator('[data-novie-more]'); for (let i = 0; i < 6 && await allow.isDisabled(); i += 1) { if (await way.count()) await way.click(); await wait(400); } await on(); };
    const asks = async (word) => {
      await page.locator('[data-novie-stop]').waitFor({ state: 'detached', timeout: 15000 });
      await page.locator('[data-novie-box]').fill(word); await page.locator('[data-novie-send]').click(); await card.waitFor({ timeout: 15000 }); await wait(700);
      return { id: await card.getAttribute('data-novie-ask'), was: await answers() };
    };
    const gone = () => card.waitFor({ state: 'detached', timeout: 6000 }).then(() => true, () => false);
    const text = async (l) => (await l.textContent()).trim();
    const allowed = async (id, was, label) => { const away = await gone(), got = (await answers()).slice(was.length); check(away && got.join() === `once ${id}`, `${at}: ${label}`, { away, got }); };
    const none = async (was) => (await answers()).length === was.length;

    // Not read yet. The button is off, so the press lands beside it.
    let { id, was } = await asks('#long'); await shot('long');
    check(await allow.isDisabled() && !(await text(why)), `${at}: a long command: off, and nothing said yet`);
    const b = await allow.boundingBox(), end = () => page.evaluate(() => Math.round(document.querySelector('[data-novie-end]').getBoundingClientRect().bottom));
    if (touch) await page.touchscreen.tap(b.x + b.width / 2, b.y + b.height / 2); else await page.mouse.click(b.x + b.width / 2, b.y + b.height / 2);
    await on().catch(() => {}); const low = await end();
    check(await allow.isEnabled() && low > 0 && low <= view.h && await none(was), `${at}: a press on it leads to the end, and allows nothing`, { low, answers: await answers() });
    await shot('led'); await press(allow); await allowed(id, was, 'read, then one press allows it, once');

    // The button moves under his finger.
    ({ id, was } = await asks('#command')); await on(); await wait(700);
    const start = await allow.boundingBox(); const [x, y] = [start.x + start.width / 2, start.y + start.height / 2];
    if (touch) await cdp.send('Input.dispatchTouchEvent', { type: 'touchStart', touchPoints: [{ x, y }] }); else { await page.mouse.move(x, y); await page.mouse.down(); }
    await allow.evaluate((el) => { const row = el.closest('.nt-acts'); row.style.position = 'relative'; row.style.top = '10px'; }); await wait(150);
    if (touch) await cdp.send('Input.dispatchTouchEvent', { type: 'touchEnd', touchPoints: [] }); else await page.mouse.up();
    await wait(300);
    check((await text(why)).includes(say.moved) && await none(was) && await card.count() === 1, `${at}: moved under the finger: nothing allowed, and it says so`, { why: await text(why), answers: await answers() });
    await shot('moved'); await allow.evaluate((el) => { const row = el.closest('.nt-acts'); row.style.position = ''; row.style.top = ''; });

    // The passkey window is open.
    await passkey('open'); await press(allow); await wait(500);
    check(await text(waits) === say.waits && !(await text(why)) && await none(was), `${at}: while his passkey is asked for, it says so`, { waits: await text(waits), why: await text(why) });
    await shot('waits'); await passkey(null); await page.evaluate(() => window.qaGo());
    await allowed(id, was, 'with the passkey it is allowed, once');

    // He closes the passkey window; then with his phone.
    ({ id, was } = await asks('#command')); await on(); await passkey('no'); await press(allow); await wait(400);
    const phone = page.locator('[data-novie-ask] [data-novie-phone]');
    check(await text(why) === say.no && (await card.innerText()).includes(say.elsewhere) && await none(was), `${at}: no passkey came: nothing allowed, and where he can allow it`, { why: await text(why), answers: await answers() });
    await shot('no-key');
    await allow.evaluate((el) => { const row = el.closest('.nt-acts'); row.style.position = 'relative'; row.style.top = '10px'; el.click(); row.style.position = ''; row.style.top = ''; }); await wait(200);
    check((await text(why)).includes(say.moved) && await none(was), `${at}: a press after that which doesn’t count says so, and not the older reason`, await text(why)); await passkey(null);
    if (await phone.count()) { await press(phone); await allowed(id, was, '"Use my phone" asks once more, and allows it, once'); check((await page.evaluate(() => window.qaAsked.at(-1))).join() === 'hybrid', `${at}: and the browser was asked to begin with the phone`); }
    else { console.log(`NOTE ${at}: this browser offers no phone`); await press(allow); await allowed(id, was, 'once more, and it is allowed'); }

    // Her door says that a tap is enough: read to its end as ever, then one tap, and no passkey window.
    await door({ byTap: true }); await page.reload(); await unlocked();
    ({ id, was } = await asks('#long')); const begins = async () => (await door()).heard.filter((h) => h.do === 'approval' && h.step === 'begin').length, begun = await begins();
    check(await allow.isDisabled(), `${at}: by a tap: still off until it was read`);
    await page.evaluate(() => { window.qaAsked.length = 0; }); await page.locator('[data-novie-more]').click(); await on(); await wait(700);
    // The press is guarded as ever: not in the moment it has moved, and nothing wider than this once is offered.
    await allow.evaluate((el) => { const row = el.closest('.nt-acts'); row.style.position = 'relative'; row.style.top = '10px'; el.click(); }); await wait(300);
    check(await none(was) && (await text(why)).includes(say.moved), `${at}: by a tap: a button that has just moved allows nothing, and says so`, { why: await text(why), answers: await answers() });
    check(await card.locator('button[data-armed]').count() === 2, `${at}: by a tap: "Allow once" and "Deny", nothing that lasts`, await card.innerText());
    await allow.evaluate((el) => { const row = el.closest('.nt-acts'); row.style.position = ''; row.style.top = ''; });
    await press(allow); await allowed(id, was, 'by a tap: read, then one tap allows it, once');
    check(await begins() === begun && await page.evaluate(() => window.qaAsked.length) === 0, `${at}: by a tap: no passkey was asked for`);
    // It says so, and wants the passkey for this one all the same: the same press goes on to it.
    await door({ needKey: true }); ({ id, was } = await asks('#command')); await on(); await press(allow);
    check(await gone() && (await answers()).slice(was.length).at(-1) === `once ${id}` && await begins() === begun + 1 && await page.evaluate(() => window.qaAsked.length) === 1, `${at}: by a tap, but her door wants the passkey: the same press asks for it, and it is allowed`, await answers());
    await door({ byTap: false, needKey: false }); await page.reload(); await unlocked();

    // A browser without passkeys, for whatever reason: he reads it before he presses.
    await page.evaluate(() => { window.PublicKeyCredential = undefined; });
    ({ id, was } = await asks('#command')); await read();
    check(await page.locator('[data-novie-ask-key="cannot"]').count() === 1 && (await card.innerText()).includes(say.cannot), `${at}: a browser without passkeys: it says so before he presses`);
    await shot('cannot'); await press(allow); await wait(500);
    check((await text(why)).includes(say.failed) && await none(was), `${at}: and pressing it says so once more`, { why: await text(why), answers: await answers() });

    // The unlock is over while she asks: "Deny" alone, and why.
    await passkey(null); await page.reload(); await unlocked(); await card.waitFor({ timeout: 10000 }); await read(); await door({ forget: true }); await press(allow);
    await page.locator('[data-novie-tab="locked"]').waitFor({ timeout: 8000 }); await card.waitFor({ timeout: 8000 }); await wait(700);
    check(await allow.count() === 0 && await deny.isEnabled() && (await card.innerText()).includes(say.locked), `${at}: locked: "Deny" alone, and what allowing takes`, await card.innerText());
    await shot('locked'); const side = await page.evaluate(() => document.documentElement.scrollWidth - innerWidth); check(side <= 0, `${at}: nothing sideways`, side);
    await press(deny); check(await gone() && (await answers()).slice(was.length).join() === `deny ${id}`, `${at}: and "Deny" works there`, await answers());
  } catch (e) { check(false, `${at}: ${String(e.message).split('\n')[0]}`); if (page) await shot('broken').catch(() => {}); } finally { await ctx?.close().catch(() => {}); child.kill(); }
}

(async () => {
  const browser = await pw.chromium.launch(process.env.QA_CHROME_PATH ? { executablePath: process.env.QA_CHROME_PATH } : {});
  try { await Promise.all(VIEWS.map((v) => one(browser, v))); } finally { await browser.close(); }
  console.log(failed ? `${failed} check(s) failed` : 'v2-allow-says: all checks passed');
  process.exit(failed ? 1 : 0);
})();
