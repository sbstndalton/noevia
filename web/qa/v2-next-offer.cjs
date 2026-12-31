#!/usr/bin/env node
// Part A browser QA: "Shall I make this a task?" card on /next in a real browser (320-de-200, 390-en, 390-light, 1440-en).
// Uses made-up data and intercepts /api/chat/task-offer (since the feature is off by default on the stub server).
'use strict';
const fs = require('node:fs');
const path = require('node:path');
const { spawn } = require('node:child_process');
const { takePort } = require('./ports.cjs');

const DIST = path.resolve(process.env.QA_DIST || path.join(__dirname, '..', 'dist'));
const OUT = path.resolve(process.env.QA_SHOTS || path.join(__dirname, '..', 'qa-out', 'v2-next-offer'));
const { chromium } = require(process.env.PLAYWRIGHT_MODULE || 'playwright');

let failed = 0, passed = 0;
const check = (ok, what, seen) => { if (ok) passed += 1; else failed += 1; console.log(`${ok ? 'PASS' : 'FAIL'} ${what}${ok || seen === undefined ? '' : `: ${JSON.stringify(seen)}`}`); return ok; };
const wait = (ms) => new Promise((r) => { setTimeout(r, ms); });

const SIZES = {
  '390-en': { w: 390, h: 844, locale: 'en-GB', phone: true },
  '390-light': { w: 390, h: 844, locale: 'en-GB', phone: true, light: true },
  '320-de-200': { w: 320, h: 640, locale: 'de-DE', phone: true, letters: 200 },
  '1440-en': { w: 1440, h: 900, locale: 'en-GB' },
};

const NAMES = {
  'en-GB': { from: 'Noevia · Not from Novie', title: 'Shall I make this a task?', who: 'Novie', get: 'An answer in Tasks', start: 'Start', dismiss: 'Just talking' },
  'de-DE': { from: 'Noevia · Nicht von Novie', title: 'Soll ich daraus eine Aufgabe machen?', who: 'Novie', get: 'Eine Antwort in Aufgaben', start: 'Starten', dismiss: 'Nur geredet' },
};

async function openChat(browser, how, offerHandler, featureFlag = true) {
  const port = takePort(), base = `http://localhost:${port}`;
  const child = spawn(process.execPath, [path.join(__dirname, 'v2-stub-server.cjs'), String(port)], { env: { ...process.env, QA_DIST: DIST, QA_NOVIE_TAB: '1', QA_TRY_NEW: '1', QA_NEXT: '1' }, stdio: 'ignore' });
  const door = async (set) => (await fetch(`${base}/api/qa-novie-tab`, { method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify(set ? { set } : {}) })).json();
  for (let i = 0; i < 120; i += 1) { try { if ((await fetch(`${base}/api/ready`)).status < 500) break; } catch { /* not yet */ } await wait(100); }
  const at = (m) => new Date(Date.UTC(2026, 11, 30, 10, m)).toISOString();
  await door({ history: [{ message: 'm_1', at: at(1), who: 'him', text: 'Good morning', cut: false, pictures: 0 }, { message: 'm_2', at: at(2), who: 'novie', text: 'Morning! What would you like to work on today?', cut: false, pictures: 0 }] });

  const ctx = await browser.newContext({ viewport: { width: how.w, height: how.h }, isMobile: !!how.phone, hasTouch: !!how.phone, colorScheme: how.light ? 'light' : 'dark', locale: how.locale, reducedMotion: 'reduce', deviceScaleFactor: 2 });
  if (!(await ctx.request.post(`${base}/api/auth/login/password`, { data: { username: 'qa-v2', password: 'qa-v2-password' } })).ok()) throw new Error('login failed');
  await ctx.request.put(`${base}/api/account/preferences`, { data: { locale: how.locale } });
  const { user } = await (await ctx.request.get(`${base}/api/auth/session`)).json();
  await ctx.addInitScript(({ id, light, letters }) => {
    try {
      localStorage.setItem(`noevia.v2.tryNew.tasks.${id}`, 'true');
      localStorage.setItem('noevia.v2.themeNext', JSON.stringify(light ? 'light' : 'dark'));
      localStorage.setItem('noevia.v2.dots', JSON.stringify(true));
    } catch { /* no storage */ }
    if (letters) {
      const set = () => { document.documentElement.style.fontSize = `${letters}%`; };
      if (document.documentElement) set(); else document.addEventListener('DOMContentLoaded', set);
    }
  }, { id: user.id, light: !!how.light, letters: how.letters || 0 });

  const page = await ctx.newPage(); page.setDefaultTimeout(12000);
  const errors = [], offerCalls = [], taskPosts = [];
  page.on('pageerror', (e) => errors.push(e.message));
  page.on('request', (r) => {
    if (r.method() === 'POST' && /\/api\/novie-tab\/task(\?|$)/.test(r.url())) taskPosts.push(r.postData() || '');
  });
  await page.route('**/api/features', async (route) => {
    const resp = await route.fetch();
    const body = await resp.json();
    const flags = { ...(body && body.flags ? body.flags : {}) };
    if (featureFlag === 'missing') delete flags.taskOffer;
    else flags.taskOffer = featureFlag;
    await route.fulfill({ response: resp, json: { ...body, flags } });
  });
  await page.route('**/api/chat/task-offer', async (route) => {
    offerCalls.push(route.request().postData() || '');
    await offerHandler(route);
  });

  const cdp = await ctx.newCDPSession(page), { key } = await door();
  await cdp.send('WebAuthn.enable');
  const { authenticatorId } = await cdp.send('WebAuthn.addVirtualAuthenticator', { options: { protocol: 'ctap2', transport: 'internal', hasResidentKey: true, hasUserVerification: true, isUserVerified: true, automaticPresenceSimulation: true } });
  await cdp.send('WebAuthn.addCredential', { authenticatorId, credential: { credentialId: Buffer.from(key.id, 'base64url').toString('base64'), isResidentCredential: false, rpId: 'localhost', privateKey: key.privateKey, signCount: 0 } });

  await page.goto(`${base}/ui-next.html#/agents`);
  const unlock = page.locator('[data-novie-unlock]'), box = page.locator('[data-novie-box]');
  await unlock.or(box).first().waitFor({ timeout: 15000 });
  if (await unlock.count()) await unlock.first().click({ timeout: 3000 }).catch(() => {});
  await box.waitFor({ timeout: 15000 });
  await wait(400);
  return { child, ctx, page, door, errors, offerCalls, taskPosts, base };
}

