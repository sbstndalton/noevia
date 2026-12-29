#!/usr/bin/env node
'use strict';
// A real finger: it stays down for 200 to 400 ms and slips by 2 to 6 px meanwhile. On every kind of card that asks (a chat, a run and a code task on the Agents page, the question in Code,
// Novie's card, and hers inside an open list, which is a dialog), with touch and mouse, with all the motion there is: one press is one answer. (A finger that stands still, and what must
// not count: v2-allow-press.cjs.) A real browser, made-up data only; no answer leaves the page, but for Novie's, which goes to the made-up door.
//   npm run build && node qa/v2-allow-finger.cjs
const path = require('node:path');
const { spawn } = require('node:child_process');
const { takePort } = require('./ports.cjs');
const DIST = path.resolve(process.env.QA_DIST || path.join(__dirname, '..', 'dist'));
const pw = require(process.env.PLAYWRIGHT_MODULE || 'playwright');
let failed = 0;
const check = (ok, label, seen) => { if (!ok) failed += 1; console.log(`${ok ? 'PASS' : 'FAIL'} ${label}${ok || seen === undefined ? '' : `: ${JSON.stringify(seen)}`}`); };
const wait = (ms) => new Promise((r) => setTimeout(r, ms));
/** How long, and how far to the side and down. */
const FINGERS = [[200, 2, 0], [300, -3, 3], [250, 1, 6], [400, 6, 1]]; // mostly downwards drags a sheet
const VIEWS = [{ at: '393 touch', w: 393, h: 852, touch: true }, { at: '1280 mouse', w: 1280, h: 800 }];

async function slip({ page, cdp, touch }, button, [ms, dx, dy]) {
  const b = await button.boundingBox(), x = b.x + b.width / 2, y = b.y + b.height / 2, STEPS = 5;
  const to = (type, n) => cdp.send('Input.dispatchTouchEvent', { type, touchPoints: type === 'touchEnd' ? [] : [{ x: x + (dx * n) / STEPS, y: y + (dy * n) / STEPS }] });
  if (touch) await to('touchStart', 0); else { await page.mouse.move(x, y); await page.mouse.down(); }
  for (let n = 1; n <= STEPS; n += 1) { await wait(ms / STEPS); if (touch) await to('touchMove', n); else await page.mouse.move(x + (dx * n) / STEPS, y + (dy * n) / STEPS); }
  if (touch) await to('touchEnd'); else await page.mouse.up();
}
async function up(env, run) {
  const port = takePort(), base = `http://localhost:${port}`;
  const child = spawn(process.execPath, [path.join(__dirname, 'v2-stub-server.cjs'), String(port)], { env: { ...process.env, QA_DIST: DIST, ...env }, stdio: 'ignore' });
  try {
    for (let i = 0; i < 150; i += 1) { try { if ((await fetch(`${base}/api/ready`)).status < 500) break; } catch { /* not yet */ } await wait(100); }
    await run(base);
  } finally { child.kill(); }
}
async function open(browser, base, view) {
  const ctx = await browser.newContext({ viewport: { width: view.w, height: view.h }, isMobile: !!view.touch, hasTouch: !!view.touch, colorScheme: 'dark', locale: 'en-GB', reducedMotion: 'no-preference' });
  if (!(await ctx.request.post(`${base}/api/auth/login/password`, { data: { username: 'qa-v2', password: 'qa-v2-password' } })).ok()) throw new Error('login failed');
  const page = await ctx.newPage(); page.on('pageerror', (e) => check(false, `${view.at}: page error ${e.message}`));
  return { ctx, page, cdp: await ctx.newCDPSession(page), touch: !!view.touch };
}
/** Its beginning and its end were before him, it is on, and it has stood still. */
async function ready(page, button) {
  await button.waitFor({ timeout: 15000 });
  for (const mark of ['[data-request-start]', '[data-request-end], [data-action-end], [data-novie-end]']) {
    const m = page.locator(mark).last(); if (await m.count()) { await m.evaluate((e) => e.scrollIntoView({ block: 'center' })); await wait(450); }
  }
  await button.scrollIntoViewIfNeeded(); await page.waitForFunction((b) => !b.disabled, await button.elementHandle(), { timeout: 8000 }); await wait(800);
}

