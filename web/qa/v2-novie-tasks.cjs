#!/usr/bin/env node
'use strict';
// His tasks for Novie (surfaces/OurTasks.tsx, NovieTasks.tsx) in a real browser, with a made-up server and the made-up door only: the row in her menu with its number, the list, one task
// with its talk, his answer, a command she wants to run inside a task, a task from his words to its result. The list and a task stand in the place of Our talk: nothing there counts as
// seen meanwhile, and an "Allow" that was on is off afterwards and has to be earned anew. Without the switch nobody finds a word of tasks. 320 in German, 393 in the light, 768, 1280, and
// 1280 at 200 %.
const fs = require('node:fs');
const path = require('node:path');
const { spawn } = require('node:child_process');
const { takePort } = require('./ports.cjs');

const ROOT = path.join(__dirname, '..');
const DIST = path.resolve(process.env.QA_DIST || path.join(ROOT, 'dist'));
const OUT = path.resolve(process.env.QA_SHOTS || path.join(ROOT, 'qa-out', 'v2-novie-tasks'));
const pw = require(process.env.PLAYWRIGHT_MODULE || 'playwright');

let passed = 0, failed = 0;
const check = (ok, label, detail = '') => { if (ok) passed += 1; else failed += 1; console.log(`${ok ? 'PASS' : 'FAIL'} ${label}${detail && !ok ? `: ${detail}` : ''}`); };
const wait = (ms) => new Promise((r) => setTimeout(r, ms));
async function waitUp(base) {
  for (let i = 0; i < 120; i += 1) { try { if ((await fetch(`${base}/api/ready`)).status < 500) return; } catch { /* not yet */ } await wait(100); }
  throw new Error('stub server did not start');
}
const SIZES = {
  '320-de-black': { w: 320, h: 640, locale: 'de-DE', phone: true }, '393-light': { w: 393, h: 852, locale: 'en-GB', phone: true, light: true }, '768-black': { w: 768, h: 1024, locale: 'en-GB', phone: true },
  '1280-black': { w: 1280, h: 800, locale: 'en-GB' }, '1280-light': { w: 1280, h: 800, locale: 'de-DE', light: true }, '1280-at-200-de': { w: 640, h: 400, locale: 'de-DE' },
};
const WORDS = {
  'en-GB': { row: /^Our tasks/, frost: 'Frost plan for the balcony', photos: 'Sort the old photos', folders: 'Name the folders', books: 'List of the books', radio: 'Repair the radio', ask: 'Which plant comes in first? There is room for one on the sill, and the night will be cold.', one: 'The lemon tree', two: 'The basil', line: 'Twelve folders so far', ready: 'Forty of them are sorted.', why: 'The list didn’t open.' },
  'de-DE': { row: /^Unsere Aufgaben/, frost: 'Frostschutzplan für den Balkon', photos: 'Die alten Fotos sortieren', folders: 'Die Ordner benennen', books: 'Liste der Bücher', radio: 'Das Radio reparieren', ask: 'Welche Pflanze kommt zuerst herein? Auf der Fensterbank ist Platz für eine, und die Nacht wird kalt.', one: 'Der Zitronenbaum', two: 'Das Basilikum', line: 'Bisher zwölf Ordner', ready: 'Vierzig davon sind sortiert.', why: 'Die Liste ließ sich nicht öffnen.' },
};

