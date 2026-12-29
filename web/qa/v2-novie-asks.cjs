#!/usr/bin/env node
// A question of Novie's, seen from every page: browser check and pictures on the stub server's made-up door. He is on the Diary, in Chat, Code or Settings; she asks; the line at the top says so
// without a word of the question, and one press leads to her talk with Deny in reach. And while a question of Code's stands open: what a press does in the moment the line comes. Phone (320 px in German, 393), on its side, a computer with the Settings dialog.
'use strict';
const fs = require('node:fs');
const path = require('node:path');
const { spawn } = require('node:child_process');
const { takePort } = require('./ports.cjs');

const DIST = path.resolve(process.env.QA_DIST || path.join(__dirname, '..', 'dist'));
const OUT = path.resolve(process.env.QA_SHOTS || path.join(__dirname, '..', '..', 'reports', 'novie-asks'));
const { chromium } = require(process.env.PLAYWRIGHT_MODULE || 'playwright-core');
const SIZES = { '320-de': { w: 320, h: 640, phone: true, locale: 'de-DE' }, 393: { w: 393, h: 852, phone: true }, sideways: { w: 640, h: 320, phone: true }, 1280: { w: 1280, h: 800 }, 'low window': { w: 1100, h: 460 } };
let failed = 0, passed = 0;
const check = (ok, what, seen) => { if (ok) passed += 1; else failed += 1; console.log(`${ok ? 'PASS' : 'FAIL'}: ${what}${ok || seen === undefined ? '' : ` ${JSON.stringify(seen)}`}`); return ok; };
const reach = (page, sel) => page.evaluate((s) => {
  const b = [...document.querySelectorAll(s)].filter((x) => x.getClientRects().length).at(-1);
  if (!b) return 'not there';
  const r = b.getBoundingClientRect(), hit = document.elementFromPoint((r.left + r.right) / 2, (r.top + r.bottom) / 2);
  return r.top < -0.5 || r.bottom > innerHeight + 0.5 || r.right > innerWidth + 0.5 ? `at ${Math.round(r.top)} to ${Math.round(r.bottom)} of ${innerHeight}` : r.height < 43.5 && r.width < 43.5 ? `only ${Math.round(r.height)} high` : b.contains(hit) ? '' : `under ${hit?.className || 'something'}`;
}, sel);

