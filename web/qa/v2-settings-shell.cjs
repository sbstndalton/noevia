#!/usr/bin/env node
// Browser check: the grouped Settings shell (breadcrumb, group headings, "/" search, per-row reset, Restore defaults) and the Providers and Environments pages,
// as the QA administrator and the QA member, desktop and phone, light and dark. Uses the stub with QA_AI_PANE=1 QA_CLI_RUNNER=1.
'use strict';
const path = require('node:path');
const fs = require('node:fs');
const net = require('node:net');
const { spawn } = require('node:child_process');

const ROOT = path.join(__dirname, '..');
const DIST = path.resolve(process.env.QA_DIST || path.join(ROOT, 'dist'));
let PORT = Number(process.env.QA_PORT || 31897);
const SHOTS = process.env.QA_SHOTS || process.env.QA_SCREENSHOTS || '';
const { chromium } = require(process.env.PLAYWRIGHT_MODULE || 'playwright');
let BASE = `http://127.0.0.1:${PORT}`;
const freePort = () => new Promise((res, rej) => { const s = net.createServer(); s.once('error', rej); s.listen(0, '127.0.0.1', () => { const { port } = s.address(); s.close(() => res(port)); }); });
const SIZES = { desktop: { viewport: { width: 1280, height: 800 } }, phone: { viewport: { width: 390, height: 844 }, isMobile: true, hasTouch: true } };

let failed = 0;
const check = (ok, m) => { if (!ok) failed++; console.log(`${ok ? 'PASS' : 'FAIL'}: ${m}`); };
const shot = async (p, name) => {
  // QA_SHOTS_STDOUT=1 prints the main shots as base64 lines ("SHOT <name> <base64 png>") for a run whose files cannot be fetched afterwards.
  if (process.env.QA_SHOTS_STDOUT === '1' && /^settings-/.test(name)) {
    const buf = await p.screenshot({ fullPage: false });
    console.log(`SHOT ${name} ${buf.toString('base64')}`);
  }
  if (!SHOTS) return;
  fs.mkdirSync(SHOTS, { recursive: true });
  await p.screenshot({ path: path.join(SHOTS, `${name}.png`), fullPage: false });
};

async function startStub(env) {
  PORT = await freePort();
  BASE = `http://127.0.0.1:${PORT}`;
  const child = spawn(process.execPath, [path.join(__dirname, 'v2-stub-server.cjs'), String(PORT)], { env: { ...process.env, QA_DIST: DIST, ...env }, stdio: 'ignore' });
  for (let i = 0; i < 100; i++) {
    try { if ((await fetch(`${BASE}/api/ready`)).status < 500) return child; } catch { /* not yet */ }
    await new Promise((r) => setTimeout(r, 100));
  }
  child.kill();
  throw new Error('stub server did not start');
}
const stopStub = (child) => new Promise((r) => { child.once('exit', r); child.kill(); });

async function signIn(p, user = 'qa-v2') {
  await p.locator('textarea, input[autocomplete^="username"], button:has-text("Use a password instead")').first().waitFor({ state: 'visible', timeout: 30000 });
  if (await p.locator('textarea').count()) return;
  const use = p.getByRole('button', { name: 'Use a password instead' });
  if (await use.count()) await use.click();
  await p.locator('input[autocomplete^="username"]').fill(user);
  await p.locator('input[autocomplete="current-password"]').fill('qa-v2-password');
  await p.locator('button[type=submit]').click();
  await p.waitForTimeout(1500);
  const later = p.getByRole('button', { name: 'Set up later' });
  if (await later.count()) { await later.click(); await p.waitForTimeout(1000); }
}

async function open(browser, size, scheme, hash, user = 'qa-v2', extra = {}) {
  const ctx = await browser.newContext({ ...SIZES[size], colorScheme: scheme, ...extra });
  const p = await ctx.newPage();
  const seen = { errors: [] };
  p.on('pageerror', (e) => seen.errors.push(e.message));
  await p.goto(BASE + '/#/chat');
  await p.waitForTimeout(600);
  await signIn(p, user);
  if (hash !== '#/chat') await p.goto(BASE + '/' + hash);
  await p.waitForTimeout(800);
  return { ctx, p, seen };
}
const overflow = (p) => p.evaluate(() => document.documentElement.scrollWidth - document.documentElement.clientWidth);