WORDS['en-GB'].boats = 'Fold the paper boats'; WORDS['en-GB'].three = 'The rosemary, because it stands in the wind'; WORDS['en-GB'].four = 'None of them, they all stay outside'; WORDS['en-GB'].before = 'I looked at the sill and at the forecast.';
WORDS['de-DE'].boats = 'Die Papierboote falten'; WORDS['de-DE'].three = 'Der Rosmarin, weil er im Wind steht'; WORDS['de-DE'].four = 'Keine davon, sie bleiben alle draußen'; WORDS['de-DE'].before = 'Ich habe mir die Fensterbank und die Vorhersage angesehen.';
async function one(browser, name, how, run, { tries = true, withTasks = true } = {}) {
  const port = takePort(), base = `http://localhost:${port}`, say = WORDS[how.locale];
  const child = spawn(process.execPath, [path.join(__dirname, 'v2-stub-server.cjs'), String(port)], { env: { ...process.env, QA_DIST: DIST, QA_NOVIE_TAB: '1', QA_TRY_NEW: '1' }, stdio: 'ignore' });
  const door = async (set) => (await fetch(`${base}/api/qa-novie-tab`, { method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify(set ? { set } : {}) })).json();
  let ctx, page;
  const shot = async (n) => { fs.mkdirSync(OUT, { recursive: true }); await page.screenshot({ path: path.join(OUT, `${name}-${n}.png`) }); };
  try {
    await waitUp(base);
    ctx = await browser.newContext({ viewport: { width: how.w, height: how.h }, isMobile: !!how.phone, hasTouch: !!how.phone, colorScheme: how.light ? 'light' : 'dark', locale: how.locale, reducedMotion: 'reduce', deviceScaleFactor: 2 });
    if (!(await ctx.request.post(`${base}/api/auth/login/password`, { data: { username: 'qa-v2', password: 'qa-v2-password' } })).ok()) throw new Error('login failed');
    await ctx.request.put(`${base}/api/account/preferences`, { data: { locale: how.locale } });
    const { user } = await (await ctx.request.get(`${base}/api/auth/session`)).json();
    await ctx.addInitScript(({ light, id, on }) => {
      try {
        localStorage.setItem('noevia.v2.theme', JSON.stringify(light ? 'light' : 'dark')); if (!light) localStorage.setItem('noevia.v2.appearance', JSON.stringify({ trueBlack: true }));
        if (on) localStorage.setItem(`noevia.v2.tryNew.tasks.${id}`, 'true');
      } catch { /* no storage */ }
      // Every state the "Allow" has had, also one that lasts a moment only.
      window.__allow = []; let was = 'none';
      const look = () => { const b = document.querySelector('[data-novie-allow]'), now = !b ? 'none' : b.disabled || b.getAttribute('aria-disabled') === 'true' ? 'off' : 'on'; if (now !== was) { was = now; window.__allow.push(now); } };
      new MutationObserver(look).observe(document, { subtree: true, childList: true, attributes: true, attributeFilter: ['disabled', 'aria-disabled'] });
    }, { light: how.light, id: user.id, on: tries });
    page = await ctx.newPage(); const errors = [], asked = []; page.on('pageerror', (e) => errors.push(e.message)); page.on('request', (r) => asked.push(r.url().replace(base, '')));
    const { key } = await door();
    const history = Array.from({ length: 130 }, (_, i) => ({ message: `m_${i}`, at: new Date(Date.now() - (200 - i) * 60000).toISOString(), who: i % 2 ? 'novie' : 'him', text: `${i}. ${how.locale === 'de-DE' ? 'Ein Satz über den Balkon.' : 'A line about the balcony.'}`, cut: false, pictures: 0 }));
    await door({ history, withTasks, tasks: !withTasks ? [] : [
      ['add', say.radio], ['is', say.radio, 'stopped'], ['add', say.books], ['is', say.books, 'failed', { why: 'model' }], ['add', say.photos], ['ends', say.photos, say.ready], ['add', say.boats], ['is', say.boats, 'unclear'],
      ['add', say.folders], ['add', say.frost], ['asks', say.frost, say.ask, [say.one, say.two, say.three], say.before],
    ] });
    const cdp = await ctx.newCDPSession(page);
    await cdp.send('WebAuthn.enable');
    const { authenticatorId } = await cdp.send('WebAuthn.addVirtualAuthenticator', { options: { protocol: 'ctap2', transport: 'internal', hasResidentKey: true, hasUserVerification: true, isUserVerified: true, automaticPresenceSimulation: true } });
    await cdp.send('WebAuthn.addCredential', { authenticatorId, credential: { credentialId: Buffer.from(key.id, 'base64url').toString('base64'), isResidentCredential: false, rpId: 'localhost', privateKey: key.privateKey, signCount: 0 } });
    await page.goto(`${base}/#/agents`);
    await page.locator('[data-novie-tab="open"], [data-novie-unlock]').first().waitFor({ timeout: 15000 });
    if (await page.locator('[data-novie-unlock]').count()) await page.locator('[data-novie-unlock]').click({ timeout: 3000 }).catch(() => {});
    await page.locator('[data-novie-tab="open"]').waitFor({ timeout: 10000 });
    const go = async (hash) => { await page.evaluate((h) => { window.location.hash = h; }, hash); await wait(250); };
    const tell = async (text) => { await page.locator('[data-novie-box]').fill(text); await page.locator('[data-novie-send]').click(); };
    const id = async (title) => (await door()).tasks.find((x) => x.title === title).task;
    const fits = async (what) => {
      const bad = await page.evaluate((finger) => {
        const all = [...document.querySelectorAll('main button, main a, main input, main textarea')].filter((e) => { const r = e.getBoundingClientRect(); return r.width && r.height && !e.closest('.sr-only') && !(innerWidth >= 768 && e.matches('.back-btn')); }); // today's way back is 32 high on a tablet, on every page
        const free = [...document.querySelectorAll('.nk-box, .nk-box button, .nk-asks button')].filter((e) => { const r = e.getBoundingClientRect(), hit = document.elementFromPoint(r.left + r.width / 2, r.bottom - 8); return !hit || !e.contains(hit); }).length;
        return { free, side: document.documentElement.scrollWidth - innerWidth, out: [...document.querySelectorAll('.nk *')].filter((e) => { const r = e.getBoundingClientRect(); return r.width > 1 && (r.right > innerWidth + 1 || r.left < -1); }).length,
          small: finger ? all.filter((e) => { const r = e.getBoundingClientRect(); return r.height < 43.5 || r.width < 43.5; }).map((e) => e.outerHTML.slice(0, 90)) : [], black: getComputedStyle(document.body).backgroundColor,
          lines: [...document.querySelectorAll('.nk-row, .nk-question, .nk-box > form, .nk-entry')].filter((e) => parseFloat(getComputedStyle(e).borderTopWidth) > 0).length };
      }, !!how.phone);
      check(bad.side <= 0 && !bad.out, `${name}: ${what}: nothing sideways`, JSON.stringify([bad.side, bad.out])); check(!bad.small.length, `${name}: ${what}: big enough for a finger`, bad.small.join(' ')); check(!bad.free, `${name}: ${what}: the box lies free, under no bar`, String(bad.free)); check(!bad.lines, `${name}: ${what}: no outlines`, String(bad.lines));
      if (!how.light) check(bad.black === 'rgb(0, 0, 0)', `${name}: ${what}: black stays black`, bad.black);
    };
    await run({ ctx, page, door, go, tell, shot, id, say, fits, asked, base });
    check(!errors.length, `${name}: no page error`, errors.join(' | '));
  } catch (e) { check(false, `${name}: ${String(e.message).split('\n')[0]}`); if (page) await shot('broken').catch(() => {}); } finally { await ctx?.close().catch(() => {}); child.kill(); }
}
const LIST = '[data-novie-tasks]', TASK = '[data-novie-task="here"]', TALK = '[data-novie-tab="open"]', ALLOW = '[data-novie-allow]', LINE = '[data-waiting-line="hers"]'; // her question, said above every page (WaitingLine.tsx)
const seen = async (door) => (await door()).heard.filter((h) => h.do === 'seen' && h.mark !== '0000000000001').length;
const CASES = [];

