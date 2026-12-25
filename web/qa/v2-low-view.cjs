#!/usr/bin/env node
// Every room on a phone on its side (568x320 and 844x390, touch) while something waits for an answer: the line takes no height, nothing that can be pressed or
// written in lies outside the page or under the line, and nothing goes sideways. Made-up chats, tasks and Novie over the stub server.
//   npm run build && QA_SHOTS=<dir> node qa/v2-low-view.cjs
'use strict';
const path = require('node:path');
const fs = require('node:fs');
const net = require('node:net');
const { spawn } = require('node:child_process');
const DIST = path.resolve(process.env.QA_DIST || path.join(__dirname, '..', 'dist'));
const SHOTS = process.env.QA_SHOTS || '';
const { chromium } = require(process.env.PLAYWRIGHT_MODULE || 'playwright');
let failed = 0;
const check = (ok, m) => { if (!ok) failed++; console.log(`${ok ? 'PASS' : 'FAIL'}: ${m}`); };
const ROOMS = [
  ['chat', '#/chat'], ['a chat', '#/chat/qa-c1'], ['projects', '#/projects'], ['a project', '#/projects/proj-qa1'], ['code', '#/code'], ['a new code task', '#/code/new'], ['agents', '#/agents'], ['earlier tasks', '#/agents/tasks'],
  ['a run', '#/agents/tasks/qa-pelican-pending'], ['diary', '#/diary'], ['diary files', '#/diary/files'], ['make', '#/make'], ['settings', '#/settings'], ['appearance', '#/settings/appearance'], ['models', '#/engine'], ["Novie's computer", '#/workspace/novie-computer'],
];
async function stub(extra) {
  const port = await new Promise((r) => { const s = net.createServer(); s.listen(0, '127.0.0.1', () => { const p = s.address().port; s.close(() => r(p)); }); });
  const child = spawn(process.execPath, [path.join(__dirname, 'v2-stub-server.cjs'), String(port)], { env: { ...process.env, QA_DIST: DIST, QA_CODE: '1', AGENTS_BACKEND: '1', QA_AGENT_STATES: '1', QA_NOVIE_SCREEN: 'live', ...extra }, stdio: 'ignore' });
  const base = `http://127.0.0.1:${port}`;
  for (let i = 0; i < 100; i++) { try { if ((await fetch(`${base}/api/ready`)).status < 500) return { child, base }; } catch { /* not yet */ } await new Promise((r) => setTimeout(r, 100)); }
  throw new Error('stub server did not start');
}
/** What lies outside the room the page has, or under the line. Something in a part that scrolls can be reached; that part itself must have a height worth the name. */
const outside = () => {
  const main = document.querySelector('main'); const m = main.getBoundingClientRect(); const l = document.querySelector('[data-waiting-line]')?.getBoundingClientRect() ?? null;
  const right = l && l.height > l.width ? l.left : m.right; const top = l && l.height <= l.width ? l.bottom : m.top;
  const shown = (e) => { const c = getComputedStyle(e); const r = e.getBoundingClientRect(); return c.visibility !== 'hidden' && c.opacity !== '0' && r.width > 2 && r.height > 2 && !e.closest('[inert], [aria-hidden="true"]'); };
  const scroller = (e) => { for (let p = e.parentElement; p && p !== main; p = p.parentElement) { if (/(auto|scroll)/.test(getComputedStyle(p).overflowY) && p.scrollHeight > p.clientHeight + 1) return p; } return null; };
  const name = (e) => (e.getAttribute('aria-label') || e.textContent || e.placeholder || e.tagName).trim().slice(0, 30);
  const bad = [];
  for (const e of main.querySelectorAll('button, a[href], input:not([type="file"]), textarea, select, [role="switch"]')) {
    if (!shown(e) || e.closest('[data-waiting-line]')) continue;
    const s = scroller(e); const r = (s ?? e).getBoundingClientRect(); const own = e.getBoundingClientRect();
    if (r.top < top - 1 || r.bottom > m.bottom + 1) bad.push(`${name(e)}: ${s ? 'its list ' : ''}${Math.round(r.top)}-${Math.round(r.bottom)} of ${Math.round(top)}-${Math.round(m.bottom)}`);
    else if (s && r.height < 60) bad.push(`${name(e)}: only ${Math.round(r.height)} px to scroll in`);
    if (own.right > right + 1 || own.left < m.left - 1) { let side = false; for (let p = e.parentElement; p && p !== main; p = p.parentElement) side ||= /(auto|scroll)/.test(getComputedStyle(p).overflowX) && p.scrollWidth > p.clientWidth + 1; if (!side) bad.push(`${name(e)}: ${Math.round(own.left)}-${Math.round(own.right)} beside ${Math.round(m.left)}-${Math.round(right)}`); }
  }
  return { bad: [...new Set(bad)].slice(0, 8), line: l && { w: Math.round(l.width), h: Math.round(l.height), top: Math.round(l.top - m.top), right: Math.round(m.right - l.right) }, words: document.querySelector('[data-waiting-line]')?.textContent ?? '', side: document.documentElement.scrollWidth - innerWidth };
};
(async () => {
  const browser = await chromium.launch(process.env.QA_CHROME_PATH ? { executablePath: process.env.QA_CHROME_PATH } : {});
  const servers = [];
  try {
    await Promise.all([['old', {}, ROOMS], ['hers', { QA_NOVIE_TAB: '1' }, [['Novie', '#/agents'], ['earlier tasks', '#/agents/tasks'], ["Novie's computer", '#/workspace/novie-computer']]]].flatMap(([who, env, rooms]) => [[568, 320], [844, 390]].map(async ([width, height]) => {
      const { child, base } = await stub(env); servers.push(child);
      const ctx = await browser.newContext({ viewport: { width, height }, locale: 'en-GB', colorScheme: 'dark', isMobile: true, hasTouch: true, reducedMotion: 'reduce' });
      await ctx.addInitScript(() => { Document.prototype.hasFocus = () => false; });
      await ctx.request.post(`${base}/api/auth/login/password`, { data: { username: 'qa-v2', password: 'qa-v2-password' } });
      const p = await ctx.newPage();
      for (const [room, hash] of rooms) {
        const at = `${width}x${height}${who === 'hers' ? ' (Novie)' : ''}, ${room}`;
        await p.goto('about:blank'); await p.goto(`${base}/ui-v2.html${hash}`);
        await p.locator('main').waitFor({ timeout: 20000 });
        const there = await p.locator('main [data-waiting-line]').waitFor({ timeout: 10000 }).then(() => true, () => false);
        await p.waitForFunction(() => !document.querySelector('main [data-lazy-loading], [data-chat-loading]'), null, { timeout: 10000 }).catch(() => undefined); await p.waitForTimeout(700);
        if (SHOTS) { fs.mkdirSync(SHOTS, { recursive: true }); await p.screenshot({ path: path.join(SHOTS, `${width}-${who}-${room.replace(/\W+/g, '-')}.png`) }); }
        const o = await p.evaluate(outside);
        check(there && o.line && o.line.w === 44 && o.line.h >= 44 && o.line.top === 0 && o.line.right === 0 && /wait/.test(o.words), `${at}: the line stands at the edge (${JSON.stringify(o.line)})`);
        check(o.bad.length === 0 && o.side <= 0, `${at}: nothing outside (${o.bad.join('; ') || 'all in'}, ${o.side})`);
      }
      await ctx.close();
    })));
  } catch (e) { check(false, `stopped: ${e.message}`); } finally { await browser.close(); for (const s of servers) s.kill(); }
  console.log(failed ? `${failed} failed` : 'all passed');
  process.exit(failed ? 1 : 0);
})();
