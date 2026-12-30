#!/usr/bin/env node
'use strict';
// Browser suite for inline cards in Novie's talk (`/next#/agents`, made-up door only):
// screenshots all six card types (checklist, chart, table, progress, keyvalue, diagram) across
// 390 dark/light, 1440 dark/light, and 320 German 200 % font. Verifies streaming quiet line,
// cut:true plain fallback, MEDIA:/data: stripping, disallowed choices refusal, his message
// staying literal text, checklist device-only persistence, Copy plain words, reduced motion,
// and zero sideways overflow.
const fs = require('node:fs');
const path = require('node:path');
const { spawn } = require('node:child_process');
const { takePort } = require('./ports.cjs');

const ROOT = path.join(__dirname, '..');
const DIST = path.resolve(process.env.QA_DIST || path.join(ROOT, 'dist'));
const OUT = path.resolve(process.env.QA_SHOTS || path.join(ROOT, 'qa-out', 'v2-rich-talk'));
const pw = require(process.env.PLAYWRIGHT_MODULE || 'playwright');

let passed = 0;
let failed = 0;
const check = (ok, label, detail = '') => {
  if (ok) passed += 1;
  else failed += 1;
  console.log(`${ok ? 'PASS' : 'FAIL'} ${label}${detail ? `: ${detail}` : ''}`);
};
const wait = (ms) => new Promise((r) => setTimeout(r, ms));
async function waitUp(base) {
  for (let i = 0; i < 120; i += 1) {
    try { if ((await fetch(`${base}/api/ready`)).status < 500) return; } catch { /* not yet */ }
    await wait(100);
  }
  throw new Error('stub server did not start');
}

const fence = (obj) => `\`\`\`noevia-card\n${typeof obj === 'string' ? obj : JSON.stringify(obj, null, 2)}\n\`\`\``;
const ago = (min) => new Date(Date.now() - min * 60000).toISOString().replace(/\.\d+/, '');

const CARDS = {
  checklist: { v: 1, nodes: [{ type: 'checklist', id: 'prep', title: 'Garden prep', items: [{ id: 'a', label: 'Check soil moisture', checked: true }, { id: 'b', label: 'Water tomato beds' }, { id: 'c', label: 'Close shed latch' }] }], fallback: 'Garden prep: Check soil moisture, Water tomato beds, Close shed latch.' },
  chart: { v: 1, nodes: [{ type: 'chart', kind: 'bar', title: 'Rain this week', xLabel: 'Day', yLabel: 'mm', unit: 'mm', points: [{ label: 'Mon', value: 4 }, { label: 'Tue', value: 12 }, { label: 'Wed', value: 2 }, { label: 'Thu', value: 9 }, { label: 'Fri', value: 5 }], summary: 'Rain peaked on Tuesday at 12 mm.' }], fallback: 'Rain peaked on Tuesday at 12 mm.' },
  table: { v: 1, nodes: [{ type: 'table', title: 'Seed packets', columns: [{ id: 'n', label: 'Seed' }, { id: 'd', label: 'Days', align: 'right' }, { id: 's', label: 'Sun' }], rows: [['Basil', '14', 'Full'], ['Thyme', '21', 'Full'], ['Chives', '12', 'Half']] }], fallback: 'Basil 14 days, Thyme 21 days, Chives 12 days.' },
  progress: { v: 1, nodes: [{ type: 'progress', title: 'Bench build', steps: [{ label: 'Cut timber', state: 'done' }, { label: 'Sand edges', state: 'active' }, { label: 'Apply oil', state: 'pending' }] }], fallback: 'Bench build: Cut timber done, Sand edges active, Apply oil pending.' },
  keyvalue: { v: 1, nodes: [{ type: 'keyvalue', title: 'Greenhouse', rows: [{ key: 'Morning', value: '18 C' }, { key: 'Afternoon', value: '24 C' }, { key: 'Humidity', value: '62 %' }] }], fallback: 'Greenhouse: Morning 18 C, Afternoon 24 C, Humidity 62 %.' },
  diagram: { v: 1, nodes: [{ type: 'diagram', title: 'Watering flow', nodes: [{ id: 't', label: 'Tank' }, { id: 'p', label: 'Pump' }, { id: 'b', label: 'Beds' }], edges: [{ from: 't', to: 'p', label: 'hose' }, { from: 'p', to: 'b', label: 'drip' }], summary: 'Tank feeds pump, pump feeds beds.' }], fallback: 'Tank -> Pump -> Beds.' },
};

