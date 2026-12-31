#!/usr/bin/env node
'use strict';
// A page that hangs hears a press late. What counts is when it was made: one that came 0.3 s after the button moved allows nothing, however long the page took to hear of it
// (src/v2/lib/answer-guard.ts, pressedAgo). And the browser's own time for a press must be one the page can reckon with, or no press would ever count. Chromium, or QA_ENGINE=webkit.
//   npm run build && node qa/v2-allow-slow.cjs
const path = require('node:path');
const { spawn } = require('node:child_process');
const { takePort } = require('./ports.cjs');
const DIST = path.resolve(process.env.QA_DIST || path.join(__dirname, '..', 'dist')), ENGINE = process.env.QA_ENGINE || 'chromium';
const pw = require(process.env.PLAYWRIGHT_MODULE || 'playwright');
let failed = 0;
const check = (ok, label, seen) => { if (!ok) failed += 1; console.log(`${ok ? 'PASS' : 'FAIL'} ${ENGINE}: ${label}${ok || seen === undefined ? '' : `: ${JSON.stringify(seen)}`}`); };
const wait = (ms) => new Promise((r) => setTimeout(r, ms));
(async () => {
  const port = takePort(), base = `http://localhost:${port}`;
  const child = spawn(process.execPath, [path.join(__dirname, 'v2-stub-server.cjs'), String(port)], { env: { ...process.env, QA_DIST: DIST }, stdio: 'ignore' });
  const browser = await pw[ENGINE].launch(ENGINE === 'chromium' && process.env.QA_CHROME_PATH ? { executablePath: process.env.QA_CHROME_PATH } : {});
  try {
    for (let i = 0; i < 150; i += 1) { try { if ((await fetch(`${base}/api/ready`)).status < 500) break; } catch { /* not yet */ } await wait(100); }
    const ctx = await browser.newContext({ viewport: { width: 1280, height: 800 }, locale: 'en-GB', reducedMotion: 'no-preference' });
    if (!(await ctx.request.post(`${base}/api/auth/login/password`, { data: { username: 'qa-v2', password: 'qa-v2-password' } })).ok()) throw new Error('login failed');
    const page = await ctx.newPage(), answers = []; page.on('pageerror', (e) => check(false, `page error ${e.message}`));
    await page.route(/\/api\/tool-approvals(\?|\/|$)/, (r) => { if (r.request().method() === 'POST') { answers.push(r.request().postDataJSON().decision); return r.fulfill({ json: { ok: true } }); } return r.fulfill({ json: { pending: [{ id: 'qa-slow', kind: 'write', card: { id: 'qa-slow', name: 'write_file', targetKind: 'drive', target: 'Trips/walk.md', args: '{"path":"Trips/walk.md","content":"Bring water."}' } }] } }); });
    await page.route(/\/api\/chats\/qa-c1\/history/, (r) => r.fulfill({ json: r.request().method() === 'GET' ? { history: [{ role: 'user', content: 'Save this for me, please.' }], revision: 'qa-r1' } : { ok: true, revision: 'qa-r1' } }));
    await page.goto(`${base}/ui-v2.html#/chat/qa-c1`);
    const card = page.locator('[data-approval="open"]').first(), allow = card.locator('button', { hasText: /^(Approve|Allow once)$/ });
    await allow.waitFor({ timeout: 15000 }); await page.waitForFunction((b) => !b.disabled, await allow.elementHandle(), { timeout: 8000 }); await wait(900);
    await page.evaluate(() => { window.qaAgo = []; document.addEventListener('click', (e) => window.qaAgo.push(Math.round(performance.now() - e.timeStamp)), true); });

    for (const hangs of [1000, 2500]) {
      const b = await allow.boundingBox(), x = b.x + b.width / 2, y = b.y + b.height / 2 + 12;
      // It moves; the page notices within a tenth of a second, and hangs. He presses 0.3 s after the move.
      await allow.evaluate((el, ms) => { const row = el.closest('[data-approval]'); row.style.position = 'relative'; row.style.top = '12px'; setTimeout(() => { for (const end = performance.now() + ms; performance.now() < end;); }, 150); }, hangs);
      await wait(300); await Promise.all([page.mouse.move(x, y), page.mouse.down(), page.mouse.up()]); await wait(300);
      const ago = await page.evaluate(() => window.qaAgo.splice(0)), says = (await card.locator('[data-approval-said]').textContent().catch(() => null)) ?? '';
      check(ago.length === 1 && ago[0] > hangs - 600, `the page hung for ${hangs / 1000} s and heard the press late, and the browser says when it was made`, ago);
      check(answers.length === 0 && says.startsWith('That press didn’t count'), `pressed 0.3 s after it moved, heard ${hangs / 1000} s later: no answer, and it says so`, { answers, says });
      await allow.evaluate((el) => { const row = el.closest('[data-approval]'); row.style.position = ''; row.style.top = ''; }); await wait(900);
      if (answers.length) break;
    }
    await allow.click({ delay: 120 }); await wait(300);
    const ago = await page.evaluate(() => window.qaAgo.splice(0));
    check(ago.length === 1 && ago[0] >= 0 && ago[0] < 200, 'a press on a page that doesn’t hang is a moment old by the browser’s own time', ago);
    check(answers.join() === 'approve', 'and it counts, once', answers);
  } catch (e) { check(false, String(e.message).split('\n')[0]); } finally { await browser.close(); child.kill(); }
  console.log(failed ? `${failed} check(s) failed` : 'v2-allow-slow: all checks passed');
  process.exit(failed ? 1 : 0);
})();
