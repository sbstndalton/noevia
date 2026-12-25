#!/usr/bin/env node
// Two faults of Chat that only a real browser can show, over the stub server with made-up chats: Rename puts the cursor into the name (mouse, keyboard, finger), and a
// file on a new chat that was not sent is still on it after a reload.   npm run build && node qa/v2-chat-faults.cjs
'use strict';
const path = require('node:path');
const fs = require('node:fs');
const { spawn } = require('node:child_process');
const DIST = path.resolve(process.env.QA_DIST || path.join(__dirname, '..', 'dist'));
const PORT = Number(process.env.QA_PORT || 31911);
const SHOTS = process.env.QA_SHOTS || '';
const { chromium } = require(process.env.PLAYWRIGHT_MODULE || 'playwright');
const BASE = `http://127.0.0.1:${PORT}`;
let failed = 0;
const check = (ok, m) => { if (!ok) failed++; console.log(`${ok ? 'PASS' : 'FAIL'}: ${m}`); };
(async () => {
  const server = spawn(process.execPath, [path.join(__dirname, 'v2-stub-server.cjs'), String(PORT)], { env: { ...process.env, QA_DIST: DIST, QA_FRAMING: '1' }, stdio: 'ignore' });
  const browser = await chromium.launch(process.env.QA_CHROME_PATH ? { executablePath: process.env.QA_CHROME_PATH } : {});
  try {
    for (let i = 0; i < 100; i++) { try { if ((await fetch(`${BASE}/api/ready`)).status < 500) break; } catch { /* not yet */ } await new Promise((r) => setTimeout(r, 100)); }
    for (const how of ['mouse', 'keyboard', 'finger']) {
      const phone = how === 'finger';
      const ctx = await browser.newContext({ viewport: phone ? { width: 390, height: 844 } : { width: 1280, height: 800 }, locale: 'en-GB', reducedMotion: 'reduce', ...(phone ? { isMobile: true, hasTouch: true } : {}) });
      await ctx.request.post(`${BASE}/api/auth/login/password`, { data: { username: 'qa-v2', password: 'qa-v2-password' } });
      const p = await ctx.newPage();
      p.on('pageerror', (e) => check(false, `${how}: page error ${e.message}`));
      const shot = async (name) => { if (!SHOTS) return; fs.mkdirSync(SHOTS, { recursive: true }); await p.screenshot({ path: path.join(SHOTS, `${how}-${name}.png`) }); };
      await p.goto(`${BASE}/ui-v2.html#/chat`); await p.locator('textarea[aria-label="Message"]').waitFor({ timeout: 15000 });
      if (phone) { await p.locator('[data-phone-tab="classic"]').tap(); await p.locator('[role="dialog"][data-phone-menu]').waitFor(); await p.waitForTimeout(400); }
      const row = p.locator('[data-chat-row]:visible').first(); await row.waitFor();
      const id = await row.getAttribute('data-chat-row');
      const more = row.locator('[data-row-menu]');
      const rename = p.getByRole('menuitem', { name: 'Rename' });
      if (how === 'mouse') { await row.hover(); await more.click(); await rename.click(); } else if (phone) { await more.tap(); await rename.tap(); } else { await more.focus(); await p.keyboard.press('Enter'); await rename.waitFor(); await rename.focus(); await p.keyboard.press('Enter'); }
      await p.waitForTimeout(400);
      check((await p.evaluate(() => document.activeElement?.getAttribute('aria-label'))) === 'Chat name', `${how}: the cursor is in the name`);
      await p.keyboard.type(`Named by ${how}`); await shot('rename'); await p.keyboard.press('Enter'); await p.waitForTimeout(300);
      check((await p.locator(`[data-chat-row="${id}"]:visible`).innerText()).includes(`Named by ${how}`), `${how}: what was typed is the new name`);
      if (how === 'mouse') {
        await p.locator('input[type="file"]').first().setInputFiles({ name: 'soup.txt', mimeType: 'text/plain', buffer: Buffer.from('leeks') });
        const chip = p.locator('[aria-label="Files attached to your message"]'); await chip.waitFor({ timeout: 15000 });
        await p.reload(); await p.locator('textarea[aria-label="Message"]').waitFor(); await p.waitForTimeout(800); await shot('kept');
        check((await chip.count()) === 1 && (await chip.innerText()).includes('soup.txt'), 'the file is still on the new chat after a reload');
      }
      if (how !== 'keyboard') {
        // The filing suggestion: after the answer, on its line, all of it readable, nothing sideways.
        await p.goto('about:blank'); await p.goto(`${BASE}/ui-v2.html#/chat`); await p.locator('textarea[aria-label="Message"]').fill('Which shares does the server have?');
        await p.locator('button[aria-label="Send"]').click();
        const line = p.locator('section[aria-label="Suggested project and tags"]'); await line.waitFor({ timeout: 20000 }); await p.waitForTimeout(600); await shot('filing');
        const m = await p.evaluate(() => { const l = document.querySelector('section[aria-label="Suggested project and tags"]'); const a = document.querySelector('[data-role="assistant"]'); return { after: !!(a.compareDocumentPosition(l) & 4), h: Math.round(l.getBoundingClientRect().height), cut: [...l.querySelectorAll('p, button')].some((e) => !e.classList.contains('sr-only') && e.scrollWidth > e.clientWidth + 1), small: [...l.querySelectorAll('button')].filter((b) => b.getBoundingClientRect().height < 43.5).length, side: document.documentElement.scrollWidth - innerWidth }; });
        check(m.after && m.h < (phone ? 90 : 40) && !m.cut && m.side <= 0 && (!phone || m.small === 0), `${how}: the suggestion is a quiet line after the answer (${JSON.stringify(m)})`);
        await line.getByRole('button', { name: 'Edit' }).click(); await p.waitForTimeout(200); await shot('filing-edit');
      }
      await ctx.close();
    }
  } catch (e) { check(false, `stopped: ${e.message}`); } finally { await browser.close(); server.kill(); }
  console.log(failed ? `${failed} failed` : 'all passed');
  process.exit(failed ? 1 : 0);
})();
