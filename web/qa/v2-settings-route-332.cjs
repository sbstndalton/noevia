#!/usr/bin/env node
// Playwright check for web#332: opening `#/settings/<page>` sent `GET /api/chats/<page>/history` (the page name read as an open chat id). At 1280x800
// and 390x844 (touch), against the stub server, each settings address is opened in a fresh tab of a signed-in browser (as a pasted or bookmarked link
// would be): the Settings dialog must show that page, the address must go back to chat home, and no `/api/chats/*/history` request may be sent.
// A real chat address `#/chat/<id>` must still load that chat's history (the positive control).
//   npm run build && QA_SHOTS=<dir> node qa/v2-settings-route-332.cjs
'use strict';
const path = require('node:path');
const fs = require('node:fs');
const { spawn } = require('node:child_process');

const ROOT = path.join(__dirname, '..');
const DIST = path.resolve(process.env.QA_DIST || path.join(ROOT, 'dist'));
const PORT = Number(process.env.QA_PORT || 31851);
const SHOTS = process.env.QA_SHOTS || process.env.QA_SCREENSHOTS || '';
const { chromium } = require(process.env.PLAYWRIGHT_MODULE || 'playwright');
const BASE = `http://127.0.0.1:${PORT}`;

let failed = 0;
const pass = (m) => console.log(`PASS: ${m}`);
const fail = (m) => { failed++; console.log(`FAIL: ${m}`); };
const check = (ok, m) => (ok ? pass(m) : fail(m));
const shot = async (p, name) => {
  if (!SHOTS) return;
  fs.mkdirSync(SHOTS, { recursive: true });
  await p.screenshot({ path: path.join(SHOTS, `${name}.png`) });
  console.log(`SHOT: ${name}.png`);
};

/** The settings page names from the source (src/v2/lib/entry-routes.ts SETTINGS_PAGES), so the check follows the code. */
function settingsLabel(slug) {
  const text = fs.readFileSync(path.join(ROOT, 'src', 'v2', 'lib', 'entry-routes.ts'), 'utf8');
  const block = /export const SETTINGS_PAGES[^=]*=\s*\{([\s\S]*?)\};/.exec(text);
  const m = block && new RegExp(`(?:^|[\\s,{])'?${slug}'?:\\s*'([^']+)'`).exec(block[1]);
  if (!m) throw new Error(`SETTINGS_PAGES has no ${slug}`);
  return m[1];
}
const PAGES = ['members', 'backups', 'appearance'];
const HISTORY = /\/api\/chats\/[^/]+\/history(\?|$)/;

async function waitUp() {
  for (let i = 0; i < 100; i++) {
    try { if ((await fetch(`${BASE}/api/ready`)).status < 500) return; } catch { /* not yet */ }
    await new Promise((r) => setTimeout(r, 100));
  }
  throw new Error('stub server did not start');
}
const post = (p, body = {}) => fetch(`${BASE}${p}`, { method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify(body) });
const pageFits = (p) => p.evaluate(() => document.documentElement.scrollWidth <= window.innerWidth + 1);

/** A fresh tab opened on `hash`, recording every chat history request. A fresh phone page can miss its first render while it settles, so a
 *  page that shows nothing in time is reloaded once (as qa/v2-web-source-links-307.cjs retries its first tap). */
async function open(ctx, tag, hash, ready) {
  const p = await ctx.newPage();
  const history = [];
  p.on('pageerror', (e) => fail(`${tag}: page error on ${hash}: ${e.message}`));
  p.on('request', (r) => { const u = new URL(r.url()); if (HISTORY.test(u.pathname)) history.push(`${r.method()} ${u.pathname}`); });
  await p.goto(`${BASE}/ui-v2.html${hash}`);
  const ok = await ready(p).then(() => true, () => false);
  if (!ok) { await p.reload(); await ready(p); }
  await p.waitForTimeout(800); // a late request would land here
  return { p, history };
}

