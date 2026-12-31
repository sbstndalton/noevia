#!/usr/bin/env node
'use strict';
// Where the focus is after a question or a window that code opened was closed: where he was, also when that is inside another window (Settings, the phone's menu), and never nowhere, or Tab
// starts at the top of everything (Dec 29, 2026: 18 of 20 were lost). And it moves nothing: while Novie waits for his answer her card stays where it is, to the pixel, and the next press counts.
// The built app, the real keyboard, the synthetic stub and the made-up door.
//   npm run build && node qa/v2-focus-comes-back.cjs
const path = require('node:path');
const { spawn } = require('node:child_process');
const { takePort } = require('./ports.cjs');
const DIST = path.resolve(process.env.QA_DIST || path.join(__dirname, '..', 'dist'));
const { chromium } = require(process.env.PLAYWRIGHT_MODULE || 'playwright');
let failed = 0; const check = (ok, m, seen = '') => { if (!ok) failed += 1; console.log(`${ok ? 'PASS' : 'FAIL'}: ${m}${ok || !seen ? '' : ` (${seen})`}`); };
const wait = (ms) => new Promise((r) => { setTimeout(r, ms); }), QUESTION = '[role="alertdialog"]:not([data-state="closed"])', now = Date.now();
const CHATS = [{ id: 'c1', title: 'Before the train', preview: '', updatedAt: now - 9e6, createdAt: 1 }, { id: 'c2', title: 'Soup for six', preview: '', updatedAt: now - 60000, createdAt: 1 }];
/** Every question of these groups of Settings, by the button that asks it. */
const SETTINGS = { devices: ['Revoke Diary on my phone'], members: ['Remove QA Member', 'Switch QA Sam off'], memory: ['Forget everything…', 'Forget: QA lives in Oslo'], 'service-tokens': ['Revoke app access key qa-n8n'], 'web-address': ['Remove https://old.qa.invalid'] };
const where = (p) => p.evaluate(() => { const a = document.activeElement; return !a || a === document.body ? 'nowhere' : `${(a.getAttribute('aria-label') || a.textContent || a.tagName).trim().replace(/\s+/g, ' ').slice(0, 50)}${a.closest('[inert],[hidden],[aria-hidden="true"]') ? ', which can not be seen' : ''}`; });

async function stub(more) {
  const port = takePort(), base = `http://localhost:${port}`, child = spawn(process.execPath, [path.join(__dirname, 'v2-stub-server.cjs'), String(port)], { env: { ...process.env, QA_DIST: DIST, ...more }, stdio: 'ignore' });
  for (let i = 0; i < 100; i += 1) { try { if ((await fetch(`${base}/api/ready`)).status < 500) return { base, child }; } catch { /* not yet */ } await wait(100); }
  child.kill(); throw new Error('the stub did not start');
}
async function open(browser, base, width, hash, chats = true) {
  const ctx = await browser.newContext({ viewport: { width, height: 800 }, reducedMotion: 'reduce', locale: 'en-GB' });
  await ctx.request.post(`${base}/api/auth/login/password`, { data: { username: 'qa-v2', password: 'qa-v2-password' } });
  if (chats) await ctx.route('**/api/workspace', (r) => (r.request().method() === 'GET' ? r.fulfill({ json: { projects: [], freeChats: CHATS } }) : r.continue()));
  const p = await ctx.newPage(); p.on('pageerror', (e) => check(false, `${width} ${hash}: page error ${e.message}`));
  await p.goto(`${base}/ui-v2.html${hash}`); return p;
}
/** The question is there: closed by the keyboard, and he is where he was. */
async function comesBack(p, at, opener, how = 'Escape') {
  const said = (what) => (e) => { throw new Error(`${at}, ${how}: ${what}: ${String(e.message).split('\n')[0]}`); };
  await p.locator(QUESTION).waitFor({ timeout: 5000 }).catch(said('no question came')); await wait(150);
  if (how === 'Escape') await p.keyboard.press('Escape'); else { await p.locator(`${QUESTION} button`, { hasText: 'Cancel' }).focus(); await p.keyboard.press('Enter'); }
  await p.locator(QUESTION).waitFor({ state: 'detached', timeout: 5000 }).catch(said('it did not close')); await wait(350);
  check(await opener.evaluate((e) => e === document.activeElement), `${at}, ${how}: the focus is back on its button`, await where(p));
}
async function menu(p) { const b = p.locator('main [data-menu-button]').first(); await b.waitFor({ timeout: 15000 }); await b.focus(); await p.keyboard.press('Enter'); await p.locator('[role="dialog"][data-phone-menu]').waitFor({ timeout: 5000 }); await wait(400); return b; }

