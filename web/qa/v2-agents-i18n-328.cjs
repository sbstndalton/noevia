#!/usr/bin/env node
// Playwright verification + screenshots for web#328 (the Agents screen speaks the interface language) at 1280x800 and 390x844 (touch),
// light and dark, in German (browser locale de-DE; the account language is "system"). "Show unfinished features" is on, so the sample
// composer, the approvals list (a drawer on a phone, a popover on a computer), the new-task run and the sample task composer all show.
// Each spot is checked for the German words from the catalogue, for no English left, and for German that fits without sideways overflow.
// Runs the stub with QA_HARNESSES=1 (the run chooser needs a harness). Every wait is on an element, never on English text.
//   npm run build && QA_SHOTS=<dir> node qa/v2-agents-i18n-328.cjs
'use strict';
const path = require('node:path');
const fs = require('node:fs');
const { spawn } = require('node:child_process');

const ROOT = path.join(__dirname, '..');
const DIST = path.resolve(process.env.QA_DIST || path.join(ROOT, 'dist'));
const PORT = Number(process.env.QA_PORT || 31838);
const SHOTS = process.env.QA_SHOTS || process.env.QA_SCREENSHOTS || '';
const { chromium } = require(process.env.PLAYWRIGHT_MODULE || 'playwright');
const BASE = `http://127.0.0.1:${PORT}`;

let failed = 0;
const pass = (m) => console.log(`PASS: ${m}`);
const fail = (m) => { failed++; console.log(`FAIL: ${m}`); };
const check = (ok, m) => (ok ? pass(m) : fail(m));
const shot = async (p, name) => {
  if (!SHOTS) return;
  fs.mkdirSync(SHOTS, { recursive: true });
  await p.screenshot({ path: path.join(SHOTS, `${name}.png`) });
  console.log(`SHOT: ${name}.png`);
};

/** A catalogue value read from the source (the check compares with the catalogue, not a copy of the German). */
function word(loc, key) {
  const area = key.split('.')[0];
  const text = fs.readFileSync(path.join(ROOT, 'src', 'v2', 'i18n', area, `${loc}.ts`), 'utf8');
  const m = new RegExp(`"${key.replace(/\./g, '\\.')}": ("(?:[^"\\\\]|\\\\.)*")`).exec(text);
  if (!m) throw new Error(`${area}/${loc} has no ${key}`);
  return JSON.parse(m[1]);
}
const de = (k) => word('de-DE', k);
const en = (k) => word('en-GB', k);

async function waitUp() {
  for (let i = 0; i < 100; i++) {
    try { if ((await fetch(`${BASE}/api/ready`)).status < 500) return; } catch { /* not yet */ }
    await new Promise((r) => setTimeout(r, 100));
  }
  throw new Error('stub server did not start');
}
const post = (p, body = {}) => fetch(`${BASE}${p}`, { method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify(body) });

/** No English left: none of these English sentences shows in `text`. */
const escapeRe = (s) => s.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
const noEnglish = (text, keys) => keys.filter((k) => en(k) !== de(k) && new RegExp(`(^|[^\\p{L}])${escapeRe(en(k))}(?![\\p{L}])`, 'u').test(text)).map(en);
/** Elements inside `root` whose text runs past their own box (German is longer than English). */
const overflowing = (loc) => loc.evaluateAll((roots) => roots.flatMap((root) => [...root.querySelectorAll('button, span, p, h2, label, li')]
  .filter((e) => e.children.length === 0 && e.textContent.trim() && !e.closest('.sr-only') && getComputedStyle(e).display !== 'inline' && e.scrollWidth > e.clientWidth + 1)
  .map((e) => e.textContent.trim())));
const pageFits = (p) => p.evaluate(() => document.documentElement.scrollWidth <= window.innerWidth + 1);