for (const [name, how] of Object.entries(SIZES)) CASES.push((b) => one(b, name, how, async ({ page, door, go, shot, id, say, fits }) => {
  // Her menu: the row, its number, and the list behind it.
  const menu = page.locator('[data-menu-button]').first(), row = page.locator('.nav-i').filter({ hasText: say.row }).first();
  // Between 768 and 1023 her list starts away: "Novie" in the narrow bar, pressed once more on her talk, slides it out.
  if (!await row.isVisible().catch(() => false)) {
    if (await menu.isVisible().catch(() => false)) await menu.click(); else { await page.locator('[data-slim-menu] [data-mode="agent"]').click(); await page.locator('.second-menu[data-open]').waitFor({ timeout: 8000 }); }
  }
  await row.waitFor({ timeout: 8000 }); await wait(300);
  check((await row.locator('[data-task-count]').textContent()) === '1', `${name}: the row says how many wait for his answer`, await row.textContent()); await shot('1-menu');
  await row.click(); await page.locator(`${LIST} [data-task]`).first().waitFor({ timeout: 8000 }); await wait(400);
  check(new URL(page.url()).hash === '#/agents/our-tasks' && await page.locator(`${TALK}, [data-line]`).count() === 0, `${name}: the list stands in the place of the talk`);
  check((await page.locator('[data-task-group]').evaluateAll((all) => all.map((x) => x.dataset.taskGroup))).join() === 'needs_you,ready,working,failed', `${name}: the groups in their order`);
  check(await page.locator(`[data-task="${await id(say.frost)}"] .nk-next`).evaluate((e, q) => e.textContent === q && e.scrollHeight <= e.clientHeight + 1, say.ask), `${name}: her question stands whole in the list`);
  await fits('list'); await shot('2-list');
  // By the keyboard into a task and back to its row.
  const frost = await id(say.frost); await page.locator(`[data-task="${frost}"]`).focus(); await page.keyboard.press('Enter'); await page.locator(TASK).waitFor({ timeout: 8000 }); await wait(300);
  check(await page.evaluate(() => document.activeElement?.tagName) === 'H1', `${name}: the focus is on the name of the task`); check(await page.locator('[data-task-choice]').count() === 3, `${name}: three choices, three buttons`);
  await fits('a question'); await shot('3-question');
  const along = page.locator('[data-task-along] button'); await along.click(); await wait(200); check((await page.locator('[data-task-along] li').first().textContent()).startsWith(`[Noevia task ${frost}]`), `${name}: what was sent along, word for word`); await along.scrollIntoViewIfNeeded(); await fits('what went along'); await shot('4-along'); await along.click();
  await page.locator('.back-btn').first().click(); await page.locator(LIST).waitFor({ timeout: 8000 }); await wait(200); check(await page.evaluate((x) => document.activeElement?.dataset.task === x, frost), `${name}: back on its row`);
  // His answer counts, and nothing of an "Allow" was in it.
  const { touches } = await door(); await door({ tasks: [['ends', say.folders, say.ready]] }); await go('#/agents/our-tasks/' + frost); await page.locator('[data-task-choice="1"]').click(); await page.locator('[data-task-question]').waitFor({ state: 'detached', timeout: 8000 });
  const heard = await door(); check(heard.touches === touches && !heard.heard.some((h) => h.do === 'approval') && heard.tasks.find((x) => x.task === frost).state === 'working', `${name}: his answer is with her, without a touch`); await page.locator('[data-task-chat-waits]').waitFor({ timeout: 8000 }); await fits('she works'); await shot('5-works');
  await go('#/agents/our-tasks/' + await id(say.photos)); await page.locator('[data-task-done]').waitFor({ timeout: 8000 }); await wait(300); await fits('a result'); await shot('6-result');
  await go('#/agents/our-tasks/' + await id(say.boats)); await page.locator(`${TASK}[data-state="unclear"]`).waitFor({ timeout: 8000 }); await fits('nobody can say'); await shot('7-unclear');
  // Out of reach: what was known, without a clock and without a number.
  await go('#/agents/our-tasks/' + frost); await page.locator('[data-task-stop]').waitFor({ timeout: 8000 }); await go('#/agents/our-tasks'); await page.locator(LIST).waitFor(); await door({ gone: true }); await page.evaluate(() => window.dispatchEvent(new Event('online'))); await page.locator('[data-task-lost]').waitFor({ timeout: 15000 }); await wait(300);
  check(await page.locator('.nk-age').count() === 0 && await page.locator('[data-task]').count() > 0 && await page.locator('[data-turns]').count() === 0, `${name}: out of reach the rows stay, nothing turns and no clock runs`); await fits('out of reach'); await shot('8-out-of-reach');
  // Stop alone stays, and says that it didn't get through.
  await page.locator(`[data-task="${frost}"]`).click(); const stop = page.locator('[data-task-stop]'); await stop.waitFor({ timeout: 8000 }); check(await stop.isEnabled(), `${name}: out of reach Stop can be pressed`); await stop.click(); await page.locator('[data-task-why]:not(:empty)').waitFor({ timeout: 25000 }); check(await stop.isEnabled(), `${name}: and it says that it didn't get through`); await shot('9-stop');
}));

