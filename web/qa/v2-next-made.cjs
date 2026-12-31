#!/usr/bin/env node
// "What she made" in the next front end (src/v2/next/menu/made/AllSheMade.tsx) in a real browser, on the stub server with Novie's made-up door: the list from the newest on, older ones by a press, a file
// that opens and is saved as in the talk, one that is gone, a task it came from; nothing is fetched before he presses, and nothing of it is kept in the browser. With pictures.
'use strict';
const fs = require('node:fs');
const path = require('node:path');
const { spawn } = require('node:child_process');
const { takePort } = require('./ports.cjs');
const { LEMON } = require('../../rs/contracts/novie-door/made-up-door.cjs');

const DIST = path.resolve(process.env.QA_DIST || path.join(__dirname, '..', 'dist'));
const OUT = path.resolve(process.env.QA_SHOTS || path.join(__dirname, '..', 'qa-out', 'v2-next-made'));
const { chromium } = require(process.env.PLAYWRIGHT_MODULE || 'playwright');
let failed = 0, passed = 0;
const check = (ok, what, seen) => { if (ok) passed += 1; else failed += 1; console.log(`${ok ? 'PASS' : 'FAIL'} ${what}${ok || seen === undefined ? '' : `: ${JSON.stringify(seen)}`}`); return ok; };
const wait = (ms) => new Promise((r) => { setTimeout(r, ms); });
const SIZES = { '390-en': { w: 390, h: 844, locale: 'en-GB', phone: true }, '320-de': { w: 320, h: 568, locale: 'de-DE', phone: true }, '320-de-200': { w: 320, h: 640, locale: 'de-DE', phone: true, letters: 200 }, '1440-en': { w: 1440, h: 900, locale: 'en-GB' }, '390-light': { w: 390, h: 844, locale: 'en-GB', phone: true, light: true } };
const NAMES = { 'en-GB': { older: /Show older ones/, gone: /This file is gone/, task: /Open the task/ }, 'de-DE': { older: /Ältere zeigen/, gone: /nicht mehr|weg|gibt es/, task: /Aufgabe öffnen/ } };