async function runViewport(browser, opts) {
  const tag = `${opts.colorScheme}-${opts.viewport.width}`;
  const login = await post('/api/auth/login/password', { username: 'qa-v2', password: 'qa-v2-password' });
  if (login.status !== 200) throw new Error(`sign-in failed (${login.status})`);
  const ctx = await browser.newContext(opts);
  try {
    for (const slug of PAGES) {
      const label = settingsLabel(slug);
      const title = '[role="dialog"] h1';
      const { p, history } = await open(ctx, tag, `#/settings/${slug}`, (pg) => pg.locator(title, { hasText: label }).first().waitFor({ state: 'visible', timeout: 20000 }));
      check((await p.locator(title).first().innerText()).trim() === label, `${tag}: #/settings/${slug} opens Settings on ${label}`);
      if (slug === 'members') check(await p.getByText('QA Sam').first().isVisible(), `${tag}: the Members page lists the people (QA Sam)`);
      check(new URL(p.url()).hash === '#/chat', `${tag}: #/settings/${slug} puts the address back to chat home (${new URL(p.url()).hash})`);
      check(history.length === 0, `${tag}: #/settings/${slug} sends no /api/chats/*/history request (${history.join(', ') || 'none'})`);
      check(await pageFits(p), `${tag}: ${label} does not scroll sideways`);
      await shot(p, `settings332-${slug}-${tag}`);
      await p.close();
    }

    // Positive control: a real chat address still loads its own history, and only that one.
    const ws = await (await fetch(`${BASE}/api/workspace`, { headers: { cookie: login.headers.get('set-cookie') || '' } })).json().catch(() => ({}));
    const chat = (ws.freeChats || []).find((c) => !c.archived) || (ws.projects || []).flatMap((x) => x.chats || []).find((c) => !c.archived);
    if (!chat) { fail(`${tag}: the stub has no chat to open`); return; }
    const { p, history } = await open(ctx, tag, `#/chat/${chat.id}`, (pg) => pg.waitForFunction(() => document.querySelectorAll('textarea[aria-label="Message"]').length > 0, null, { timeout: 20000 }));
    const want = `GET /api/chats/${chat.id}/history`;
    check(history.includes(want) && history.every((h) => h === want), `${tag}: #/chat/${chat.id} loads that chat's history and no other (${history.join(', ') || 'none'})`);
    check(new URL(p.url()).hash === `#/chat/${chat.id}`, `${tag}: the chat address stays`);
    await shot(p, `settings332-chat-control-${tag}`);
    await p.close();
  } catch (e) {
    fail(`${tag}: ${e.stack || e.message}`);
  } finally { await ctx.close(); }
}

(async () => {
  if (!fs.existsSync(path.join(DIST, 'ui-v2.html'))) {
    console.error(`no build at ${DIST}: run npm run build first`);
    process.exit(1);
  }
  let browser;
  try {
    browser = await chromium.launch(process.env.QA_CHROME_PATH ? { executablePath: process.env.QA_CHROME_PATH } : {});
    for (const opts of [{ viewport: { width: 1280, height: 800 }, colorScheme: 'light' }, { viewport: { width: 390, height: 844 }, isMobile: true, hasTouch: true, colorScheme: 'light' }]) {
      const server = spawn(process.execPath, [path.join(__dirname, 'v2-stub-server.cjs'), String(PORT)], { env: { ...process.env, QA_DIST: DIST }, stdio: 'ignore' });
      try {
        await waitUp();
        await post('/api/auth/logout').catch(() => undefined);
        await runViewport(browser, opts);
      } catch (e) {
        fail(`${opts.viewport.width}: ${e.stack || e.message}`);
      } finally {
        server.kill();
        await new Promise((r) => server.once('exit', r));
      }
    }
  } catch (e) {
    fail(`run: ${e.stack || e.message}`);
  } finally {
    if (browser) await browser.close();
  }
  console.log(failed ? `RESULT: FAIL (${failed})` : 'RESULT: PASS');
  process.exit(failed ? 1 : 0);
})();