const CODE = { id: 'ap-edit', kind: 'edit', action: 'edit_file', title: 'Edit src/units.ts', command: '', paths: ['src/units.ts'], reason: 'The short names are hard to read.', arguments: null, diff: { path: 'src/units.ts', oldText: "export const G = 'g';\n", newText: "export const G = 'gram';\n" } };
const KINDS = {
  'a chat': { hash: '#/chat/qa-c1', button: (p) => p.locator('[data-approval="open"] button', { hasText: /^(Approve|Allow once)$/ }).first(), mock: async (p) => {
    await p.route(/\/api\/tool-approvals(\?|$)/, (r) => (r.request().method() === 'GET' ? r.fulfill({ json: { pending: [{ id: 'qa-f', kind: 'write', card: { id: 'qa-f', name: 'write_file', targetKind: 'drive', target: 'Trips/walk.md', args: JSON.stringify({ path: 'Trips/walk.md', content: 'Bring water.' }) } }] } }) : r.fallback()));
    await p.route(/\/api\/chats\/qa-c1\/history/, (r) => r.fulfill({ json: r.request().method() === 'GET' ? { history: [{ role: 'user', content: 'Save this for me, please.' }], revision: 'qa-r1' } : { ok: true, revision: 'qa-r1' } }));
  } },
  'a run on the Agents page': { hash: '#/agents', button: (p) => p.locator('[data-approval="open"] [data-agent-action="approve"]').first() },
  'a code task on the Agents page': { hash: '#/agents/tasks', button: (p) => p.locator('[data-approval="open"]').last().locator('button', { hasText: /^Allow once$/ }), mock: async (p) => {
    await p.route(/\/api\/code\/active$/, (r) => r.fulfill({ json: { total: 1, tasks: [{ id: 'qa-code', projectId: 'kitchen', projectName: 'Recipe box', title: 'Tidy the recipes', status: 'waiting_approval', stage: null, updatedAt: Date.now() - 120000, approvalAction: 'edit_file' }] } }));
    await p.route(/\/api\/projects\/kitchen\/code\/qa-code$/, (r) => r.fulfill({ json: { id: 'qa-code', status: 'waiting_approval', approval: CODE } }));
  } },
  'the question in Code': { hash: '#/code/proj-qa1/qa-t1', button: (p) => p.locator('[data-question] [data-answer="approve"]') },
};

async function pages(browser, base, view) {
  for (const [name, kind] of Object.entries(KINDS)) {
    const h = await open(browser, base, view), { page } = h, at = `${view.at}, ${name}`; const sent = [];
    try {
      // Whatever would answer is kept here: the made-up server stays as it was, and the same question comes again.
      await page.route((u) => /approv/.test(u.pathname), (r) => { if (r.request().method() !== 'POST') return r.fallback(); sent.push(`${new URL(r.request().url()).pathname} ${r.request().postData() ?? ''}`); return r.fulfill({ json: { ok: true, state: 'approved' } }); });
      await kind.mock?.(page);
      for (const finger of FINGERS) {
        await page.goto('about:blank'); await page.goto(`${base}/ui-v2.html${kind.hash}`); const button = kind.button(page); await ready(page, button); sent.length = 0;
        await slip(h, button, finger); await wait(400);
        check(sent.length === 1 && /approve/.test(sent[0]), `${at}: ${finger[0]} ms, slipped by ${Math.abs(finger[1])} and ${finger[2]} px: one answer`, sent);
      }
    } catch (e) { check(false, `${at}: ${String(e.message).split('\n')[0]}`); } finally { await h.ctx.close(); }
  }
}

