#!/usr/bin/env node
'use strict';
// Her live log, in a real browser and against the made-up door only: where it stands (beside the talk, or in its place from the bar to the message box), that her question comes first,
// that what he reads stays while new lines come, that the talk is where he left it, and that nothing is cut or runs. 393 in the light, 320 in German, a phone on its side, a narrow
// window of a computer (840) and 1280.
const fs = require('node:fs');
const path = require('node:path');
const { spawn } = require('node:child_process');
const { takePort } = require('./ports.cjs');

const ROOT = path.join(__dirname, '..');
const DIST = path.resolve(process.env.QA_DIST || path.join(ROOT, 'dist'));
const OUT = path.resolve(process.env.QA_SHOTS || path.join(ROOT, 'qa-out', 'v2-novie-log'));
const pw = require(process.env.PLAYWRIGHT_MODULE || 'playwright');

let passed = 0, failed = 0;
const check = (ok, label, detail = '') => { if (ok) passed += 1; else failed += 1; console.log(`${ok ? 'PASS' : 'FAIL'} ${label}${detail ? `: ${detail}` : ''}`); };
const wait = (ms) => new Promise((r) => setTimeout(r, ms));
async function waitUp(base) {
  for (let i = 0; i < 120; i += 1) { try { if ((await fetch(`${base}/api/ready`)).status < 500) return; } catch { /* not yet */ } await wait(100); }
  throw new Error('stub server did not start');
}
const DE = { locale: 'de-DE', phone: true };
const SIZES = { '320-de': { w: 320, h: 568, ...DE }, '393-light': { w: 393, h: 852, locale: 'en-GB', phone: true, light: true }, 'sideways-de': { w: 568, h: 320, ...DE }, '393-dots': { w: 393, h: 852, locale: 'en-GB', phone: true, dots: true }, 840: { w: 840, h: 700, locale: 'en-GB' }, 1280: { w: 1280, h: 800, locale: 'en-GB' } };

/** Whether he sees this one whole and a press on it lands there. */
const inReach = (page, what) => page.evaluate((sel) => {
  const all = [...document.querySelectorAll(sel)].filter((b) => b.getClientRects().length), b = all[0];
  if (all.length !== 1) return `there ${all.length} times`;
  if (getComputedStyle(b).opacity !== '1') return 'not to be seen';
  const r = b.getBoundingClientRect();
  if (r.top < 0 || r.left < 0 || r.right > innerWidth || r.bottom > innerHeight) return `at ${Math.round(r.left)} ${Math.round(r.top)} ${Math.round(r.right)} ${Math.round(r.bottom)}`;
  const hit = [r.left + 6, (r.left + r.right) / 2, r.right - 6].map((x) => document.elementFromPoint(x, (r.top + r.bottom) / 2));
  return hit.every((h) => b.contains(h)) ? '' : `under ${hit.find((h) => !b.contains(h))?.className || 'something'}`;
}, what);

