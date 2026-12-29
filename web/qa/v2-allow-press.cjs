#!/usr/bin/env node
'use strict';
// "Allow" pressed the way a person does it: the finger stays down for a moment. The guard behind it (src/v2/lib/answer-guard.ts) throws away a press on a button that moved, and a
// pressed button used to shrink: so every press of a human length was thrown away, and "Deny" worked. The other scripts press for no time at all, or ask for less motion, and saw nothing.
// Novie's card (does "once" arrive at the made-up door, exactly once, for that question?) and an ordinary card in a chat; mouse and touch; and what must stay as it is: a button that
// really moves under the finger allows nothing. Escape and a reload answer nothing. A real browser, made-up data only.
//   npm run build && node qa/v2-allow-press.cjs
const path = require('node:path');
const { spawn } = require('node:child_process');
const { takePort } = require('./ports.cjs');
const DIST = path.resolve(process.env.QA_DIST || path.join(__dirname, '..', 'dist'));
const pw = require(process.env.PLAYWRIGHT_MODULE || 'playwright');
let failed = 0;
const check = (ok, label, seen) => { if (!ok) failed += 1; console.log(`${ok ? 'PASS' : 'FAIL'} ${label}${ok || seen === undefined ? '' : `: ${JSON.stringify(seen)}`}`); };
const wait = (ms) => new Promise((r) => setTimeout(r, ms));
const HELD = [80, 150, 300, 600];
const VIEWS = [
  { at: '393 touch', w: 393, h: 852, touch: true },
  { at: '1280 mouse', w: 1280, h: 800 },
  { at: '1280 touch', w: 1280, h: 800, touch: true },
  { at: '393 mouse', w: 393, h: 852 },
  { at: '393 touch, the system asks for less motion', w: 393, h: 852, touch: true, held: [150], reduced: true },
  { at: '393 touch, the app is set to less motion', w: 393, h: 852, touch: true, held: [150], app: 'reduce' },
];

/** Down, held, up, in the middle of the button. `during`: what happens to the page while the finger is down. Says whether the browser made a click of it, and how far the button changed. */
async function press({ page, cdp, touch }, button, ms, during) {
  const b = await button.boundingBox(), x = b.x + b.width / 2, y = b.y + b.height / 2;
  await button.evaluate((el) => {
    const was = el.getBoundingClientRect(), p = window.qaPress = { clicks: 0, off: 0 };
    const look = () => { if (el.isConnected) { const r = el.getBoundingClientRect(); p.off = Math.max(p.off, ...['x', 'y', 'width', 'height'].map((k) => Math.abs(r[k] - was[k]))); } };
    const frames = () => { if (window.qaPress === p && !p.clicks) { look(); requestAnimationFrame(frames); } };
    frames(); document.addEventListener('click', (e) => { if (window.qaPress === p && el.contains(e.target)) { look(); p.clicks += 1; } }, { capture: true });
  });
  if (touch) await cdp.send('Input.dispatchTouchEvent', { type: 'touchStart', touchPoints: [{ x, y }] });
  else { await page.mouse.move(x, y); await page.mouse.down(); }
  if (during) await during();
  await wait(ms);
  if (touch) await cdp.send('Input.dispatchTouchEvent', { type: 'touchEnd', touchPoints: [] }); else await page.mouse.up();
  await wait(120);
  return page.evaluate(() => { const p = window.qaPress; window.qaPress = null; return { clicks: p.clicks, off: Math.round(p.off * 10) / 10 }; });
}