async function runViewport(browser, opts) {
  const tag = `${opts.colorScheme}-${opts.viewport.width}`;
  const phone = !!opts.hasTouch;
  const tap = (loc) => (phone ? loc.tap() : loc.click());
  await post('/api/auth/logout');
  const login = await post('/api/auth/login/password', { username: 'qa-v2', password: 'qa-v2-password' });
  if (login.status !== 200) throw new Error(`sign-in failed (${login.status})`);
  const ctx = await browser.newContext({ ...opts, locale: 'de-DE' });
  await ctx.addInitScript(() => { try { localStorage.setItem('noevia.v2.showUnfinished', 'true'); } catch { /* ignore */ } });
  const p = await ctx.newPage();
  p.on('pageerror', (e) => fail(`${tag}: page error: ${e.message}`));
  try {
    // ── Feed: the sample composer ──
    await p.goto(`${BASE}/ui-v2.html#/agents/feed`);
    const box = p.locator(`textarea[placeholder="${de('agents.composer.ask')}"]`);
    const anyBox = p.locator('textarea').last();
    await anyBox.waitFor({ state: 'visible', timeout: 20000 });
    await p.locator('[role="tab"]', { hasText: de('agents.tab.tasks') }).first().waitFor({ state: 'visible', timeout: 15000 });
    check(await box.count() === 1, `${tag}: the composer placeholder is German (${await anyBox.getAttribute('placeholder')})`);
    const chip = p.locator('button', { hasText: de('agents.appr.chipManual') }).last();
    check(await chip.count() === 1, `${tag}: the approval chip reads "${de('agents.appr.chipManual')}"`);
    check(await p.getByText(de('agents.composer.project'), { exact: true }).count() >= 1, `${tag}: the project label is German`);
    const feedLeft = noEnglish(await p.locator('body').innerText(), ['agents.composer.project', 'agents.appr.chipManual', 'agents.sample.badge', 'agents.ch.new', 'agents.away.caught']);
    check(feedLeft.length === 0, `${tag}: no English on the feed (${feedLeft.join(' | ') || 'none'})`);
    check(await pageFits(p), `${tag}: the feed does not scroll sideways`);
    await anyBox.scrollIntoViewIfNeeded();
    await shot(p, `agents328-feed-${tag}`);

    // ── Approvals: a drawer on a phone, a popover on a computer ──
    const list = p.locator(phone ? '[data-slot="drawer-content"]' : '[data-radix-popper-content-wrapper]');
    for (let i = 0; i < 3 && !(await list.count()); i++) {
      await tap(chip);
      await list.first().waitFor({ state: 'visible', timeout: 4000 }).catch(() => undefined);
    }
    await list.first().waitFor({ state: 'visible', timeout: 10000 });
    await p.waitForTimeout(500); // the drawer's slide-in
    const listText = await list.first().innerText();
    if (phone) {
      check(await list.locator('h2', { hasText: de('agents.appr.title') }).count() === 1, `${tag}: the approvals drawer title is "${de('agents.appr.title')}"`);
      check(listText.includes(de('agents.appr.desc')), `${tag}: the drawer description is German`);
    }
    check(['agents.appr.manual', 'agents.appr.manualHint', 'agents.appr.auto', 'agents.appr.skip', 'agents.appr.skipHint'].every((k) => listText.includes(de(k))), `${tag}: the approval choices are German`);
    const apprLeft = noEnglish(listText, ['agents.appr.title', 'agents.appr.desc', 'agents.appr.manual', 'agents.appr.manualHint', 'agents.appr.auto', 'agents.appr.autoHint', 'agents.appr.skip', 'agents.appr.skipHint']);
    check(apprLeft.length === 0, `${tag}: no English in the approvals list (${apprLeft.join(' | ') || 'none'})`);
    const apprOver = await overflowing(list);
    check(apprOver.length === 0, `${tag}: the German approval text fits (${apprOver.join(' | ') || 'no overflow'})`);
    await shot(p, `agents328-approvals-${tag}`);
    await tap(list.locator('button', { hasText: de('agents.appr.manual') }).first());
    await list.first().waitFor({ state: 'hidden', timeout: 10000 });

    // ── A new task: the run with "Neue Aufgabe" and a German Close ──
    await anyBox.fill('QA: Notizen aufräumen');
    let chooser = false;
    for (let i = 0; i < 3 && !chooser; i++) {
      await anyBox.press('Enter');
      chooser = await p.locator('[data-harness-chooser="ready"]').waitFor({ state: 'visible', timeout: 6000 }).then(() => true, () => false);
    }
    if (!chooser) throw new Error('the run chooser did not open');
    await tap(p.locator('[data-harness-chooser] button', { hasText: de('agents.harness.start') }).first());
    const runHead = p.getByText(de('agents.run.newTask'), { exact: true });
    await runHead.waitFor({ state: 'visible', timeout: 10000 });
    const close = p.locator('button', { hasText: de('common.close') });
    check(await close.count() >= 1 && await close.first().isVisible(), `${tag}: Close reads "${de('common.close')}"`);
    check(await p.locator('button', { hasText: /^Close$/ }).count() === 0, `${tag}: no English Close`);
    check(await p.locator(`textarea[placeholder="${de('agents.composer.message')}"]`).count() === 1, `${tag}: the follow-up placeholder is German`);
    const runLeft = noEnglish(await p.locator('body').innerText(), ['agents.run.newTask', 'agents.run.plan', 'agents.run.step1', 'agents.run.editPlan', 'agents.run.start', 'agents.composer.message']);
    check(runLeft.length === 0, `${tag}: no English in the run (${runLeft.join(' | ') || 'none'})`);
    const runRow = runHead.locator('xpath=ancestor::div[2]');
    const runOver = await overflowing(runRow);
    check(runOver.length === 0, `${tag}: the German run text fits (${runOver.join(' | ') || 'no overflow'})`);
    check(await pageFits(p), `${tag}: the run does not scroll sideways`);
    await runHead.scrollIntoViewIfNeeded();
    await shot(p, `agents328-run-${tag}`);

    // ── Tasks: the sample task composer ──
    await p.goto(`${BASE}/ui-v2.html#/agents/tasks`);
    await p.reload({ waitUntil: 'domcontentloaded' });
    const add = p.locator('form input').last();
    await add.waitFor({ state: 'visible', timeout: 15000 });
    check(await add.getAttribute('placeholder') === de('agents.tasks.addPlaceholder'), `${tag}: the task composer placeholder is "${de('agents.tasks.addPlaceholder')}"`);
    check(await add.getAttribute('aria-label') === de('agents.tasks.addAria'), `${tag}: the task composer label is German`);
    check(await p.locator('form button', { hasText: de('agents.add') }).count() === 1, `${tag}: the Add button is German`);
    const tasksLeft = noEnglish(await p.locator('body').innerText(), ['agents.tasks.sample', 'agents.sample.preview', 'agents.routines.title', 'agents.add', 'common.preview', 'agents.sample.banner']);
    check(tasksLeft.length === 0, `${tag}: no English on Tasks (${tasksLeft.join(' | ') || 'none'})`);
    check(await pageFits(p), `${tag}: Tasks does not scroll sideways`);
    await add.scrollIntoViewIfNeeded();
    await shot(p, `agents328-tasks-${tag}`);
  } catch (e) {
    fail(`${tag}: ${e.message}`);
    await shot(p, `agents328-error-${tag}`).catch(() => undefined);
    console.log(`PAGE TEXT: ${(await p.evaluate(() => document.body.innerText).catch(() => '')).slice(0, 1500).replace(/\s+/g, ' ')}`);
  } finally { await ctx.close(); }
}