async function walk(browser, name, how, run = pages) {
  const port = takePort(), base = `http://localhost:${port}`;
  const child = spawn(process.execPath, [path.join(__dirname, 'v2-stub-server.cjs'), String(port)], { env: { ...process.env, QA_DIST: DIST, QA_NOVIE_TAB: '1', QA_CODE: '1' }, stdio: 'ignore' });
  const door = async (set) => (await fetch(`${base}/api/qa-novie-tab`, { method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify(set ? { set } : {}) })).json();
  let ctx, page;
  try {
    for (let i = 0; i < 100; i += 1) { try { if ((await fetch(`${base}/api/ready`)).status < 500) break; } catch { /* not yet */ } await new Promise((r) => setTimeout(r, 100)); }
    ctx = await browser.newContext({ viewport: { width: how.w, height: how.h }, isMobile: !!how.phone, hasTouch: !!how.phone, colorScheme: 'dark', locale: how.locale || 'en-GB', reducedMotion: 'reduce', deviceScaleFactor: how.phone ? 2 : 1 });
    await ctx.request.post(`${base}/api/auth/login/password`, { data: { username: 'qa-v2', password: 'qa-v2-password' } });
    if (how.locale) await ctx.request.put(`${base}/api/account/preferences`, { data: { locale: how.locale } });
    page = await ctx.newPage(); page.on('pageerror', (e) => check(false, `${name}: page error ${e.message}`));
    const cdp = await ctx.newCDPSession(page), { key } = await door();
    await cdp.send('WebAuthn.enable');
    const { authenticatorId } = await cdp.send('WebAuthn.addVirtualAuthenticator', { options: { protocol: 'ctap2', transport: 'internal', hasResidentKey: true, hasUserVerification: true, isUserVerified: true, automaticPresenceSimulation: true } });
    await cdp.send('WebAuthn.addCredential', { authenticatorId, credential: { credentialId: Buffer.from(key.id, 'base64url').toString('base64'), isResidentCredential: false, rpId: 'localhost', privateKey: key.privateKey, signCount: 0 } });
    const LINE = '[data-waiting-line="hers"]', press = (sel) => (how.phone ? page.locator(sel).last().tap() : page.locator(sel).last().click());
    await page.goto(`${base}/#/agents`);
    await page.locator('[data-novie-tab="open"], [data-novie-unlock]').first().waitFor({ timeout: 15000 });
    if (await page.locator('[data-novie-unlock]').count()) await page.locator('[data-novie-unlock]').click({ timeout: 3000 }).catch(() => {});
    await page.locator('[data-novie-tab="open"]').waitFor({ timeout: 10000 });
    await run({ page, name, how, press, LINE, door });
  } catch (e) { check(false, `${name}: ${String(e.message).split('\n')[0]}`); await page?.screenshot({ path: path.join(OUT, `${name}-broken.png`) }).catch(() => {}); } finally { await ctx?.close().catch(() => {}); child.kill(); }
}
async function pages({ page, name, how, press, LINE }) {
    const at = [['diary', '#/diary'], ['chat', '#/chat'], ['code', '#/code/new'], ['settings', '#/settings']];
    for (const [what, hash] of at) {
      // He writes, goes elsewhere, and there she asks him: every second time with a page that was loaded anew, where nobody has opened her talk.
      const anew = what === 'chat' || what === 'settings';
      await page.locator('[data-novie-box]').fill('#steps #command'); await press('[data-novie-send]');
      if (anew) await page.locator('[data-novie-ask]').waitFor({ timeout: 15000 });
      await page.evaluate((h) => { location.hash = h; }, hash);
      if (anew) await page.reload();
      await page.locator(LINE).last().waitFor({ timeout: 30000 }); await page.waitForTimeout(500);
      await page.screenshot({ path: path.join(OUT, `${name}-${what}.png`) });
      const seen = await reach(page, LINE); check(seen === '', `${name}, ${what}${anew ? ', loaded anew' : ''}: the line is in reach`, seen);
      const l = await page.evaluate((s) => { const e = [...document.querySelectorAll(s)].at(-1), w = e.querySelector('span'); return { words: e.textContent, over: document.documentElement.scrollWidth - innerWidth, cut: getComputedStyle(w).position !== 'absolute' && w.scrollWidth > w.clientWidth + 1, asked: !!document.querySelector('[data-novie-ask]') }; }, LINE);
      check(l.words.startsWith(how.locale ? 'Novie fragt dich etwas' : 'Novie asks you something') && l.over <= 0 && !l.cut && !l.asked, `${name}, ${what}: it says that she asks, and no more`, l);
      await press(LINE); await page.locator('[data-novie-ask]').waitFor({ timeout: 10000 }); await page.waitForTimeout(900);
      await page.screenshot({ path: path.join(OUT, `${name}-${what}-led.png`) });
      const no = await reach(page, '[data-novie-deny]'); check(no === '', `${name}, ${what}: one press, and her question is in view with "Deny" in reach`, no);
      check(await page.locator('[data-novie-ask]').count() === 1 && await page.locator(LINE).count() === 0, `${name}, ${what}: it stands there once, without the line`);
      await page.waitForTimeout(1200); await press('[data-novie-deny]'); await page.locator('[data-novie-ask]').waitFor({ state: 'detached', timeout: 8000 });
      await page.locator('[data-novie-stop]').waitFor({ state: 'detached', timeout: 15000 });
    }
    await page.evaluate(() => { location.hash = '#/diary'; }); await page.waitForTimeout(800);
    check(await page.locator(LINE).count() === 0, `${name}: answered: no line`);
}

/** A question of Code's stands open, he is about to press "Allow", and the line comes: the page moves down under his finger. A press on the place where "Allow" stood a moment ago answers nothing
 *  that he didn't mean: on a button that moved it doesn't count, and nothing else that acts may lie there. If the buttons stay where they are, the press is the one he meant, and counts once. */