async function runSize(browser, name, how) {
  const says = NAMES[how.locale];
  const wantTheme = how.light ? 'light' : 'dark';
  const shot = async (page, tag) => {
    const gotTheme = await page.evaluate(() => document.documentElement.dataset.theme);
    check(gotTheme === wantTheme, `${name} (${tag}): theme is ${wantTheme}`, gotTheme);
    fs.mkdirSync(OUT, { recursive: true });
    await page.screenshot({ path: path.join(OUT, `offer-${name}-${tag}.png`) });
  };
  const s = await openChat(browser, how, async (route) => {
    await route.fulfill({
      status: 200,
      contentType: 'application/json',
      body: JSON.stringify({
        suggestTask: true,
        shouldPlan: true,
        reasonCode: 'multi_step',
        readOnlyPlanCeiling: true,
        offer: { title: 'Compare two backup plans', helpers: 'research', outcome: 'Drafts a read-only plan.', actions: ['start', 'plan_first', 'just_talking'] },
      }),
    });
  });
  try {
    // History alone never triggers task-offer.
    check(s.offerCalls.length === 0, `${name}: opening old history sends no task-offer request`, s.offerCalls.length);
    const box = s.page.locator('[data-novie-box]');
    await box.fill('Compare two backup plans for the home shelf');
    await box.press('Enter');
    const card = s.page.locator('[data-next-offer="shown"]');
    await card.waitFor({ timeout: 10000 });
    await wait(250);
    await shot(s.page, 'card');

    const text = await card.innerText();
    check(text.includes(says.from), `${name}: marks offer as from Noevia, not Novie`, text);
    check(text.includes(says.title), `${name}: card title matches prototype`, text);
    check(text.includes(says.who) && text.includes(says.get), `${name}: truthful Who: Novie and You get`, text);
    check(!/research help|code help|focused lookup|recherche-hilfe|code-hilfe/i.test(text), `${name}: promises no fake helper`, text);
    check(text.includes('Compare two backup plans'), `${name}: card shows offer title`);
    check(!/plan first|zuerst planen/i.test(text), `${name}: Plan first is omitted while server lacks plan mode`, text);
    check(s.taskPosts.length === 0, `${name}: nothing becomes a task without his press`, s.taskPosts.length);

    const geom = await s.page.evaluate((phone) => {
      const cardEl = document.querySelector('[data-next-offer="shown"]');
      const btns = [...cardEl.querySelectorAll('button')].map((b) => {
        const r = b.getBoundingClientRect();
        return { text: b.innerText.trim(), w: Math.round(r.width), h: Math.round(r.height), out: r.right > innerWidth + 1 || r.left < -1 };
      });
      return { over: document.documentElement.scrollWidth - innerWidth, btns, phone };
    }, !!how.phone);
    check(geom.over <= 0, `${name}: no horizontal overflow`, geom.over);
    check(geom.btns.length === 2, `${name}: exactly Start and Just talking buttons`, geom.btns.length);
    if (how.phone) check(geom.btns.every((b) => b.h >= 43.5 && b.w >= 43.5 && !b.out), `${name}: tap targets >= 44px and inside viewport`, geom.btns);

    // Just talking creates ZERO tasks.
    await card.locator('[data-next-offer-dismiss]').click();
    await card.waitFor({ state: 'detached' });
    check(s.taskPosts.length === 0, `${name}: Just talking creates no task`, s.taskPosts.length);

    // Send another message and press Start -> uses the existing Tasks add route.
    await box.fill('Check the kettle price list');
    await box.press('Enter');
    await card.waitFor({ timeout: 10000 });
    check(s.taskPosts.length === 0, `${name}: second offer still waits for press`, s.taskPosts.length);
    await card.locator('[data-next-offer-start]').click();
    await wait(500);
    check(s.taskPosts.length === 1 && s.taskPosts[0].includes('Check the kettle price list'), `${name}: Start uses /api/novie-tab/task add`, s.taskPosts);
    await shot(s.page, 'started');

    // Diary navigation never calls task-offer.
    const beforeDiary = s.offerCalls.length;
    await s.page.evaluate(() => { location.hash = '#/diary'; });
    await wait(300);
    check(s.offerCalls.length === beforeDiary, `${name}: entering Diary sends no task-offer request`);

    check(!s.errors.length, `${name}: no page errors`, s.errors);
  } catch (e) {
    check(false, `${name}: ${String(e.message).split('\n')[0]}`);
    await shot(s.page, 'broken').catch(() => {});
  } finally {
    await s.ctx.close().catch(() => {});
    s.child.kill();
  }
}

