'use strict';
// sbstndalton/noevia#2691: a tab restoring the saved empty new chat leased it only after the workspace had loaded, so a second tab loading
// in that gap adopted the same chat and both sent into one. The saved place now says it was an empty new chat, and the restoring tab
// leases it at once. The workspace answer of tab A is held back here to make the gap long. 375 and 1280 px, light and dark. Offline
// (diary-fixture.cjs). Fails on a build of main (both tabs save into one chat id).
const assert = require('node:assert/strict');
const fs = require('node:fs');
const { chromium } = require(process.env.PLAYWRIGHT_MODULE || 'playwright');
const { createFixture } = require('./diary-fixture.cjs');
const { withLocale } = require('./qa-locale.cjs');

const VIEWS = [[375, 812, 'light'], [375, 812, 'dark'], [1280, 900, 'light'], [1280, 900, 'dark']];
const SHOTS = process.env.QA_SHOTS || '';
if (SHOTS) fs.mkdirSync(SHOTS, { recursive: true });
const PORT = Number(process.env.QA_PORT || 32691), origin = `http://localhost:${PORT}`;

function watch(page, ids) {
  page.on('request', (r) => {
    const m = /^\/api\/chats\/([^/]+)\/history$/.exec(new URL(r.url()).pathname);
    if (m && r.method() === 'POST') ids.add(decodeURIComponent(m[1]));
  });
}

(async () => {
  const fixture = createFixture(PORT); await fixture.listen();
  const browser = await chromium.launch({ headless: true, ...(process.env.QA_CHROME_PATH ? { executablePath: process.env.QA_CHROME_PATH } : { channel: 'chrome' }) });
  let failed = 0;
  const check = async (label, fn) => {
    try { await fn(); console.log(`PASS two-tabs-restored-chat-2691: ${label}`); }
    catch (e) { failed++; console.log(`FAIL two-tabs-restored-chat-2691: ${label}\n  ${String(e.message).split('\n').slice(0, 6).join('\n  ')}`); }
  };
  try {
    for (const [width, height, theme] of VIEWS) {
      await check(`${width} px ${theme}: a second tab loading while the first still restores the saved new chat starts its own`, async () => {
        const context = await browser.newContext(withLocale({ viewport: { width, height }, colorScheme: theme }));
        try {
          // A first visit saves its empty new chat as the place; closing the tab gives its lease up (waited out below in case that failed).
          const first = await context.newPage();
          await first.goto(origin);
          await first.getByRole('textbox', { name: 'Message', exact: true }).waitFor();
          await first.waitForFunction(() => { try { return JSON.parse(localStorage.getItem('noevia:last-view') || 'null')?.view?.kind === 'chat'; } catch { return false; } }, null, { timeout: 10000 });
          await first.waitForTimeout(800);
          await first.close({ runBeforeUnload: true });
          await new Promise((r) => setTimeout(r, 10500));
          // Tab A restores that chat while the workspace answer is held; tab B loads in the gap.
          const a = await context.newPage(), b = await context.newPage();
          let release; const held = new Promise((r) => { release = r; });
          await a.route('**/api/workspace**', async (route) => { await held; await route.continue(); });
          const idsA = new Set(), idsB = new Set();
          watch(a, idsA); watch(b, idsB);
          await a.goto(origin, { waitUntil: 'commit' });
          const boxA = a.getByRole('textbox', { name: 'Message', exact: true }), boxB = b.getByRole('textbox', { name: 'Message', exact: true });
          await boxA.waitFor();
          await a.waitForTimeout(800);
          await b.goto(origin);
          await boxB.waitFor();
          release();
          await a.waitForTimeout(800);
          await boxA.fill('synthetic message from tab A');
          await boxB.fill('synthetic message from tab B');
          await Promise.all([boxA.press('Enter'), boxB.press('Enter')]);
          await a.waitForFunction(() => document.body.innerText.includes('synthetic message from tab A'), null, { timeout: 10000 });
          await b.waitForFunction(() => document.body.innerText.includes('synthetic message from tab B'), null, { timeout: 10000 });
          await a.waitForTimeout(2500);
          if (SHOTS) { await a.screenshot({ path: `${SHOTS}/two-tabs-restored-chat-2691-A-${width}-${theme}.png` }); await b.screenshot({ path: `${SHOTS}/two-tabs-restored-chat-2691-B-${width}-${theme}.png` }); }
          assert.ok(idsA.size >= 1 && idsB.size >= 1, `both tabs saved a history (A ${[...idsA]}, B ${[...idsB]})`);
          assert.equal([...idsA].filter((id) => idsB.has(id)).length, 0, `the two tabs saved into different chats (A ${[...idsA]}, B ${[...idsB]})`);
        } finally { await context.close(); }
      });
    }
  } finally { await browser.close(); await fixture.close(); }
  if (failed) process.exitCode = 1;
})().catch((e) => { console.error(e); process.exitCode = 1; });