async function overCode({ page, name, how, LINE, door }) {
  const now = Date.now(), answers = [], row = { id: 'g1', projectId: 'garden', projectName: 'Garden site', title: 'Add a switch to the top bar.', status: 'waiting_approval', stage: null, updatedAt: now - 20000, approvalAction: 'edit_file' };
  const task = { id: 'g1', status: 'waiting_approval', stage: null, error: null, branch: 'task/switch', capabilities: ['read_repository', 'edit_file'], plan: null, meta: null, result: null, createdAt: now - 240000, updatedAt: now - 20000, task: row.title, steps: [{ id: '1', title: 'Read the project', status: 'done' }], assistantOutput: { text: 'The top bar is in one file, so I add the switch there.', truncated: false },
    approval: { id: 'ap-g1', action: 'edit_file', title: 'Edit src/Header.tsx', kind: 'edit', command: '', paths: ['src/Header.tsx'], reason: '', arguments: {}, diff: { path: 'src/Header.tsx', oldText: 'export const Header = () => <Bar />;\n', newText: 'export const Header = () => <Bar><Switch /></Bar>;\n' } } };
  await page.route(/\/api\/workspace$/, async (route) => { const res = await route.fetch(), w = await res.json(); w.projects = [{ ...w.projects[0], id: 'garden', name: 'Garden site', chats: [], files: [], memories: [] }]; await route.fulfill({ response: res, json: w }); });
  await page.route(/\/api\/code\/(tasks|active)$/, (route) => route.fulfill({ json: { tasks: [row], total: 1 } }));
  await page.route(/\/api\/projects\/garden\/code$/, (route) => route.fulfill({ json: { repositories: [{ id: 'garden-app' }], capabilities: ['read_repository', 'edit_file'], defaultCapabilities: ['read_repository'], harnesses: [{ id: 'pi', label: 'pi', version: '1' }], promptPreparation: [], sandboxed: true, network: true, networkState: 'ready', tasks: [task] } }));
  await page.route(/\/api\/projects\/garden\/code\/g1(\/.*)?$/, (route) => { if (route.request().method() === 'POST') { answers.push(`${route.request().url().split('/').pop()} ${route.request().postData()}`); return route.fulfill({ json: { ok: true } }); } return route.fulfill({ json: task }); });
  await page.evaluate(() => { location.hash = '#/code/garden/g1'; }); await page.reload();
  const allow = page.locator('[data-answer="approve"]');
  await allow.waitFor({ timeout: 15000 });
  await page.evaluate(() => { const b = document.querySelector('[data-answer="approve"]'); (b.closest('[data-code-page]') ?? document).querySelectorAll('*').forEach((e) => { if (e.scrollHeight > e.clientHeight + 1 && /auto|scroll/.test(getComputedStyle(e).overflowY)) e.scrollTop = e.scrollHeight; }); });
  await page.waitForFunction(() => { const b = document.querySelector('[data-answer="approve"]'); return b && !b.disabled; }, null, { timeout: 8000 });
  // Watched frame by frame: where the buttons stood in the last picture without the line, and what lies there in the first one with it.
  const seen = page.evaluate((line) => new Promise((done) => {
    const box = (n) => { const r = document.querySelector(`[data-answer="${n}"]`)?.getBoundingClientRect(); return r && { x: r.x, y: r.y, w: r.width, h: r.height }; };
    const names = [...document.querySelectorAll('[data-answer]')].map((b) => b.dataset.answer);
    let was = null;
    const look = () => {
      if (!document.querySelector(line)) { was = Object.fromEntries(names.map((n) => [n, box(n)])); requestAnimationFrame(look); return; }
      const at = was?.approve; if (!at) { done(null); return; }
      const x = at.x + at.w / 2, y = at.y + at.h / 2, hit = document.elementFromPoint(x, y), acts = hit?.closest('button, a, [role="button"], input, textarea, summary');
      done({ x, y, was, is: Object.fromEntries(names.map((n) => [n, box(n)])), hit: acts ? acts.dataset.answer ?? (acts.getAttribute('aria-label') || acts.textContent).trim().slice(0, 40) : null });
    };
    look();
  }), LINE);
  const before = answers.length;
  await door({ falsely: { state: { approval: { run: 'r_made', request: 'q_made', generation: 1, command: 'made up', reason: 'made up', choices: ['once', 'deny'], expires: new Date(Date.now() + 240000).toISOString() } } } });
  await page.evaluate(() => document.dispatchEvent(new Event('visibilitychange')));
  const s = await seen;
  if (!check(!!s, `${name}: the line came while the question stood open`)) return;
  if (how.phone) await page.touchscreen.tap(s.x, s.y); else await page.mouse.click(s.x, s.y);
  await page.waitForTimeout(250); await page.screenshot({ path: path.join(OUT, `${name}-pressed.png`) });
  const moved = Math.round(Math.abs(s.is.approve.y - s.was.approve.y) * 10) / 10, sent = answers.slice(before);
  console.log(`SEEN ${name}: "Allow" moved ${moved} px when the line came; at its old place then: ${s.hit ?? 'nothing that acts'}; sent: ${sent.join(' | ') || 'nothing'}`);
  check(s.hit === null || s.hit === 'approve', `${name}: nothing else that acts lies where "Allow" stood`, s.hit);
  if (moved > 1.5) check(sent.length === 0, `${name}: it moved, so the press at once doesn't count`, sent);
  else check(sent.length === 1 && !/deny|decline/i.test(sent[0]), `${name}: it stayed where it was, and the press he meant counts once`, sent);
  if (moved > 1.5) {
    await page.waitForTimeout(900); await page.waitForFunction(() => { const b = document.querySelector('[data-answer="approve"]'); return b && !b.disabled; }, null, { timeout: 5000 }).catch(() => {});
    await allow.click({ delay: 80, timeout: 5000 }); await page.waitForTimeout(250);
    check(answers.length === before + 1, `${name}: once it stood still, "Allow" works again, once`, answers.slice(before));
  }
}

(async () => {
  fs.mkdirSync(OUT, { recursive: true });
  const browser = await chromium.launch({ executablePath: process.env.QA_CHROME_PATH || undefined });
  await Promise.all([...Object.entries(SIZES).map(([name, how]) => walk(browser, name, how)), ...['320-de', '393', '1280'].map((n) => walk(browser, `code-${n}`, SIZES[n], overCode))]);
  await browser.close();
  console.log(`${passed} passed, ${failed} failed`);
  process.exit(failed ? 1 : 0);
})();