async function runOffCheck(browser) {
  const s = await openChat(browser, SIZES['390-en'], async (route) => {
    await route.fulfill({ status: 404, contentType: 'application/json', body: '{"error":"not found"}' });
  });
  try {
    const box = s.page.locator('[data-novie-box]');
    await box.fill('Compare two backup plans');
    await box.press('Enter');
    await wait(500);
    check(await s.page.locator('[data-next-offer]').count() === 0, 'feature-off 404 shows nothing');
    const afterFirst = s.offerCalls.length;
    await box.fill('Another message after 404');
    await box.press('Enter');
    await wait(400);
    check(s.offerCalls.length === afterFirst, 'feature-off 404 stops further requests', { afterFirst, now: s.offerCalls.length });
    check(s.taskPosts.length === 0, 'feature-off creates no task');
  } finally {
    await s.ctx.close().catch(() => {});
    s.child.kill();
  }
}

async function runFlagOffCheck(browser, label, flagValue) {
  const s = await openChat(browser, SIZES['390-en'], async (route) => {
    await route.fulfill({ status: 200, contentType: 'application/json', body: JSON.stringify({ suggestTask: true, offer: { title: 'Should not appear', helpers: 'novie' } }) });
  }, flagValue);
  try {
    const box = s.page.locator('[data-novie-box]');
    await box.fill('Compare two backup plans');
    await box.press('Enter');
    await wait(500);
    check(await s.page.locator('[data-next-offer]').count() === 0, `${label}: shows no card`);
    check(s.offerCalls.length === 0, `${label}: sends zero task-offer requests`, s.offerCalls.length);
    check(s.taskPosts.length === 0, `${label}: creates no task`);
  } finally {
    await s.ctx.close().catch(() => {});
    s.child.kill();
  }
}

(async () => {
  const browser = await chromium.launch(process.env.QA_CHROME_PATH ? { executablePath: process.env.QA_CHROME_PATH } : {});
  try {
    for (const [name, how] of Object.entries(SIZES)) await runSize(browser, name, how);
    await runFlagOffCheck(browser, 'flag-off', false);
    await runFlagOffCheck(browser, 'flag-missing', 'missing');
    await runOffCheck(browser);
  } finally {
    await browser.close();
  }
  console.log(`SUMMARY: ${passed} passed, ${failed} failed`);
  process.exit(failed ? 1 : 0);
})();
