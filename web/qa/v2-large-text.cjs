#!/usr/bin/env node
// The browser's text size at 200 %, by its own setting: every letter is twice as large, and nothing lies on something else or runs off. Phone 320 (German) and 393, computer
// 1280; chat, start, Novie (over the made-up door), Diary, Models, Settings, Appearance, the model picker, files
// on their way to Novie, a tick list of hers (its card in the talk, and open; and with her question, and with the card of a new device on top of it; and with marks of whose line it is), a picture in its window while she asks behind it, files she made as cards and one of them open, a long command of hers that has to be read to its end (also with two of his messages waiting), a long command that a task in Code asks about, her password on a locked page and where it is set, and "Add a model" with one result open. A real browser over the stub server, made-up content only.
//   npm run build && QA_SHOTS=<dir> node qa/v2-large-text.cjs       (SCALE=100: the same pages as they are, for pictures and a list of every place and size; ONLY=chat,ask: only these)
'use strict';
const path = require('node:path'), fs = require('node:fs'), { spawn } = require('node:child_process');
const { takePort } = require('./ports.cjs');
const { chromium } = require(process.env.PLAYWRIGHT_MODULE || 'playwright');
const DIST = path.resolve(process.env.QA_DIST || path.join(__dirname, '..', 'dist')), SHOTS = process.env.QA_SHOTS || '', SCALE = Number(process.env.SCALE || 200);
let failed = 0; const check = (ok, m) => { if (!ok) failed += 1; console.log(`${ok ? 'PASS' : 'FAIL'}: ${m}`); };
const VIEWS = [{ w: 320, h: 640, lang: 'de-DE', phone: true }, { w: 393, h: 852, lang: 'en-US', phone: true }, { w: 1280, h: 800, lang: 'en-US' }];
/** The same small phone on its side, and a phone just outside the limits that are made for very large letters: only what has to be read before it is allowed. */
const ALSO = [{ w: 640, h: 320, lang: 'de-DE', phone: true }, { w: 375, h: 667, lang: 'de-DE', phone: true }];
const PAGES = [['chat', '#/chat/qa-c1'], ['start', '#/chat'], ['diary', '#/diary'], ['models', '#/engine'], ['settings', '#/settings'], ['appearance', '#/settings/appearance'], ['code', '#/code'], ['picker', '#/chat'], ['files', '#/agents'], ['card', '#/agents'], ['list', '#/agents'], ['add', '#/engine/get']];
/** What asks him something on top of an open list (or checks its own messages): each with a Novie of its own, or concurrent pages mutate the same stub talk. */
const OVER = [['novie', '#/agents'], ['ask', '#/agents'], ['key', '#/agents'], ['whose', '#/agents'], ['view', '#/agents'], ['made', '#/agents'], ['file', '#/agents'], ['long', '#/agents'], ['waits', '#/agents'], ['pass', '#/agents'], ['opens', '#/agents'], ['question', '#/code/recipes/r1'], ['both', '#/code/recipes/r1']], READ = ['long', 'waits', 'question', 'both'], ASKED = ['question', 'both'], HERS = ['novie', 'files', 'card', 'list', 'ask', 'key', 'whose', 'view', 'made', 'file', 'long', 'waits', 'opens'];
const { LEMON } = require(path.join(__dirname, '..', '..', 'rs', 'contracts', 'novie-door', 'made-up-door.cjs'));
const SIZES = ['Q2_K', 'Q4_K_M', 'Q5_K_M', 'Q8_0'].map((quant, i) => ({ quant, path: `Made-Up-Model-24B-${quant}.gguf`, bytes: (i * 5 + 9) * 1e9, fitVerdict: ['beside', 'instead', 'instead', 'does_not_fit'][i] }));
const option = (o) => ({ path: o.path, bytes: o.bytes, shards: 1, gb: o.bytes / 1e9, quant: o.quant, fits: false, fitVerdict: o.fitVerdict, reasons: [] });
const FOUND = { budgetGb: 28.8, fitBudgets: { besideGb: 0.5, insteadGb: 28.8, totalVramGb: 31.8, usedVramGb: 28.3, freeVramGb: 3.5, cardFloorGb: 1.5, readAt: '2026-12-28T11:00:00Z' }, counts: { found: 1, shown: 1, hiddenUntrusted: 0, hiddenUnsuitable: 0 }, trusted: ['made-up'],
  results: [{ id: 'made-up/Made-Up-Model-24B-GGUF', owner: 'made-up', downloads: 900, trusted: true, options: SIZES.map(option), best: option(SIZES[1]), smallestFitVerdict: 'beside', downloaded: [] }] };
const GROUPS = SIZES.map((o) => ({ shardBase: '', shards: null, bytes: o.bytes, quant: o.quant, projector: false, files: [{ path: o.path, bytes: o.bytes }], fit: [] }));
const DAY = '2026-12-28', NOW = new Date(`${DAY}T12:00:00Z`), wait = (ms) => new Promise((r) => { setTimeout(r, ms); });