async function one(browser, name, how, run) {
  const port = takePort(), base = `http://localhost:${port}`;
  const child = spawn(process.execPath, [path.join(__dirname, 'v2-stub-server.cjs'), String(port)], { env: { ...process.env, QA_DIST: DIST, QA_NOVIE_TAB: '1' }, stdio: 'ignore' });
  const door = async (set) => (await fetch(`${base}/api/qa-novie-tab`, { method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify(set ? { set } : {}) })).json();
  let ctx, page;
  const shot = async (n) => { fs.mkdirSync(OUT, { recursive: true }); await page.screenshot({ path: path.join(OUT, `${name}-${n}.png`) }); };
  try {
    await waitUp(base);
    await door({ history: TALK, log: LOG(how) });
    ctx = await browser.newContext({ viewport: { width: how.w, height: how.h }, isMobile: !!how.phone, hasTouch: !!how.phone, colorScheme: how.light ? 'light' : 'dark', locale: how.locale, reducedMotion: 'reduce', deviceScaleFactor: 2 });
    if (!(await ctx.request.post(`${base}/api/auth/login/password`, { data: { username: 'qa-v2', password: 'qa-v2-password' } })).ok()) throw new Error('login failed');
    await ctx.request.put(`${base}/api/account/preferences`, { data: { locale: how.locale } });
    await ctx.addInitScript(([l, dots]) => { try { localStorage.setItem('noevia.v2.theme', JSON.stringify(l ? 'light' : 'dark')); if (dots) localStorage.setItem('noevia.v2.movingBackground', 'true'); } catch { /* no storage */ } }, [!!how.light, !!how.dots]);
    await ctx.grantPermissions(['clipboard-read', 'clipboard-write'], { origin: base });
    let engine = null, asks = 0;
    await ctx.route('**/api/engine/devices', (r) => { asks += 1; return engine ? r.fulfill({ json: { measuredAt: new Date().toISOString(), ...engine } }) : r.fulfill({ status: 404, json: {} }); });
    page = await ctx.newPage(); const errors = []; page.on('pageerror', (e) => errors.push(e.message));
    const cdp = await ctx.newCDPSession(page), { key } = await door();
    await cdp.send('WebAuthn.enable');
    const { authenticatorId } = await cdp.send('WebAuthn.addVirtualAuthenticator', { options: { protocol: 'ctap2', transport: 'internal', hasResidentKey: true, hasUserVerification: true, isUserVerified: true, automaticPresenceSimulation: true } });
    await cdp.send('WebAuthn.addCredential', { authenticatorId, credential: { credentialId: Buffer.from(key.id, 'base64url').toString('base64'), isResidentCredential: false, rpId: 'localhost', privateKey: key.privateKey, signCount: 0 } });
    await page.goto(`${base}/#/agents`);
    await page.locator('[data-novie-tab="open"], [data-novie-unlock]').first().waitFor({ timeout: 15000 });
    if (await page.locator('[data-novie-unlock]').count()) await page.locator('[data-novie-unlock]').click({ timeout: 3000 }).catch(() => {});
    await page.locator('[data-novie-tab="open"]').waitFor({ timeout: 10000 });
    await run({ page, door, shot, engine: (e) => { engine = e; }, asked: () => asks });
    const side = await page.evaluate(() => document.documentElement.scrollWidth - innerWidth); check(side <= 0, `${name}: nothing sideways`, String(side));
    check(!errors.length, `${name}: no page error`, errors.join(' | '));
  } catch (e) { check(false, `${name}: ${String(e.message).split('\n')[0]}`); if (page) await shot('broken').catch(() => {}); } finally { await ctx?.close().catch(() => {}); child.kill(); }
}
const ago = (min) => new Date(Date.now() - min * 60000).toISOString().replace(/\.\d+/, '');
const LONG = Array.from({ length: 14 }, (_, i) => `Part ${i + 1}. ${'A few more words about nothing at all. '.repeat(5)}`).join('\n\n');
const said = (n, who, text) => ({ message: `m_${n}`, at: ago(20 - n), who, text, cut: false, pictures: 0 });
const TALK = [said(1, 'him', 'First question'), said(2, 'novie', LONG), said(3, 'him', 'Ok'), said(4, 'novie', LONG)];
const id = (n) => `e_${String(n).padStart(10, '0')}`, over = (seconds, end, line) => ({ seconds, ...(end ? { end } : {}), ...(line ? { line } : {}) });
const WIDE = 'W'.repeat(80), EVIL = '<img src=x onerror="window.__bad=1"> **x** https://elsewhere.invalid/a';
const DONE = [{ entry: id(20), kind: 'heartbeat', at: ago(30), ...over(40, 'done') }, { entry: id(19), kind: 'helper', at: ago(43), ...over(360, 'done', 'comparing seed prices') }, { entry: id(18), kind: 'job', at: ago(55), ...over(12, 'failed', 'Weather for the garden') },
  { entry: id(17), kind: 'private', at: ago(70), ...over(1500) }, { entry: id(16), kind: 'chat', at: ago(90), ...over(540, 'stopped', EVIL) }, { entry: id(15), kind: 'heartbeat', at: ago(100), ...over(60, 'done', WIDE) },
  ...Array.from({ length: 90 }, (_, i) => ({ entry: id(1000 - i), kind: i % 3 ? 'heartbeat' : 'chat', at: ago(120 + i * 40), ...over(35 + i, 'done', i % 5 === 4 ? undefined : i % 4 ? 'watering' : `line ${i} of the garden and its beds`) }))];
