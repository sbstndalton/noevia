#!/usr/bin/env node
'use strict';
// Live things on Novie's page (Release 1: tick list, Section 15) in a real browser, with the made-up door only.
// 320-de-black (phone sheet), 393-light (phone sheet), 1280-black & 1280-light (side pane beside chat):
// plays him + her changing the list, one step back <-> step forward again, two at once (409 changed),
// open lists in left rail / phone menu (including a list under no message), keyboard, and planted faults
// (HTML/URL/script plain text S1, unknown part refused, >64 KB refused, locked refused). Then whose line it is: his, hers, together.
const fs = require('node:fs');
const path = require('node:path');
const { spawn } = require('node:child_process');
const { takePort } = require('./ports.cjs');

const ROOT = path.join(__dirname, '..');
const DIST = path.resolve(process.env.QA_DIST || path.join(ROOT, 'dist'));
const OUT = path.resolve(process.env.QA_SHOTS || path.join(ROOT, 'qa-out', 'v2-novie-things'));
const pw = require(process.env.PLAYWRIGHT_MODULE || 'playwright');

let passed = 0;
let failed = 0;
const check = (ok, label, detail = '') => {
  if (ok) { passed += 1; console.log(`PASS ${label}${detail ? `: ${detail}` : ''}`); }
  else { failed += 1; console.log(`FAIL ${label}${detail ? `: ${detail}` : ''}`); }
};

const wait = (ms) => new Promise((r) => setTimeout(r, ms));
async function waitUp(base) {
  for (let i = 0; i < 120; i += 1) {
    try { if ((await fetch(`${base}/api/ready`)).status < 500) return; } catch {}
    await wait(100);
  }
  throw new Error('stub server did not start');
}

async function doorApi(base, set) {
  const res = await fetch(`${base}/api/qa-novie-tab`, {
    method: 'POST',
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify(set ? { set } : {}),
  });
  return res.json();
}

async function addPasskey(ctx, page, base) {
  const { key } = await doorApi(base);
  const cdp = await ctx.newCDPSession(page);
  await cdp.send('WebAuthn.enable');
  const { authenticatorId } = await cdp.send('WebAuthn.addVirtualAuthenticator', {
    options: { protocol: 'ctap2', transport: 'internal', hasResidentKey: true, hasUserVerification: true, isUserVerified: true, automaticPresenceSimulation: true },
  });
  await cdp.send('WebAuthn.addCredential', {
    authenticatorId,
    credential: { credentialId: Buffer.from(key.id, 'base64url').toString('base64'), isResidentCredential: false, rpId: 'localhost', privateKey: key.privateKey, signCount: 0 },
  });
}

async function setLanguage(ctx, base, locale) {
  await ctx.request.put(`${base}/api/account/preferences`, { data: { locale } }).catch(() => {});
}

const CASES = [
  { name: '320-de-black', w: 320, h: 640, locale: 'de-DE', phone: true },
  { name: '393-light', w: 393, h: 852, locale: 'en-GB', phone: true, light: true },
  { name: '1280-black', w: 1280, h: 800, locale: 'en-GB' },
  { name: '1280-light', w: 1280, h: 800, locale: 'en-GB', light: true },
];