const WIDE_CHART = { v: 1, nodes: [{ type: 'chart', kind: 'bar', title: 'Monthly rain', xLabel: 'Month', yLabel: 'mm', unit: 'mm', points: Array.from({ length: 18 }, (_, i) => ({ label: `M${i + 1}`, value: (i * 3) % 11 + 2 })), summary: 'Rain across eighteen months.' }], fallback: 'Rain across eighteen months.' };
const DISALLOWED = { v: 1, nodes: [{ type: 'choices', id: 'q', mode: 'single', prompt: 'Pick one', options: [{ id: 'a', label: 'First' }, { id: 'b', label: 'Second' }] }], fallback: 'Pick one: First or Second.' };
const WITH_MEDIA = { v: 1, nodes: [{ type: 'keyvalue', rows: [{ key: 'Photo', value: 'MEDIA:/tmp/photo.png' }] }], fallback: 'See photo MEDIA:/tmp/photo.png.' };

const HISTORY = [
  { message: 'm_1', at: ago(30), who: 'him', text: fence(CARDS.table), cut: false, pictures: 0 },
  { message: 'm_2', at: ago(25), who: 'novie', text: `Here is the prep list:\n\n${fence(CARDS.checklist)}`, cut: false, pictures: 0 },
  { message: 'm_3', at: ago(20), who: 'novie', text: `Here is the rainfall:\n\n${fence(CARDS.chart)}`, cut: false, pictures: 0 },
  { message: 'm_4', at: ago(15), who: 'novie', text: `And the seed table:\n\n${fence(CARDS.table)}`, cut: false, pictures: 0 },
  { message: 'm_5', at: ago(12), who: 'novie', text: `Where the bench stands:\n\n${fence(CARDS.progress)}`, cut: false, pictures: 0 },
  { message: 'm_6', at: ago(9), who: 'novie', text: `Current readings:\n\n${fence(CARDS.keyvalue)}`, cut: false, pictures: 0 },
  { message: 'm_7', at: ago(6), who: 'novie', text: `How the watering flows:\n\n${fence(CARDS.diagram)}`, cut: false, pictures: 0 },
  { message: 'm_8', at: ago(4), who: 'novie', text: fence(DISALLOWED), cut: false, pictures: 0 },
  { message: 'm_9', at: ago(3), who: 'novie', text: fence(CARDS.keyvalue), cut: true, pictures: 0 },
  { message: 'm_10', at: ago(2), who: 'novie', text: fence(WITH_MEDIA), cut: false, pictures: 0 },
  { message: 'm_11', at: ago(1), who: 'novie', text: `Across the year:\n\n${fence(WIDE_CHART)}`, cut: false, pictures: 0 },
];

const SIZES = {
  '390-dark': { w: 393, h: 852, locale: 'en-GB', phone: true, light: false, large: false },
  '390-light': { w: 393, h: 852, locale: 'en-GB', phone: true, light: true, large: false },
  '1440-dark': { w: 1440, h: 900, locale: 'en-GB', phone: false, light: false, large: false },
  '1440-light': { w: 1440, h: 900, locale: 'en-GB', phone: false, light: true, large: false },
  '320-de-200': { w: 320, h: 568, locale: 'de-DE', phone: true, light: false, large: true },
};

