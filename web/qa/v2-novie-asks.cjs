#!/usr/bin/env node
// A question of Novie's, seen from every page: browser check and pictures on the stub server's made-up door. He is on the Diary, in Chat, Code or Settings; she asks; the line at the top says so
// without a word of the question, and one press leads to her talk with Deny in reach. And while another question stands open, in Code or on a card in the page: what a press does in the moment the line comes. Phone (320 px in German, 393), on its side, a computer with the Settings dialog.
'use strict';
const fs = require('node:fs');
const path = require('node:path');
const { spawn } = require('node:child_process');
const { takePort } = require('./ports.cjs');
const { pressed } = require('./steady.cjs');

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

async function walk(browser, name, how, run = pages, aim) {
  const port = takePort(), base = `http://localhost:${port}`;
  const child = spawn(process.execPath, [path.join(__dirname, 'v2-stub-server.cjs'), String(port)], { env: { ...process.env, QA_DIST: DIST, QA_NOVIE_TAB: '1', QA_CODE: '1', ...(run === overCard ? { AGENTS_BACKEND: '1', QA_AGENT_STATES: '1' } : {}) }, stdio: 'ignore' });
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
    await run({ page, name, how, press, LINE, door, aim });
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

/** A question of Code's stands open, he is about to press, and the line comes. */
async function overCode({ page, name, how, LINE, door, aim }) {
  const now = Date.now(), answers = [], row = { id: 'g1', projectId: 'garden', projectName: 'Garden site', title: 'Add a switch to the top bar.', status: 'waiting_approval', stage: null, updatedAt: now - 20000, approvalAction: 'edit_file' };
  const task = { id: 'g1', status: 'waiting_approval', stage: null, error: null, branch: 'task/switch', capabilities: ['read_repository', 'edit_file'], plan: null, meta: null, result: null, createdAt: now - 240000, updatedAt: now - 20000, task: row.title, steps: [{ id: '1', title: 'Read the project', status: 'done' }], assistantOutput: { text: 'The top bar is in one file, so I add the switch there.', truncated: false },
    approval: { id: 'ap-g1', action: 'edit_file', title: 'Edit src/Header.tsx', kind: 'edit', command: '', paths: ['src/Header.tsx'], reason: '', arguments: {}, diff: { path: 'src/Header.tsx', oldText: 'export const Header = () => <Bar />;\n', newText: 'export const Header = () => <Bar><Switch /></Bar>;\n' } } };
  await page.route(/\/api\/workspace$/, async (route) => { const res = await route.fetch(), w = await res.json(); w.projects = [{ ...w.projects[0], id: 'garden', name: 'Garden site', chats: [], files: [], memories: [] }]; await route.fulfill({ response: res, json: w }); });
  await page.route(/\/api\/code\/(tasks|active)$/, (route) => route.fulfill({ json: { tasks: [row], total: 1 } }));
  await page.route(/\/api\/projects\/garden\/code$/, (route) => route.fulfill({ json: { repositories: [{ id: 'garden-app' }], capabilities: ['read_repository', 'edit_file'], defaultCapabilities: ['read_repository'], harnesses: [{ id: 'pi', label: 'pi', version: '1' }], promptPreparation: [], sandboxed: true, network: true, networkState: 'ready', tasks: [task] } }));
  await page.route(/\/api\/projects\/garden\/code\/g1(\/.*)?$/, (route) => { if (route.request().method() === 'POST') { answers.push(`${route.request().url().split('/').pop()} ${route.request().postData()}`); return route.fulfill({ json: { ok: true } }); } return route.fulfill({ json: task }); });
  await page.evaluate(() => { location.hash = '#/code/garden/g1'; }); await page.reload();
  await underThumb({ page, name, how, LINE, door, answers, attr: 'data-answer', yes: 'approve', aim });
}
/** The same on a card that stands in the page itself, on the page of an older agent's task: there the buttons do move with the page, and "Approve" can come to lie where "Deny" was. */
async function overCard({ page, name, how, LINE, door, aim }) {
  const answers = [];
  await page.route(/\/api\/agents\/approvals\//, (route) => { answers.push(route.request().postDataJSON().choice); return route.fulfill({ json: { state: answers.at(-1) === 'approve' ? 'approved' : 'rejected' } }); });
  // Nothing else waits anywhere, so that no line stands there yet: then hers pushes the page down.
  await page.route(/\/api\/code\/active$/, (route) => route.fulfill({ json: { tasks: [], total: 0 } }));
  await page.route(/\/api\/agents\/runs\?.*needs-input/, async (route) => { const res = await route.fetch(), body = await res.json(); await route.fulfill({ response: res, json: { ...body, runs: (body.runs ?? []).filter((x) => x.id === 'qa-pelican-pending') } }); });
  await page.evaluate(() => { location.hash = '#/agents/tasks/qa-pelican-pending'; }); await page.reload();
  await page.locator('[data-run-approval-card]').waitFor({ timeout: 15000 });
  await underThumb({ page, name, how, LINE, door, answers, attr: 'data-agent-action', yes: 'approve', aim });
}
/** He aims at one of the two answers, the line comes, and his press lands where that button stood a moment ago. Whatever lies there now: nothing is allowed that he didn't mean. */
async function underThumb({ page, name, how, LINE, door, answers, attr, yes, aim }) {
  const sel = `[${attr}="${yes}"]`, allow = page.locator(sel).first();
  await allow.waitFor({ timeout: 15000 });
  // Read from its beginning to its end, as he would: before that "Allow" is off, and rightly.
  for (const [block, up] of [['start', true], ['center', true], ['end', false], ['nearest', false]]) { await allow.evaluate((x, [to, top]) => ((top && x.closest('[data-approval], [data-code-page]')) || x).scrollIntoView({ block: to }), [block, up]); await page.waitForTimeout(350); }
  await allow.evaluate((x) => { const page = x.closest('[data-code-page]'); for (const e of page?.querySelectorAll('*') ?? []) if (e.scrollHeight > e.clientHeight + 1 && /auto|scroll/.test(getComputedStyle(e).overflowY)) e.scrollTop = e.scrollHeight; });
  await page.waitForFunction((x) => { const b = document.querySelector(x); return b && !b.disabled; }, sel, { timeout: 8000 });
  // A button that has only just come to life hears no press for half a second, line or no line: that is not what is looked at here.
  await page.waitForTimeout(1200);
  // Watched frame by frame: where the buttons stood in the last picture without the line, and what lies there in the first one with it.
  const seen = page.evaluate(({ line, attr: a, yes: y, aim: to }) => new Promise((done) => {
    const allowed = document.querySelector(`[${a}="${y}"]`), row = allowed.closest('[data-question], [data-approval]') ?? document;
    const buttons = [...row.querySelectorAll(`button[${a}]`)], no = buttons.find((b) => b !== allowed && /deny|decline|reject/.test(b.getAttribute(a))), aimed = to === 'yes' ? allowed : no;
    const box = (b) => { const r = b.getBoundingClientRect(); return { x: r.x, y: r.y, w: r.width, h: r.height }; };
    let was = null;
    const look = () => {
      if (!document.querySelector(line)) { was = { aimed: box(aimed), allow: box(allowed) }; requestAnimationFrame(look); return; }
      if (!was) { done(null); return; }
      const x = was.aimed.x + was.aimed.w / 2, y2 = was.aimed.y + was.aimed.h / 2, hit = document.elementFromPoint(x, y2), acts = hit?.closest('button, a, [role="button"], input, textarea, summary');
      done({ x, y: y2, moved: Math.round(Math.abs(box(allowed).y - was.allow.y) * 10) / 10, hit: !acts ? null : acts === allowed ? 'yes' : acts === no ? 'no' : (acts.getAttribute('aria-label') || acts.textContent).trim().slice(0, 40) });
    };
    look();
  }), { line: LINE, attr, yes, aim });
  await door({ falsely: { state: { approval: { run: 'r_made', request: 'q_made', generation: 1, command: 'made up', reason: 'made up', choices: ['once', 'deny'], expires: new Date(Date.now() + 240000).toISOString() } } } });
  await page.evaluate(() => document.dispatchEvent(new Event('visibilitychange')));
  const s = await seen;
  if (!check(!!s, `${name}: the line came while the question stood open`)) return;
  if (how.phone) await page.touchscreen.tap(s.x, s.y); else await page.mouse.click(s.x, s.y);
  await page.waitForTimeout(250); await page.screenshot({ path: path.join(OUT, `${name}-pressed.png`) });
  const yeses = () => answers.filter((x) => !/deny|decline|reject/i.test(x)), aims = aim === 'yes' ? '"Allow"' : '"Deny"';
  console.log(`SEEN ${name}: the buttons moved ${s.moved} px when the line came; where ${aims} stood lies then: ${s.hit === 'yes' ? '"Allow"' : s.hit === 'no' ? '"Deny"' : s.hit ?? 'nothing that acts'}; sent: ${answers.join(' | ') || 'nothing'}`);
  if (/^card/.test(name)) check(s.moved > 1.5, `${name}: the line does push this card down, or nothing was tried here`, s.moved);
  check(s.hit === null || s.hit === 'yes' || s.hit === 'no', `${name}: nothing else that acts lies where ${aims} stood`, s.hit);
  if (aim === 'no') { check(yeses().length === 0, `${name}: he meant "Deny", and nothing is allowed`, answers); if (s.moved > 1.5) { await page.waitForTimeout(900); check(yeses().length === 0, `${name}: nor a moment later`, answers); } return; }
  if (s.moved <= 1.5) { check(yeses().length === 1 && answers.length === 1, `${name}: "Allow" stayed where it was, and the press he meant counts once`, answers); return; }
  check(yeses().length === 0, `${name}: "Allow" moved, so the press at once allows nothing`, answers);
  if (answers.length) return;
  // Brought into view first, then left alone, then pressed: a scroll moves it too.
  await page.waitForTimeout(900); await pressed(allow); await page.waitForTimeout(250);
  check(yeses().length === 1, `${name}: once it stood still, "Allow" works again, once`, answers);
}

(async () => {
  fs.mkdirSync(OUT, { recursive: true });
  const browser = await chromium.launch({ executablePath: process.env.QA_CHROME_PATH || undefined });
  const jobs = [...Object.entries(SIZES).map(([name, how]) => () => walk(browser, name, how)),
    ...['320-de', '393', '1280'].flatMap((n) => ['yes', 'no'].flatMap((aim) => [[overCode, 'code'], [overCard, 'card']].map(([run, what]) => () => walk(browser, `${what}-${n}-${aim}`, SIZES[n], run, aim))))];
  await Promise.all(Array.from({ length: 6 }, async () => { while (jobs.length) await jobs.shift()(); }));
  await browser.close();
  console.log(`${passed} passed, ${failed} failed`);
  process.exit(failed ? 1 : 0);
})();