const app = [
  ...[[393, true], [640, true], [1280, false]].map(([width, phone]) => async (browser, base) => {
    const p = await open(browser, base, width, '#/chat'), at = `${width}, ${phone ? "the phone's menu" : 'the side'}, delete a chat`, button = phone ? await menu(p) : null;
    for (const how of ['Escape', 'Cancel']) {
      const row = p.locator(`${phone ? '[data-phone-menu] ' : ''}[aria-label="Soup for six actions"]`).first(); await row.waitFor({ timeout: 15000 }); await row.focus();
      await p.keyboard.press('Enter'); await p.locator('[role="menu"]').waitFor({ timeout: 5000 }); await wait(150); await p.keyboard.press('End'); await p.keyboard.press('Enter'); await comesBack(p, at, row, how);
    }
    if (phone) { await p.keyboard.press('Tab'); check(await p.evaluate(() => !!document.activeElement?.closest('[data-phone-menu]')), `${width}: Tab goes on inside the menu`, await where(p)); await p.keyboard.press('Escape'); await wait(500); check(await button.evaluate((e) => e === document.activeElement), `${width}: and Escape closes the menu, back on its button`, await where(p)); }
    await p.context().close();
  }),
  async (browser, base) => { const p = await open(browser, base, 640, '#/agents'); await menu(p); const stop = p.locator('[data-phone-menu] button', { hasText: 'Stop all agents' }).first(); await stop.waitFor({ timeout: 8000 }); await stop.focus(); await p.keyboard.press('Enter'); await comesBack(p, "640, the phone's menu, Stop all agents", stop); await p.context().close(); },
  ...Object.entries(SETTINGS).flatMap(([group, names]) => ['its address', 'its button'].map((by) => async (browser, base) => {
    const at = `1280, Settings by ${by}, ${group}`, p = await open(browser, base, 1280, by === 'its button' ? '#/chat' : `#/settings/${group}`); let gear = null;
    if (by === 'its button') { gear = p.getByRole('button', { name: /^Settings/ }).or(p.getByRole('link', { name: /^Settings/ })).first(); await gear.waitFor({ timeout: 15000 }); await gear.focus(); await p.keyboard.press('Enter'); await p.locator('[data-settings-modal]').waitFor({ timeout: 8000 }); await p.evaluate((g) => { location.replace(`#/settings/${g}`); }, group); /* as the app does it: one Back leaves Settings */ }
    for (const name of names) { const b = p.locator('[data-settings-modal]').getByRole('button', { name, exact: true }).first(); await b.waitFor({ timeout: 15000 }); await b.focus(); await p.keyboard.press('Enter'); await comesBack(p, `${at}, "${name}"`, b); }
    await p.keyboard.press('Escape'); await p.locator('[data-settings-modal]').waitFor({ state: 'detached', timeout: 5000 }).catch(() => { throw new Error(`${at}: Settings did not close`); }); await wait(400);
    const to = await where(p); check(gear ? await gear.evaluate((e) => e === document.activeElement) : to !== 'nowhere' && !/can not be seen/.test(to), `${at}: Settings closed, ${gear ? 'back on its button' : 'and the focus is on the page, not nowhere'}`, to);
    if (!gear) { await p.keyboard.press('Tab'); check((await where(p)) !== 'nowhere', `${at}: and Tab goes on from there`, await where(p)); }
    await p.context().close();
  })),
];