async function open(browser, base, view) {
  const ctx = await browser.newContext({ viewport: { width: view.w, height: view.h }, isMobile: !!view.touch && view.w < 500, hasTouch: !!view.touch, colorScheme: 'dark', locale: 'en-GB', reducedMotion: view.reduced ? 'reduce' : 'no-preference' });
  if (!(await ctx.request.post(`${base}/api/auth/login/password`, { data: { username: 'qa-v2', password: 'qa-v2-password' } })).ok()) throw new Error('login failed');
  const page = await ctx.newPage(), cdp = await ctx.newCDPSession(page);
  page.on('pageerror', (e) => check(false, `${view.at}: page error ${e.message}`));
  return { ctx, page, cdp, touch: !!view.touch };
}
const setApp = (page, view) => page.evaluate((m) => { if (m) document.documentElement.dataset.motion = m; }, view.app);
/** The button is on and has stood still for longer than the guard asks. */
const ready = async (button) => { await button.waitFor({ timeout: 15000 }); await button.scrollIntoViewIfNeeded(); await button.page().waitForFunction((b) => !b.disabled, await button.elementHandle(), { timeout: 8000 }); await wait(800); };
/** Pushes the buttons 12 px down while the finger is on them: it still lies on the button when it goes up. */
const push = (button) => button.evaluate((b) => { b.parentElement.style.position = 'relative'; b.parentElement.style.top = '12px'; });
const pushBack = (button) => button.evaluate((b) => { b.parentElement.style.position = ''; b.parentElement.style.top = ''; });
/** Chromium makes no click of a finger that stays longer than half a second (it is a long press there). Then there is nothing for the page to hear. */
const longPress = (view, ms, did) => !!view.touch && ms > 500 && did.clicks === 0;

async function novie(browser, base, view) {
  const door = async () => (await fetch(`${base}/api/qa-novie-tab`, { method: 'POST', headers: { 'content-type': 'application/json' }, body: '{}' })).json();
  const h = await open(browser, base, view), { page, cdp } = h, at = `${view.at}, her card`;
  try {
    const { key } = await door();
    await cdp.send('WebAuthn.enable');
    const { authenticatorId } = await cdp.send('WebAuthn.addVirtualAuthenticator', { options: { protocol: 'ctap2', transport: 'internal', hasResidentKey: true, hasUserVerification: true, isUserVerified: true, automaticPresenceSimulation: true } });
    await cdp.send('WebAuthn.addCredential', { authenticatorId, credential: { credentialId: Buffer.from(key.id, 'base64url').toString('base64'), isResidentCredential: false, rpId: 'localhost', privateKey: key.privateKey, signCount: 0 } });
    const unlocked = async () => {
      await page.locator('[data-novie-tab="open"], [data-novie-unlock]').first().waitFor({ timeout: 15000 });
      if (await page.locator('[data-novie-unlock]').count()) await page.locator('[data-novie-unlock]').click({ timeout: 3000 }).catch(() => {});
      await page.locator('[data-novie-tab="open"]').waitFor({ timeout: 10000 }); await setApp(page, view);
    };
    await page.goto(`${base}/#/agents`); await unlocked();
    const card = page.locator('[data-novie-ask]'), allow = page.locator('[data-novie-allow]'), deny = page.locator('[data-novie-deny]');
    const heard = async (from) => (await door()).heard.slice(from).filter((x) => x.do === 'approval').map((x) => `${x.step} ${x.choice} ${x.request}`);
    const asks = async () => {
      await page.locator('[data-novie-stop]').waitFor({ state: 'detached', timeout: 15000 });
      await page.locator('[data-novie-box]').fill('#command'); await page.locator('[data-novie-send]').click(); await ready(allow);
      return { request: await card.getAttribute('data-novie-ask'), from: (await door()).heard.length };
    };
    const gone = () => card.waitFor({ state: 'detached', timeout: 5000 }).then(() => true, () => false);
    for (const ms of view.held ?? HELD) {
      const { request, from } = await asks(), did = await press(h, allow, ms);
      if (longPress(view, ms, did)) { console.log(`NOTE ${at}, ${ms} ms: this browser makes no click of it`); await ready(deny); await press(h, deny, 60); await gone(); continue; }
      const answered = await gone(), got = await heard(from);
      check(answered && did.clicks === 1 && got.join() === `begin once ${request},answer once ${request}`, `${at}, held ${ms} ms: "once" arrives at the door, once, for this question`, { answered, ...did, got });
      check(did.off <= 1.5, `${at}, held ${ms} ms: the button keeps its size and place`, did.off);
      if (!answered) { await wait(700); await press(h, deny, 80); const away = await gone(), no = await heard(from); check(away && no.join() === `answer deny ${request}`, `${at}: "Deny" held 80 ms works, and is the only "deny" the door heard`, no); }
    }
    if (!view.held) {
      const { request, from } = await asks(), did = await press(h, allow, 200, () => push(allow));
      check(did.clicks === 1 && did.off > 1.5 && (await heard(from)).length === 0 && await card.count() === 1, `${at}: a button that really moves under the finger allows nothing`, { ...did, got: await heard(from) });
      await page.keyboard.press('Escape'); await page.keyboard.press('Escape'); await page.reload(); await unlocked(); await ready(allow);
      check((await heard(from)).length === 0 && await card.getAttribute('data-novie-ask') === request, `${at}: Escape and a reload answer nothing, and the question is still there`, await heard(from));
      await allow.focus(); await page.keyboard.press('Enter');
      const answered = await gone(), got = await heard(from);
      check(answered && got.join() === `begin once ${request},answer once ${request}`, `${at}: Enter on it, too`, { answered, got });
    }
  } catch (e) { check(false, `${at}: ${String(e.message).split('\n')[0]}`); } finally { await h.ctx.close(); }
}

