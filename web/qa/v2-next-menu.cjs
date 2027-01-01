#!/usr/bin/env node
// Her menu's pages in the next front end, at /next on the stub server with Novie's made-up door: every page on a phone and on a computer, what it says, that nothing is cut or too small for a
// thumb, and Back. With pictures.
'use strict';
const fs = require('node:fs');
const path = require('node:path');
const { spawn } = require('node:child_process');
const { takePort } = require('./ports.cjs');

const DIST = path.resolve(process.env.QA_DIST || path.join(__dirname, '..', 'dist'));
const OUT = path.resolve(process.env.QA_SHOTS || path.join(__dirname, '..', '..', 'reports', 'next-menu'));
const { chromium } = require(process.env.PLAYWRIGHT_MODULE || 'playwright-core');
const DOOR = 'https://code.example';
let failed = 0, passed = 0;
const check = (ok, what, seen) => { if (ok) passed += 1; else failed += 1; console.log(`${ok ? 'PASS' : 'FAIL'}: ${what}${ok || seen === undefined ? '' : ` ${JSON.stringify(seen)}`}`); return ok; };
const PAGES = [
  ['code', 'agents/more/code', '[data-next-page="code"]', /Open your coding app[\s\S]*Code as today/], ['search', 'agents/more/search', '[data-next-page="search"]', /Never the Diary\./],
  ['made', 'agents/more/made', '[data-next-page="made"]', /Make[\s\S]*His[\s\S]*From the old agents, not Novie’s[\s\S]*Hers[\s\S]*hasn’t given you a file yet\./], ['earlier', 'agents/more/earlier', '[data-next-page="earlier"]', /Earlier[\s\S]*a model/],
  ['channels', 'agents/more/channels', '[data-next-page="channels"]', /New channel[\s\S]*ops/], ['channel', 'agents/channels/ops', '[data-next-channel-note]', /The old agents answer here, not Novie\./],
  ['screen', 'workspace/novie-computer', '[data-novie-computer]', /./], ['place', 'workspace/novies-place', '[data-workspace-sandbox]', /./], ['projects', 'projects', 'main', /QA HomeLab/], ['settings', 'settings', '[data-side-body="settings"], [data-settings-group-btn], [role="dialog"]', /Appearance/], ['code-today', 'code', '[data-code-page], .code-note', /./],
];