(async () => {
  if (!fs.existsSync(path.join(DIST, 'ui-v2.html'))) {
    console.error(`no build at ${DIST}: run npm run build first`);
    process.exit(1);
  }
  let browser;
  try {
    browser = await chromium.launch(process.env.QA_CHROME_PATH ? { executablePath: process.env.QA_CHROME_PATH } : {});
    for (const colorScheme of ['light', 'dark']) {
      for (const opts of [{ viewport: { width: 1280, height: 800 }, colorScheme }, { viewport: { width: 390, height: 844 }, isMobile: true, hasTouch: true, colorScheme }]) {
        const server = spawn(process.execPath, [path.join(__dirname, 'v2-stub-server.cjs'), String(PORT)], { env: { ...process.env, QA_DIST: DIST, QA_HARNESSES: '1' }, stdio: 'ignore' });
        try {
          await waitUp();
          await runViewport(browser, opts);
        } finally { server.kill(); await new Promise((r) => setTimeout(r, 300)); }
      }
    }
  } catch (e) {
    fail(`run: ${e.stack || e.message}`);
  } finally {
    if (browser) await browser.close();
  }
  console.log(failed ? `RESULT: FAIL (${failed})` : 'RESULT: PASS');
  process.exit(failed ? 1 : 0);
})();