/** Her card waits, and can be allowed. He looks at a picture and closes it: nothing of the card moves in any frame, and the next press counts. */
async function besideHerCard(browser, width) {
  const { base, child } = await stub({ QA_NOVIE_TAB: '1' }), at = `${width}, her card waits`;
  const door = async () => (await fetch(`${base}/api/qa-novie-tab`, { method: 'POST', headers: { 'content-type': 'application/json' }, body: '{}' })).json();
  try {
    const p = await open(browser, base, width, '#/chat', false), cdp = await p.context().newCDPSession(p), { key } = await door();
    await cdp.send('WebAuthn.enable'); const { authenticatorId } = await cdp.send('WebAuthn.addVirtualAuthenticator', { options: { protocol: 'ctap2', transport: 'internal', hasResidentKey: true, hasUserVerification: true, isUserVerified: true, automaticPresenceSimulation: true } });
    await cdp.send('WebAuthn.addCredential', { authenticatorId, credential: { credentialId: Buffer.from(key.id, 'base64url').toString('base64'), isResidentCredential: false, rpId: 'localhost', privateKey: key.privateKey, signCount: 0 } });
    await p.goto(`${base}/#/agents`); await p.locator('[data-novie-tab="open"], [data-novie-unlock]').first().waitFor({ timeout: 15000 }); if (await p.locator('[data-novie-unlock]').count()) await p.locator('[data-novie-unlock]').click({ timeout: 3000 }).catch(() => {}); await p.locator('[data-novie-tab="open"]').waitFor({ timeout: 10000 });
    const say = async (words) => { await p.locator('[data-novie-box]').fill(words); await p.locator('[data-novie-send]').click(); }, allow = p.locator('[data-novie-allow]'), picture = p.locator('button[data-novie-picture]').first();
    await say('#draw'); await picture.waitFor({ timeout: 15000 }); await p.locator('[data-novie-stop]').waitFor({ state: 'detached', timeout: 15000 });
    await say('#command'); await p.locator('[data-novie-ask]').waitFor({ timeout: 15000 }); await wait(700);
    for (let i = 0; i < 8 && await allow.isDisabled(); i += 1) { await p.evaluate(() => document.querySelector('[data-novie-more]')?.click()); await wait(500); }
    check(await allow.isEnabled(), `${at}: it can be allowed`);
    // Opened by the keyboard, wherever the picture stands: the page is moved for nothing.
    await picture.evaluate((e) => e.focus({ preventScroll: true })); await p.keyboard.press('Enter'); await p.locator('[data-novie-large]').waitFor({ timeout: 6000 }); await wait(500);
    await p.evaluate(() => { const seen = window.qaSeen = new Set(), look = () => { const r = (s) => { const b = document.querySelector(s)?.getBoundingClientRect(); return b ? [b.left, b.top, b.width, b.height].map((n) => Math.round(n * 10) / 10).join() : 'gone'; }; seen.add(`${r('[data-novie-allow]')} | ${r('[data-novie-deny]')} | ${document.querySelector('[data-novie-allow]')?.disabled}`); if (!window.qaDone) requestAnimationFrame(look); }; look(); });
    await p.keyboard.press('Escape'); await p.locator('[data-novie-large]').waitFor({ state: 'detached', timeout: 5000 }); await wait(700);
    const seen = await p.evaluate(() => { window.qaDone = true; return [...window.qaSeen]; });
    check(seen.length === 1 && /false$/.test(seen[0]), `${at}: a picture closed, and neither "Allow once" nor "Deny" moved in any frame, or went off`, seen.join('  THEN  '));
    check(await picture.evaluate((e) => e === document.activeElement), `${at}: the focus is back on the picture`, await where(p));
    const from = (await door()).heard.length; await allow.evaluate((e) => e.scrollIntoView({ block: 'nearest' })); await wait(700); await allow.click({ timeout: 5000 }); await p.locator('[data-novie-ask]').waitFor({ state: 'detached', timeout: 8000 }).catch(() => {});
    const got = (await door()).heard.slice(from).filter((x) => x.do === 'approval' && x.step === 'answer').map((x) => x.choice).join(); check(got === 'once', `${at}: and the next press allows it, once`, got || 'nothing');
    await p.context().close();
  } catch (e) { check(false, `${at}: ${String(e.message).split('\n')[0]}`); } finally { child.kill(); }
}

(async () => {
  const browser = await chromium.launch(process.env.QA_CHROME_PATH ? { executablePath: process.env.QA_CHROME_PATH } : {}), { base, child } = await stub({ AGENTS_BACKEND: '1', QA_AGENT_STATES: '1', QA_CODE: '1' });
  const jobs = [...app.map((run) => async () => { try { await run(browser, base); } catch (e) { check(false, `stopped: ${String(e.message).split('\n')[0]}`); } }), () => besideHerCard(browser, 393), () => besideHerCard(browser, 1280)];
  try { await Promise.all(Array.from({ length: 5 }, async () => { while (jobs.length) await jobs.shift()(); })); } finally { child.kill(); await browser.close(); }
  console.log(failed ? `${failed} failed` : 'v2-focus-comes-back: all passed'); process.exit(failed ? 1 : 0);
})();