// More choices than buttons: none is one, and her words stand there as she wrote them.
for (const name of ['320-de-black', '1280-black']) CASES.push((b) => one(b, `${name}-four`, SIZES[name], async ({ page, door, go, shot, id, say, fits }) => {
  const four = [say.one, say.two, say.three, say.four]; await door({ tasks: [['ends', say.folders, say.ready], ['asks', say.frost, say.ask, four, say.before]] }); await go(`#/agents/our-tasks/${await id(say.frost)}`); await page.locator('[data-task-question]').waitFor({ timeout: 8000 }); await wait(300);
  check(await page.locator('[data-task-choice]').count() === 0 && (await page.locator('.nk-record .nk-words').last().textContent()).endsWith(`${say.ask}\n- ${four.join('\n- ')}`), `${name}: four choices, no button, and her words whole`); await fits('four choices'); await shot('four');
  await page.locator('[data-task-box] textarea').fill(say.four); await page.locator('[data-task-send]').click(); await page.locator('[data-task-question]').waitFor({ state: 'detached', timeout: 8000 }); check(true, `${name}: he answers in his words`);
}));

// F: a command she wants to run inside a task. The same card as in Our talk with the same guard, on the page of that task and nowhere else.
for (const name of ['320-de-black', '393-light', '768-black', '1280-black', '1280-at-200-de']) CASES.push((b) => one(b, `${name}-command`, SIZES[name], async ({ page, door, go, shot, id, say, fits }) => {
  await door({ tasks: [['ends', say.folders, say.ready]] }); await go('#/agents/our-tasks'); await page.locator('[data-task-box="new"] textarea').fill('#long Tidy up'); await page.locator('[data-task-send]').click();
  await page.locator('[data-task-group="needs_you"] [data-task]').nth(1).waitFor({ timeout: 15000 }); const mine = await id('#long Tidy up'), card = page.locator('[data-novie-ask]'), line = page.locator(LINE);
  check(await card.count() === 0, `${name}: F: not in the list`); await line.waitFor({ timeout: 8000 });
  await go('#/agents'); await page.locator(TALK).waitFor({ timeout: 8000 }); await wait(500); check(await card.count() === 0, `${name}: F: not in Our talk`); await line.waitFor({ timeout: 8000 });
  await go(`#/agents/our-tasks/${await id(say.photos)}`); await page.locator(TASK).waitFor({ timeout: 8000 }); await wait(300); check(await card.count() === 0, `${name}: F: not on another task`);
  await page.evaluate(() => { window.__allow.length = 0; }); await line.click(); await card.waitFor({ timeout: 8000 }); check(new URL(page.url()).hash === `#/agents/our-tasks/${mine}`, `${name}: F: the line leads to that very task`); await wait(1500);
  check(await page.locator(ALLOW).isDisabled() && !(await page.evaluate(() => window.__allow)).includes('on'), `${name}: F: unread, it can't be allowed`); check(await line.count() === 0, `${name}: F: and here it is said once`);
  check(await page.locator('[data-task-choice], [data-task-box]').count() === 0, `${name}: F: nothing here could answer it but the card`); await fits('a command'); await shot('1-asks');
  const read = async () => { for (let i = 0; i < 8 && await page.locator(ALLOW).isDisabled(); i += 1) { await page.locator('[data-novie-more]').evaluate((x) => x.click(), null, { timeout: 1500 }).catch(() => {}); await wait(700); } };
  // Something lies over it: led to its end he still hasn't had it before him, however long he waits.
  const lid = (on) => page.evaluate((x) => { document.getElementById('qa-lid')?.remove(); if (!x) return; const e = document.createElement('div'); e.id = 'qa-lid'; e.style.cssText = 'position:fixed;inset:0;background:#000;z-index:2147483647'; document.body.append(e); }, on);
  await lid(true); await read(); check(await page.locator(ALLOW).isDisabled() && !(await page.evaluate(() => window.__allow)).includes('on'), `${name}: F: with something over it, it waits`); await lid(false);
  await read(); check(await page.locator(ALLOW).isEnabled(), `${name}: F: read to its end, it can be`); await shot('2-read');
  // Away and back: off, and to be read anew.
  await go('#/agents/our-tasks'); await page.locator(LIST).waitFor(); await page.evaluate(() => { window.__allow.length = 0; }); await go(`#/agents/our-tasks/${mine}`); await card.waitFor({ timeout: 8000 }); await wait(1200); check((await page.evaluate(() => window.__allow))[0] === 'off', `${name}: F: after coming back it is off`);
  // Like a person: a press on a button that has only just moved there counts for nothing.
  await read(); await page.locator(ALLOW).scrollIntoViewIfNeeded(); await wait(900); const { touches } = await door(); await page.locator(ALLOW).click(); await page.locator(`${TASK}[data-state="ready"]`).waitFor({ timeout: 20000 }); const after = await door(), asked = after.heard.filter((h) => h.do === 'approval');
  check(after.touches === touches + 1 && asked.length === 2 && asked.every((h) => h.own?.endsWith(mine) && h.choice === 'once'), `${name}: F: allowed once, with a touch, in that task's talk`, JSON.stringify(asked.map((h) => [h.own, h.choice]))); await shot('3-done');
}));