const RUNS = [{ entry: id(31), kind: 'chat', at: ago(2), open: true, line: 'planning the garden beds' }, { entry: id(30), kind: 'job', at: ago(18), open: true }];
const LOG = () => ({ number: 5, entries: [...RUNS, ...DONE] });
const GB = 1024 ** 3, ENGINE = (used) => ({ activity: [{ model: 'Model B', state: 'idle', tokensPerSecond: 41.2 }, { model: 'Model A', state: 'busy', tokensPerSecond: null }, { model: 'Model C', state: 'unknown' }], machines: [{ machineId: 'e', kind: 'engine', source: 'agent', devices: [{ id: 'g', kind: 'gpu', name: 'Card', inference: true, memTotalBytes: 32 * GB, memUsedBytes: used }] }] });

const quiet = (page) => page.evaluate(() => new Promise((r) => { let n = 6; const f = () => { n -= 1; if (n) requestAnimationFrame(f); else r(); }; f(); }));
const rect = (page, sel) => page.evaluate((s) => { const r = document.querySelector(s)?.getBoundingClientRect(); return r ? { top: r.top, bottom: r.bottom, left: r.left, right: r.right, w: r.width, h: r.height } : null; }, sel);
const BUTTON = '[data-novie-log-button]', PANE = '[data-novie-log]', BOX = '.nt-box .composer', DENY = '[data-novie-deny]';
const again = (page) => page.evaluate(() => window.dispatchEvent(new Event('online')));
/** The part that scrolls: the list, or on a low view all of it. */
const inPane = (page, f, x) => page.evaluate(([src, y]) => { const list = document.querySelector('.nt-log-list'), el = getComputedStyle(list).overflowY === 'visible' ? list.parentElement : list; return new Function('el', 'x', `return (${src})(el, x)`)(el, y); }, [String(f), x]);

const cutIn = (page) => page.evaluate(() => [...document.querySelectorAll('[data-novie-log] :is(li, li p, h2, h3, p:not(.sr-only), a)')].filter((x) => { const r = x.getBoundingClientRect(), p = document.querySelector('[data-novie-log]').getBoundingClientRect(); return x.scrollWidth > x.clientWidth + 1 && getComputedStyle(x).display !== 'inline' || r.right > p.right + 1 || r.left < p.left - 1; }).map((x) => x.textContent.slice(0, 40)));