/** What a person sees of every text on the screen, cut to the boxes that cut it; and what is wrong with it. */
const measure = (scale) => {
  const shown = (r, e) => { let b = { left: r.left, top: r.top, right: r.right, bottom: r.bottom }; for (let p = e; p && p !== document.body; p = p.parentElement) { const s = getComputedStyle(p); if (s.overflowX !== 'visible' || s.overflowY !== 'visible') { const c = p.getBoundingClientRect(); b = { left: Math.max(b.left, c.left), top: Math.max(b.top, c.top), right: Math.min(b.right, c.right), bottom: Math.min(b.bottom, c.bottom) }; } if (s.position === 'fixed') break; } return b; };
  // (The button that leads to the newest words floats over them on purpose.)
  const texts = []; const walk = document.createTreeWalker(document.body, NodeFilter.SHOW_TEXT);
  for (let n; (n = walk.nextNode());) {
    const words = n.data.trim(), e = n.parentElement; if (!words || !e || e.closest('.sr-only, [aria-hidden=true], [inert], .chat-jump, .nt-jump, script, style') || (e.closest('details:not([open])') && !e.closest('summary'))) continue;
    const s = getComputedStyle(e); if (s.visibility === 'hidden' || Number(s.opacity) < 0.05) continue;
    const range = document.createRange(); range.selectNodeContents(n);
    for (const r of range.getClientRects()) { const b = shown(r, e); if (b.right - b.left > 2 && b.bottom - b.top > 2) texts.push({ words: words.slice(0, 26), b, e, size: parseFloat(s.fontSize), line: r.height, r }); }
  }
  // Only what is on top counts: a page under an open window is not read.
  const top = texts.filter(({ b, e }) => { const x = (b.left + b.right) / 2, y = (b.top + b.bottom) / 2; if (x < 0 || x > innerWidth || y < 0 || y > innerHeight) return false; const h = document.elementFromPoint(x, y); return !!h && (h === e || e.contains(h) || h.contains(e)); });
  // (So does the line that leads to what is new from her, or to her question; two of them may not lie on each other.)
  const floats = (e) => !!e.closest('.nt-below');
  const over = []; for (let i = 0; i < top.length; i += 1) for (let j = i + 1; j < top.length; j += 1) { const a = top[i], c = top[j]; if (a.e === c.e || floats(a.e) !== floats(c.e)) continue; const x = Math.min(a.b.right, c.b.right) - Math.max(a.b.left, c.b.left), y = Math.min(a.b.bottom, c.b.bottom) - Math.max(a.b.top, c.b.top); if (x > 3 && y > Math.min(a.line, c.line) * 0.35) over.push(`${a.words} × ${c.words}`); }
  // Cut off at the side: only a line that ends in "…" may be, or one that can be pushed along.
  const cut = texts.filter(({ r, b, e }) => { if (r.right <= Math.min(b.right, innerWidth) + 3 && r.left >= b.left - 3) return false; for (let p = e; p && p !== document.body; p = p.parentElement) { const s = getComputedStyle(p); if (s.textOverflow === 'ellipsis' || s.webkitLineClamp !== 'none' || (/auto|scroll/.test(s.overflowX) && p.scrollWidth > p.clientWidth + 1)) return false; } return true; }).map((t) => t.words);
  // Covered: two texts that move together (the same page, nothing that stays in place) and lie on each other, whichever is on top.
  const holds = (e) => { for (let p = e; p && p !== document.body; p = p.parentElement) { const s = getComputedStyle(p); if (/fixed|sticky|absolute/.test(s.position)) return null; if (/auto|scroll/.test(s.overflowY)) return p; } return null; };
  const page = texts.map((t) => ({ ...t, in: holds(t.e) })).filter((t) => t.in);
  for (let i = 0; i < page.length; i += 1) for (let j = i + 1; j < page.length; j += 1) { const a = page[i], c = page[j]; if (a.in !== c.in || a.e === c.e) continue; const x = Math.min(a.b.right, c.b.right) - Math.max(a.b.left, c.b.left), y = Math.min(a.b.bottom, c.b.bottom) - Math.max(a.b.top, c.b.top); if (x > 3 && y > Math.min(a.line, c.line) * 0.35) over.push(`${a.words} × ${c.words}`); }
  // Scrolled to its end, an open sheet ends with its last part, not with an empty page.
  const sheet = document.querySelector('[data-slot="drawer-content"]'), atEnd = sheet && sheet.scrollHeight > sheet.clientHeight + 40 && sheet.scrollTop > 0 && sheet.scrollTop + sheet.clientHeight > sheet.scrollHeight - 4;
  const after = atEnd ? Math.round(sheet.getBoundingClientRect().bottom - Math.max(...[...sheet.children].map((e) => e.getBoundingClientRect().bottom))) : 0;
  // The writing box is whole and in reach, above the bar.
  const write = document.querySelector('.composer')?.getBoundingClientRect(), bar = document.querySelector('.tabbar')?.getBoundingClientRect();
  if (write && write.height && write.bottom > (bar?.height ? bar.top : innerHeight) + 1) cut.push(`the writing box, by ${Math.round(write.bottom - (bar?.height ? bar.top : innerHeight))} px`);
  const box = (q) => [...document.querySelectorAll(q)].filter((e) => e.getClientRects().length && !e.closest('[inert]'));
  const tight = box('.top, .tabbar, .tabbar button, .slim-item, .code-mark-of, .avatar, .model-picker-monogram, .ap-mode button').filter((e) => { const o = e.getBoundingClientRect(); return texts.some((t) => e.contains(t.e) && (t.b.bottom > o.bottom + 2 || t.b.top < o.top - 2 || t.b.right > o.right + 2 || t.b.left < o.left - 2)); }).map((e) => `${String(e.className).slice(0, 20)}: ${e.textContent.trim().slice(0, 20)}`);
  // Anything with a ground or an edge of its own (a chip, a button, a field) holds its letters.
  const ground = (e) => { const s = getComputedStyle(e); return s.display !== 'contents' && !/^(rgba\(.*, 0\)|transparent)$/.test(s.backgroundColor) || s.display !== 'contents' && parseFloat(s.borderTopWidth) > 0; };
  const burst = texts.filter((t) => { let p = t.e; for (let i = 0; i < 4 && p && !ground(p); i += 1) p = p.parentElement; if (!p || !ground(p)) return false; const o = p.getBoundingClientRect(); return o.height < 90 && (t.b.bottom - t.b.top > o.height + 1 || t.b.bottom > o.bottom + 3 || t.b.top < o.top - 3); }).map((t) => `in ${t.e.tagName.toLowerCase()}: ${t.words}`);
  // The small marks, also those that no page shows just now.
  const marks = []; for (const [cls, inside] of [['tag'], ['preview'], ['kbd'], ['model-picker-kbd'], ['slim-badge'], ['tbadge'], ['avatar'], ['badge', 'nav-i']]) {
    const o = document.createElement('div'), m = document.createElement('span'); o.className = inside ?? ''; o.style.cssText = 'position:absolute;left:0;top:0'; m.className = cls; m.textContent = '8'; o.append(m); document.body.append(o);
    const s = getComputedStyle(m), own = parseFloat(s.height); if (own && parseFloat(s.fontSize) * 1.15 > own) marks.push(`${cls}: ${s.fontSize} in ${own}px`); o.remove();
  }
  // Every text against its own size at 100 %: also a large heading has to grow. (The five names of the bar and the sun and moon of a day have no room for it.)
  // (And on a screen as low as over a keyboard her answers and her bar grow by a line's height only: "Allow" and "Deny" must be in reach. The lint has the reasons.)
  const stays = (e) => !!e.closest(`.tabbar, .dt-day, .tbadge, .slim-badge, svg${'shortViewport' in document.documentElement.dataset ? ', .nt-bar, .nt[data-asks] :is(.nt-acts button, .nt-more, .nt-left)' : ''}`);
  const root = document.documentElement, had = root.style.fontSize; root.style.fontSize = '16px'; const once = top.map((t) => parseFloat(getComputedStyle(t.e).fontSize)); root.style.fontSize = had;
  const still = top.filter((t, i) => t.size < once[i] * (1 + (Math.min(scale, 2) - 1) * 0.15) && !stays(t.e)).map((t) => `${t.words} stays ${t.size}px`);
  // One word broken in two lines without a hyphen: only where there was no other way.
  const small = top.filter((t) => t.size < 8 * Math.min(scale, 2) && !stays(t.e)).map((t) => `${t.words} ${t.size}px`);
  return { side: Math.max(document.documentElement.scrollWidth, document.body.scrollWidth) - innerWidth, off: [...new Set([...cut.map((w) => `cut: ${w}`), ...top.filter(({ b }) => b.right > innerWidth + 1 || b.left < -1).map((t) => t.words)])], over: [...new Set(over)], tight: [...new Set(tight)], small: [...new Set([...small, ...still])].slice(0, 8), burst: [...new Set([...burst, ...marks])].slice(0, 12), seen: top.length, after };
};