for (const name of ['320-de-black', '393-light', '1280-black']) for (const where of ['list', 'task']) CASES.push((b) => one(b, `${name}-covers-${where}`, SIZES[name], async ({ page, door, go, tell, shot, id, say }) => {
  const at = `${name}, ${where}`, place = '#/agents/our-tasks' + (where === 'task' ? `/${await id(say.frost)}` : ''), part = where === 'task' ? TASK : LIST;
  // What she writes meanwhile is not seen until the talk is there again.
  await go(place); await page.locator(part).waitFor({ timeout: 8000 }); const before = await seen(door);
  await door({ begins: 'Bertha has her first bud.' }); await page.evaluate(() => window.dispatchEvent(new Event('online'))); await wait(2500);
  check(await seen(door) === before, `${at}: what she writes meanwhile doesn't count as seen`);
  await go('#/agents'); await page.locator('[data-novie-began]').last().waitFor({ timeout: 10000 }); for (let i = 0; i < 40 && (await seen(door) === before || await page.locator('[data-novie-new]').count()); i += 1) await wait(150);
  check(await seen(door) > before && await page.locator('[data-novie-new]').count() === 0, `${at}: back in the talk it does`, `${before} ${await seen(door)} ${await page.locator('[data-novie-new]').count()}`); await shot('0-seen');
  // S2: an "Allow" that was on.
  await tell('#long'); await page.locator(ALLOW).waitFor({ timeout: 15000 });
  const read = async () => { for (let i = 0; i < 6 && await page.locator(ALLOW).isDisabled(); i += 1) { await page.locator('[data-novie-more]').evaluate((x) => x.click(), null, { timeout: 1500 }).catch(() => {}); await wait(700); } };
  await read(); check(await page.locator(ALLOW).isEnabled(), `${at}: S2: read to its end, it can be allowed`);
  const { touches } = await door(); await go(place); await page.locator(LINE).waitFor({ timeout: 8000 }); await wait(400);
  check(await page.locator(`${ALLOW}, [data-novie-ask]`).count() === 0, `${at}: S4: no "Allow" there, only the line that she asks`); check(await page.locator('[data-novie-behind]').count() === 0, `${at}: and it is said once`); await shot('1-asks');
  await page.evaluate(() => { window.__allow.length = 0; }); await page.locator(LINE).click(); await page.locator(ALLOW).waitFor({ timeout: 8000 }); await wait(1500);
  const states = await page.evaluate(() => window.__allow); check(states[0] === 'off', `${at}: S2: after coming back it is off`, states.join()); check(await page.locator(ALLOW).isDisabled(), `${at}: S2: and stays off until it is read anew`, states.join()); await shot('2-back');
  await read(); check(await page.locator(ALLOW).isEnabled(), `${at}: S2: read again, it can be allowed`); check((await door()).touches === touches, `${at}: nothing was allowed by going there and back`);
  await page.locator('[data-novie-deny]').click(); await page.locator('[data-novie-ask]').waitFor({ state: 'detached', timeout: 8000 });
}));