async function one(browser, name, how) {
  const port = takePort(), base = `http://localhost:${port}`, says = NAMES[how.locale];
  const child = spawn(process.execPath, [path.join(__dirname, 'v2-stub-server.cjs'), String(port)], { env: { ...process.env, QA_DIST: DIST, QA_NOVIE_TAB: '1', QA_TRY_NEW: '1', QA_NEXT: '1' }, stdio: 'ignore' });
  const door = async (set) => (await fetch(`${base}/api/qa-novie-tab`, { method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify(set ? { set } : {}) })).json();
  let ctx, page; const shot = async (n) => { fs.mkdirSync(OUT, { recursive: true }); await page.screenshot({ path: path.join(OUT, `${name}-${n}.png`) }); };
  try {
    for (let i = 0; i < 120; i += 1) { try { if ((await fetch(`${base}/api/ready`)).status < 500) break; } catch { /* not yet */ } await wait(100); }
    const at = (n) => new Date(Date.UTC(2026, 11, 28, 9, n)).toISOString(), many = Array.from({ length: 30 }, (_, i) => ({ name: `seed list ${i + 1}.txt`, data: `Beans ${i + 1}` }));
    await door({ history: [{ message: 'm_1', at: at(1), who: 'novie', text: 'The lists.', cut: false, pictures: 0 }, { message: 'm_2', at: at(9), who: 'novie', text: 'And the plan.', cut: false, pictures: 0 }] });
    await door({ attached: [{ message: 'm_1', files: many }] }); await door({ forgetMade: true });
    await door({ attached: [{ message: 'm_2', files: [{ name: 'lemon.png', base64: LEMON.toString('base64') }, { name: 'lemon.svg', data: '<svg viewBox="0 0 120 80"><rect width="120" height="80" fill="#241830"/><ellipse cx="58" cy="40" rx="34" ry="22" fill="#ffd428"/></svg>' }, { name: 'plan.pdf', data: '%PDF-1.7\nmade up\n' }, { name: 'a plan for the whole balcony with a rather long name.md', data: '# Balcony\n\n- Water the lemon tree\n' }] }] });
    ctx = await browser.newContext({ viewport: { width: how.w, height: how.h }, isMobile: !!how.phone, hasTouch: !!how.phone, colorScheme: how.light ? 'light' : 'dark', locale: how.locale, reducedMotion: 'reduce', deviceScaleFactor: 2, acceptDownloads: true });
    if (!(await ctx.request.post(`${base}/api/auth/login/password`, { data: { username: 'qa-v2', password: 'qa-v2-password' } })).ok()) throw new Error('login failed');
    await ctx.request.put(`${base}/api/account/preferences`, { data: { locale: how.locale } });
    const { user } = await (await ctx.request.get(`${base}/api/auth/session`)).json(); await ctx.addInitScript((id) => { try { localStorage.setItem(`noevia.v2.tryNew.tasks.${id}`, 'true'); } catch { /* no storage */ } }, user.id);
    await ctx.addInitScript(({ light, letters }) => { try { localStorage.setItem('noevia.v2.themeNext', JSON.stringify(light ? 'light' : 'dark')); } catch { /* no storage */ } if (letters) { const set = () => { document.documentElement.style.fontSize = `${letters}%`; }; if (document.documentElement) set(); else document.addEventListener('DOMContentLoaded', set); } }, how);
    page = await ctx.newPage(); page.setDefaultTimeout(10000); const errors = [], asked = []; page.on('pageerror', (e) => errors.push(e.message)); page.on('request', (r) => { if (/novie-tab\/made/.test(r.url())) asked.push(r.url().split('/novie-tab/')[1]); });
    const cdp = await ctx.newCDPSession(page), { key } = await door(); await cdp.send('WebAuthn.enable');
    const { authenticatorId } = await cdp.send('WebAuthn.addVirtualAuthenticator', { options: { protocol: 'ctap2', transport: 'internal', hasResidentKey: true, hasUserVerification: true, isUserVerified: true, automaticPresenceSimulation: true } });
    await cdp.send('WebAuthn.addCredential', { authenticatorId, credential: { credentialId: Buffer.from(key.id, 'base64url').toString('base64'), isResidentCredential: false, rpId: 'localhost', privateKey: key.privateKey, signCount: 0 } });
    await page.goto(`${base}/ui-next.html#/agents/more/made`); const list = page.locator('.nxm-made'), unlock = page.locator('[data-novie-unlock]');
    await unlock.or(list).first().waitFor({ timeout: 15000 }); if (await unlock.count()) { check(await list.count() === 0 && !/seed list|plan/.test(await page.locator('main').innerText()), `${name}: locked, nothing of it is drawn`); await unlock.first().click({ timeout: 3000 }).catch(() => {}); }
    await list.waitFor(); await wait(500); await shot('1-list');
    const names = () => page.locator('.nxm-made > li bdi').allTextContents(); let all = await names(); check(all.length === 30 && /plan for the whole/.test(all[0]) && all[2] === 'lemon.svg' && all[3] === 'lemon.png' && all[4] === 'seed list 30.txt', `${name}: the newest first, thirty of them`, all.slice(0, 4));
    check(asked.every((x) => x.startsWith('made-all')), `${name}: no file is fetched before he presses`, asked);
    const fits = async (what) => { const l = await page.evaluate((finger) => { const own = [...document.querySelectorAll('.nx-page a, .nx-page button')].filter((e) => e.getClientRects().length), r = (e) => e.getBoundingClientRect(); return { over: document.documentElement.scrollWidth - innerWidth, out: own.filter((e) => r(e).right > innerWidth + 1 || r(e).left < -1).length, small: finger ? own.filter((e) => r(e).height < 43.5 || r(e).width < 43.5).map((e) => `${(e.getAttribute('aria-label') || e.innerText).slice(0, 24)} ${Math.round(r(e).width)}x${Math.round(r(e).height)}`) : [] }; }, !!how.phone); check(l.over <= 0 && !l.out && !l.small.length, `${name}: ${what}: nothing sideways, everything large enough`, l); };
    await fits('the list');
    // "Show pictures": only then, only the picture, small, and gone again with a press and when he leaves.
    const pictures = page.locator('[data-next-made-pictures]'), small = page.locator('.nxm-art-small'), files = () => asked.filter((x) => x.startsWith('made?'));
    await pictures.click(); await page.locator('.nxm-made > li').nth(3).scrollIntoViewIfNeeded(); await small.waitFor(); const drawn = await small.evaluate((e) => ({ w: e.naturalWidth, src: e.src.slice(0, 22), box: Math.round(e.getBoundingClientRect().width) }));
    check(await small.count() === 1 && drawn.w > 0 && drawn.w <= 480 && drawn.src === 'data:image/jpeg;base64' && drawn.box > 100, `${name}: his press for pictures shows the one there is, small`, drawn); check(files().length === 1, `${name}: and fetches only that one`, files().length); await fits('with pictures'); await shot('1-pictures');
    await pictures.scrollIntoViewIfNeeded(); await pictures.click(); check(await small.count() === 0, `${name}: a second press takes them away`); await pictures.click(); await page.locator('.nxm-made > li').nth(3).scrollIntoViewIfNeeded(); await small.waitFor();
    await page.evaluate(() => { location.hash = '#/agents'; }); await list.waitFor({ state: 'detached' }); await page.evaluate(() => { location.hash = '#/agents/more/made'; }); await list.waitFor(); await wait(400); check(await small.count() === 0 && await pictures.getAttribute('data-next-made-pictures') === 'off', `${name}: they are for this visit only`);
    const more = page.locator('[data-next-made-more]'); check(says.older.test(await more.innerText()), `${name}: older ones by a press`); await more.scrollIntoViewIfNeeded(); await more.click(); await more.waitFor({ state: 'detached' }); all = await names(); check(all.length === 34 && all.at(-1) === 'seed list 1.txt', `${name}: and then the rest`, all.length);
    const gone = page.locator('.nxm-made > li').last(); await gone.scrollIntoViewIfNeeded(); check(says.gone.test(await gone.innerText()) && await gone.locator('[aria-disabled="true"]').count() >= 1, `${name}: one that is gone says so, and can't be pressed`, await gone.innerText()); await fits('its end'); await shot('2-end');
    const first = page.locator('.nxm-made > li').first(); await first.scrollIntoViewIfNeeded(); await first.locator('.nt-made-look').click(); await page.locator('[data-novie-made-open="here"]').waitFor(); check(/Water the lemon tree/.test(await page.locator('.nt-made-words').innerText()), `${name}: it opens as in the talk`); await shot('3-open');
    const [file] = await Promise.all([page.waitForEvent('download'), page.locator('[data-novie-made-open] [data-novie-made-save]').click()]); check(/rather long name\.md$/.test(file.suggestedFilename()), `${name}: and is saved under its name`, file.suggestedFilename());
    await page.keyboard.press('Escape'); await page.locator('[data-novie-made-open]').waitFor({ state: 'detached' });
    const kept = await page.evaluate(async () => JSON.stringify([{ ...localStorage }, { ...sessionStorage }, await Promise.all((await caches.keys()).map(async (k) => (await (await caches.open(k)).keys()).map((r) => r.url))), await indexedDB.databases?.()])); check(!/seed list|lemon|balcony|made-all|made=/.test(kept), `${name}: nothing of it is kept in the browser`);
    // One from a task leads to that task.
    if (name === '390-en' || name === '320-de') {
      await page.evaluate(() => { location.hash = '#/agents/our-tasks'; }); const box = page.locator('[data-task-box="new"] textarea');
      await box.waitFor(); {
        await box.fill('#files for the balcony'); await page.locator('[data-task-send]').click(); let mine; for (let i = 0; i < 80 && !(mine = (await door()).tasks.find((x) => /#files/.test(x.title) && x.state === 'ready')?.task); i += 1) await wait(150);
        await page.evaluate(() => { location.hash = '#/agents/more/made'; }); await page.locator('.nxm-made > li').first().waitFor(); check((await names())[0] === 'seeds.bin', `${name}: what came from a task is first`); await page.locator('.nxm-made > li').first().locator('.nt-made-look').click(); const way = page.locator('[data-novie-made-open] [data-next-made-task]').first(); await way.waitFor(); check(says.task.test(await way.innerText()), `${name}: and says which task inside`); await fits('with a task'); await shot('4-task'); await way.click(); await wait(400); check(new URL(page.url()).hash === `#/agents/our-tasks/${mine}`, `${name}: and leads there`, page.url());
      }
    }
    // Her door can't be reached: that is said, and nothing else.
    await door({ away: true, gone: true }); await page.goto('about:blank'); await page.goto(`${base}/ui-next.html#/agents/more/made`); await wait(2500); check(!/hasn.t given|noch keine Datei/.test(await page.locator('body').innerText()), `${name}: out of reach it never says "nothing yet"`); await shot('5-away');
    check(!errors.length, `${name}: no page error`, errors);
  } catch (e) { check(false, `${name}: ${String(e.message).split('\n')[0]}`); if (page) await shot('broken').catch(() => {}); } finally { await ctx?.close().catch(() => {}); child.kill(); }
}

(async () => {
  const browser = await chromium.launch(process.env.QA_CHROME_PATH ? { executablePath: process.env.QA_CHROME_PATH } : {}), jobs = Object.entries(SIZES);
  try { await Promise.all(Array.from({ length: 3 }, async () => { while (jobs.length) await one(browser, ...jobs.shift()); })); } finally { await browser.close(); }
  console.log(`SUMMARY: ${passed} passed, ${failed} failed`); process.exit(failed ? 1 : 0);
})();