// Opens a Settings page from inside the open dialog: the phone's select, or the wide list's button.
async function goPage(p, name) {
  const sel = p.locator('select[aria-label="Settings page"]');
  if (await sel.isVisible()) await sel.selectOption({ label: name });
  else await p.locator('nav[aria-label="Settings pages"]').getByRole('button', { name, exact: true }).click();
  await p.waitForTimeout(800);
}
async function walk(browser, size, scheme, user) {
  const at = `${user} ${size} ${scheme}`;
  const admin = user === 'qa-v2';
  const { ctx, p, seen } = await open(browser, size, scheme, '#/settings/appearance', user);
  const dlg = p.getByRole('dialog').first();
  await dlg.waitFor({ state: 'visible', timeout: 20000 });
  const h1 = await dlg.locator('h1').innerText();
  check(/Settings/.test(await dlg.locator('[data-settings-crumb]').innerText()) && /Appearance/.test(h1), `${at}: breadcrumb header reads Settings / Appearance (${h1.replace(/\s+/g, ' ')})`);
  check((await dlg.locator('[data-restore-defaults]').count()) === 1, `${at}: Restore defaults is in the header`);
  if (size === 'desktop') {
    const groups = await dlg.locator('[data-settings-group]').evaluateAll((e) => e.map((x) => x.getAttribute('data-settings-group')));
    check(groups.join(',') === (admin ? 'general,agents,workspaces,connections,admin,more' : 'general,agents,workspaces,connections,more'), `${at}: left list is grouped (${groups.join(',')})`);
    await p.keyboard.press('/');
    check(await p.evaluate(() => document.activeElement?.hasAttribute('data-settings-search') === true), `${at}: "/" focuses the search`);
    await p.locator('[data-settings-search]:visible').first().fill(''); // the key may also type its character in the test browser
    await dlg.locator('h1').click(); // leave the box without closing the dialog
  }
  // per-row reset
  const motion = dlg.getByRole('switch', { name: /reduce motion|motion/i }).first();
  if (await motion.count()) {
    await motion.click();
    check((await dlg.locator('[data-setting-reset]').count()) === 1, `${at}: a changed row shows its reset icon`);
    await dlg.locator('[data-setting-reset]').first().click();
    check((await dlg.locator('[data-setting-reset]').count()) === 0 && (await motion.getAttribute('aria-checked')) === 'false', `${at}: the reset icon puts the row back and goes away`);
  } else check(false, `${at}: motion switch found`);
  await shot(p, `settings-${user}-${size}-${scheme}-appearance`);
  // Providers
  await goPage(p, 'Providers');
  await p.locator('[data-providers-pane]').waitFor({ state: 'visible', timeout: 20000 });
  await p.locator('[data-cli-row]').first().waitFor({ state: 'visible', timeout: 15000 }).catch(() => undefined);
  const rows = await p.locator('[data-provider-row], [data-cli-row]').count();
  check(rows >= 2, `${at}: the provider list shows the local engine and the sign-ins (${rows})`);
  const detailBefore = await p.locator('[data-provider-detail]').innerText();
  check(admin ? /MODELHOST|Apphost/.test(detailBefore) : /administrator/i.test(detailBefore), `${at}: local engine detail ${admin ? 'names its machines' : 'says only an administrator changes it'}`);
  await p.locator('[data-cli-row="claude"]').click();
  await p.waitForTimeout(500);
  const det = await p.locator('[data-provider-detail]').innerText();
  check(/Sign in|Sign out/.test(det), `${at}: a sign-in row opens its detail with Sign in / Sign out`);
  check(/Checked just now/.test(await p.locator('[data-checked]').innerText()), `${at}: "Checked just now"`);
  await shot(p, `settings-${user}-${size}-${scheme}-providers`);
  // Environments
  await goPage(p, 'Environments');
  if (admin) {
    await p.locator('[data-environments-pane]').waitFor({ state: 'visible', timeout: 20000 });
    await p.locator('[data-env-machine]:visible').first().waitFor({ state: 'visible', timeout: 15000 });
    const states = await p.locator('[data-env-machine]').evaluateAll((e) => e.filter((x) => x.getBoundingClientRect().width > 0).map((x) => x.getAttribute('data-env-state')));
    check(states.length >= 2 && states.every((x) => x === 'online'), `${at}: machines show their online state (${states.join(',')})`);
    if (size === 'desktop') check(await p.locator('[data-env-map]').isVisible(), `${at}: the map is drawn`);
    else check(!(await p.locator('[data-env-map]').isVisible()) && await p.locator('[data-env-list]').isVisible(), `${at}: the phone shows the list`);
    await p.getByRole('searchbox', { name: /find a machine/i }).fill('zzz-none');
    check(await p.getByText('No machine matches that.').isVisible(), `${at}: the machine search says when nothing matches`);
    await p.getByRole('searchbox', { name: /find a machine/i }).fill('');
  } else {
    await p.locator('[data-env-adminonly]').waitFor({ state: 'visible', timeout: 15000 });
    check(true, `${at}: a member is told the machines are for administrators`);
  }
  await shot(p, `settings-${user}-${size}-${scheme}-environments`);
  // General, Chat, Keybindings, About, Archive
  await goPage(p, 'General');
  await p.locator('[data-general-pane]').waitFor({ state: 'visible', timeout: 15000 });
  check((await p.locator('[data-general-pane] select').count()) === 1 && (await p.locator('[data-general-pane] [data-restore-defaults]').count()) === 1, `${at}: General has the language, notifications and Restore defaults`);
  await shot(p, `settings-${user}-${size}-${scheme}-general`);
  await goPage(p, 'Chat');
  await p.locator('[data-chat-pane]').waitFor({ state: 'visible', timeout: 15000 });
  const modEnter = p.locator('[data-chat-pane] [role=radio]').nth(1);
  await modEnter.click(); await p.waitForTimeout(1200);
  check((await p.locator('[data-chat-pane] [data-setting-reset]').count()) >= 1, `${at}: a changed send key shows its reset icon`);
  await p.locator('[data-chat-pane] [data-setting-reset]').first().click(); await p.waitForTimeout(1200);
  check((await p.locator('[data-chat-pane] [role=radio]').first().getAttribute('aria-checked')) === 'true', `${at}: the reset icon puts the send key back to Enter`);
  await shot(p, `settings-${user}-${size}-${scheme}-chat`);
  await goPage(p, 'Keybindings');
  await p.locator('[data-keybindings-pane]').waitFor({ state: 'visible', timeout: 15000 });
  const keys = await p.locator('[data-keys]').allInnerTexts();
  check(keys.includes('Enter') && keys.includes('Esc') && keys.includes('/'), `${at}: Keybindings lists Enter, Esc and / (${keys.join(' ')})`);
  await goPage(p, 'About');
  await p.locator('[data-about-pane]').waitFor({ state: 'visible', timeout: 15000 });
  check((await p.locator('[data-notices] li').count()) >= 5 && /T3 Tools Inc\./.test(await p.locator('[data-about-pane]').innerText().then(async (x) => x + (await p.locator('[data-t3-licence]').textContent()))), `${at}: About lists the notices and keeps the T3 Code MIT notice`);
  await shot(p, `settings-${user}-${size}-${scheme}-about`);
  await goPage(p, 'Archive');
  await p.locator('[data-archive-pane]').waitFor({ state: 'visible', timeout: 15000 });
  await p.waitForTimeout(800);
  const before = await p.locator('[data-archived-chat]').count();
  if (before > 0) {
    await p.locator('[data-archived-chat] button').first().click(); await p.waitForTimeout(1500);
    check((await p.locator('[data-archived-chat]').count()) === before - 1, `${at}: Restore takes a chat out of the archive list (${before} -> ${before - 1})`);
  } else check(await p.locator('[data-archive-empty]').isVisible(), `${at}: an empty archive says so`);
  await shot(p, `settings-${user}-${size}-${scheme}-archive`);
  await goPage(p, 'Scheduled tasks');
  await p.locator('[data-sched-pane]').waitFor({ state: 'visible', timeout: 15000 });
  check((await p.locator('[data-sched-pane] [role=switch]').count()) === 1 && (await p.locator('[data-sched-used]').count()) === 1, `${at}: Scheduled tasks shows the pause switch and tokens used today`);
  await shot(p, `settings-${user}-${size}-${scheme}-scheduled`);
  await goPage(p, 'Browser');
  await p.locator('[data-browser-pane] [data-browser-state]').waitFor({ state: 'visible', timeout: 15000 });
  check(true, `${at}: Browser shows the server's isolated-browser state (${await p.locator('[data-browser-state]').getAttribute('data-browser-state')})`);
  await goPage(p, 'Projects');
  await p.locator('[data-projects-pane]').waitFor({ state: 'visible', timeout: 15000 });
  check(true, `${at}: Projects lists the person's projects (${await p.locator('[data-project-row]').count()})`);
  await shot(p, `settings-${user}-${size}-${scheme}-projects`);
  await goPage(p, 'Sharing');
  await p.locator('[data-sharing-pane]').waitFor({ state: 'visible', timeout: 15000 });
  const shareLinks = await p.locator('[data-sharing-pane] [data-open-page]').evaluateAll((e) => e.map((x) => x.getAttribute('data-open-page')));
  check(admin ? shareLinks.includes('Members') && shareLinks.includes('Web address') : !shareLinks.includes('Members') && !shareLinks.includes('Web address') && shareLinks.includes('Devices'), `${at}: Sharing offers ${shareLinks.join(',')}`);
  await shot(p, `settings-${user}-${size}-${scheme}-sharing`);
  await goPage(p, 'Maintenance');
  await p.locator('[data-maintenance-pane]').waitFor({ state: 'visible', timeout: 15000 });
  const mLinks = await p.locator('[data-maintenance-pane] [data-open-page]').evaluateAll((e) => e.map((x) => x.getAttribute('data-open-page')));
  check(admin === mLinks.includes('Backups'), `${at}: Maintenance links ${mLinks.join(',')}`);
  await p.locator('[data-maintenance-pane] [data-open-page="Your data"]').click();
  await p.locator('[data-yourdata-pane], [data-data-pane]').first().waitFor({ state: 'visible', timeout: 15000 }).catch(() => {});
  await shot(p, `settings-${user}-${size}-${scheme}-maintenance`);
  check(await overflow(p) <= 0, `${at}: no sideways scroll`);
  check(seen.errors.length === 0, `${at}: no page errors (${seen.errors.join('; ')})`);
  await ctx.close();
}

(async () => {
  if (!fs.existsSync(path.join(DIST, 'index.html'))) { console.log(`FAIL: ${DIST} has no index.html: run npm run build first`); process.exit(1); }
  let browser;
  try {
    browser = await chromium.launch(process.env.QA_CHROME_PATH ? { executablePath: process.env.QA_CHROME_PATH } : { channel: 'chrome' });
    // The stub keeps one signed-in account at a time, so each account gets its own stub.
    for (const user of ['qa-v2', 'qa-member']) {
      const server = await startStub({ QA_AI_PANE: '1', QA_CLI_RUNNER: '1', AGENTS_BACKEND: '1' });
      try { for (const size of ['desktop', 'phone']) for (const scheme of ['light', 'dark']) await walk(browser, size, scheme, user); } finally { await stopStub(server); }
    }
  } catch (e) { failed++; console.log(`FAIL: ${e.message}`); }
  finally { if (browser) await browser.close(); }
  console.log(failed ? `${failed} check(s) failed` : 'all checks passed');
  process.exit(failed ? 1 : 0);
})();