async function walk(browser, at, phone) {
  const port = takePort(), base = `http://localhost:${port}`;
  const child = spawn(process.execPath, [path.join(__dirname, 'v2-stub-server.cjs'), String(port)], { env: { ...process.env, QA_DIST: DIST, AGENTS_BACKEND: '1', QA_AGENT_STATES: '1', QA_CODE: '1', QA_TRY_NEW: '1', QA_NEXT: '1', QA_NOVIE_TAB: '1', QA_NOVIE_SCREEN: 'live', QA_WORKSPACES: 'novies-place', QA_FRAMING: '1' }, stdio: 'ignore' });
  let ctx;
  try {
    for (let i = 0; i < 100; i += 1) { try { if ((await fetch(`${base}/api/ready`)).status < 500) break; } catch { /* not up yet */ } await new Promise((r) => setTimeout(r, 100)); }
    ctx = await browser.newContext({ viewport: phone ? { width: 390, height: 844 } : { width: 1440, height: 900 }, isMobile: phone, hasTouch: phone, deviceScaleFactor: phone ? 2 : 1, colorScheme: 'dark', reducedMotion: 'reduce', locale: 'en-GB' });
    await ctx.request.post(`${base}/api/auth/login/password`, { data: { username: 'qa-v2', password: 'qa-v2-password' } });
    // Two results of the old agents, so that the page has something to show.
    await ctx.route(/\/api\/agents\/outputs/, (r) => r.fulfill({ json: { outputs: [{ id: 'o1', runId: 'r1', kind: 'briefing', title: 'Morning brief', points: ['The seed calendar is ready', 'Two packets are still missing'], createdAt: Date.now() - 3600000 }, { id: 'o2', runId: 'r2', kind: 'update', title: 'A longer look at the beds by the fence', body: 'The soil by the fence is dry. Beans would do well there, tomatoes would not. Water it on two evenings before anything is planted.', points: [], createdAt: Date.now() - 86400000 }] } }));
    const page = await ctx.newPage(); page.on('pageerror', (e) => check(false, `${at}: page error ${String(e).slice(0, 160)}`));
    const { key } = await (await fetch(`${base}/api/qa-novie-tab`, { method: 'POST', headers: { 'content-type': 'application/json' }, body: '{}' })).json(), cdp = await ctx.newCDPSession(page);
    await cdp.send('WebAuthn.enable');
    const { authenticatorId } = await cdp.send('WebAuthn.addVirtualAuthenticator', { options: { protocol: 'ctap2', transport: 'internal', hasResidentKey: true, hasUserVerification: true, isUserVerified: true, automaticPresenceSimulation: true } });
    await cdp.send('WebAuthn.addCredential', { authenticatorId, credential: { credentialId: Buffer.from(key.id, 'base64url').toString('base64'), isResidentCredential: false, rpId: 'localhost', privateKey: key.privateKey, signCount: 0 } });
    await page.goto(`${base}/next#/agents`); await page.locator('[data-nav="next"]').waitFor({ timeout: 20000 }); await page.waitForTimeout(900);
    const lock = page.locator('[data-novie-unlock]'); if (await lock.count()) { /* She may open by herself just now, and the button goes. */ await lock.last().click({ timeout: 3000 }).catch(() => {}); } await page.locator('[data-novie-tab="open"]').first().waitFor({ timeout: 15000 }); await page.waitForTimeout(600);
    for (const [name, hash, there, says] of PAGES) {
      await page.evaluate((h) => { location.hash = `#/${h}`; }, hash);
      if (!check(await page.locator(there).first().waitFor({ timeout: 8000 }).then(() => true, () => false), `${at}: ${name}: its page stands`, await page.evaluate(() => location.hash))) { await page.screenshot({ path: path.join(OUT, `${name}-${at}.png`) }); continue; }
      await page.waitForTimeout(700); await page.screenshot({ path: path.join(OUT, `${name}-${at}.png`) });
      const l = await page.evaluate(() => {
        const box = document.querySelector('[data-side-body="settings"]') ?? document.querySelector('[role="dialog"]') ?? document.querySelector('main'), seen = (e) => e.getClientRects().length > 0 && !e.closest('[inert],[aria-hidden="true"]');
        const own = [...document.querySelectorAll('.nx-page a, .nx-page button, .nx-page input, .nx-page select, .nx-under a, .nx-under summary')].filter(seen);
        return { text: box.innerText, over: document.documentElement.scrollWidth - innerWidth, small: own.filter((e) => { const r = e.getBoundingClientRect(); return r.height < 43.5 || r.width < 43.5; }).map((e) => `${(e.getAttribute('aria-label') || e.innerText || e.tagName).trim().slice(0, 24)} ${Math.round(e.getBoundingClientRect().width)}x${Math.round(e.getBoundingClientRect().height)}`),
          out: own.filter((e) => e.getBoundingClientRect().right > innerWidth + 1).map((e) => e.innerText.slice(0, 24)), marks: [...document.querySelectorAll('.nx-page .nx-mark[data-state]')].map((e) => e.dataset.state) };
      });
      check(says.test(l.text), `${at}: ${name}: says what it is`, l.text.slice(0, 200)); check(l.over <= 0 && l.out.length === 0, `${at}: ${name}: nothing is wider than the window`, l);
      if (phone) check(l.small.length === 0, `${at}: ${name}: big enough for a thumb`, l.small);
      if (['search', 'made', 'earlier'].includes(name)) check(l.marks.length === 0, `${at}: ${name}: no colour that would mean a task`, l.marks);
    }
    // Code's first row, both ways: with the door open it leads there in this tab and Back returns; with it shut it says so and is nothing to press.
    let open = true; const left = [];
    await ctx.route(`${DOOR}/**`, (r) => { left.push(r.request().url()); return r.fulfill({ contentType: 'text/html', body: '<h1>The coding app</h1>' }); });
    await ctx.route(/\/api\/features(\?|$)/, async (r) => { const res = await r.fetch(), body = await res.json(); if (open) body.continue = { origin: DOOR }; else delete body.continue; await r.fulfill({ response: res, json: body }); });
    for (const state of ['on', 'off']) {
      open = state === 'on'; await page.goto(`${base}/next#/agents/more/code`); await page.reload(); const row = page.locator(`[data-next-code-door="${state}"]`);
      if (!check(await row.waitFor({ timeout: 10000 }).then(() => true, () => false), `${at}: code: the door is ${state}, and the row says so`, await page.locator('[data-next-code-door]').evaluateAll((e) => e.map((x) => x.dataset.nextCodeDoor)))) continue;
      await page.waitForTimeout(500); await page.screenshot({ path: path.join(OUT, `code-door-${state}-${at}.png`) });
      if (!open) { check(await row.locator('a, button').count() === 0 && await row.evaluate((e) => !e.closest('a, button')), `${at}: code: the shut door is nothing to press`); continue; }
      const h = (await row.boundingBox())?.height ?? 0; check(h >= 43.5, `${at}: code: the open door is big enough for a thumb`, h);
      await row.click(); await page.waitForURL(`${DOOR}/**`, { timeout: 8000 }).catch(() => {}); check(page.url() === `${DOOR}/_door/start` && ctx.pages().length === 1, `${at}: code: a press leads to the coding app, in this tab`, [page.url(), left, ctx.pages().length]);
      await page.goBack(); check(await row.waitFor({ timeout: 10000 }).then(() => true, () => false), `${at}: code: and Back leads to the Code page`, page.url());
    }
    // Search: opens with Go to (quick places) and Recent (live chats), zero Diary content rows, and input focused via Cmd/Ctrl+K;
    // then the first hit has its ground, and the ring only comes with an arrow key.
    await page.keyboard.press('Control+k'); await page.locator('[data-next-search-input]').waitFor(); await page.locator('[data-next-search-hit^="chat:"]').first().waitFor({ timeout: 5000 }); await page.waitForTimeout(300);
    const emptyState = await page.evaluate(() => {
      const input = document.querySelector('[data-next-search-input]');
      const keys = [...document.querySelectorAll('[data-next-search-hit]')].map((e) => e.getAttribute('data-next-search-hit') || '');
      const hasGoTo = !!document.querySelector('#next-search-results [role="group"][aria-label="Go to"]') && keys.includes('new-chat') && keys.includes('settings') && keys.some((k) => k.startsWith('place:'));
      const hasRecent = !!document.querySelector('#next-search-results [role="group"][aria-label="Recent"]') && keys.includes('chat:qa-c1') && keys.includes('chat:qa-c2') && !keys.includes('chat:qa-c3');
      const allowedKey = (k) => /^(new-chat|new-task|settings|place:[a-z0-9-]+|chat:.+)$/.test(k);
      const diaryRows = keys.filter((k) => !allowedKey(k) || (k !== 'place:diary' && /diary/i.test(k)));
      const diaryFetches = performance.getEntriesByType('resource').map((e) => e.name).filter((u) => /\/api\/diary(\/|\?|$)/.test(u));
      const focused = !!input && document.activeElement === input;
      const expanded = input?.getAttribute('aria-expanded') === 'true';
      const moved = !!document.querySelector('#next-search-results')?.hasAttribute('data-moved');
      return { hasGoTo, hasRecent, diaryRows, diaryFetches, focused, expanded, moved, hash: location.hash, count: keys.length };
    });
    check(emptyState.hash === '#/agents/more/search' && emptyState.hasGoTo && emptyState.hasRecent && emptyState.diaryRows.length === 0 && emptyState.diaryFetches.length === 0 && emptyState.focused && emptyState.expanded && !emptyState.moved, `${at}: search: initial list shows quick places and recent chats, zero Diary rows, input focused`, emptyState);
    const ring = () => page.evaluate(() => { const r = document.querySelector('[data-next-search-hit][aria-selected="true"]'); return r ? getComputedStyle(r, '::before').outlineStyle : null; });
    await page.locator('[data-next-search-input]').fill('grocery'); await page.locator('[data-next-search-hit]').first().waitFor({ timeout: 5000 }); await page.mouse.move(2, 2); const before = await ring(); await page.locator('[data-next-search-input]').press('ArrowDown'); const after = await ring();
    check(before === 'none' && after === 'solid', `${at}: search: the ring comes with the first arrow key, not before`, [before, after]); await page.locator('[data-next-search-input]').fill('');
    // What opens her begins under the picture, as Search does. The first thing's own margin counts here (Search's field 8 px, the line there 4).
    const tops = []; for (const h of ['#/agents/more/search', '#/agents/more/opens']) { await page.evaluate((x) => { location.hash = x; }, h); await page.waitForTimeout(1500); tops.push(await page.evaluate(() => Math.round([...document.querySelectorAll('main .nx-page')].find((e) => e.getClientRects().length).getBoundingClientRect().top))); }
    check(Math.abs(tops[0] - tops[1]) <= 4 && tops[0] > 150, `${at}: what opens her begins as low as Search`, tops);
    await page.evaluate(() => { location.hash = '#/agents/more/search'; }); const field = page.locator('[data-next-search-input]'); await field.waitFor(); await field.fill('grocery'); await page.locator('[data-next-search-hit]').first().waitFor({ timeout: 5000 });
    check(await page.evaluate(() => { const r = [...document.querySelectorAll('[data-next-search-hit]')], bg = (e) => getComputedStyle(e).backgroundColor, on = r.find((e) => e.getAttribute('aria-selected') === 'true'); return !!on && (r.length < 2 || bg(on) !== bg(r.find((e) => e !== on))); }), `${at}: search: the chosen row can be seen`);
    await page.screenshot({ path: path.join(OUT, `search-found-${at}.png`) });
    check(await field.evaluate((e) => { const on = getComputedStyle(e).boxShadow; e.blur(); return on !== getComputedStyle(e).boxShadow; }), `${at}: search: it shows that the keyboard is in the field`);
    await page.evaluate(() => { location.hash = '#/diary'; }); await page.waitForTimeout(500); await page.evaluate(() => { location.hash = '#/agents/more/channels/ops'; }); await page.waitForTimeout(700);
    check(await page.evaluate(() => location.hash) === '#/agents/channels/ops', `${at}: an address of a channel under her menu leads to it`); await page.goBack(); await page.waitForTimeout(500);
    check(await page.evaluate(() => location.hash) === '#/diary', `${at}: and Back leads where he came from`, await page.evaluate(() => location.hash));
  } catch (e) { check(false, `${at}: stopped: ${String(e.message).split('\n')[0]}`); } finally { child.kill(); await ctx?.close().catch(() => {}); }
}

(async () => {
  fs.mkdirSync(OUT, { recursive: true });
  const browser = await chromium.launch(process.env.QA_CHROME_PATH ? { executablePath: process.env.QA_CHROME_PATH } : {});
  try { await Promise.all([walk(browser, 'phone', true), walk(browser, 'computer', false)]); } finally { await browser.close(); }
  console.log(`${passed} passed, ${failed} failed`); process.exit(failed ? 1 : 0);
})();
