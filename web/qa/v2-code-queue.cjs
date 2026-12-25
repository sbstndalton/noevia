#!/usr/bin/env node
// Messages that wait behind a Code task, in a real browser over a made-up server (qa/code-queue-stub.cjs). Phone 393 and 320 wide with touch, computer 1280; black and light;
// English and German. Checks: the box, its two buttons and what waits are in view and whole, nothing sideways, 44 px for a finger, nothing of it without the server's switch.
//   npm run build && QA_SHOTS=<dir> node qa/v2-code-queue.cjs
'use strict';
const path = require('node:path');
const fs = require('node:fs');
const { spawn } = require('node:child_process');
const { queueServer } = require('./code-queue-stub.cjs');
const DIST = path.resolve(process.env.QA_DIST || path.join(__dirname, '..', 'dist'));
const PORT = Number(process.env.QA_PORT || 31953);
const SHOTS = process.env.QA_SHOTS || '';
const { chromium } = require(process.env.PLAYWRIGHT_MODULE || 'playwright');
const BASE = `http://127.0.0.1:${PORT}`;
let failed = 0;
const check = (ok, m) => { if (!ok) failed++; console.log(`${ok ? 'PASS' : 'FAIL'}: ${m}`); };
const EN = { ask: 'Add a dark mode switch to the top bar and remember the choice.', said: 'The top bar is in **one file**, so I add the switch there.', one: 'Then write a line about it in the README.', two: 'After that, run the tests and tell me which ones are slow. If one takes longer than a second, say why, and leave it as it is.', three: 'And check the contrast of the switch.', now: 'The old bar is not used any more, leave it alone.' };
const DE = { ask: 'Baue oben in die Leiste einen Schalter für das dunkle Design und merke dir die Wahl.', said: 'Die Leiste steht in **einer Datei**, dort kommt der Schalter hinein.', one: 'Schreib danach eine Zeile darüber in die README.', two: 'Lass dann die Tests laufen und sag mir, welche langsam sind. Dauert einer länger als eine Sekunde, sag warum, und lass ihn, wie er ist.', three: 'Und prüfe den Kontrast des Schalters.', now: 'Die alte Leiste wird nicht mehr benutzt, lass sie in Ruhe.' };
const ME = [{ name: 'phone-393-dark', w: 393, h: 852, lang: 'en-US', theme: 'dark', touch: true }, { name: 'phone-320-german', w: 320, h: 640, lang: 'de-DE', theme: 'light', touch: true }, { name: 'computer-1280-dark', w: 1280, h: 800, lang: 'en-US', theme: 'dark' }];
const msgs = (x) => [{ messageId: 'm-1', text: x.one }, { messageId: 'm-2', text: x.two }, { messageId: 'm-3', text: x.three }];
const SCENES = {
  works: (x) => { const s = queueServer({ now: true, messages: msgs(x).slice(0, 2) }); s.tasks.push(s.task({ task: x.ask, request: x.ask, now: true, assistantOutput: { text: x.said, truncated: false } })); return s; },
  given: (x) => { const s = queueServer({ now: true, messages: msgs(x).slice(0, 1), added: [{ messageId: 'm-7', text: x.now, state: 'step' }] }); s.tasks.push(s.task({ task: x.ask, request: x.ask, assistantOutput: { text: x.said, truncated: false } })); return s; },
  stopped: (x) => { const s = queueServer({ held: 'stopped', messages: msgs(x) }); s.tasks.push(s.task({ task: x.ask, request: x.ask, status: 'cancelled', assistantOutput: { text: x.said, truncated: false } })); return s; },
  goes_on: (x) => { const s = queueServer(); s.tasks.push(s.task({ task: x.ask, request: x.ask, status: 'completed', result: { tools: 4 }, files: ['src/Header.tsx'], assistantOutput: { text: x.said, truncated: false } }), s.task({ task: x.one, request: x.one, continues: 't1', status: 'completed', result: { tools: 1 }, assistantOutput: { text: 'README.md', truncated: false } })); return s; },
  off: (x) => { const s = queueServer({ queue: false, goesOn: false }); s.tasks.push(s.task({ task: x.ask, request: x.ask, assistantOutput: { text: x.said, truncated: false } })); return s; },
};
async function mock(p, s) {
  s.project = 'garden'; s.name = 'Garden site';
  await p.route(/\/api\/workspace$/, async (route) => { const r = await route.fetch(); const w = await r.json(); w.projects = [{ ...w.projects[0], id: 'garden', name: 'Garden site', chats: [], files: [], memories: [], updatedAt: Date.now() }]; await route.fulfill({ response: r, json: w }); });
  await p.route(/\/api\/(code\/(tasks|active)|projects\/garden\/code.*)$/, (route) => { const u = new URL(route.request().url()); const b = route.request().postData(); const r = s.routes(u.pathname + u.search, route.request().method(), b ? JSON.parse(b) : undefined); return r ? route.fulfill({ json: r.body, status: r.status }) : route.continue(); });
}
(async () => {
  const server = spawn(process.execPath, [path.join(__dirname, 'v2-stub-server.cjs'), String(PORT)], { env: { ...process.env, QA_DIST: DIST, QA_CODE: '1', AGENTS_BACKEND: '1' }, stdio: 'ignore' });
  const browser = await chromium.launch(process.env.QA_CHROME_PATH ? { executablePath: process.env.QA_CHROME_PATH } : {});
  if (SHOTS) fs.mkdirSync(SHOTS, { recursive: true });
  try {
    for (let i = 0; i < 100; i++) { try { if ((await fetch(`${BASE}/api/ready`)).status < 500) break; } catch { /* not yet */ } await new Promise((r) => setTimeout(r, 100)); }
    // Each view is a browser context of its own, so they run side by side.
    await Promise.all(ME.map(async (v) => { for (const [scene, make] of Object.entries(SCENES)) {
      const x = v.lang === 'de-DE' ? DE : EN; const s = make(x); const at = `${v.name} ${scene}`;
      const ctx = await browser.newContext({ viewport: { width: v.w, height: v.h }, deviceScaleFactor: 2, hasTouch: !!v.touch, isMobile: !!v.touch, locale: v.lang, colorScheme: v.theme, reducedMotion: 'reduce' });
      await ctx.request.post(`${BASE}/api/auth/login/password`, { data: { username: 'qa-v2', password: 'qa-v2-password' } });
      const p = await ctx.newPage(); const errors = []; p.on('pageerror', (e) => errors.push(String(e))); await mock(p, s);
      await p.goto(`${BASE}/ui-v2.html#/code/garden/${s.tasks.at(-1).id}`); await p.waitForSelector('[data-code-box] textarea', { timeout: 15000 });
      await p.evaluate((t) => { const d = document.documentElement.dataset; d.theme = t; if (t === 'dark') d.oled = 'on'; }, v.theme);
      if (s.messages.length && s.queue) await p.waitForSelector('[data-message]', { timeout: 8000 });
      if (scene === 'works') await p.fill('[data-code-box] textarea', x.three);
      await p.waitForTimeout(400);
      if (SHOTS) await p.screenshot({ path: path.join(SHOTS, `${scene}-${v.name}.png`) });
      const m = await p.evaluate(() => {
        const box = (e) => { const r = e.getBoundingClientRect(); return { t: r.top, b: r.bottom, l: r.left, r: r.right, h: r.height, name: e.textContent || e.getAttribute('aria-label') }; };
        const all = (q) => [...document.querySelectorAll(q)];
        return { side: document.documentElement.scrollWidth - innerWidth, h: document.querySelector('[data-phone-tabs]')?.getBoundingClientRect().top || innerHeight, w: innerWidth, act: box(document.querySelector('.code-act')), talk: box(document.querySelector('.code-scroll')).h, waits: all('[data-message]').length, buttons: all('.code-queue button, .code-during button').map(box), cut: all('.code-queue button, .code-during button, .code-queue span').filter((e) => e.scrollWidth > e.clientWidth + 1 && e.clientWidth > 0).map((e) => e.textContent), queue: !!document.querySelector('[data-code-queue], [data-queue-it], [data-send-now]') };
      });
      check(m.side <= 0, `${at}: nothing sideways (${m.side})`); check(m.act.b <= m.h + 1 && m.act.t >= 0, `${at}: box and queue are in view (${Math.round(m.act.t)} to ${Math.round(m.act.b)} of ${m.h})`);
      check(m.talk >= 90, `${at}: the talk keeps room (${Math.round(m.talk)} px)`); check(m.buttons.every((b) => b.l >= 0 && b.r <= m.w + 1), `${at}: every button is within the width`); check(m.cut.length === 0, `${at}: no word is cut (${m.cut.join('|')})`);
      if (v.touch) { const small = m.buttons.filter((b) => b.h < 43.5); check(small.length === 0, `${at}: 44 px for a finger (${small.map((b) => `${b.name} ${b.h}`).join('|')})`); }
      if (scene === 'off') check(!m.queue, `${at}: nothing of it without the switch`); else check(m.waits === s.messages.length, `${at}: ${m.waits} of ${s.messages.length} wait on the page`);
      if (scene === 'works') { check(!!(await p.$('[data-send-now]')), `${at}: Send now is there`); await p.click('[data-queue-it]'); await p.waitForTimeout(500); check((await p.$$('[data-message]')).length === 3 && (await p.inputValue('[data-code-box] textarea')) === '', `${at}: queued, and the box is empty`);
        await p.click('[data-message="m-1"] [data-change]'); await p.waitForTimeout(200); if (SHOTS) await p.screenshot({ path: path.join(SHOTS, `change-${v.name}.png`) }); }
      check(errors.length === 0, `${at}: no page error ${errors.join(' ')}`); await ctx.close();
    } }));
  } finally { await browser.close(); server.kill(); }
  console.log(failed ? `${failed} failed` : 'all passed'); process.exit(failed ? 1 : 0);
})().catch((e) => { console.log(`FAIL: ${e.stack}`); process.exit(1); });