const CASES = Object.entries(SIZES).map(([name, how]) => (b) => one(b, name, how, async ({ page, door, shot, engine, asked }) => {
  const side = how.w >= 1200, close = side ? '[data-novie-log-close]' : BUTTON, press = (sel) => (how.phone ? page.locator(sel).tap() : page.locator(sel).click());
  await page.locator(BUTTON).waitFor(); await page.locator('[data-novie-log-count]').waitFor(); await quiet(page); await shot('closed');
  const no = await inReach(page, BUTTON), size = await rect(page, BUTTON); check(!no && size.w >= 44 && size.h >= 44, `${name}: the button is in reach and large enough`, `${no} ${JSON.stringify(size)}`);
  check(await page.locator('[data-novie-log-count]').innerText() === '1', `${name}: it says that one runs`);
  const title = await page.evaluate(() => { const el = document.querySelector('.nt-bar b, .nt-bar h1'), r = document.createRange(); r.selectNodeContents(el); const t = r.getBoundingClientRect(); return { left: t.left, right: t.right, mid: (t.left + t.right) / 2 }; });
  check(title.right <= size.left && (!how.phone || Math.abs(title.mid - how.w / 2) <= 2), `${name}: her name stays in the middle, clear of it`, JSON.stringify(title));

  if (how.dots) check(await page.locator('[data-moving-background]').waitFor({ state: 'attached', timeout: 9000 }).then(() => true, () => false), `${name}: the moving background is on`);
  // Where he left the talk.
  await page.evaluate(() => { const el = document.querySelector('.nt-scroll'); el.dispatchEvent(new WheelEvent('wheel', { bubbles: true })); el.scrollTop = 260; }); await quiet(page); await page.waitForTimeout(200);
  const was = await page.evaluate(() => document.querySelector('.nt-scroll').scrollTop);
  engine(ENGINE(null)); await press(BUTTON); await page.locator(`${PANE} li`).first().waitFor(); await page.locator('[data-novie-log-engine]').waitFor({ timeout: 8000 }); await page.waitForTimeout(300); await shot('open');
  const covers = async (when) => {
    const pane = await rect(page, PANE), box = await rect(page, BOX), bar = await rect(page, how.phone ? '.top[data-mobile]' : 'header.nt-bar');
    if (side) { const talk = await rect(page, '.nt-scroll'); check(pane.left >= talk.right - 1 && !(await inReach(page, '[data-novie-box]')), `${name}, ${when}: beside the talk, which stays usable`, JSON.stringify({ pane, talk })); return; }
    check(pane.top >= bar.bottom - 1 && pane.top - bar.bottom < 16 && pane.bottom <= box.top + 1 && pane.h > 40, `${name}, ${when}: from the bar down to the message box`, JSON.stringify({ pane, box, bar }));
    const reach = await inReach(page, '[data-novie-box]'); check(!reach, `${name}, ${when}: the message box is free`, reach);
    const through = await page.evaluate((p) => [0.1, 0.5, 0.9].flatMap((x) => [0.05, 0.5, 0.95].map((y) => [p.left + p.w * x, p.top + p.h * y])).filter(([x, y]) => !document.elementFromPoint(x, y)?.closest('[data-novie-log]')).length, pane);
    check(through === 0, `${name}, ${when}: nothing of the talk shows through or can be pressed`, String(through));
  };
  await covers('open');
  check(await page.locator('[data-novie-log-now] li').count() === 1 && await page.locator(`[data-line="${id(30)}"]`).count() === 0, `${name}: a talk with him runs; what she does by herself stands there only when it is over`);
  const cut = await cutIn(page);
  check(!cut.length, `${name}: nothing is cut`, cut.join(' | '));
  check(await page.locator(`[data-line="${id(17)}"], [data-line="${id(20)}"]`).count() === 0 && await page.locator(`[data-line="${id(18)}"]`).count() === 1, `${name}: nothing stands for her private time, nor for a round without words`);
  const broken = await page.evaluate(() => [...document.querySelectorAll('.nt-log-row small')].filter((x) => x.getBoundingClientRect().height > 24).map((x) => x.textContent)); check(!broken.length, `${name}: a length stays in one piece`, broken.join(' | '));
  const off = await page.evaluate(() => [...document.querySelectorAll('.nt-log-row')].filter((r) => { const p = r.querySelector('p').getBoundingClientRect(), x = r.querySelector('small')?.getBoundingClientRect(); return x?.width && x.left < p.left + 40 && Math.abs(x.left - p.left) > 1; }).length); check(!off, `${name}: a length on a line of its own begins where the words do`, String(off));
  const column = await page.evaluate(() => { const row = document.querySelector('.nt-log-row'), at = document.createRange(); at.selectNodeContents(row.querySelector('time')); return row.querySelector('p').getBoundingClientRect().left - at.getBoundingClientRect().right; }); check(column >= 4 && column <= 24, `${name}: the words stand close to the time`, String(column));
  // How much of the log he sees at once: at least three rows, also on the smallest phone.
  const rows = await page.evaluate(() => { const low = Math.min(document.querySelector('[data-novie-log]').getBoundingClientRect().bottom, document.querySelector('[data-novie-log-engine]').getBoundingClientRect().top); return [...document.querySelectorAll('.nt-log-row')].filter((x) => x.getBoundingClientRect().bottom <= low + 1).length; }); check(rows >= (how.h < 400 ? 2 : 3), `${name}: enough of the log is in view`, String(rows));
  check(await page.evaluate(() => window.__bad === undefined && !document.querySelector('[data-novie-log] :is(img, li a, li strong)')) && (await page.locator(PANE).textContent()).includes(EVIL), `${name}: her words are only text`);
  check(await page.evaluate(() => document.activeElement?.matches('[data-novie-log] h2')), `${name}: the focus is on the title`);
  // What the engine is at is not told here, and not asked for.
  engine(ENGINE(18.4 * GB)); await page.waitForTimeout(2500); check(asked() === 0 && !/Model A|Model B/.test(await page.locator(PANE).innerText()), `${name}: nothing of the engine`, String(asked()));
  // The same hour without her private time, from an older door that tells of it, and from the one that leaves it out and takes lengths away beside it: the same page, drawn to the letter.
  let n = 0; const at = ago(0), told = (x) => x.kind === 'chat' || !!x.line, own = DONE.filter(told), mute = DONE.filter((x) => x.kind !== 'private'), hour = [RUNS[1], { entry: id(60), kind: 'private', at: ago(1), open: true }, ...DONE.filter((x) => told(x) || x.kind === 'private')];
  const drawn = async (entries, hides) => {
    n += 1; const mark = { entry: id(5000 + n), kind: 'job', at, ...over(1, 'done', `mark ${n}`) };
    await door({ log: { number: 100 + n, entries: [mark, ...entries], hides } }); await again(page); await page.locator(`[data-line="${mark.entry}"]`).waitFor({ timeout: 9000 }); await quiet(page);
    const html = await page.evaluate(() => [document.querySelector('[data-novie-log]').outerHTML, document.querySelector('[data-novie-log-button]')?.outerHTML ?? ''].join('\n')); return html.replaceAll(mark.entry, '').replaceAll(`mark ${n}`, '');
  };
  const plain = await drawn(own, false), older = await drawn(hour, false), since = await drawn(hour, true);
  check(plain.length > 2000 && plain === older && plain === since, `${name}: an hour with her private time looks like one without`, `${plain.length} ${older.length} ${since.length}`);
  const silent = await drawn(mute, false), both = await drawn(hour.concat(mute.filter((x) => !told(x))).sort((a, b) => Date.parse(b.at) - Date.parse(a.at)), true);
  check(mute.length > own.length && plain === silent && plain === both, `${name}: and so does an hour with rounds without words`, `${plain.length} ${silent.length} ${both.length}`);

  // Untouched, a new line just comes. While he reads, it is counted and nothing moves.
  await door({ log: { number: 6, entries: [{ entry: id(40), kind: 'heartbeat', at: ago(0), ...over(20, 'done', 'a round') }, ...RUNS, ...DONE] } }); await again(page); await page.locator(`[data-line="${id(40)}"]`).waitFor({ timeout: 9000 });
  check(await page.locator('[data-novie-log-new]').count() === 0, `${name}: at the top it just comes`);
  await inPane(page, (el) => { el.scrollTop = 500; }); await quiet(page);
  const first = await inPane(page, (el) => { const v = el.getBoundingClientRect().top; const li = [...el.querySelectorAll('[data-line]')].find((x) => x.getBoundingClientRect().top >= v + 60); return { id: li.dataset.line, top: li.getBoundingClientRect().top }; });
  await door({ log: { number: 7, entries: [{ entry: id(42), kind: 'job', at: ago(0), ...over(3, 'done', 'a new one') }, { entry: id(41), kind: 'chat', at: ago(0), open: true }, { entry: id(40), kind: 'heartbeat', at: ago(0), ...over(20, 'done', 'a round') }, ...RUNS, ...DONE] } }); await again(page);
  await page.locator('[data-novie-log-new="2"]').waitFor({ timeout: 9000 }); await quiet(page); await shot('new');
  const now = (await rect(page, `[data-line="${first.id}"]`)).top; check(Math.abs(now - first.top) <= 1, `${name}: what he reads stays`, `${first.top} ${now}`);
  if (how.h > 400) { const up = await inReach(page, '[data-novie-log-new]'); check(!up, `${name}: the way up is in reach`, up); }
  await page.locator('[data-novie-log-new]').evaluate((x) => x.click()); await quiet(page); check(await inPane(page, (el) => el.scrollTop) === 0 && await page.locator('[data-novie-log-new]').count() === 0, `${name}: one press leads up`);
  const flat = await inPane(page, (el) => { el.scrollTop = el.scrollHeight; return el.scrollHeight - el.scrollTop - el.clientHeight; }); check(flat <= 1, `${name}: it scrolls to its end`, String(flat)); await inPane(page, (el) => { el.scrollTop = 0; });

  // A long round ends: it comes further down, at the time it began. The button leads there.
  const deep = { entry: id(61), kind: 'heartbeat', at: DONE[70].at, ...over(9000, 'done', 'a long round') };
  await door({ log: { number: 8, entries: [...RUNS, ...DONE.slice(0, 71), deep, ...DONE.slice(71)] } }); await again(page); await page.locator('[data-novie-log-new="1"]').waitFor({ timeout: 9000 }); await quiet(page);
  await page.locator('[data-novie-log-new]').evaluate((x) => x.click()); await quiet(page); const its = await rect(page, `[data-line="${deep.entry}"]`), around = await rect(page, PANE);
  check(its.top >= around.top && its.bottom <= around.bottom && await page.locator('[data-novie-log-new]').count() === 0, `${name}: a line that turns up further down is told, and one press leads there`, JSON.stringify({ its, around }));
  await inPane(page, (el) => { el.scrollTop = 0; }); await quiet(page);

  // The keyboard: what is left of the page is still log and message box.
  // Not with the moving background: the free room above the talk goes with the keyboard and comes back later by itself (NovieDots.tsx), and the place in the talk with it.
  if (how.phone && how.h > 500 && !how.dots) { await page.setViewportSize({ width: how.w, height: how.h - 260 }); await quiet(page); await page.waitForTimeout(250); await shot('keyboard'); await covers('with the keyboard'); await page.setViewportSize({ width: how.w, height: how.h }); await quiet(page); await page.waitForTimeout(250); }

  // Closed: the talk is where he left it, the focus is on the button.
  if (side) await page.keyboard.press('Escape'); else await press(close); await page.locator(PANE).waitFor({ state: 'detached' }); await quiet(page);
  const back = await page.evaluate(() => document.querySelector('.nt-scroll').scrollTop); check(Math.abs(back - was) <= 1, `${name}: the talk stands where he left it`, `${was} ${back}`);
  check(await page.evaluate((s) => !!document.activeElement?.matches(s), BUTTON), `${name}: the focus is back on the button`);

  // She asks while it is open.
  await page.locator('[data-novie-box]').fill('#steps #command'); await page.locator('[data-novie-send]').click(); await page.evaluate(() => document.activeElement?.blur()); await press(BUTTON); await page.locator(PANE).waitFor();
  await page.locator('[data-novie-ask]').waitFor({ timeout: 15000 }); await page.waitForTimeout(700); await shot('asks');
  const deny = await inReach(page, DENY); check(!deny, `${name}: her question can be answered at once`, deny);
  check((await page.locator(PANE).count() === 1) === side, `${name}: ${side ? 'both stand beside each other' : 'the log has made room for it'}`);
  if (!side) { check(await page.locator(BUTTON).getAttribute('aria-disabled') === 'true', `${name}: and its button rests`); await page.locator(BUTTON).click({ force: true }); await quiet(page); check(await page.locator(PANE).count() === 0, `${name}: pressed or not`); }
  await page.locator(DENY).click(); await page.waitForFunction(() => !document.querySelector('[data-novie-ask]'), null, { timeout: 8000 }); await page.locator('[data-novie-stop]').waitFor({ state: 'detached', timeout: 15000 });
  if (!side) {
    check(await page.locator(PANE).count() === 0, `${name}: it doesn't open by itself`);
    await press(BUTTON); await page.locator(PANE).waitFor(); await page.locator('[data-novie-box]').fill('Hello'); await page.locator('[data-novie-send]').click(); await quiet(page); check(await page.locator(PANE).count() === 0, `${name}: sending closes it`);
    await page.locator('[data-novie-stop]').waitFor({ state: 'detached', timeout: 15000 });
  }
  // An older door. Beside the talk the button is away while the log is open, so both have to go.
  await door({ log: null }); await again(page); const gone = await page.waitForFunction((both) => !document.querySelector(both), `${BUTTON}, ${PANE}`, { timeout: 9000 }).then(() => true, () => false);
  check(gone, `${name}: an older door, and there is neither button nor log`);
}));

