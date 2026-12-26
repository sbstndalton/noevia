#!/usr/bin/env node
// Browser check and pictures of Settings > Devices > "Novie can work in Noevia" (/api/novie-door), answered here with made-up data on top of
// qa/v2-stub-server.cjs: on with a list, being turned off, off, not saved, no key, the server can't tell, not offered at all. 390 and 1440
// wide in dark and light, 320 wide in all nine languages.   npm run build && QA_SHOTS=<dir> node qa/v2-novie-in-noevia.cjs
'use strict';
const path = require('node:path');
const fs = require('node:fs');
const { spawn } = require('node:child_process');
const { takePort } = require('./ports.cjs');

const DIST = path.resolve(process.env.QA_DIST || path.join(__dirname, '..', 'dist'));
const SHOTS = process.env.QA_SHOTS || '';
const { chromium } = require(process.env.PLAYWRIGHT_MODULE || 'playwright');
let failed = 0;
const check = (ok, m) => { if (!ok) failed++; console.log(`${ok ? 'PASS' : 'FAIL'}: ${m}`); };

const now = Math.floor(Date.now() / 1000);
const project = (name) => ({ id: `proj-${name || 'gone'}`, name });
const did = (min, kind, name, more = {}) => ({ at: now - min * 60, kind, project: name === undefined ? null : project(name), diary: false, result: 'ok', times: 1, ...more });
const ENTRIES = [
  did(2, 'document', 'Lighthouse'), did(3, 'chat', 'Lighthouse', { times: 3 }), did(5, 'project', 'Lighthouse'), did(6, 'projects'),
  did(1500, 'code_task', 'A garden shed with a very long name that has to wrap somewhere'), did(1510, 'chat', 'Lighthouse', { diary: true, result: 'diary_off' }),
  did(2890, 'document', 'Lighthouse', { result: 'unavailable' }), did(2895, 'document', 'Lighthouse', { result: 'too_long' }), did(2897, 'document', 'Lighthouse', { result: 'no_text' }), did(2900, 'waiting'), did(2950, 'goal', null), did(3000, 'project', undefined, { result: 'missing' }),
];