async function view(browser, { w, h, lang, phone = false }, pages) {
  const port = takePort(), base = `http://localhost:${port}`, at = `${w}-${lang.slice(0, 2)}`;
  const server = spawn(process.execPath, [path.join(__dirname, 'v2-stub-server.cjs'), String(port)], { env: { ...process.env, QA_DIST: DIST, QA_NOVIE_TAB: '1', QA_DIARY_TALK: '1', QA_CODE: '1', AGENTS_BACKEND: '1', QA_AGENT_STATES: '1' }, stdio: 'ignore' });
  try {
    for (let i = 0; i < 100; i += 1) { try { if ((await fetch(`${base}/api/ready`)).status < 500) break; } catch { /* not yet */ } await wait(100); }
    // Each page in a context of its own: the clock belongs to the whole context.
    const open = async () => {
      const ctx = await browser.newContext({ viewport: { width: w, height: h }, deviceScaleFactor: phone ? 2 : 1, locale: lang, timezoneId: 'UTC', colorScheme: 'dark', reducedMotion: 'reduce', ...(phone ? { isMobile: true, hasTouch: true } : {}) });
      await ctx.addInitScript(() => { Math.random = () => 0.42; });
      await ctx.request.post(`${base}/api/auth/login/password`, { data: { username: 'qa-v2', password: 'qa-v2-password' } });
      await ctx.request.post(`${base}/api/qa-diary`, { data: { talk: { days: { [DAY]: [{ xid: '00000001-0000-4000-8000-000000000000', time: '09:12', me: 'Made up: a morning with too little sleep and too many plans.', assistant: 'Took up the plans.' }] } } } });
      return ctx;
    };
    await Promise.all(pages.map(async ([name, hash]) => {
      const ctx = await open(), p = await ctx.newPage(); p.on('pageerror', (e) => check(false, `${at} ${name}: page error ${e.message}`));
      try {
        if (HERS.includes(name)) {
          const { key } = await (await ctx.request.post(`${base}/api/qa-novie-tab`, { data: {} })).json(), cdp = await ctx.newCDPSession(p);
          await cdp.send('WebAuthn.enable');
          const { authenticatorId } = await cdp.send('WebAuthn.addVirtualAuthenticator', { options: { protocol: 'ctap2', transport: 'internal', hasResidentKey: true, hasUserVerification: true, isUserVerified: true, automaticPresenceSimulation: true } });
          await cdp.send('WebAuthn.addCredential', { authenticatorId, credential: { credentialId: Buffer.from(key.id, 'base64url').toString('base64'), isResidentCredential: false, rpId: 'localhost', privateKey: key.privateKey, signCount: 0 } });
        }
        if (name === 'add') { await p.route('**/api/model-manager/search?*', (route) => route.fulfill({ json: FOUND })); await p.route('**/api/model-manager/search/repo?*', (route) => route.fulfill({ json: { repo: FOUND.results[0].id, groups: GROUPS, gated: '' } })); }
        // A task in Code that asks: project, task and answer are made up here.
        let asks = true; const sent = [];
        if (ASKED.includes(name)) {
          // What scrolls the command: the talk, or on a wide screen the code beside it.
          await p.addInitScript(() => { window.qaScroller = () => { let q = document.querySelector('[data-action-end]').parentElement; while (q && !/auto|scroll/.test(getComputedStyle(q).overflowY)) q = q.parentElement; return q; }; });
          const task = () => ({ id: 'r1', status: asks ? 'waiting_approval' : 'running', task: 'Die alten Rezepte nach Jahreszeiten sortieren', createdAt: +NOW - 120000, updatedAt: +NOW - 60000, steps: [], stage: null, error: null, branch: 'task/recipes', capabilities: ['read_repository', 'edit_file'], plan: null, meta: null, result: null, assistantOutput: { text: 'I move them into folders by season.', truncated: false }, approval: asks ? { id: 'ap-r1', action: 'execute_command', title: 'Move the recipes', kind: 'execute', command: Array.from({ length: 160 }, (_, i) => `mv recipes/old-${i + 1}.md recipes/${['spring', 'summer', 'autumn', 'winter'][i % 4]}/`).join('\n'), paths: [], reason: 'They are hard to find where they are now.', arguments: null, diff: null } : null });
          const more = name === 'both' ? [{ id: 'r2', projectId: 'recipes', projectName: 'Recipe box', title: 'Made up: another one', status: 'waiting_approval', stage: null, updatedAt: +NOW - 50000, approvalAction: 'edit_file' }] : [];
          const rows = () => ({ total: 1 + more.length, tasks: [...more, { id: 'r1', projectId: 'recipes', projectName: 'Recipe box', title: task().task, status: task().status, stage: null, updatedAt: +NOW - 60000, approvalAction: asks ? 'execute_command' : null }] });
          await p.route(/\/api\/workspace$/, async (route) => { try { const r = await route.fetch(), v = await r.json(); v.projects = [{ ...v.projects[0], id: 'recipes', name: 'Recipe box', chats: [], files: [], memories: [], updatedAt: +NOW }]; await route.fulfill({ response: r, json: v }); } catch { await route.abort().catch(() => {}); } });
          await p.route(/\/api\/code\/(tasks|active)$/, (route) => route.fulfill({ json: rows() }));
          if (name === 'both') { // Novie asks, too: of her status the page takes only that, and until when. Nothing of the older agents' waits.
            await p.route(/\/api\/novie-tab\/status$/, (route) => route.fulfill({ json: { unlocked: true, approval: { expires: new Date(+NOW + 3600000).toISOString() } } }));
            await p.route(/\/api\/agents\/runs\?.*needs-input/, async (route) => { try { const r = await route.fetch(), v = await r.json(); await route.fulfill({ response: r, json: { ...v, runs: [] } }); } catch { await route.abort().catch(() => {}); } });
          }
          await p.route(/\/api\/projects\/recipes\/code$/, (route) => route.fulfill({ json: { repositories: [{ id: 'recipes-app' }], capabilities: ['read_repository', 'edit_file', 'execute_command'], defaultCapabilities: ['read_repository'], harnesses: [{ id: 'pi', label: 'pi', version: '1' }], promptPreparation: [], sandboxed: true, network: false, networkState: 'off', tasks: [task()] } }));
          await p.route(/\/api\/projects\/recipes\/code\/r1$/, (route) => route.fulfill({ json: task() }));
          await p.route(/\/api\/projects\/recipes\/code\/r1\/changes$/, (route) => route.fulfill({ json: { available: false, code: 'no_change' } }));
          await p.route(/\/api\/projects\/recipes\/code\/r1\/approve$/, (route) => { sent.push(route.request().postData() ?? ''); asks = false; return route.fulfill({ json: { ok: true } }); });
        }
        if (name === 'pass') await p.addInitScript(() => { delete window.PublicKeyCredential; try { Object.defineProperty(navigator, 'credentials', { value: undefined }); } catch { /* as it is */ } });
        await p.clock.install({ time: NOW }); await p.goto(`${base}/ui-v2.html${hash}`); await p.clock.runFor(3000);
        // Until the page stands: its text stays the same and nothing is still being fetched for it. A fixed time is too short on a busy machine.
        for (let i = 0, was = '', same = 0; i < 100 && same < 4; i += 1) { await p.clock.runFor(300); await wait(250); const now = await p.evaluate(() => (document.querySelector('[data-lazy-loading]') ? '' : document.body.innerText)); same = now.length > 60 && now === was ? same + 1 : 0; was = now; }
        await p.addStyleTag({ content: '*, *::before, *::after { caret-color: transparent !important; animation: none !important; transition: none !important }' });
        if (HERS.includes(name)) {
          const unlock = p.locator('[data-novie-unlock]'); await unlock.click({ timeout: 5000 }).catch(() => { /* it is open already */ });
          await p.clock.runFor(3000); await p.locator('.nt textarea').waitFor({ timeout: 10000 });
          if (name === 'files') {
            await p.locator('[data-novie-files]').setInputFiles([{ name: 'lemon.png', mimeType: 'image/png', buffer: LEMON }, { name: 'a-made-up-shopping-list-with-a-very-long-name.txt', mimeType: 'text/plain', buffer: Buffer.from('lemons, sugar, water') }]);
            for (let i = 0; i < 40 && await p.locator('[data-novie-file="there"]').count() < 2; i += 1) { await p.clock.runFor(500); await wait(100); }
            check(await p.locator('[data-novie-file="there"]').count() === 2, `${at} files: two files stand above the box`);
          }
          if (name === 'card' || name === 'list') {
            await p.locator('.nt textarea').fill('#list Made up: Wochenendeinkauf'); await p.locator('[data-novie-send]').click(); const card = p.locator('[data-novie-thing-card]').first();
            for (let i = 0; i < 40 && !await card.count(); i += 1) { await p.clock.runFor(500); await wait(100); }
            check(await card.count() === 1, `${at} ${name}: her list has a card in the talk`); await p.clock.runFor(1500); await wait(300);
            if (name === 'list') {
              await card.click(); const add = p.locator('[data-novie-thing-add]').first(); await add.waitFor({ timeout: 10000 }); await add.fill('Something made up with a long name'); await add.press('Enter');
              const there = p.locator('[data-novie-thing-item]').filter({ hasText: 'long name' }); for (let i = 0; i < 30 && !await there.count(); i += 1) { await p.clock.runFor(500); await wait(100); }
              check(await there.count() === 1, `${at} list: a new item stands in it`);
              // Head and foot leave the items room: what scrolls them is at least a third of the screen.
              const room = await there.evaluate((e) => { let q = e.parentElement; while (q && !/auto|scroll/.test(getComputedStyle(q).overflowY)) q = q.parentElement; return Math.round(q.clientHeight / innerHeight * 100); });
              check(room >= 33, `${at} list: its items have room (${room} % of the screen)`);
            }
          }
          const until = async (what, n = 60) => { for (let i = 0; i < n && !await p.locator(what).count(); i += 1) { await p.clock.runFor(300); await wait(100); } return p.locator(what).count(); };
          const say = async (words) => { await p.locator('.nt textarea').fill(words); await p.locator('[data-novie-send]').click(); };
          const door = async (set) => (await ctx.request.post(`${base}/api/qa-novie-tab`, { data: set ? { set } : {} })).json();
          if (name === 'whose') {
            await say('#list Garden shed'); await until('[data-novie-thing-card]'); await p.clock.runFor(1500); await wait(300);
            await door({ herThingEdit: { thing: await p.locator('[data-novie-thing-card]').first().getAttribute('data-novie-thing-card'), values: { items: [{ text: 'Four posts', done: false }, { text: 'Farbe aussuchen', done: false, whose: 'him' }, { text: 'Nachsehen, wann die Farbe trocken ist', done: false, whose: 'her' }] } } });
            await p.locator('[data-novie-thing-card]').first().click(); check(await until('[data-novie-thing-whose]') === 2, `${at} whose: his line and hers are marked`);
            await p.locator('[data-novie-thing-add]').first().fill('Geburtstagskarte kaufen'); check(await until('[data-novie-thing-for]') === 2, `${at} whose: "for both" and "only mine" are there`); await p.clock.runFor(600); await wait(300);
            // As a browser does it when he taps the field. In a very small sheet the list and the field scroll together: then the list needs no room of its own beside it.
            const [room, low] = await p.evaluate(() => {
              const item = document.querySelector('[data-novie-thing-item]'), add = document.querySelector('[data-novie-thing-add]'), sheet = document.querySelector('.nt-thing-sheet'); add.scrollIntoView({ block: 'center' });
              let q = item.parentElement; while (q && !/auto|scroll/.test(getComputedStyle(q).overflowY)) q = q.parentElement;
              return [q === sheet ? 'all of it scrolls' : Math.round(q.clientHeight / item.getBoundingClientRect().height * 10) / 10, [add, ...document.querySelectorAll('[data-novie-thing-for]')].some((e) => { const r = e.getBoundingClientRect(); return r.top < 0 || r.bottom > innerHeight + 0.5; })];
            });
            check((room === 'all of it scrolls' || room >= 1) && !low, `${at} whose: while he writes, his field and both choices are in view together, and the list has room (${room})`);
          }
          if (name === 'view') {
            await say('#draw'); check(await until('[data-novie-picture]') === 1, `${at} view: she sent a picture`); for (let i = 0; i < 40 && await p.locator('[data-novie-stop]').count(); i += 1) { await p.clock.runFor(300); await wait(100); }
            await say('#steps #command'); await p.locator('[data-novie-picture]').first().click(); await p.locator('[data-novie-large]').waitFor({ timeout: 10000 });
            check(await until('[data-novie-behind]') === 1, `${at} view: the window says that she asks`); await p.clock.runFor(1000); await wait(300);
            const seen = await p.evaluate(() => { const b = document.querySelector('[data-novie-behind]'), r = b.getBoundingClientRect(), w = document.querySelector('[data-novie-large]').getBoundingClientRect(), h = b.closest('[data-slot=dialog-header]').getBoundingClientRect(), x = document.querySelector('[data-novie-large] [data-slot=dialog-close], [data-novie-large] button:not([data-novie-behind])')?.getBoundingClientRect(); return { whole: r.left >= w.left && r.right <= w.right + 0.5 && r.top >= 0 && r.bottom <= innerHeight && b.contains(document.elementFromPoint((r.left + r.right) / 2, (r.top + r.bottom) / 2)), head: Math.round(h.height / innerHeight * 100), clear: !x || x.bottom <= r.top || x.top >= r.bottom || x.left >= r.right || x.right <= r.left }; });
            check(seen.whole && seen.clear && seen.head <= 60, `${at} view: the line is whole, clear of the cross, and the head leaves the picture room (${JSON.stringify(seen)})`);
          }
          if (name === 'long' || name === 'waits') {
            if (name === 'waits') { // He writes three times while she is still at it, and stops that answer: she reads the first of them next, and asks.
              await say('#slow'); await until('[data-novie-stop]');
              for (const [i, words] of ['#long', 'Made up: und wie geht es dem Zitronenbaum?', 'Made up: und noch etwas, das warten kann, bis du damit fertig bist.'].entries()) { await p.locator('.nt textarea').fill(words); await p.locator('[data-novie-send="later"]').evaluate((b) => b.click()); for (let n = 0; n < 40 && await p.locator('[data-novie-waits]').count() <= i; n += 1) { await p.clock.runFor(200); await wait(50); } }
              if (await p.locator('[data-novie-waits]').count() === 3) await p.locator('[data-novie-stop]').first().evaluate((b) => b.click()); /* (unless she is through with it by herself) */ await until('[data-novie-ask]'); check(await p.locator('[data-novie-waits]').count() === 2, `${at} waits: two messages wait for her`);
            } else await say('#long');
            check(await until('[data-novie-ask]', 120) === 1, `${at} ${name}: she asks`); await p.clock.runFor(1500); await wait(300);
            const allow = p.locator('[data-novie-allow]'), off = () => allow.isDisabled(), stands = async () => { for (let i = 0; i < 6; i += 1) { await p.clock.runFor(200); await wait(60); } };
            // To where the end of the command stands `under` px below the lower edge of what he sees of it (above whatever stays at the bottom).
            const to = (under) => p.evaluate((n) => { const end = document.querySelector('[data-novie-ask] [data-novie-end]'); let q = end.parentElement; while (q && !/auto|scroll/.test(getComputedStyle(q).overflowY)) q = q.parentElement; const foot = document.querySelector('[data-novie-ask] .nt-foot'), stays = (getComputedStyle(foot).display === 'contents' ? document.querySelector('[data-novie-deny]') : foot).getBoundingClientRect(), low = Math.min(q.getBoundingClientRect().bottom, stays.top, innerHeight); q.scrollTop += end.getBoundingClientRect().top - low - n; }, under);
            const line = await p.locator('[data-novie-ask] .nt-command').evaluate((e) => parseFloat(getComputedStyle(e).lineHeight));
            // Met at its beginning, wherever the answers stand. (On a phone he may have to press the line that leads there.)
            const lead = p.locator('[data-novie-below="question"]'); if (await lead.count()) { await lead.click(); await stands(); }
            const met = await p.evaluate(() => { const b = document.querySelector('[data-novie-ask] [data-request-start]'); let q = b.parentElement; while (q && !/auto|scroll/.test(getComputedStyle(q).overflowY)) q = q.parentElement; const o = q.getBoundingClientRect(), at = b.getBoundingClientRect().top; return [at >= o.top - 60 && at <= o.bottom, Math.round(at - o.top)]; });
            check(met[0], `${at} ${name}: he meets it at its beginning (${met[1]} px below the upper edge)`);
            await to(line * 40); await stands();
            const deny = await p.locator('[data-novie-deny]').evaluate((b) => { const o = b.getBoundingClientRect(); return o.top >= 0 && o.bottom <= innerHeight && [0.1, 0.5, 0.9].every((x) => b.contains(document.elementFromPoint(o.left + o.width * x, (o.top + o.bottom) / 2))) ? '' : `at ${Math.round(o.top)} to ${Math.round(o.bottom)} of ${innerHeight}`; });
            check(!deny && await off(), `${at} ${name}: in the middle of the command "Deny" is one press away ${deny}, and "Allow" is off`);
            // For Security, by name, in whichever way her card is laid out at this size: the answers in a row at the bottom; (a) only "Deny" there, as wide as the card; (b) and the message box waits.
            const how = await p.evaluate(() => { const alone = getComputedStyle(document.querySelector('[data-novie-ask] .nt-foot')).display === 'contents', box = document.querySelector('.nt-box'); return !alone ? 'row at the bottom' : !box || getComputedStyle(box).display === 'none' ? '(b) "Deny" alone, the box waits' : '(a) "Deny" alone'; });
            // Whether the whole last line of the command is before him: in the talk, above what stays at the bottom, and nothing drawn over it.
            const lastLine = () => p.evaluate(() => {
              const card = document.querySelector('[data-novie-ask]'), text = card.querySelector('.nt-command'), foot = card.querySelector('.nt-foot'), stays = getComputedStyle(foot).display === 'contents' ? card.querySelector('[data-novie-deny]') : foot;
              let q = card.parentElement; while (q && !/auto|scroll/.test(getComputedStyle(q).overflowY)) q = q.parentElement;
              const range = document.createRange(); range.selectNodeContents(text); const r = [...range.getClientRects()].at(-1), o = q.getBoundingClientRect(), low = Math.min(o.bottom, stays.getBoundingClientRect().top, innerHeight);
              const free = [0.05, 0.5, 0.95].every((x) => [0.1, 0.5, 0.9].every((y) => text.contains(document.elementFromPoint(r.left + r.width * x, r.top + r.height * y))));
              return { whole: r.top >= o.top && r.bottom <= low && free, says: `last line ${Math.round(r.top)} to ${Math.round(r.bottom)}, free down to ${Math.round(low)}` };
            });
            const there = await allow.count() === 1, tall = await p.locator('[data-novie-ask] .nt-command').evaluate((e) => e.getBoundingClientRect().height);
            let places = 0, early = ''; for (let part = 1; part > 0.02 && !early; part -= 0.09) { await to(tall * part); await stands(); places += 1; if (!await off()) early = `on with ${Math.round(tall * part)} px to come`; }
            check(there && !early, `${at} ${name}, ${how}: "Allow" is there and off at ${places} places from the beginning of the command to near its end ${early}`);
            // The last bit in small steps: where does it come on, and what does he see there?
            let covered = 0, wrong = '', first = null; for (let n = Math.round(line * 1.5); n > -line * 2 && !first && !wrong; n -= 5) { await to(n); await stands(); const now = await lastLine(), isOn = !await off(); if (isOn && !now.whole) wrong = now.says; else if (isOn) first = now.says; else if (!now.whole) covered += 1; }
            check(covered > 0 && !wrong, `${at} ${name}, ${how}: off at ${covered} places where a part of the last line was still covered ${wrong && `BUT ON WITH THE ${wrong}`}`);
            check(!!first, `${at} ${name}, ${how}: it comes on, and the whole last line is in sight then (${first})`);
            await to(-line * 0.5); await stands(); check(!await off(), `${at} ${name}: read to its end, "Allow" comes on`);
            // It is on now, and may stand below what he sees. A press on it in the moment in which it comes into sight doesn't count.
            const rushed = await p.evaluate(() => { const card = document.querySelector('[data-novie-ask]'), b = card.querySelector('[data-novie-allow]'); let q = card.parentElement; while (q && !/auto|scroll/.test(getComputedStyle(q).overflowY)) q = q.parentElement; const o = q.getBoundingClientRect(), was = b.getBoundingClientRect(), hidden = was.top >= o.bottom || was.bottom <= o.top; b.scrollIntoView({ block: 'center' }); const moved = Math.abs(b.getBoundingClientRect().top - was.top) > 1, sent = !b.disabled && (hidden || moved); if (sent) for (const [kind, Of] of [['pointerdown', PointerEvent], ['pointerup', PointerEvent], ['click', MouseEvent]]) b.dispatchEvent(new Of(kind, { bubbles: true, cancelable: true, detail: 1 })); return { hidden, moved, sent }; });
            await stands(); const still = await p.locator('[data-novie-ask]').count() === 1, missed = await p.locator('[data-novie-missed="moved"]').count() === 1;
            if (rushed.sent) check(still && missed, `${at} ${name}, ${how}: a press in the moment "Allow" comes into sight allows nothing (${rushed.hidden ? 'it was out of sight' : 'it moved'}, ${still ? 'she still asks' : 'ANSWERED'}, ${missed ? 'and he is told' : 'NOT TOLD'})`);
            const pressed = await allow.evaluate((b) => { b.scrollIntoView({ block: 'center' }); const o = b.getBoundingClientRect(); return o.top >= 0 && o.bottom <= innerHeight && b.contains(document.elementFromPoint((o.left + o.right) / 2, (o.top + o.bottom) / 2)); }); await stands();
            check(pressed && !await off(), `${at} ${name}: he gets to it, and it stays on`);
            // (By two pixels: the limits of the screen don't follow a size that is set in the page, as they follow the browser's own.)
            // His letters grow meanwhile: the same words run another way, so all of them have to be before him once more, from the beginning.
            const grow = (to) => p.evaluate((x) => { document.documentElement.style.fontSize = x; }, to), larger = 16 * SCALE / 100 + 2, now = line * larger / (16 * SCALE / 100);
            await to(now * 6); await grow(`${larger}px`); await stands(); check(await off(), `${at} ${name}: with still larger letters "Allow" is off again`);
            await to(-now * 0.5); await stands(); check(await off(), `${at} ${name}: the end alone is not enough`);
            await p.evaluate(() => { const begin = document.querySelector('[data-novie-ask] [data-request-start]'); let q = begin.parentElement; while (q && !/auto|scroll/.test(getComputedStyle(q).overflowY)) q = q.parentElement; q.scrollTop += begin.getBoundingClientRect().top - q.getBoundingClientRect().top - 12; }); await stands();
            const after = () => p.evaluate(() => { const card = document.querySelector('[data-novie-ask]'), at = (q) => { const e = card.querySelector(q); return e && [Math.round(e.getBoundingClientRect().top), Math.round(e.getBoundingClientRect().bottom)].join(' to '); }; let q = card.parentElement; while (q && !/auto|scroll/.test(getComputedStyle(q).overflowY)) q = q.parentElement; const o = q.getBoundingClientRect(); return `says ${card.querySelector('[data-novie-more]')?.dataset.novieMore ?? 'nothing'}; talk ${Math.round(o.top)} to ${Math.round(o.bottom)}, beginning ${at('[data-request-start]')}, end ${at('[data-novie-end]')}, answers ${at('.nt-foot')}, "Deny" ${at('[data-novie-deny]')}`; });
            const begun = await after(); await to(-now * 0.5); await stands(); const on = !await off();
            check(on, `${at} ${name}: read once more from its beginning to its end, it is on${on ? '' : ` (at the beginning: ${begun}; at the end: ${await after()})`}`);
            // However that came out, he must never be stuck. The page's own line leads to what he hasn't had before him; and going away and coming back starts anew.
            await grow(''); await stands(); await to(line * 6); await grow(`${larger}px`); await stands();
            let presses = 0; for (; presses < 6 && await off(); presses += 1) { const way = p.locator('[data-novie-more]'); if (!await way.count()) break; await way.evaluate((b) => b.scrollIntoView({ block: 'nearest' })); await way.click({ timeout: 5000 }).catch(() => {}); await stands(); }
            const byLine = !await off(); check(byLine, `${at} ${name}: the page's own line brings him on (${presses} presses${byLine ? '' : `; ${await after()}`})`);
            await p.evaluate(() => { location.hash = '#/chat'; }); await stands(); await p.evaluate(() => { location.hash = '#/agents'; }); await until('[data-novie-ask]'); await stands();
            if (await p.locator('[data-novie-unlock]').count()) { await p.locator('[data-novie-unlock]').click().catch(() => {}); await stands(); }
            await grow(`${larger}px`); await stands(); if (await lead.count()) { await lead.click({ timeout: 5000 }).catch(() => {}); await stands(); }
            await p.evaluate(() => { const begin = document.querySelector('[data-novie-ask] [data-request-start]'); let q = begin.parentElement; while (q && !/auto|scroll/.test(getComputedStyle(q).overflowY)) q = q.parentElement; q.scrollTop += begin.getBoundingClientRect().top - q.getBoundingClientRect().top - 12; }); await stands();
            await to(-now * 0.5); await stands(); const back = !await off(); check(back, `${at} ${name}: gone and come back, read from its beginning to its end: on${back ? '' : ` (${await after()})`}`);
            await grow(''); await stands();
            // Read once more, so that it stands the same way at the end wherever this runs. (At 100 % the page is compared as it stands here, so her question stays.)
            await p.evaluate(() => { const begin = document.querySelector('[data-novie-ask] [data-request-start]'); let q = begin.parentElement; while (q && !/auto|scroll/.test(getComputedStyle(q).overflowY)) q = q.parentElement; q.scrollTop += begin.getBoundingClientRect().top - q.getBoundingClientRect().top - 12; }); await stands(); await to(-line * 0.5); await stands();
            if (SCALE !== 100) {
              await allow.evaluate((b) => b.scrollIntoView({ block: 'center' })); await stands(); await allow.click({ timeout: 5000 }).catch(() => {}); for (let i = 0; i < 20 && await p.locator('[data-novie-ask]').count(); i += 1) { await p.clock.runFor(300); await wait(100); }
              check(await p.locator('[data-novie-ask]').count() === 0, `${at} ${name}, ${how}: read, in sight and standing still, a press on "Allow" counts`);
            }
          }
          if (name === 'opens') {
            // What opens her, with the password being changed and the list of what is open.
            await door({ password: 'made up and long enough' }); if (phone) await p.locator('[data-menu-button]').first().click(); await p.clock.runFor(500); await p.locator('.nav-i', { hasText: lang === 'de-DE' ? 'Was sie öffnet' : 'What opens her' }).click();
            check(await until('[data-novie-password-set]') === 1 && await until('[data-novie-session]') > 0, `${at} opens: the password and what is open stand there`); await p.clock.runFor(500);
            await p.locator('[data-novie-password-change]').click(); check(await until('[data-novie-word="first"]') === 1, `${at} opens: he can write another one`); await p.locator('[data-novie-word="first"]').fill('short'); await p.locator('[data-novie-word="second"]').fill('short').catch(() => {}); await p.clock.runFor(500); await wait(200);
          }
          if (name === 'made' || name === 'file') {
            await say('#files please'); check(await until('[data-novie-made-file]') > 1, `${at} ${name}: the files she made have cards`); await p.clock.runFor(1500); await wait(300);
            if (name === 'file') {
              await p.locator('[data-novie-made-file] .nt-made-look').first().click(); await p.locator('[data-novie-made-open]:not([data-novie-made-open=fetching])').waitFor({ timeout: 10000 }); await p.clock.runFor(600); await wait(200);
              // The window is whole on the screen, and what is in it has room; Save may take a move, as in any window that scrolls.
              const [inside, room, save] = await p.locator('[data-novie-made-open]').evaluate((w) => { const o = w.getBoundingClientRect(), what = w.querySelector('.nt-made-words, .nt-large, .nt-drawing, iframe'), b = w.querySelector('[data-novie-made-save]'); const tall = what ? Math.round(what.getBoundingClientRect().height) : 0; b.scrollIntoView({ block: 'nearest' }); const q = b.getBoundingClientRect(); const ok = q.top >= o.top - 1 && q.bottom <= Math.min(o.bottom, innerHeight) + 1; w.scrollTop = 0; return [o.top >= -1 && o.bottom <= innerHeight + 1 && o.left >= -1 && o.right <= innerWidth + 1, tall, ok]; });
              check(inside && room >= 100 && save, `${at} file: the window is whole (${inside}), the file has room (${room} px), Save is in reach (${save})`);
            }
          }
          if (name === 'ask' || name === 'key') {
            // She is at some steps, he opens her list, and then she asks. Or: another device of his asks to be added.
            await p.locator('.nt textarea').fill(name === 'ask' ? '#list Made up: Wochenendeinkauf' : '#list Garden shed'); await p.locator('[data-novie-send]').click(); await until('[data-novie-thing-card]'); await p.clock.runFor(1500); await wait(300);
            if (name === 'ask') { await p.locator('.nt textarea').fill('#steps #command'); await p.locator('[data-novie-send]').click(); }
            await p.locator('[data-novie-thing-card]').first().click(); await p.locator('[data-novie-thing-pane]').first().waitFor({ state: 'attached', timeout: 10000 }); // (her question may be there already, and the list has stepped aside)
            if (name === 'key') {
              const other = await (await open()).newPage(), wa = await other.context().newCDPSession(other); await wa.send('WebAuthn.enable');
              await wa.send('WebAuthn.addVirtualAuthenticator', { options: { protocol: 'ctap2', transport: 'internal', hasResidentKey: true, hasUserVerification: true, isUserVerified: true, automaticPresenceSimulation: true } });
              await other.goto(`${base}/ui-v2.html#/agents`); await other.locator('[data-novie-add], [data-novie-unlock]').first().waitFor({ timeout: 15000 }); if (!await other.locator('[data-novie-add]').count()) await other.locator('[data-novie-unlock]').click().catch(() => {});
              await other.locator('[data-novie-add]').waitFor({ timeout: 15000 }); await other.locator('[data-novie-add]').click(); await other.locator('[data-novie-number]').waitFor({ timeout: 10000 });
              await p.evaluate(() => window.dispatchEvent(new Event('online')));
            }
            const card = name === 'ask' ? '[data-novie-ask]' : '[data-novie-new-device]', no = name === 'ask' ? '[data-novie-deny]' : '[data-novie-new-no]';
            check(await until(card) === 1, `${at} ${name}: it stands on the open list`); await p.clock.runFor(1500); await wait(300);
            // "No" is there without looking for it, whole, and a press lands on it.
            const there = await p.locator(no).evaluate((b) => { const q = b.getBoundingClientRect(), y = (q.top + q.bottom) / 2, hit = [q.left + 12, (q.left + q.right) / 2, q.right - 12].every((x) => b.contains(document.elementFromPoint(x, y))); return q.top >= 0 && q.bottom <= innerHeight + 0.5 && hit ? '' : `at ${Math.round(q.top)} to ${Math.round(q.bottom)} of ${innerHeight}${hit ? '' : ', under something'}`; });
            // The card of a new device has much to say; with letters this large it may take one move to its end, but never beside a list that takes its room.
            if (name === 'ask' || !there) check(!there, `${at} ${name}: "No" is before him ${there}`);
            else {
              const [room, end] = await p.locator(no).evaluate((b) => { let q = b.parentElement; while (q && !/auto|scroll/.test(getComputedStyle(q).overflowY)) q = q.parentElement; const had = q.scrollTop; q.scrollTop = q.scrollHeight; const r = b.getBoundingClientRect(), o = q.getBoundingClientRect(), ok = r.top >= o.top && r.bottom <= Math.min(o.bottom, innerHeight) + 0.5 && b.contains(document.elementFromPoint((r.left + r.right) / 2, (r.top + r.bottom) / 2)); q.scrollTop = had; return [Math.round(o.height / innerHeight * 100), ok]; });
              check(end && room >= 60, `${at} ${name}: "No" is one move away (${end}), and the card has the sheet (${room} % of the screen)`);
            }
          }
          if (name === 'novie') { if (!phone) check(await p.evaluate(() => matchMedia('(hover: hover) and (pointer: fine)').matches), `${at} novie: there is a mouse`); await p.locator('.nt textarea').fill('Made up: how was your night?'); await p.locator('[data-novie-send]').click(); await p.clock.runFor(4000); await wait(900);
            // When it was, and "Copy": by a tap on his message, or by pointing at hers. Pin the message ID so the check reads the exact row we opened.
            const hersFirst = p.locator('[data-novie-message][data-who="novie"]').first(); await hersFirst.waitFor({ timeout: 10000 });
            const targetId = await (phone ? p.locator('[data-novie-message][data-who="him"]').last() : hersFirst).getAttribute('data-novie-message');
            const target = p.locator(`[data-novie-message="${targetId}"]`);
            if (phone) { await target.locator('.msg-u').tap(); await p.locator(`[data-novie-message="${targetId}"][data-open]`).waitFor({ timeout: 5000 }); } else { await target.evaluate((el) => el.scrollIntoView({ block: 'center' })); await p.waitForTimeout(100); await target.hover(); } await p.clock.runFor(600); await wait(200);
            const row = await target.locator('[data-novie-row]').evaluate((e) => { const o = getComputedStyle(e), time = e.querySelector('time').getBoundingClientRect(), all = [...document.querySelectorAll('.nt-col .msg-u, .nt-col [data-novie-words], .nt-col .nt-day')].map((x) => x.getBoundingClientRect()); return [o.opacity === '1' && time.width > 10, all.filter((x) => Math.min(x.right, time.right) - Math.max(x.left, time.left) > 2 && Math.min(x.bottom, time.bottom - time.height / 5) - Math.max(x.top, time.top + time.height / 5) > 2).length, `the time at ${Math.round(time.top)} to ${Math.round(time.bottom)}, the words at ${all.map((x) => `${Math.round(x.top)} to ${Math.round(x.bottom)}`).join(', ')}`]; });
            check(row[0] && row[1] === 0, `${at} novie: the time and "Copy" of a message are to be seen and lie on nobody's words (${row})`);
          }
        }
        if (ASKED.includes(name)) {
          // A task in Code asks about 160 lines. The question stands where the message box was and never scrolls: what is asked about needs room above it.
          const stands = async () => { for (let i = 0; i < 6; i += 1) { await p.clock.runFor(200); await wait(60); } }, allow = p.locator('[data-question] [data-answer="approve"]'), off = () => allow.isDisabled();
          await p.locator('[data-question]').waitFor({ timeout: 10000 }); await stands();
          if (name === 'both') {
            // Her line above it, with two other things that wait. It is there before he reads, and it may not take the room that the command needs.
            const hers = p.locator('main [data-waiting-line="hers"]'); for (let i = 0; i < 30 && !await hers.count(); i += 1) { await p.clock.runFor(300); await wait(60); }
            const l = await hers.evaluate((e) => ({ high: Math.round(e.getBoundingClientRect().height), all: e.textContent, short: e.dataset.short, width: innerWidth / parseFloat(getComputedStyle(document.documentElement).fontSize), low: innerHeight <= 480 }));
            console.log(`SEEN ${SCALE} ${at} both: her line is ${l.high} px high, "${l.all}", the short one "${l.short}"`);
            // On a computer Code's own list stands beside it and names the other two: then the line speaks of her alone.
            check(phone ? /^Novie .*2 /.test(l.all) && l.short === '3' : /^Novie [^·]*$/.test(l.all) && l.short === '1', `${at} both: it says that she asks, and on a phone that two more things wait, also to a screen reader (${l.all})`);
            if (l.width <= 18 && !l.low) check(l.high <= 45, `${at} both: with very large letters her line keeps to one row (${l.high} px)`);
          }
          const line = await p.locator('[data-line]').last().evaluate((e) => parseFloat(getComputedStyle(e).lineHeight));
          const begin = () => p.evaluate(() => { const o = window.qaScroller(); o.scrollTop += document.querySelector('[data-request-start]').getBoundingClientRect().top - o.getBoundingClientRect().top - 12; });
          /** To where the end of the command stands `under` px below the lower edge of what he sees of it. */
          const to = (under) => p.evaluate((n) => { const o = window.qaScroller(); o.scrollTop += document.querySelector('[data-action-end]').getBoundingClientRect().top - Math.min(o.getBoundingClientRect().bottom, innerHeight) - n; }, under);
          /** What he sees: the room above the question, whether each answer is there, whole and with nothing over it, and whether the last line of the command is. */
          const looks = () => p.evaluate(() => {
            const o = window.qaScroller().getBoundingClientRect(), low = Math.min(o.bottom, innerHeight), free = (e, r) => r.top >= 0 && r.bottom <= innerHeight + 0.5 && r.left >= 0 && r.right <= innerWidth + 0.5 && [0.1, 0.5, 0.9].every((x) => [0.2, 0.5, 0.8].every((y) => { const h = document.elementFromPoint(r.left + r.width * x, r.top + r.height * y); return !!h && (e.contains(h) || h.contains(e)); }));
            const gone = [...document.querySelectorAll('[data-question] [data-answer], [data-question-more]')].filter((e) => !free(e, e.getBoundingClientRect())).map((e) => { const r = e.getBoundingClientRect(); return `${e.textContent.trim().slice(0, 20)} at ${Math.round(r.top)} to ${Math.round(r.bottom)} of ${innerHeight}`; });
            const last = [...document.querySelectorAll('[data-action-code] [data-line], [data-line]')].at(-1), text = document.createRange(); text.selectNodeContents(last.querySelector('.code-text') ?? last); const r = [...text.getClientRects()].at(-1), words = document.querySelector('.question-words'), kept = words.scrollHeight <= words.clientHeight + 1 || /auto|scroll/.test(getComputedStyle(words).overflowY);
            return { room: Math.round(low - Math.max(0, o.top)), asks: Math.round(document.querySelector('[data-question]').getBoundingClientRect().height), gone, kept, whole: r.top >= o.top && r.bottom <= low + 0.5 && free(last, r), says: `last line ${Math.round(r.top)} to ${Math.round(r.bottom)}, free down to ${Math.round(low)}` };
          });
          await begin(); await stands(); const met = await looks();
          console.log(`SEEN ${SCALE} ${at} ${name}: ${met.room} px for the command, a line is ${line}, the question ${met.asks}, out of reach: ${met.gone.join(' | ') || 'nothing'}`);
          check(met.room >= line * 1.5 && met.kept, `${at} ${name}: the command has room above it, a line and a half or more (${met.room} px, a line is ${line}, the question ${met.asks}), and its own words can all be read`);
          check(met.gone.length === 0 && await off(), `${at} ${name}: at the beginning every answer is before him ${met.gone.join(' | ')}, and "Allow" is off`);
          // He presses it too early: it says so, which takes room, and he can still read to the end.
          await allow.evaluate((b) => { const o = b.getBoundingClientRect(); document.elementFromPoint((o.left + o.right) / 2, (o.top + o.bottom) / 2)?.dispatchEvent(new MouseEvent('click', { bubbles: true, cancelable: true, detail: 1 })); }); await stands(); const early = await looks();
          check(await p.locator('[data-question-said="unread"]').count() === 1 || !await off(), `${at} ${name}: pressed too early it says why nothing happened, or has led him to the end`); check(early.gone.length === 0, `${at} ${name}: and every answer is still before him ${early.gone.join(' | ')}`);
          await p.reload(); await p.clock.runFor(3000); await p.locator('[data-question]').waitFor({ timeout: 10000 }); await stands(); await begin(); await stands();
          const tall = await p.evaluate(() => document.querySelector('[data-action-end]').getBoundingClientRect().top - document.querySelector('[data-request-start]').getBoundingClientRect().top);
          let places = 0, soon = ''; for (let part = 0.92; part > 0.02 && !soon; part -= 0.1) { await to(tall * part); await stands(); places += 1; const now = await looks(); if (!await off()) soon = `ON WITH ${Math.round(tall * part)} px TO COME`; else if (now.gone.length) soon = `OUT OF REACH: ${now.gone.join(' | ')}`; }
          check(!soon, `${at} ${name}: "Allow" is off and "Deny" in reach at ${places} places on the way to the end ${soon}`);
          let covered = 0, wrong = '', first = null; for (let n = Math.round(line * 1.5); n > -line * 2 && !first && !wrong; n -= 5) { await to(n); await stands(); const now = await looks(), isOn = !await off(); if (isOn && !now.whole) wrong = now.says; else if (isOn) first = now.says; else if (!now.whole) covered += 1; }
          check(covered > 0 && !wrong, `${at} ${name}: off at ${covered} places where a part of the last line was still out of sight ${wrong && `BUT ON WITH THE ${wrong}`}`);
          const end = await looks(); check(!!first && end.gone.length === 0, `${at} ${name}: read to its end "Allow" comes on, and the whole last line and every answer are in sight then (${first ?? `STILL OFF, ${end.says}`}) ${end.gone.join(' | ')}`);
          if (SCALE !== 100) { await stands(); await allow.click({ timeout: 5000 }).catch(() => {}); for (let i = 0; i < 20 && !sent.length; i += 1) { await p.clock.runFor(200); await wait(50); } check(sent.length === 1 && /"approve"/.test(sent[0]), `${at} ${name}: a press on "Allow" counts, once (${sent.join(' | ')})`); asks = true; await p.reload(); await p.clock.runFor(3000); await p.locator('[data-question]').waitFor({ timeout: 10000 }); await stands(); }
        }
        if (name === 'pass') {
          // A device without a passkey: the password, and that it was the wrong one.
          await ctx.request.post(`${base}/api/qa-novie-tab`, { data: { set: { password: 'made up and long enough' } } });
          const shows = async (what) => { for (let i = 0; i < 40 && !await p.locator(what).count(); i += 1) { await p.clock.runFor(300); await wait(100); } return p.locator(what).count(); };
          if (!await p.locator('[data-novie-password-form]').count()) await p.locator('[data-novie-password]').first().click({ timeout: 8000 });
          check(await shows('[data-novie-password-form]') === 1, `${at} pass: the page asks for the password`);
          await p.locator('[data-novie-word="open"]').fill('not this one, my friend'); await p.locator('[data-novie-password-open]').click(); check(await shows('[data-novie-password-why]') > 0, `${at} pass: and says that it was the wrong one`); await p.clock.runFor(600); await wait(200);
          const fits = await p.evaluate(() => ['[data-novie-word="open"]', '[data-novie-password-open]'].every((q) => { const e = document.querySelector(q); e.scrollIntoView({ block: 'center' }); const o = e.getBoundingClientRect(); return o.top >= 0 && o.bottom <= innerHeight && o.right <= innerWidth && e.contains(document.elementFromPoint((o.left + o.right) / 2, (o.top + o.bottom) / 2)); }));
          check(fits, `${at} pass: the box and its button can be reached`);
        }
        if (name === 'add') {
          await p.locator('[data-hub-search]').fill('made up'); await p.locator('[data-hub-search]').press('Enter'); await p.clock.runFor(1500);
          await p.locator('[data-result-button]').first().click({ timeout: 10000 }); await p.clock.runFor(1500); await p.locator('[data-other-sizes]').first().click({ timeout: 10000 }); await p.clock.runFor(800); await wait(300);
          check(await p.locator('[data-quant-row]').count() === SIZES.length, `${at} add: all sizes of the model are there`);
        }
        if (name === 'picker') { await p.locator('[data-control=model] button').first().click(); await p.clock.runFor(1500); await wait(600); }
        if (!phone && READ.includes(name)) await p.mouse.move(2, 2); // what shows only under the mouse is looked at on her own page
        const all = { side: 0, off: [], over: [], tight: [], small: [], burst: [], seen: 0 };
        for (const part of name === 'picker' ? [0] : [0, 0.5, 1]) {
          await p.evaluate((x) => { const e = [...document.querySelectorAll('*')].filter((o) => o.scrollHeight > o.clientHeight + 40 && /auto|scroll/.test(getComputedStyle(o).overflowY) && o.clientHeight > 150).sort((a, b) => b.clientHeight * b.clientWidth - a.clientHeight * a.clientWidth)[0]; if (e) e.scrollTop = x * (e.scrollHeight - e.clientHeight); }, part); if (name === 'add' && part === 0.5) await p.locator('[data-quant-row]').first().evaluate((e) => e.scrollIntoView({ block: 'center' })); await wait(150);
          const m = await p.evaluate(measure, SCALE / 100); all.side = Math.max(all.side, m.side); all.seen += m.seen; if (m.after > 60) all.off.push(`an open sheet ends in ${m.after} px of nothing`); for (const k of ['off', 'over', 'tight', 'small', 'burst']) all[k] = [...new Set([...all[k], ...m[k]])];
          if (SHOTS) { fs.mkdirSync(SHOTS, { recursive: true }); await p.screenshot({ path: path.join(SHOTS, `text-${SCALE}-${at}-${name}${part ? `-${part * 2}` : ''}.png`) }); }
        }
        // The compact setting keeps its lower bar at the normal size, also where the bar has two lines.
        if (phone && ['novie', 'diary'].includes(name)) {
          const [low, bar] = await p.evaluate(() => { const root = document.documentElement, top = document.querySelector('.top[data-mobile]'), had = [root.style.fontSize, root.dataset.density], probe = document.createElement('i'); root.style.fontSize = '16px'; root.dataset.density = 'compact'; probe.style.cssText = 'position:absolute;width:1px;height:var(--topbar-h)'; top.append(probe); const both = [probe, top].map((e) => Math.round(e.getBoundingClientRect().height * 10) / 10); probe.remove(); root.style.fontSize = had[0]; if (had[1] === undefined) delete root.dataset.density; else root.dataset.density = had[1]; return both; });
          if (SCALE !== 100 || process.env.COMPACT) check(low === 42 && bar === 42, `${at} ${name}: compact, the bar is 42 px high (${low}, ${bar})`);
        }
        if (SCALE === 100) { if (SHOTS && name !== 'waits') /* (where her stopped answer ended is never the same twice) */ fs.writeFileSync(path.join(SHOTS, `text-100-${at}-${name}.json`), JSON.stringify(await p.evaluate(() => [...document.body.querySelectorAll('*')].filter((e) => !e.closest('script, style, wbr')).map((e) => { const r = e.getBoundingClientRect(), s = getComputedStyle(e); return [`${e.tagName}.${String(e.className?.baseVal ?? e.className).slice(0, 40)}`, [r.left, r.top, r.width, r.height].map((v) => Math.round(v * 20) / 20).join(), s.fontSize, s.lineHeight].join(' | '); })))); return; }
        check(all.seen > 3 && all.small.length === 0, `${at} ${name}: every letter has grown (${all.seen} texts) ${all.small.join(' | ')}`);
        check(all.side <= 1 && all.off.length === 0, `${at} ${name}: nothing runs off (${all.side}) ${all.off.join(' | ')}`);
        check(all.over.length === 0, `${at} ${name}: nothing lies on something else ${all.over.join(' | ')}`);
        check(all.tight.length === 0, `${at} ${name}: heads, bar and badges hold what stands in them ${all.tight.join(' | ')}`);
        check(all.burst.length === 0, `${at} ${name}: chips, buttons, fields and small marks hold their letters ${all.burst.join(' | ')}`);
      } catch (e) { check(false, `${at} ${name}: ${e.message.split('\n').slice(0, 3).join(' ')}`); if (SHOTS) await p.screenshot({ path: path.join(SHOTS, `broken-${SCALE}-${at}-${name}.png`) }).catch(() => {}); } finally { await ctx.close(); }
    }));
  } finally { server.kill(); }
}
(async () => {
  const browser = await chromium.launch({ ...(process.env.QA_CHROME_PATH ? { executablePath: process.env.QA_CHROME_PATH } : {}), // Playwright says by the same switch that there is a mouse, and only one of them counts.
    args: SCALE === 100 ? [] : [`--blink-settings=primaryHoverType=2,availableHoverTypes=2,primaryPointerType=4,availablePointerTypes=4,defaultFontSize=${16 * SCALE / 100}`] });
  try { const only = (process.env.ONLY || '').split(',').filter(Boolean), of = (pages) => pages.filter(([n]) => !only.length || only.includes(n));
    await Promise.all(VIEWS.map((v) => view(browser, v, of(PAGES)))); await Promise.all(VIEWS.flatMap((v) => of(OVER).map((o) => view(browser, v, [o])))); await Promise.all(ALSO.flatMap((v) => of(OVER).filter(([n]) => n === 'long' || ASKED.includes(n)).map((o) => view(browser, v, [o])))); } finally { await browser.close(); }
  console.log(failed ? `${failed} failed` : 'all passed'); process.exit(failed ? 1 : 0);
})();