/** The browser's own text size at 200 %: her log grows with it, nothing of it is cut or lies on something else, and all of it can be reached. */
const TWICE = ['320-de', '393-light', 840, 1280].map((size) => (b, large) => one(large, `${size}-twice`, SIZES[size], async ({ page, shot, engine }) => {
  const name = `${size}-twice`, how = SIZES[size], side = how.w >= 1200, px = (sel) => page.evaluate((s) => parseFloat(getComputedStyle(document.querySelector(s)).fontSize), sel);
  await page.locator('[data-novie-log-count]').waitFor(); await quiet(page);
  const button = await rect(page, BUTTON), count = await rect(page, '[data-novie-log-count]'); check(!(await inReach(page, BUTTON)) && count.top >= button.top && count.right <= button.right + 1 && count.h <= 24, `${name}: the number stays on its button`, JSON.stringify({ button, count }));
  engine(ENGINE(18.4 * GB)); await (how.phone ? page.locator(BUTTON).tap() : page.locator(BUTTON).click()); await page.locator(`${PANE} li`).first().waitFor(); await page.locator('[data-novie-log-engine]').waitFor({ timeout: 8000 }); await quiet(page); await shot('open');
  const sizes = [await px('.nt-log-head h2'), await px('.nt-log-row'), await px('.nt-log-row time'), await px('.nt-log-engine h3')]; check(sizes.join() === '34,30,26,26', `${name}: its letters are twice as large`, sizes.join());
  const pane = await rect(page, PANE), box = await rect(page, BOX), bar = await rect(page, how.phone ? '.top[data-mobile]' : 'header.nt-bar');
  if (!side) check(pane.top >= bar.bottom - 1 && pane.top - bar.bottom < 48 && pane.bottom <= box.top + 1, `${name}: from the bar down to the message box`, JSON.stringify({ pane, box, bar }));
  const reach = await inReach(page, '[data-novie-box]'); check(!reach, `${name}: the message box is free`, reach);
  const cut = await cutIn(page); check(!cut.length, `${name}: nothing is cut`, cut.join(' | '));
  const over = await page.evaluate(() => { const r = [...document.querySelectorAll('.nt-log-row')].slice(0, 12).map((x) => [x.querySelector('time').getBoundingClientRect(), x.querySelector('p').getBoundingClientRect()]); return r.filter(([a, b], i) => a.right > b.left || (r[i + 1] && Math.max(a.bottom, b.bottom) > Math.min(r[i + 1][0].top, r[i + 1][1].top) + 1)).length; }); check(over === 0, `${name}: no line lies on another`, String(over));
  for (const what of ['.nt-log-older, .nt-log-day:last-of-type li:last-child', '.nt-log-engine a']) { await page.locator(what).last().scrollIntoViewIfNeeded(); await quiet(page); const at = await rect(page, PANE), r = await page.locator(what).last().boundingBox(); check(!!r && r.y >= at.top - 1 && r.y + r.height <= at.bottom + 1, `${name}: ${what.split(' ')[0]} can be reached`, JSON.stringify({ r, at })); }
  await shot('end');
}));

(async () => {
  if (!fs.existsSync(path.join(DIST, 'ui-v2.html'))) { console.error(`no build at ${DIST}`); process.exit(1); }
  const browser = await pw.chromium.launch(process.env.QA_CHROME_PATH ? { executablePath: process.env.QA_CHROME_PATH } : {});
  const large = await pw.chromium.launch({ ...(process.env.QA_CHROME_PATH ? { executablePath: process.env.QA_CHROME_PATH } : {}), args: ['--blink-settings=defaultFontSize=32'] });
  try { const todo = [...CASES, ...TWICE]; await Promise.all(Array.from({ length: 5 }, async () => { while (todo.length) await todo.shift()(browser, large); })); } finally { await browser.close(); await large.close(); }
  console.log(`SUMMARY: ${passed} passed, ${failed} failed`); process.exit(failed ? 1 : 0);
})();