async function run(browser, port, { width, height, scheme, locale = 'en-GB' }) {
  const base = `http://127.0.0.1:${port}`;
  const label = `${width}-${scheme}${locale === 'en-GB' ? '' : `-${locale}`}`;
  const full = locale === 'en-GB';
  const server = spawn(process.execPath, [path.join(__dirname, 'v2-stub-server.cjs'), String(port)], { env: { ...process.env, QA_DIST: DIST, QA_APPEARANCE: scheme }, stdio: 'ignore' });
  let ctx;
  try {
    for (let i = 0; ; i++) {
      try { if ((await fetch(`${base}/api/ready`)).status < 500) break; } catch { /* not yet */ }
      if (i > 100) throw new Error('the stub server did not start');
      await new Promise((r) => setTimeout(r, 100));
    }
    await fetch(`${base}/api/auth/login/password`, { method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify({ username: 'qa-v2', password: 'qa-v2-password' }) });
    const phone = width < 768;
    ctx = await browser.newContext({ viewport: { width, height }, colorScheme: scheme, locale, isMobile: phone, hasTouch: phone });
    const p = await ctx.newPage();
    const errors = [];
    p.on('pageerror', (e) => errors.push(e.message));
    const st = { on: true, saved: true, changedAt: now - 4 * 86400, token: { id: 'd'.repeat(32), label: 'novie-door', lastUsedAt: now - 120 }, diary: false };
    let mode = 'ok';
    let release = null;
    const send = (route, status, body) => route.fulfill({ status, contentType: 'application/json', body: JSON.stringify(body) });
    await p.route(/\/api\/novie-door(\/last)?$/, async (route) => {
      if (mode === 'absent') return send(route, 404, { error: 'Not found' });
      if (route.request().url().endsWith('/last')) return send(route, 200, { entries: ENTRIES });
      if (mode === 'gone-quiet') return route.abort();
      if (route.request().method() === 'GET') return mode === 'blind' ? send(route, 503, { error: 'unavailable' }) : send(route, 200, st);
      const { on } = route.request().postDataJSON();
      if (mode === 'slow') await new Promise((r) => { release = r; });
      if (mode === 'unsaved') { Object.assign(st, { on: false, saved: false, changedAt: null }); return send(route, 503, { error: 'unavailable', connections: 'closed' }); }
      if (mode === 'between') return send(route, 200, st);
      Object.assign(st, { on, saved: true, changedAt: now });
      return send(route, 200, on ? st : { ...st, connections: mode === 'closing' ? 'closing' : 'closed' });
    });
    const card = p.locator('[data-novie-door]');
    const open = async (there = true) => {
      await p.goto('about:blank'); await p.goto(`${base}/#/settings/devices`);
      if (there) { await card.waitFor({ timeout: 15000 }); await card.scrollIntoViewIfNeeded(); }
      await p.waitForTimeout(500);
    };
    const shot = async (name) => { if (!SHOTS) return; fs.mkdirSync(SHOTS, { recursive: true }); await p.waitForTimeout(250); await p.screenshot({ path: path.join(SHOTS, `${label}-${name}.png`) }); };
    const fits = async (what) => {
      const m = await p.evaluate(() => {
        const box = document.querySelector('[data-novie-door]');
        const reach = (b) => { const r = b.getBoundingClientRect(); const a = getComputedStyle(b, '::after'); return Math.max(r.height, a.content === 'none' ? 0 : parseFloat(a.height) || 0); };
        return { side: document.documentElement.scrollWidth - innerWidth, over: [...box.querySelectorAll('*')].filter((e) => e.getBoundingClientRect().right > box.getBoundingClientRect().right + 1).length, small: [...box.querySelectorAll('button')].map((b) => Math.round(reach(b))).filter((h) => h < 44) };
      });
      check(m.side <= 0 && m.over === 0 && (!phone || m.small.length === 0), `${label}: ${what} fits, buttons are 44 px (${JSON.stringify(m)})`);
    };
    const press = (l) => (phone ? l.tap() : l.click());
    const sw = card.getByRole('switch');
    const noteIs = (n) => p.locator(`[data-novie-door-note="${n}"]`).waitFor({ state: 'attached', timeout: 5000 }).then(() => true, () => false);

    await open(); await fits('on'); await shot('1-on');
    check(await card.locator('li').count() === 5, `${label}: five things at first`);
    await press(card.locator('[aria-expanded]')); await fits('the whole list'); await card.locator('li').last().scrollIntoViewIfNeeded(); await shot('2-all');
    check(await card.locator('li').count() === ENTRIES.length, `${label}: all on a tap`);
    await open(); mode = 'slow'; await press(sw);
    check(await noteIs('cutting') && await sw.getAttribute('aria-checked') === 'true', `${label}: still on while it is being cut`); await fits('being cut'); if (full) await shot('3-cutting');
    for (let i = 0; !release && i < 50; i++) await p.waitForTimeout(50);
    release();
    check(await noteIs('cut') && await sw.getAttribute('aria-checked') === 'false', `${label}: off when the server has answered`); await fits('cut'); await shot('4-cut');
    check(await sw.evaluate((e) => e === document.activeElement), `${label}: the keyboard is on the switch`);
    const again = () => p.evaluate(() => document.dispatchEvent(new Event('visibilitychange')));
    mode = 'gone-quiet'; await again();
    check(await card.locator('[data-novie-door-blind]').waitFor({ timeout: 5000 }).then(() => true, () => false) && await p.locator('[data-novie-door-note]').count() === 0, `${label}: says that it can't be checked`); await fits("can't be checked"); await shot('4a-cannot-check');
    Object.assign(st, { on: false, saved: true }); mode = 'ok'; await open(); mode = 'gone-quiet'; await press(sw);
    check(await noteIs('unclear') && await sw.count() === 0 && await card.getByRole('button').first().evaluate((e) => e === document.activeElement), `${label}: maybe on: no position, and the way to turn it off`); await fits('maybe on'); await shot('4c-maybe-on');
    release = null; mode = 'slow'; await press(card.getByRole('button').first());
    check(await noteIs('cutting') && await sw.count() === 0 && await card.getByRole('button').first().isDisabled(), `${label}: no position while "off" is on its way out of maybe on`); await fits('maybe on, being turned off'); await shot('4d-maybe-on-closing');
    for (let i = 0; !release && i < 50; i++) await p.waitForTimeout(50);
    release();
    check(await noteIs('cut') && await sw.getAttribute('aria-checked') === 'false', `${label}: off once the server says so`);
    Object.assign(st, { on: true, saved: true }); mode = 'closing'; await open(); await press(sw);
    check(await noteIs('closing'), `${label}: says that something is still closing`); await fits('still closing'); await shot('4b-closing');
    Object.assign(st, { on: true, saved: true }); mode = 'between'; await open(); await press(sw);
    check(await noteIs('onAgain') && await sw.getAttribute('aria-checked') === 'true', `${label}: turned on by somebody else in between`); await fits('on again'); await shot('4e-on-again');
    Object.assign(st, { on: true, saved: true }); mode = 'unsaved'; await open(); await press(sw);
    const warns = () => card.locator('[data-novie-door-unsaved]').waitFor({ timeout: 5000 }).then(() => true, () => false);
    check(await noteIs('cut') && await warns(), `${label}: says that it wasn't saved`); await fits('not saved'); await shot('5-unsaved');
    await open(); check(await warns(), `${label}: still says so after a reload`); await fits('not saved, after a reload'); if (full) await shot('5b-unsaved-reloaded');
    if (full) {
      mode = 'ok'; Object.assign(st, { on: false, saved: true, changedAt: now - 600, token: null }); await open(); await fits('no key'); await shot('6-no-key');
      await sw.focus(); await p.keyboard.press('Space');
      check(await p.waitForFunction(() => document.querySelector('[data-novie-door] [role=switch]')?.getAttribute('aria-checked') === 'true', null, { timeout: 5000 }).then(() => true, () => false), `${label}: works with the keyboard`);
      mode = 'blind'; await open(); check(await sw.count() === 0, `${label}: no switch while the server can't tell`); await fits('unknown'); await shot('7-unknown');
      mode = 'absent'; await open(false); await p.waitForTimeout(800);
      check(await card.count() === 0 && !(await p.locator('body').innerText()).includes('Novie can work'), `${label}: nothing without the server's yes`); await shot('8-absent');
    }
    check(errors.length === 0, `${label}: no page errors ${errors.join('; ')}`);
  } catch (e) { check(false, `${label}: ${e && e.message}`); } finally {
    if (ctx) await ctx.close();
    server.kill();
  }
}

(async () => {
  const browser = await chromium.launch(process.env.QA_CHROME_PATH ? { executablePath: process.env.QA_CHROME_PATH } : {});
  const jobs = [];
  for (const [width, height] of [[390, 844], [1440, 900]]) for (const scheme of ['dark', 'light']) jobs.push({ width, height, scheme });
  for (const locale of ['en-GB', 'de-DE', 'es-ES', 'fr-FR', 'it-IT', 'nb-NO', 'nl-NL', 'pt-BR', 'sv-SE']) jobs.push({ width: 320, height: 568, scheme: 'dark', locale });
  await Promise.all([0, 1, 2].map(async () => { for (let job = jobs.shift(); job; job = jobs.shift()) await run(browser, takePort(), job); }));
  await browser.close();
  console.log(failed ? `${failed} check(s) failed` : 'v2-novie-in-noevia: all checks passed');
  process.exit(failed ? 1 : 0);
})();