async function chat(browser, base, view) {
  const h = await open(browser, base, view), { page } = h, at = `${view.at}, a card in a chat`;
  let pending = []; const answers = [];
  try {
    await page.route(/\/api\/tool-approvals(\?|\/|$)/, async (route) => {
      if (route.request().method() === 'POST') { answers.push(route.request().postDataJSON()); pending = []; await route.fulfill({ json: { ok: true } }); return; }
      await route.fulfill({ json: { pending } });
    });
    await page.route(/\/api\/chats\/qa-c1\/history/, (route) => (route.request().method() === 'GET' ? route.fulfill({ json: { history: [{ role: 'user', content: 'Save this for me, please.' }], revision: 'qa-r1' } }) : route.fulfill({ json: { ok: true, revision: 'qa-r1' } })));
    const card = page.locator('[data-approval="open"]'), button = (name) => card.locator('button', { hasText: name }).first(), ONCE = /^(Approve|Allow once)$/;
    const asks = async (id) => {
      pending = [{ id, kind: 'write', card: { id, name: 'write_file', targetKind: 'drive', target: 'Trips/walk.md', args: JSON.stringify({ path: 'Trips/walk.md', content: 'Bring water.' }) } }]; answers.length = 0;
      await page.goto('about:blank'); await page.goto(`${base}/ui-v2.html#/chat/qa-c1`); await card.first().waitFor({ timeout: 15000 }); await setApp(page, view); await ready(button(ONCE));
    };
    for (const [name, words, decision] of [['Approve', ONCE, 'approve'], ['Allow for this chat', /^Allow for this chat$/, 'approve_all']]) {
      for (const ms of view.held ?? HELD) {
        await asks(`qa-press-${decision}-${ms}`); await wait(500); // the lasting one waits twice as long
        const did = await press(h, button(words), ms);
        if (longPress(view, ms, did)) { console.log(`NOTE ${at}, "${name}", ${ms} ms: this browser makes no click of it`); continue; }
        await wait(300);
        check(answers.length === 1 && answers[0].decision === decision && did.off <= 1.5, `${at}, "${name}" held ${ms} ms: one answer, and it keeps its size and place`, { ...did, answers });
      }
    }
    if (!view.held) {
      await asks('qa-press-moved'); const did = await press(h, button(ONCE), 200, () => push(button(ONCE)));
      check(did.clicks === 1 && did.off > 1.5 && answers.length === 0, `${at}: a button that really moves under the finger allows nothing`, { ...did, answers });
    }
  } catch (e) { check(false, `${at}: ${String(e.message).split('\n')[0]}`); } finally { await h.ctx.close(); }
}

(async () => {
  const browser = await pw.chromium.launch(process.env.QA_CHROME_PATH ? { executablePath: process.env.QA_CHROME_PATH } : {});
  try {
    await Promise.all(VIEWS.map(async (view) => {
      const port = takePort(), base = `http://localhost:${port}`;
      const child = spawn(process.execPath, [path.join(__dirname, 'v2-stub-server.cjs'), String(port)], { env: { ...process.env, QA_DIST: DIST, QA_NOVIE_TAB: '1' }, stdio: 'ignore' });
      try {
        for (let i = 0; i < 150; i += 1) { try { if ((await fetch(`${base}/api/ready`)).status < 500) break; } catch { /* not yet */ } await wait(100); }
        await novie(browser, base, view); await chat(browser, base, view);
      } finally { child.kill(); }
    }));
  } catch (e) { check(false, String(e.message)); } finally { await browser.close(); }
  console.log(failed ? `${failed} check(s) failed` : 'v2-allow-press: all checks passed');
  process.exit(failed ? 1 : 0);
})();