async function novie(browser, base, view) {
  const door = async () => (await fetch(`${base}/api/qa-novie-tab`, { method: 'POST', headers: { 'content-type': 'application/json' }, body: '{}' })).json();
  const h = await open(browser, base, view), { page, cdp } = h;
  try {
    const { key } = await door(); await cdp.send('WebAuthn.enable');
    const { authenticatorId } = await cdp.send('WebAuthn.addVirtualAuthenticator', { options: { protocol: 'ctap2', transport: 'internal', hasResidentKey: true, hasUserVerification: true, isUserVerified: true, automaticPresenceSimulation: true } });
    await cdp.send('WebAuthn.addCredential', { authenticatorId, credential: { credentialId: Buffer.from(key.id, 'base64url').toString('base64'), isResidentCredential: false, rpId: 'localhost', privateKey: key.privateKey, signCount: 0 } });
    await page.goto(`${base}/#/agents`); await page.locator('[data-novie-tab="open"], [data-novie-unlock]').first().waitFor({ timeout: 15000 });
    if (await page.locator('[data-novie-unlock]').count()) await page.locator('[data-novie-unlock]').click({ timeout: 3000 }).catch(() => {});
    await page.locator('[data-novie-tab="open"]').waitFor({ timeout: 10000 });
    const quiet = () => page.locator('[data-novie-stop]').waitFor({ state: 'detached', timeout: 15000 }), say = async (words) => { await page.locator('[data-novie-box]').fill(words); await page.locator('[data-novie-send]').click(); };
    await say('#list Garden shed'); await page.locator('[data-novie-thing-card]').first().waitFor({ timeout: 15000 });
    for (const inList of [false, true]) for (const finger of FINGERS) {
      const at = `${view.at}, Novie's card${inList ? ' inside an open list' : ''}`; await quiet();
      await say(inList ? '#steps #command' : '#command');
      if (inList) { await page.locator('[data-novie-thing-card]').first().click(); await page.locator('[data-novie-thing-pane]').waitFor({ timeout: 8000 }); }
      const allow = page.locator('[data-novie-allow]:visible').first() /* beside a list that covers nothing it stays in the talk */, card = page.locator('[data-novie-ask]').first();
      await ready(page, allow); const request = await card.getAttribute('data-novie-ask'), from = (await door()).heard.length;
      // What the page made of it, if it made nothing of it.
      await page.evaluate(() => { const w = window.qaTold = []; for (const type of ['pointerdown', 'pointercancel', 'click', 'scroll']) document.addEventListener(type, (e) => { if (window.qaTold === w && w.length < 30) w.push(`${type} ${e.target?.closest?.('button')?.textContent ?? e.target?.className ?? ''}`.trim().slice(0, 60)); }, true); });
      const stood = await allow.boundingBox();
      await slip(h, allow, finger);
      const gone = await card.waitFor({ state: 'detached', timeout: 6000 }).then(() => true, () => false), got = (await door()).heard.slice(from).filter((x) => x.do === 'approval').map((x) => `${x.step} ${x.choice} ${x.request}`);
      check(gone && got.join() === `begin once ${request},answer once ${request}`, `${at}: ${finger[0]} ms, slipped by ${Math.abs(finger[1])} and ${finger[2]} px: "once" at the door, once`, { gone, got, stood, stands: gone ? null : await allow.boundingBox(), says: gone ? null : await card.locator('.nt-why').textContent(), told: await page.evaluate(() => window.qaTold) });
      if (!gone) { await page.locator('[data-novie-deny]').first().click(); await card.waitFor({ state: 'detached', timeout: 6000 }); }
      if (inList) { await page.locator('[data-novie-thing-pane]').press('Escape'); await page.locator('[data-novie-thing-pane]').waitFor({ state: 'detached', timeout: 6000 }); }
    }
  } catch (e) { check(false, `${view.at}, Novie: ${String(e.message).split('\n').slice(0, 4).join(' ')}`); } finally { await h.ctx.close(); }
}

(async () => {
  const browser = await pw.chromium.launch(process.env.QA_CHROME_PATH ? { executablePath: process.env.QA_CHROME_PATH } : {});
  try {
    await Promise.all(VIEWS.flatMap((view) => [
      up({ QA_CODE: '1', AGENTS_BACKEND: '1', QA_AGENT_STATES: '1' }, (base) => pages(browser, base, view)),
      up({ QA_NOVIE_TAB: '1' }, (base) => novie(browser, base, view)),
    ]));
  } catch (e) { check(false, String(e.message)); } finally { await browser.close(); }
  console.log(failed ? `${failed} check(s) failed` : 'v2-allow-finger: all checks passed');
  process.exit(failed ? 1 : 0);
})();
