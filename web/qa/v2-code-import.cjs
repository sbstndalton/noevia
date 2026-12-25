#!/usr/bin/env node
// The sheet that brings a chat project into Code, in a real browser over the stub server and a made-up server for the folders (qa/code-folders-stub.cjs). Phone 320 and 393 wide with
// touch, computer 1280; dark and light; English and German. Checks: whole on the screen, nothing sideways, 44 px for a finger, AA contrast of its words, the way through by keyboard,
// nothing of it without the server's yes, no page error; then a task in such a folder: started, asking, finished, at its own address, in the list and on the line over a page.
//   npm run build && QA_SHOTS=<dir> node qa/v2-code-import.cjs
'use strict';
const path = require('node:path');
const fs = require('node:fs');
const { spawn } = require('node:child_process');
const { foldersServer, folder } = require('./code-folders-stub.cjs');
const DIST = path.resolve(process.env.QA_DIST || path.join(__dirname, '..', 'dist'));
const PORT = Number(process.env.QA_PORT || 31971);
const SHOTS = process.env.QA_SHOTS || '';
const { chromium } = require(process.env.PLAYWRIGHT_MODULE || 'playwright');
const BASE = `http://127.0.0.1:${PORT}`;
let failed = 0;
const check = (ok, m) => { if (!ok) failed++; console.log(`${ok ? 'PASS' : 'FAIL'}: ${m}`); };

const NAMES = { garden: 'Garden plan', recipes: 'Recipe box', bikes: 'Bike log', trip: 'Summer trip with the long name nobody shortened' };
const CLOUD = { kind: 'cloud', assistants: ['Example Cloud'] };
const STATE = { repositories: [{ id: 'garden-app' }], capabilities: ['read_repository', 'edit_file'], defaultCapabilities: ['read_repository', 'edit_file'], harnesses: [{ id: 'pi', label: 'pi', version: '1' }], promptPreparation: [{ id: 'direct', label: 'x', available: true, reason: 'x' }], sandboxed: true, network: false, networkState: 'unconfigured', tasks: [] };
const world = () => foldersServer({
  projects: NAMES,
  folders: [folder({ id: 'f_2', can: { download: true }, name: 'Recipes', project: { id: 'recipes', name: 'Recipe box' }, files: 18, bytes: 64000, newer: 3, unaccepted: 1 }), folder({ id: 'f_3', name: 'Notes tool', kind: 'empty', project: null, files: 0, bytes: 0, running: true, staysHome: true }), { id: 'garden-app', name: 'garden-app', kind: 'server' }],
  preview: { garden: { leftOut: [{ reason: 'protected', count: 2, names: [] }, { reason: 'too_large', count: 6, names: ['photos/bed.raw', 'photos/pond.raw', 'photos/shed.raw', 'photos/gate.raw', 'photos/path.raw', 'photos/tree.raw'] }, { reason: 'tool', count: 2, names: [] }, { reason: 'unreadable', count: 1, names: ['plans/2024.pdf'] }], unsure: ['beds.md', 'soil and compost, a file with a rather long name.md', 'watering.md'].map((name, i) => ({ name, size: 1830 * (i + 1) })) }, bikes: { goesTo: CLOUD, files: 7, bytes: 21000, leftOut: [] }, trip: { allowed: false, code: 'local_only', leftOut: [], goesTo: CLOUD } },
  zip: { leftOut: [{ reason: 'link', count: 1, names: ['photos/latest'] }] },
  newer: { f_2: { added: 2, changed: 1, removed: 1 } },
});
async function mock(p, s) {
  await p.route(/\/api\/workspace$/, async (route) => { const r = await route.fetch(); const w = await r.json(); w.projects = Object.entries(NAMES).map(([id, name], i) => ({ ...w.projects[0], id, name, goal: '', chats: [], files: [], memories: [], updatedAt: Date.now() - i * 60000 })); await route.fulfill({ response: r, json: w }); });
  await p.route(/\/api\/code\/(tasks|active)(\/|$)/, (route) => { const q = route.request(); const r = s.taskRoutes(new URL(q.url()).pathname, q.method(), q.postDataJSON() ?? undefined); return route.fulfill({ json: r.body, status: r.status }); });
  await p.route(/\/api\/projects\/\w+\/code$/, (route) => route.fulfill({ json: STATE }));
  await p.route(/\/api\/code\/folders/, (route) => { const q = route.request(); const u = new URL(q.url()); const r = s.routes(u.pathname + u.search, q.method(), q.postDataJSON() ?? undefined); return route.fulfill({ json: r.body, status: r.status }); });
}
/** The contrast of each text in the sheet with the first solid surface behind it. */
const contrast = () => {
  const px = (c) => { const x = document.createElement('canvas').getContext('2d', { willReadFrequently: true }); x.fillStyle = c; x.fillRect(0, 0, 1, 1); return [...x.getImageData(0, 0, 1, 1).data]; };
  const lum = (c) => { const [r, g, b] = c.map((v) => { const s = v / 255; return s <= 0.03928 ? s / 12.92 : ((s + 0.055) / 1.055) ** 2.4; }); return 0.2126 * r + 0.7152 * g + 0.0722 * b; };
  const out = [];
  for (const e of document.querySelectorAll('[data-code-import] *')) {
    if (![...e.childNodes].some((n) => n.nodeType === 3 && n.textContent.trim()) || e.closest('button:disabled')) continue;
    let at = e; let back = [0, 0, 0, 0];
    while (at && back[3] < 255) { back = px(getComputedStyle(at).backgroundColor); at = at.parentElement; }
    const [a, b] = [lum(px(getComputedStyle(e).color).slice(0, 3)), lum(back.slice(0, 3))].sort((x, y) => y - x);
    const r = (a + 0.05) / (b + 0.05);
    if (r < 4.5) out.push(`${e.textContent.trim().slice(0, 24)} ${r.toFixed(2)}`);
  }
  return out;
};