CASES.push((b) => one(b, 'from-words-to-result', SIZES['393-light'], async ({ page, door, go, shot, id, say }) => {
  await door({ tasks: [['ends', say.folders, 'x']] }); await go('#/agents/our-tasks'); await page.locator('[data-task-box="new"] textarea').fill('Will it freeze? #asks'); await page.locator('[data-task-send]').click(); await page.locator('[data-task-going]').waitFor({ state: 'detached', timeout: 8000 });
  const mine = await id('Will it freeze? #asks'); await page.locator(`[data-task-group="needs_you"] [data-task="${mine}"]`).waitFor({ timeout: 20000 }); check(await page.locator('[data-task-box="new"] textarea').inputValue() === '', 'a new task: his words are with her');
  await page.locator(`[data-task-group="needs_you"] [data-task="${mine}"]`).click(); await page.locator('[data-task-choice="0"]').click(); await page.locator(`${TASK}[data-state="working"]`).waitFor({ timeout: 8000 }); await door({ tasks: [['ends', mine, 'Not tonight.']] });
  await page.locator(`${TASK}[data-state="ready"]`).waitFor({ timeout: 20000 }); await shot('ready'); await page.locator('[data-task-done]').click(); await page.locator(`${TASK}[data-state="done"]`).waitFor({ timeout: 8000 }); check(true, 'a new task: from his words to done');
}));
// His second check: the app shut in the middle of sending, and opened again. One task, not none and not two; and with the line cut at that moment, too.
CASES.push((b) => one(b, 'shut-while-sending', SIZES['393-light'], async ({ ctx, page, door, go, base, say }) => {
  await door({ tasks: [['ends', say.folders, 'x']] });
  await go('#/agents/our-tasks'); await page.locator('[data-task-box="new"] textarea').fill('A packing list for a weekend trip'); await page.locator('[data-task-send]').click(); await page.close();
  await wait(1500); const again = await ctx.newPage(); await again.goto(`${base}/#/agents/our-tasks`); const mine = again.locator('[data-task]').filter({ hasText: 'A packing list' });
  await mine.first().waitFor({ timeout: 15000 }).catch(() => {}); await wait(6000); check(await mine.count() === 1 && (await door()).tasks.filter((x) => x.title.startsWith('A packing list')).length === 1, 'check 2: shut in the middle of sending: exactly one task', String(await mine.count()));
  await door({ tasks: [['ends', 'A packing list for a weekend trip', 'x']] }); await wait(4500);
  // The server has it, the answer is lost, and he loads the page again.
  let cut = true; await again.route('**/api/novie-tab/task', async (r) => { if (r.request().method() !== 'POST' || !cut) { await r.continue(); return; } cut = false; await r.fetch(); await r.abort(); });
  await again.locator('[data-task-box="new"] textarea').fill('Water the lemon tree'); await again.locator('[data-task-send]').click(); await wait(300); await again.reload(); await again.locator('[data-task]').first().waitFor({ timeout: 15000 }); await wait(6000);
  check(!cut && (await door()).tasks.filter((x) => x.title.startsWith('Water the')).length === 1 && await again.locator('[data-task-left="arrived"]').count() === 1, 'check 2: the answer lost and the page loaded again: exactly one task, and it says that it arrived');
  await again.screenshot({ path: path.join(OUT, 'shut-while-sending.png') });
}));
// His rule: no word of a task in the browser. Everything it can keep is searched after typing, sending and answering.
CASES.push((b) => one(b, 'no-words-kept', SIZES['393-light'], async ({ page, door, go, say }) => {
  await door({ tasks: [['ends', say.folders, 'x']] });
  const hits = (when) => page.evaluate(async (w) => {
    const found = [], look = (where, what) => { if (/quincemarmalade/i.test(typeof what === 'string' ? what : JSON.stringify(what) ?? '')) found.push(`${w} ${where}`); };
    look('local', { ...localStorage }); look('session', { ...sessionStorage }); look('address', location.href); look('history', history.state); look('title', document.title); look('cookie', document.cookie);
    for (const { name } of await indexedDB.databases()) { const db = await new Promise((r) => { const q = indexedDB.open(name); q.onsuccess = () => r(q.result); q.onerror = () => r(null); }); for (const s of db?.objectStoreNames ?? []) look(`db ${name}`, await new Promise((r) => { const q = db.transaction(s).objectStore(s).getAll(); q.onsuccess = () => r(q.result); q.onerror = () => r(null); })); db?.close(); }
    for (const c of await caches.keys()) { const box = await caches.open(c); for (const q of await box.keys()) { look(`cache ${c}`, q.url); look(`cache ${c}`, await (await box.match(q)).text()); } }
    return found;
  }, when);
  const all = [], box = page.locator('[data-task-box] textarea'); await go('#/agents/our-tasks'); await box.fill('Plan the quincemarmalade'); await wait(500); all.push(...await hits('typed'));
  await page.locator('[data-task-send]').click(); all.push(...await hits('sending')); await page.locator('[data-task]').filter({ hasText: 'quincemarmalade' }).waitFor({ timeout: 8000 }); all.push(...await hits('sent'));
  const mine = (await door()).tasks.find((x) => x.title.includes('quince')).task; await door({ tasks: [['asks', mine, 'Quincemarmalade with lemon?', ['Quincemarmalade', 'Lemon']]] }); await go(`#/agents/our-tasks/${mine}`); await page.locator('[data-task-choice="0"]').click(); all.push(...await hits('a choice')); await page.locator('[data-task-question]').waitFor({ state: 'detached', timeout: 8000 });
  await door({ tasks: [['ends', mine, 'Quincemarmalade it is.']] }); await box.waitFor({ timeout: 8000 }); await box.fill('More quincemarmalade'); await go('#/agents'); await go(`#/agents/our-tasks/${mine}`); check(await box.inputValue() === 'More quincemarmalade', 'privacy: his words are still there after another page of the app'); all.push(...await hits('half a thought'));
  check(!all.length, 'privacy: no word of a task in anything the browser keeps', all.join(', ')); await page.reload(); await box.waitFor({ timeout: 15000 }); check(await box.inputValue() === '', 'privacy: a reload takes unsent words, as agreed');
}));
// His sixth check, and his fourth: two devices, and between his answer and her work the row says what happens.
CASES.push((b) => one(b, 'two-devices', SIZES['393-light'], async ({ ctx, page, door, go, base, id, say }) => {
  await door({ tasks: [['ends', say.folders, 'x']] }); const other = await ctx.newPage(), mine = await id(say.frost); await other.setViewportSize({ width: 1280, height: 800 });
  const state = (p) => p.evaluate((x) => document.querySelector(`[data-task="${x}"]`)?.dataset.state ?? '', mine);
  const both = async (want, what) => { for (let i = 0; i < 60 && !(await state(page) === want && await state(other) === want); i += 1) await wait(200); check(await state(page) === want && await state(other) === want, `check 6: ${what}: the same on both`, `${await state(page)} | ${await state(other)}`); };
  await other.goto(`${base}/#/agents/our-tasks`); await go('#/agents/our-tasks'); await both('needs_you', 'she asks');
  await go(`#/agents/our-tasks/${mine}`); await page.locator('[data-task-choice="0"]').click(); await page.locator(`${TASK}[data-state="working"]`).waitFor({ timeout: 8000 }); check(true, 'check 4: his answer sets it back to working');
  await go('#/agents/our-tasks'); await both('working', 'his answer'); await door({ tasks: [['ends', mine, 'Done so.']] }); await both('ready', 'ready to look at');
  await other.screenshot({ path: path.join(OUT, 'two-devices-computer.png') }); await page.screenshot({ path: path.join(OUT, 'two-devices-phone.png') });
}));
CASES.push((b) => one(b, 'chat-makes-no-task', SIZES['393-light'], async ({ page, door, tell }) => {
  const before = (await door()).tasks.length; await tell('morning'); await page.locator('[data-novie-said]').last().waitFor({ timeout: 15000 }); await wait(500); const now = await door(); check(now.tasks.length === before && !now.heard.some((h) => h.own), 'check 8: an ordinary message makes no task');
}));
CASES.push((b) => one(b, 'not-tried', SIZES['393-light'], async ({ page, say }) => {
  await page.locator('[data-menu-button]').first().click(); await wait(500); check(await page.locator('.nav-i').filter({ hasText: say.row }).count() === 0, 'without the switch: no row'); await page.keyboard.press('Escape'); await wait(400);
  await page.evaluate(() => { window.location.hash = '#/agents/our-tasks'; }); await wait(800); check(await page.locator(`${LIST}, ${TASK}`).count() === 0, 'without the switch: no list at its address');
}, { tries: false }));
CASES.push((b) => one(b, 'her-side-off', SIZES['393-light'], async ({ page, door, go, shot }) => {
  await go('#/agents/our-tasks'); await page.locator('[data-task-off]').waitFor({ timeout: 8000 }); await shot('says-so');
  check((await door()).asked.length === 0, 'the server keeps none: the page says so');
}, { withTasks: false }));

(async () => {
  if (!fs.existsSync(path.join(DIST, 'ui-v2.html'))) { console.error(`no build at ${DIST}`); process.exit(1); }
  const browser = await pw.chromium.launch(process.env.QA_CHROME_PATH ? { executablePath: process.env.QA_CHROME_PATH } : {});
  try { const todo = [...CASES]; await Promise.all(Array.from({ length: 4 }, async () => { while (todo.length) await todo.shift()(browser); })); } finally { await browser.close(); }
  console.log(`SUMMARY: ${passed} passed, ${failed} failed`); process.exit(failed ? 1 : 0);
})();