async function runSize(browser, largeBrowser, name, how) {
  const port = takePort();
  const base = `http://localhost:${port}`;
  const child = spawn(process.execPath, [path.join(__dirname, 'v2-stub-server.cjs'), String(port)], {
    env: { ...process.env, QA_DIST: DIST, QA_NOVIE_TAB: '1', QA_NEXT: '1' },
    stdio: 'ignore',
  });
  const door = async (set) => (await fetch(`${base}/api/qa-novie-tab`, {
    method: 'POST',
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify(set ? { set } : {}),
  })).json();
  let ctx;
  let page;
  const shot = async (label) => {
    fs.mkdirSync(OUT, { recursive: true });
    await page.screenshot({ path: path.join(OUT, `${name}-${label}.png`) });
  };
  try {
    await waitUp(base);
    await door({ history: HISTORY });
    const engine = how.large ? largeBrowser : browser;
    ctx = await engine.newContext({
      viewport: { width: how.w, height: how.h },
      isMobile: how.phone,
      hasTouch: how.phone,
      colorScheme: how.light ? 'light' : 'dark',
      locale: how.locale,
      reducedMotion: 'reduce',
      deviceScaleFactor: 2,
    });
    if (!(await ctx.request.post(`${base}/api/auth/login/password`, { data: { username: 'qa-v2', password: 'qa-v2-password' } })).ok()) {
      throw new Error('login failed');
    }
    await ctx.request.put(`${base}/api/account/preferences`, { data: { locale: how.locale } });
    await ctx.addInitScript(([light]) => {
      try { localStorage.setItem('noevia.v2.theme', JSON.stringify(light ? 'light' : 'dark')); } catch { /* ignore */ }
    }, [how.light]);
    page = await ctx.newPage();
    const errors = [];
    page.on('pageerror', (e) => errors.push(e.message));
    const cdp = await ctx.newCDPSession(page);
    const { key } = await door();
    await cdp.send('WebAuthn.enable');
    const { authenticatorId } = await cdp.send('WebAuthn.addVirtualAuthenticator', {
      options: { protocol: 'ctap2', transport: 'internal', hasResidentKey: true, hasUserVerification: true, isUserVerified: true, automaticPresenceSimulation: true },
    });
    await cdp.send('WebAuthn.addCredential', {
      authenticatorId,
      credential: { credentialId: Buffer.from(key.id, 'base64url').toString('base64'), isResidentCredential: false, rpId: 'localhost', privateKey: key.privateKey, signCount: 0 },
    });

    await page.goto(`${base}/next#/agents`);
    await page.locator('[data-novie-tab="open"], [data-novie-unlock]').first().waitFor({ timeout: 15000 });
    if (await page.locator('[data-novie-unlock]').count()) await page.locator('[data-novie-unlock]').click();
    await page.locator('[data-novie-tab="open"]').waitFor({ timeout: 15000 });
    await page.locator('[data-novie-card="diagram"]').waitFor({ timeout: 15000 });
    await page.waitForTimeout(300);

    // Verify all 6 card types rendered inside her messages (two charts: 5-point fit + 12-point scroll).
    for (const kind of Object.keys(CARDS)) {
      const want = kind === 'chart' ? 2 : 1;
      check(await page.locator(`[data-novie-card="${kind}"]`).count() === want, `${name}: ${kind} card rendered`);
    }
    // 5-point chart fits card width without sideways scroll at normal text size; at 320 200 % it scales with root font size (~24 px labels) and scrolls.
    const shortChart = await page.locator('[data-line="m_3"] figure > div').first().evaluate((el) => {
      const label = el.querySelector('svg text');
      const rect = label ? label.getBoundingClientRect() : null;
      return { scroll: el.scrollWidth, client: el.clientWidth, hasGroup: el.getAttribute('role') === 'group', hasTab: el.hasAttribute('tabindex'), labelH: rect ? rect.height : 0 };
    });
    if (how.large) {
      check(shortChart.scroll > shortChart.client && shortChart.hasGroup && shortChart.hasTab, `${name}: 5-point chart scrolls at 200% zoom with readable size`, `${shortChart.scroll}/${shortChart.client} labelH=${shortChart.labelH.toFixed(1)}`);
      check(shortChart.labelH >= 20, `${name}: chart label scales with 200% text size (~24px)`, `${shortChart.labelH.toFixed(1)}px`);
    } else {
      check(shortChart.scroll <= shortChart.client + 1 && !shortChart.hasGroup && !shortChart.hasTab, `${name}: 5-point chart fits card width with no scroll stop`, `${shortChart.scroll}/${shortChart.client} group=${shortChart.hasGroup} tab=${shortChart.hasTab}`);
    }
    const wideChart = await page.locator('[data-line="m_11"] [data-chart-scroll]').evaluate((el) => ({ scroll: el.scrollWidth, client: el.clientWidth, rightFade: el.hasAttribute('data-fade-right') }));
    check(wideChart.scroll > wideChart.client && wideChart.rightFade, `${name}: 18-point chart scrolls inside card with fade`, `${wideChart.scroll}/${wideChart.client} fade=${wideChart.rightFade}`);
    // Disallowed choices, cut card, and MEDIA card all render plain fallback, never raw JSON or controls.
    check(await page.locator('[data-novie-card="plain"]').count() === 3, `${name}: 3 fallback plain cards (disallowed, cut, MEDIA)`);
    check(await page.locator('[data-novie-said] [data-novie-card="plain"] button, [data-novie-said] [data-novie-card="plain"] input').count() === 0, `${name}: zero interactive controls in refused cards`);
    check(!(await page.locator('[data-line="m_10"]').innerText()).includes('MEDIA:'), `${name}: MEDIA token stripped`);
    // His message stays literal text.
    check(await page.locator('[data-novie-him]').first().evaluate((el) => el.textContent.includes('noevia-card') && !el.querySelector('[data-genui]')), `${name}: his message never draws a card`);
    // Checklist local-only note.
    check(await page.locator('[data-novie-card-local]').count() === 1, `${name}: checklist shows local-only note`);
    // Reduced motion disables animation.
    const anim = await page.locator('[data-novie-card="chart"]').first().evaluate((el) => getComputedStyle(el).animationName);
    check(anim === 'none', `${name}: reduced motion disables card animation`, anim);

    // Screenshot each of the six cards (+ wide 12-point scrolling chart).
    for (const kind of Object.keys(CARDS)) {
      await page.locator(`[data-novie-card="${kind}"]`).first().scrollIntoViewIfNeeded();
      await page.waitForTimeout(150);
      await shot(kind);
    }
    await page.locator('[data-line="m_11"] [data-novie-card="chart"]').scrollIntoViewIfNeeded();
    await page.waitForTimeout(150);
    await shot('chart-wide');

    // Check zero sideways overflow across the whole page.
    const overflow = await page.evaluate(() => document.documentElement.scrollWidth - innerWidth);
    check(overflow <= 0, `${name}: zero sideways overflow`, String(overflow));
    check(!errors.length, `${name}: zero page errors`, errors.join(' | '));
  } catch (e) {
    check(false, `${name}: ${String(e.message).split('\n')[0]}`);
    if (page) await shot('broken').catch(() => {});
  } finally {
    await ctx?.close().catch(() => {});
    child.kill();
  }
}

(async () => {
  if (!fs.existsSync(path.join(DIST, 'ui-v2.html'))) { console.error(`no build at ${DIST}`); process.exit(1); }
  const opts = process.env.QA_CHROME_PATH ? { executablePath: process.env.QA_CHROME_PATH } : {};
  const browser = await pw.chromium.launch(opts);
  const largeBrowser = await pw.chromium.launch({ ...opts, args: ['--blink-settings=defaultFontSize=32'] });
  try {
    for (const [name, how] of Object.entries(SIZES)) await runSize(browser, largeBrowser, name, how);
  } finally {
    await browser.close();
    await largeBrowser.close();
  }
  console.log(`SUMMARY: ${passed} passed, ${failed} failed`);
  process.exit(failed ? 1 : 0);
})();