(async () => {
  const server = spawn(process.execPath, [path.join(__dirname, 'v2-stub-server.cjs'), String(PORT)], { env: { ...process.env, QA_DIST: DIST, QA_CODE: '1' }, stdio: 'ignore' });
  const browser = await chromium.launch(process.env.QA_CHROME_PATH ? { executablePath: process.env.QA_CHROME_PATH } : {});
  try {
    for (let i = 0; i < 100; i++) { try { if ((await fetch(`${BASE}/api/ready`)).status < 500) break; } catch { /* not yet */ } await new Promise((r) => setTimeout(r, 100)); }
    if (SHOTS) fs.mkdirSync(SHOTS, { recursive: true });
    const VIEWS = [[393, 852, 'dark'], [393, 852, 'light'], [1280, 800, 'dark'], [1280, 800, 'light'], [320, 640, 'dark', 'de-DE'], [1280, 800, 'light', 'de-DE']];
    await Promise.all(VIEWS.map(async ([w, h, theme, lang = 'en-GB']) => {
      const phone = w < 768; const at = `${w}-${theme}${lang === 'en-GB' ? '' : '-de'}`;
      const ctx = await browser.newContext({ viewport: { width: w, height: h }, locale: lang, colorScheme: theme, deviceScaleFactor: phone ? 2 : 1, reducedMotion: 'reduce', ...(phone ? { isMobile: true, hasTouch: true } : {}) });
      await ctx.request.post(`${BASE}/api/auth/login/password`, { data: { username: 'qa-v2', password: 'qa-v2-password' } });
      await ctx.addInitScript((t) => { try { localStorage.setItem('noevia.v2.theme', JSON.stringify(t)); } catch { /* blank */ } }, theme);
      const p = await ctx.newPage(); const s = world(); await mock(p, s);
      p.on('pageerror', (e) => check(false, `${at}: page error ${e.message}`));
      const shot = async (n) => { if (SHOTS) await p.screenshot({ path: path.join(SHOTS, `${n}-${at}.png`) }); };
      const go = async (hash, wait) => { await p.goto('about:blank'); await p.goto(`${BASE}/ui-v2.html${hash}`); await p.locator(wait).first().waitFor({ state: 'visible', timeout: 15000 }); };
      const view = (name) => p.locator(`[data-code-import="${name}"]`).waitFor({ state: 'visible', timeout: 8000 });
      const look = async (n) => {
        await p.waitForTimeout(350); await shot(n);
        const m = await p.evaluate(() => { const e = document.querySelector('[data-choice-sheet]'); const r = (e.closest('[data-slot="popover-content"], [data-slot="drawer-content"]') ?? e).getBoundingClientRect(); /* a menu longer than the window scrolls in itself */ const small = [...e.querySelectorAll('button, input')].filter((b) => b.getBoundingClientRect().height < 43.5).map((b) => b.textContent.slice(0, 20)); return { in: r.left >= 0 && r.right <= window.innerWidth + 1 && r.bottom <= window.innerHeight + 1 && r.top >= 0, side: e.scrollWidth - e.clientWidth, page: document.documentElement.scrollWidth - document.documentElement.clientWidth, small }; });
        check(m.in && m.side <= 0 && m.page <= 0 && (!phone || m.small.length === 0), `${at} ${n}: whole, nothing sideways, big enough (${JSON.stringify(m)})`);
        // What he does here stands whole in view, whatever is above it.
        const foot = await p.evaluate(() => { const f = document.querySelector('[data-foot]'); if (!f) return null; const b = [...f.querySelectorAll('button')].map((x) => x.getBoundingClientRect()); const s = document.querySelector('.ci-scroll'); return { in: b.every((r) => r.top >= 0 && r.bottom <= window.innerHeight && r.left >= 0 && r.right <= window.innerWidth), scroll: s.clientHeight }; });
        if (foot) check(foot.in && foot.scroll >= 60, `${at} ${n}: the button is in view, and the words above it can be read (${JSON.stringify(foot)})`);
        const weak = await p.evaluate(contrast); check(weak.length === 0, `${at} ${n}: every word is readable (${weak.join(' | ') || 'all 4.5 and more'})`);
      };
      const step = async (n, f) => { try { await f(); await look(n); } catch (e) { await shot(`${n}-stopped`); check(false, `${at} ${n}: ${e.message.split('\n')[0]}`); } };
      const press = (sel) => p.locator(sel).first().click();
      const open = async () => { await go('#/code/new', '.code-where'); await press('.code-where'); await view('list'); };

      await step('1-list', open);
      await step('2-project', async () => { await press('[data-project="garden"]'); await p.locator('[data-comes-in]').waitFor(); });
      await step('2b-mine', async () => { await p.locator('[data-mine]').first().scrollIntoViewIfNeeded(); await p.locator('[data-mine] input').first().click(); await p.getByText('43', { exact: false }).first().waitFor(); await p.locator('[data-mine]').first().evaluate((e) => e.scrollIntoView({ block: 'center' })); });
      await step('3-cloud', async () => { await press('[data-back]'); await press('[data-project="bikes"]'); await p.locator('[data-goes="cloud"]').waitFor(); });
      await step('4-stays', async () => { await press('[data-back]'); await press('[data-project="trip"]'); await p.locator('[data-refused]').waitFor(); });
      await step('5-folder', async () => { await press('[data-back]'); await press('[data-more="f_2"]'); await view('folder'); });
      await step('6-newer', async () => { await press('[data-to="newer"]'); await p.locator('[data-newer]').waitFor(); });
      await step('7-rename', async () => { await press('[data-back]'); await press('[data-to="name"]'); await view('name'); });
      await step('8-out', async () => { await press('[data-back]'); await press('[data-to="out"]'); await p.locator('[data-lost]').waitFor(); });
      await step('9-empty', async () => { await press('[data-back]'); await press('[data-back]'); await press('[data-new-empty]'); await view('empty'); });
      await step('10-coming', async () => { s.job = 3; s.counted = true; await press('[data-back]'); await press('[data-project="garden"]'); await p.locator('[data-bring-in]').waitFor(); await press('[data-bring-in]'); await p.locator('[data-code-import="project"] [role="status"]').waitFor(); await p.waitForTimeout(1200); });
      try { await p.locator('[data-choice-sheet]').waitFor({ state: 'detached', timeout: 9000 }); await p.waitForTimeout(500); await shot('11-chosen'); check((await p.locator('.code-where').textContent()) === 'Garden plan', `${at}: brought in, and the next task works there`); } catch (e) { check(false, `${at} 11-chosen: ${e.message.split('\n')[0]}`); }
      try {
        await go('#/projects/bikes', '[data-work-in-code]'); await p.waitForTimeout(300); await shot('12-page'); const b = await p.locator('[data-work-in-code]').boundingBox(); check(!phone || b.height >= 43.5, `${at}: the way from a project's page is big enough (${b.height})`);
        await press('[data-work-in-code]'); await p.locator('[data-goes="cloud"]').waitFor(); await look('13-page-sheet');
      } catch (e) { await shot('12-page-stopped'); check(false, `${at} 12-page: ${e.message.split('\n')[0]}`); }
      try {
        // A task in the folder that was just brought in. The other folder's made-up task has ended, or this one would have to wait.
        s.folders.find((f) => f.id === 'f_3').running = false;
        await go('#/code/new', '.code-where'); await p.locator('[data-code-box] textarea').fill('Sort the beds by when they are sown'); await p.waitForTimeout(150); await shot('20-ready');
        await p.locator('[data-code-box] button[type="submit"]').click(); await p.locator('[data-task-id]').first().waitFor({ timeout: 8000 });
        const t1 = s.tasks[0]; check(p.url().endsWith(`#/code/task/${t1.id}`), `${at}: the task has an address of its own (${p.url().split('#')[1]})`);
        Object.assign(t1, { assistantOutput: { text: 'The beds are in **one file**. I sort them by month.', truncated: false }, updatedAt: Date.now() }); await p.getByText('I sort them by month.').waitFor({ timeout: 8000 }); await shot('21-working');
        Object.assign(t1, { status: 'waiting_approval', updatedAt: Date.now(), approval: { id: 'q1', action: 'edit_file', title: 'edit', kind: 'edit', command: '', paths: ['beds.md'], reason: '', arguments: {}, diff: { path: 'beds.md', oldText: '- Beans, May\n- Peas, March\n', newText: '- Peas, March\n- Beans, May\n' } } });
        await p.locator('[data-question]').waitFor({ timeout: 8000 }); await p.waitForTimeout(300); await shot('22-asks');
        const side = () => p.evaluate(() => document.documentElement.scrollWidth - document.documentElement.clientWidth); check((await side()) <= 0, `${at}: nothing sideways while it asks`);
        await p.reload(); await p.locator('[data-question]').waitFor({ timeout: 15000 }); check(true, `${at}: the same question after a reload`);
        await go(phone ? '#/code' : '#/projects/garden', phone ? `.code-row[data-task-id="${t1.id}"]` : 'h1'); await p.waitForTimeout(500); await shot('23-elsewhere');
        if (phone) { await p.locator(`.code-row[data-task-id="${t1.id}"]`).click(); await p.locator('[data-question]').waitFor(); await p.goBack(); await p.locator(`.code-row[data-task-id="${t1.id}"]`).waitFor(); check(true, `${at}: back from the task is the list`); await p.goForward(); } else await go(`#/code/task/${t1.id}`, '[data-question]');
        await p.locator('[data-question]').waitFor(); await p.waitForTimeout(900);
        const buttons = p.locator('[data-question] button'); await buttons.last().click(); await p.waitForTimeout(300); check(s.decisions.length === 1 && s.decisions[0].approvalId === 'q1', `${at}: his answer goes to this task (${JSON.stringify(s.decisions)})`);
        s.about = { files: 1, bytes: 214, leftOut: [{ reason: 'link', count: 1, names: ['photos/latest'] }], deleted: { count: 1, names: ['old-beds.md'] } };
        s.changes = { available: true, baseSha: 'a', headSha: 'b', truncated: false, files: [{ path: 'beds.md', patch: 'diff --git a/beds.md b/beds.md\n@@ -1,2 +1,2 @@\n-- Beans, May\n - Peas, March\n+- Beans, May', truncated: false }, { path: 'old-beds.md', patch: 'diff --git a/old-beds.md b/old-beds.md\ndeleted file mode 100644\nindex 1..0\n--- a/old-beds.md\n+++ /dev/null\n@@ -1 +0,0 @@\n-- Leeks, June', truncated: false }] };
        Object.assign(t1, { status: 'completed', result: { tools: 3 }, lies: { state: 'apart', canTake: true, code: null, head: 'b' }, updatedAt: Date.now() }); await p.locator('[data-work-lies]').waitFor({ timeout: 8000 }); await p.waitForTimeout(300); await shot('24-done'); check((await side()) <= 0, `${at}: nothing sideways when it is done`);
        /* On a small screen the page opens at its end: the button sleeps until the beginning of the lines was in view too, and the way there is named. */
        await p.waitForTimeout(700); if (await p.locator('[data-question-more]').count()) { await shot('24a-sleeps'); check(await p.locator('[data-result-take]').isDisabled(), `${at}: asleep before the beginning was in view`); await press('[data-question-more]'); await p.waitForTimeout(700); const top = await p.locator('[data-request-start]').first().boundingBox(); check(top && top.y >= 0 && top.y < h, `${at}: the way leads to the beginning of the lines (${top?.y})`); }
        for (let i = 0; i < 2 && await p.locator('[data-question-more]').count(); i++) { await press('[data-question-more]'); await p.waitForTimeout(700); }
        await p.locator('[data-result-take]').scrollIntoViewIfNeeded(); await p.waitForTimeout(700); await p.locator('[data-result-take]').click(); await p.waitForTimeout(400); await shot('24b-taken'); check(s.taken.length === 1 && s.taken[0].head === 'b', `${at}: the version he saw is taken into the folder (${JSON.stringify(s.taken)})`);
        // One that was stopped half way, with a picture among its files: the button wakes only once the picture's place was in view.
        const png = 'diff --git a/plan.png b/plan.png\nBinary files a/plan.png and b/plan.png differ';
        s.pieces = [{ path: 'plan.png', patch: png, binary: { before: 48200, after: 51900 } }]; s.step = 1000; s.about = { files: 2, bytes: 52114, deleted: { count: 1, names: ['old-beds.md'] } };
        s.changes = { ...s.changes, files: [{ path: 'plan.png', patch: png, truncated: false }, ...s.changes.files] };
        s.tasks.push({ ...t1, id: 'half', status: 'cancelled', result: null, lies: { state: 'apart', canTake: true, code: null, head: 'b' } });
        await go('#/code/task/half', '[data-result-unfinished]'); await p.locator('[data-must-see]').waitFor(); await p.waitForTimeout(900); await shot('26-half'); check((await side()) <= 0, `${at}: nothing sideways with a file without lines`);
        for (let i = 0; i < 3 && await p.locator('[data-question-more]').count(); i++) { await press('[data-question-more]'); await p.waitForTimeout(600); }
        if (await p.locator('[data-result-files-unseen]').count()) await press('[data-result-files-unseen]'); else await p.locator('[data-must-see]').scrollIntoViewIfNeeded();
        await p.waitForTimeout(700); check(await p.locator('[data-result-take]').isEnabled(), `${at}: awake once the end and the picture's place were in view`); await shot('27-no-lines');
        await go(`#/code/task/${t1.id}`, '[data-code-box] textarea');
        /* The words first: with an empty box the page asks at once. */ await p.locator('[data-code-box] textarea').fill('And now the paths'); s.assistant = { id: 'a'.repeat(64), name: 'Example Cloud' }; await p.locator('[data-code-box] button[type="submit"]').click();
        await p.locator('[data-question]').waitFor(); await p.waitForTimeout(900); await shot('25-other-assistant'); check((await side()) <= 0, `${at}: nothing sideways while it asks about the assistant`);
        await p.locator('[data-answer="approve"]').click(); await p.waitForURL((u) => u.hash.startsWith('#/code/task/') && !u.hash.endsWith(t1.id), { timeout: 8000 }); check(s.agreed === s.assistant.id && s.starts.at(-1).prompt === 'And now the paths', `${at}: after his yes the start goes on with his words`);
      } catch (e) { await shot('20-stopped'); check(false, `${at} task: ${e.message.split('\n')[0]}`); }
      if (!phone) {
        try {
          await go('#/code/new', '.code-where'); await p.locator('.code-where').focus(); await p.keyboard.press('Enter'); await view('list');
          for (let i = 0; i < 12 && !(await p.evaluate(() => document.activeElement?.matches('[data-project="bikes"]'))); i++) await p.keyboard.press('Tab');
          const ring = await p.evaluate(() => getComputedStyle(document.activeElement).outlineStyle); check(ring === 'solid', `${at}: the focus is seen (${ring})`);
          await p.keyboard.press('Enter'); await p.locator('[data-foot]').waitFor(); await p.waitForTimeout(100);
          check(await p.evaluate(() => !!document.activeElement?.closest('[data-code-import]')), `${at}: the focus stays in the sheet from view to view`);
          await p.keyboard.press('Tab'); await p.keyboard.press('Enter'); await view('list'); await p.keyboard.press('Escape'); await p.locator('[data-choice-sheet]').waitFor({ state: 'detached' }); await p.waitForTimeout(150); /* the focus comes back a moment later */
          check(await p.evaluate(() => document.activeElement?.matches('.code-where')), `${at}: Escape closes it and gives the focus back`);
        } catch (e) { check(false, `${at} keyboard: ${e.message.split('\n')[0]}`); }
      }
      try {
        s.off = true; await go('#/code/new', '.code-where'); await press('.code-where'); await p.locator('[data-choice-sheet]').waitFor(); await p.waitForTimeout(300); await shot('14-off');
        check((await p.locator('[data-code-import]').count()) === 0 && (await p.locator('[data-folder]').count()) === 1, `${at}: without the server's yes the sheet is as before`);
        await go('#/projects/bikes', 'h1'); await p.waitForTimeout(500); check((await p.locator('[data-work-in-code]').count()) === 0, `${at}: and a project's page has no button`);
      } catch (e) { check(false, `${at} off: ${e.message.split('\n')[0]}`); }
      await ctx.close();
    }));
  } finally { await browser.close(); server.kill(); }
  console.log(failed ? `${failed} failed` : 'all passed'); process.exit(failed ? 1 : 0);
})();