async function one(browser, { name, w, h, locale, phone = false, light = false }) {
  const port = takePort(), base = `http://localhost:${port}`;
  const child = spawn(process.execPath, [path.join(__dirname, 'v2-stub-server.cjs'), String(port)], { env: { ...process.env, QA_DIST: DIST, QA_NOVIE_TAB: '1' }, stdio: 'ignore' });
  try {
    await waitUp(base);
    const ctx = await browser.newContext({ viewport: { width: w, height: h }, isMobile: phone, hasTouch: phone, colorScheme: light ? 'light' : 'dark', locale, reducedMotion: 'reduce', deviceScaleFactor: 2 });
    const login = await ctx.request.post(`${base}/api/auth/login/password`, { data: { username: 'qa-v2', password: 'qa-v2-password' } });
    if (!login.ok()) throw new Error(`login failed: ${login.status()}`);
    await setLanguage(ctx, base, locale);
    const page = await ctx.newPage(), elsewhere = [], errors = [];
    page.on('request', (r) => { if (!r.url().startsWith(base) && !/^(data|blob):/.test(r.url())) elsewhere.push(r.url()); });
    page.on('pageerror', (e) => errors.push(e.message));
    await ctx.addInitScript((l) => { try { localStorage.setItem('noevia.v2.theme', JSON.stringify(l ? 'light' : 'dark')); if (!l) localStorage.setItem('noevia.v2.appearance', JSON.stringify({ trueBlack: true })); } catch { /* no storage */ } }, light);
    await addPasskey(ctx, page, base);

    // Planted fault: without unlock, /api/novie-tab/things and /thing are refused with 423 locked.
    const lockedRes = await ctx.request.get(`${base}/api/novie-tab/things`);
    check(lockedRes.status() === 423, `${name}: locked things refused`, `status ${lockedRes.status()}`);

    await page.goto(`${base}/#/agents`);
    await page.locator('[data-novie-tab="open"], [data-novie-unlock]').first().waitFor({ timeout: 15000 });
    if (await page.locator('[data-novie-tab="open"]').count() === 0) await page.locator('[data-novie-unlock]').click().catch(() => {});
    await page.locator('[data-novie-tab="open"]').waitFor({ timeout: 15000 });

    const say = async (words) => {
      const box = page.locator('[data-novie-tab] textarea');
      await box.fill(words);
      await page.keyboard.press(phone ? 'Control+Enter' : 'Enter');
      if (await box.inputValue()) await page.locator('[data-novie-tab] [data-novie-send], [data-novie-tab] button[type=submit]').first().click();
    };
    const shot = async (n) => { fs.mkdirSync(OUT, { recursive: true }); await page.screenshot({ path: path.join(OUT, `${name}-${n}.png`) }); };
    const noOverflow = async (what) => {
      const over = await page.evaluate(() => Math.round(document.documentElement.scrollWidth - innerWidth));
      check(over <= 0, `${name}: ${what}: no sideways overflow`, String(over));
    };

    // Also open one thing under NO chat message (simulates a list made in T3 / her own round).
    await doorApi(base, {
      openThing: {
        id: 'h_errands001',
        title: 'Weekend errands',
        values: { items: [{ text: 'Pick up seed packets', done: false }, { text: 'Water basil', done: true }] },
      },
    });

    // 1. Ask Novie for a tick list -> small card appears under her message.
    await say('#list Garden shed');
    const card = page.locator('[data-novie-thing-card]').first();
    await card.waitFor({ timeout: 15000 });
    const cardBox = await card.boundingBox();
    check(cardBox && cardBox.height >= 44, `${name}: card meets 44px tap target`, `${Math.round(cardBox?.height ?? 0)}px`);
    await noOverflow('card');
    await shot('1-card');

    // 2. Open the list -> side pane on 1280 (chat stays usable), sheet on phone (320 / 393).
    await card.click();
    const expectedPane = phone ? 'sheet' : 'side';
    const pane = page.locator(`[data-novie-thing-pane="${expectedPane}"]`);
    await pane.waitFor({ timeout: 8000 });
    await page.waitForTimeout(250);
    check(await pane.isVisible(), `${name}: opens as ${expectedPane}`);
    if (!light) {
      const bg = await page.evaluate(() => getComputedStyle(document.body).backgroundColor);
      check(bg === 'rgb(0, 0, 0)', `${name}: true black stays black`, bg);
    }
    const firstItem = pane.locator('[data-novie-thing-item="1"]');
    const itemBox = await firstItem.boundingBox();
    check(itemBox && itemBox.height >= 44, `${name}: list item meets 44px tap target`, `${Math.round(itemBox?.height ?? 0)}px`);
    await noOverflow('open');

    // 3. Him ticks an item and adds one at the end (including a multi-sign ZWJ emoji).
    await firstItem.click();
    await page.waitForFunction(() => document.querySelector('[data-novie-thing-item="1"]')?.getAttribute('aria-checked') === 'true', null, { timeout: 5000 });
    const addInput = pane.locator('[data-novie-thing-add="items"]');
    await addInput.fill('Wood glue 🍋‍🟩');
    await addInput.press('Enter');
    await page.waitForFunction(() => [...document.querySelectorAll('[data-novie-thing-item]')].some((e) => e.textContent.includes('Wood glue 🍋‍🟩')), null, { timeout: 8000 });
    await page.waitForTimeout(350);
    await shot('2-edited');

    // 4. Novie adds an item concurrently (shown live via 2 s poll, with "Added by Novie" highlight).
    const { things: doorThings } = await doorApi(base);
    const shed = doorThings.find((x) => x.look.title === 'Garden shed');
    await doorApi(base, {
      herThingEdit: {
        thing: shed.thing,
        values: { items: [...shed.values.items, { text: 'Roof felt, 5 m', done: false }] },
      },
    });
    await page.waitForFunction(() => [...document.querySelectorAll('[data-novie-thing-item]')].some((e) => e.textContent.includes('Roof felt, 5 m')), null, { timeout: 8000 });
    const freshHer = pane.locator('[data-novie-thing-item][data-fresh="her"]');
    check(await freshHer.count() === 1, `${name}: Novie change highlighted with fresh=her`);
    await shot('3-novie-added');

    // 5. One step back -> button becomes "Step forward again" -> pressing twice returns to where it was.
    const backBtn = pane.locator('[data-novie-thing-back]');
    await backBtn.waitFor({ timeout: 5000 });
    check(await backBtn.getAttribute('data-novie-thing-back') === 'back', `${name}: shows One step back`);
    await backBtn.click();
    await page.waitForFunction(() => document.querySelector('[data-novie-thing-back]')?.getAttribute('data-novie-thing-back') === 'forward', null, { timeout: 8000 });
    check(await pane.locator('[data-novie-thing-item]').count() === 6, `${name}: step back removed her last addition`);
    await pane.locator('[data-novie-thing-back="forward"]').click();
    await page.waitForFunction(() => document.querySelector('[data-novie-thing-back]')?.getAttribute('data-novie-thing-back') === 'back', null, { timeout: 8000 });
    check(await pane.locator('[data-novie-thing-item]').count() === 7, `${name}: step forward restored it`);

    // 6. Two at once (409 changed): Novie changes right before his debounced save -> conflict banner + repeat!
    await pane.locator('[data-novie-thing-item="2"]').click(); // queued (250ms debounce)
    const afterBefore = (await doorApi(base)).things.find((x) => x.thing === shed.thing);
    await doorApi(base, {
      herThingEdit: {
        thing: shed.thing,
        values: { items: [...afterBefore.values.items, { text: 'Sandpaper', done: false }] },
      },
    });
    const conflict = pane.locator('[data-novie-thing-conflict]');
    await conflict.waitFor({ timeout: 8000 });
    check(await conflict.isVisible(), `${name}: two-at-once conflict banner shown`);
    await noOverflow('conflict');
    await shot('4-conflict');
    await pane.locator('[data-novie-thing-repeat]').click();
    await conflict.waitFor({ state: 'detached', timeout: 8000 });
    check(await pane.locator('[data-novie-thing-item="2"]').getAttribute('aria-checked') === 'true', `${name}: conflict repeat re-applied his tick`);

    // On desktop, verify chat stays usable beside the open pane, keyboard Space toggles, and Escape closes.
    if (!phone) {
      check(await page.locator('[data-novie-box]').isVisible(), `${name}: chat composer stays usable beside pane`);
      const kItem = pane.locator('[data-novie-thing-item="3"]');
      await kItem.focus();
      await page.keyboard.press('Space');
      await page.waitForFunction(() => document.querySelector('[data-novie-thing-item="3"]')?.getAttribute('aria-checked') === 'true', null, { timeout: 5000 });
      await page.keyboard.press('Space');
      await page.waitForFunction(() => document.querySelector('[data-novie-thing-item="3"]')?.getAttribute('aria-checked') === 'false', null, { timeout: 5000 });
      await page.keyboard.press('Escape');
      await pane.waitFor({ state: 'detached', timeout: 5000 });
      check(true, `${name}: keyboard Space toggle and Escape close work`);
    } else {
      await pane.locator('[data-novie-thing-close]').click();
      await pane.waitFor({ state: 'detached', timeout: 5000 });
    }

    // 7. Open things in left rail (desktop) or phone menu (phone), including the thing under NO message.
    if (phone) {
      await page.locator('[data-menu-button]').click();
      await page.locator('[data-phone-menu="agents"]').waitFor({ timeout: 5000 });
    }
    const errandRow = page.locator('[data-novie-thing-row="h_errands001"]').first();
    await errandRow.waitFor({ timeout: 8000 });
    check(await errandRow.isVisible(), `${name}: thing under no message listed in ${phone ? 'phone menu' : 'left rail'}`);
    await shot('5-menu');
    await errandRow.click();
    await pane.waitFor({ timeout: 8000 });
    check((await pane.locator('[data-novie-thing-title]').innerText()).includes('Weekend errands'), `${name}: opens thing from menu`);
    // Her side says that it keeps whose line it is: the choice is there while he writes, and only then. No line here has a mark.
    const choice = pane.locator('[data-novie-thing-for]');
    check(await choice.count() === 0 && await pane.locator('[data-novie-thing-whose]').count() === 0, `${name}: a list with only common lines has no mark and no choice`);
    await pane.locator('[data-novie-thing-add]').fill('Stamps');
    await choice.first().waitFor({ timeout: 5000 });
    check(await choice.count() === 2, `${name}: writing a line offers "for both" and "only mine"`);
    await pane.locator('[data-novie-thing-add]').fill('');
    await pane.locator('[data-novie-thing-close]').click();
    await pane.waitFor({ state: 'detached', timeout: 5000 });

    // 7b. Whose line it is. Nobody ticks a line that isn't theirs.
    const de = locale === 'de-DE';
    const [floor, posts, color, paint, note, card1] = de
      ? ['Boden ausmessen', 'Vier Pfosten', 'Farbe für die Tür aussuchen', 'Nachsehen, wann die Farbe trocken ist', 'Maße aufschreiben', 'Geburtstagskarte kaufen']
      : ['Measure the floor', 'Four posts', 'Pick the color of the door', 'Look up when the paint is dry', 'Write the sizes down', 'Buy a birthday card'];
    await say('#list-whose');
    await page.waitForFunction(() => document.querySelectorAll('[data-novie-thing-card]').length >= 2, null, { timeout: 15000 });
    const whoseId = await page.locator('[data-novie-thing-card]').last().getAttribute('data-novie-thing-card');
    const atDoor = async () => (await doorApi(base)).things.find((x) => x.thing === whoseId);
    const saves = async () => (await doorApi(base)).heard.filter((h) => h.do === 'thing-set').length;
    const lines = [{ text: floor, done: true }, { text: posts, done: false }, { text: color, done: false, whose: 'him' }, { text: paint, done: false, whose: 'her' }, { text: note, done: true, whose: 'her' }];
    await doorApi(base, { herThingEdit: { thing: whoseId, values: { items: lines } } });
    await page.locator('[data-novie-thing-card]').last().click();
    await pane.waitFor({ timeout: 8000 });
    const row = (words) => pane.locator('[data-novie-thing-item]', { hasText: words });
    await row(paint).waitFor({ timeout: 8000 });
    await page.waitForTimeout(300);
    await noOverflow('whose');
    await shot('7-whose');
    const markOf = (words) => row(words).locator('[data-novie-thing-whose]').innerText();
    const marks = [await markOf(color), await markOf(paint)];
    check(marks[0] === (de ? 'Deins' : 'Yours') && marks[1] === (de ? 'Novies' : 'Novie’s') && await row(posts).locator('[data-novie-thing-whose]').count() === 0, `${name}: his and hers are said in words, a common line has none`, marks.join(' / '));
    const before = await saves();
    await row(paint).click({ force: true });
    await row(note).focus();
    await page.keyboard.press('Space');
    await page.waitForTimeout(700);
    const hers = await row(paint).evaluate((e) => ({ off: e.getAttribute('aria-disabled'), on: e.getAttribute('aria-checked'), why: document.getElementById(e.getAttribute('aria-describedby') || '')?.textContent || '' }));
    check(hers.off === 'true' && hers.on === 'false' && /Novie/.test(hers.why) && await row(note).getAttribute('aria-checked') === 'true' && await saves() === before, `${name}: hers can't be ticked or unticked, by finger or key, and says why`, hers.why);
    const forged = structuredClone((await atDoor()).values.items); forged[3].done = true;
    const direct = await ctx.request.post(`${base}/api/novie-tab/thing`, { data: { thing: whoseId, base: (await atDoor()).rev, set: { items: forged } } });
    check(direct.status() === 422 && await saves() === before, `${name}: past the page it is refused too, before her door is asked to save`, `status ${direct.status()}`);
    await row(color).click();
    await page.waitForFunction((words) => [...document.querySelectorAll('[data-novie-thing-item][data-whose="him"]')].some((e) => e.textContent.includes(words) && e.getAttribute('aria-checked') === 'true'), color, { timeout: 5000 });

    // One that is only his.
    const box2 = pane.locator('[data-novie-thing-add]');
    await box2.fill(card1);
    const mineOne = pane.locator('[data-novie-thing-for="him"]');
    await mineOne.waitFor({ timeout: 5000 });
    const sizes = await choice.evaluateAll((all) => all.map((e) => Math.round(e.getBoundingClientRect().height)));
    check(sizes.length === 2 && sizes.every((h) => h >= 44), `${name}: the choice meets the 44px tap target`, sizes.join(' '));
    if (phone) await mineOne.click();
    else { await pane.locator('[data-novie-thing-for="both"] [role=radio]').focus(); await page.keyboard.press('ArrowRight', { delay: 80 }); } // held as a finger holds it: the choice follows the key while it is down
    check(await mineOne.locator('[role=radio]').getAttribute('aria-checked') === 'true', `${name}: "only mine" is chosen ${phone ? 'by finger' : 'with the keyboard'}`);
    await noOverflow('choice');
    await shot('8-only-mine');
    await box2.press('Enter');
    await row(card1).waitFor({ timeout: 5000 });
    const inView = await row(card1).evaluate((e) => { const r = e.getBoundingClientRect(), v = e.closest('.nt-thing-scroll').getBoundingClientRect(); return r.top >= v.top - 1 && r.bottom <= v.bottom + 1; });
    check(inView, `${name}: the line he added is in view`);
    for (let i = 0; i < 30 && (await atDoor()).values.items.length < 6; i += 1) await page.waitForTimeout(100);
    const kept = (await atDoor()).values.items;
    check(JSON.stringify(kept.map((x) => x.whose ?? null)) === JSON.stringify([null, null, 'him', 'her', 'her', 'him']) && kept[2].done === true, `${name}: only his is saved as his, and every other mark stayed`, JSON.stringify(kept.map((x) => x.whose ?? null)));

    // She takes a line over while his tick waits; and a word nobody here knows costs nothing but that line.
    await row(posts).click();
    await doorApi(base, { herThingEdit: { thing: whoseId, values: { items: kept.map((x) => (x.text === posts ? { ...x, whose: 'her' } : x.text === floor ? { ...x, whose: 'the-neighbor' } : x)) } } });
    await pane.locator('[data-novie-thing-not-his]').waitFor({ timeout: 8000 });
    check((await atDoor()).values.items[1].done === false && await row(posts).getAttribute('aria-checked') === 'false', `${name}: a tick on a line that just became hers is dropped and said`);
    check(await pane.locator('[data-novie-thing-item]').count() === 6 && await row(floor).getAttribute('aria-disabled') === 'true' && await row(card1).getAttribute('aria-disabled') === null, `${name}: an unknown mark leaves the list as it is and only that line can't be ticked`);
    await noOverflow('not his');
    await shot('9-not-his');
    await pane.locator('[data-novie-thing-close]').click();
    await pane.waitFor({ state: 'detached', timeout: 5000 });

    // 8. Planted faults: HTML/URL/script plain text (S1), unknown part refused (422), too big refused (422).
    await say('#list-hostile');
    const cards = page.locator('[data-novie-thing-card]');
    await page.waitForFunction(() => document.querySelectorAll('[data-novie-thing-card]').length >= 3, null, { timeout: 15000 });
    await cards.last().click();
    await pane.waitFor({ timeout: 8000 });
    const s1 = await page.evaluate(() => ({
      bad: window.__bad ?? null,
      links: document.querySelectorAll('[data-novie-thing-pane] a, [data-novie-things] a').length,
      imgs: document.querySelectorAll('[data-novie-thing-pane] img, [data-novie-things] img').length,
      scripts: document.querySelectorAll('[data-novie-thing-pane] script, [data-novie-things] script').length,
      text: document.querySelector('[data-novie-thing-pane]')?.textContent || '',
    }));
    check(s1.bad === null && s1.links === 0 && s1.imgs === 0 && s1.scripts === 0 && s1.text.includes('<script>window.__bad=1</script>'), `${name}: S1 hostile HTML/URL/script stays plain text`);
    await shot('6-hostile-plain');

    await doorApi(base, {
      rawThing: {
        thing: 'h_badkind99', rev: 1,
        look: { title: 'Bad', parts: [{ kind: 'slider', name: 'x' }] },
        values: { x: [] }, by: 'her', at: '2026-12-28T14:00:00Z', back: false,
        last: { added: [], removed: [], ticked: [], unticked: [] },
      },
    });
    const badKindRes = await ctx.request.get(`${base}/api/novie-tab/thing?thing=h_badkind99`);
    check(badKindRes.status() === 422 && (await badKindRes.json()).code === 'bad_thing', `${name}: unknown part refused with bad_thing`);

    await doorApi(base, {
      rawThing: {
        thing: 'h_toobig999', rev: 1,
        look: { title: 'Big', parts: [{ kind: 'list', name: 'a' }, { kind: 'list', name: 'b' }] },
        values: {
          a: Array.from({ length: 200 }, (_, i) => ({ text: `${String(i).padStart(3, '0')}${'x'.repeat(197)}`, done: false })),
          b: Array.from({ length: 200 }, (_, i) => ({ text: `${String(i).padStart(3, '0')}${'y'.repeat(197)}`, done: false })),
        },
        by: 'her', at: '2026-12-28T14:00:00Z', back: false,
        last: { added: [], removed: [], ticked: [], unticked: [] },
      },
    });
    const tooBigRes = await ctx.request.get(`${base}/api/novie-tab/thing?thing=h_toobig999`);
    check(tooBigRes.status() === 422 && (await tooBigRes.json()).code === 'bad_thing', `${name}: over-64KB thing refused with bad_thing`);

    check(elsewhere.length === 0, `${name}: no external requests`, elsewhere.join(' '));
    check(errors.length === 0, `${name}: no page errors`, errors.join(' | '));
    await ctx.close();
  } catch (e) { check(false, `${name}: ${String(e.message).split('\n')[0]}`); } finally { child.kill(); }
}

(async () => {
  if (!fs.existsSync(path.join(DIST, 'ui-v2.html'))) { console.error(`no build at ${DIST}`); process.exit(1); }
  const browser = await pw.chromium.launch(process.env.QA_CHROME_PATH ? { executablePath: process.env.QA_CHROME_PATH } : {});
  try { await Promise.all(CASES.map((c) => one(browser, c))); } finally { await browser.close(); }
  console.log(`SUMMARY: ${passed} passed, ${failed} failed`); process.exit(failed ? 1 : 0);
})();
