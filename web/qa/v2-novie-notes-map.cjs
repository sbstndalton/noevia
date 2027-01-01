#!/usr/bin/env node
// Browser check and screenshots for "Her notes" map (`#/agents/notes`, Map view) behind Novie's unlock.
// Uses takePort() from qa/ports.cjs. Made-up notes only.
// Covers: 393x844 phone, 320x640 German, 1280x720 desktop; dark, light, true black; 14, 150, 2,000 notes;
// ALL 10 theme presets contact sheet; 4x slower CPU perf (150/400 < 1s, drag < 8ms/frame, 2k nb < 300ms);
// idle rAF check (0 frames at rest); memory-only check (only 'map'|'list' word stored).
'use strict';
const fs = require('node:fs');
const path = require('node:path');
const { spawn } = require('node:child_process');
const { takePort } = require('./ports.cjs');

const DIST = path.resolve(process.env.QA_DIST || path.join(__dirname, '..', 'dist'));
const OUT = path.resolve(process.env.QA_SHOTS || path.join(__dirname, '..', '..', 'reports', 'ui-novie-notes-map'));
const { chromium } = require(process.env.PLAYWRIGHT_MODULE || 'playwright-core');

const PRESETS = ['burgundy', 'cobalt', 'espresso', 'graphite', 'matcha', 'pine', 'rose', 'slate', 'terracotta', 'violet'];

let failed = 0, passed = 0;
const check = (ok, what, seen) => {
  if (ok) passed += 1;
  else failed += 1;
  console.log(`${ok ? 'PASS' : 'FAIL'} ${what}${ok || seen === undefined ? '' : ` ${JSON.stringify(seen)}`}`);
};

async function stub() {
  const port = takePort();
  const child = spawn(process.execPath, [path.join(__dirname, 'v2-stub-server.cjs'), String(port)], {
    env: { ...process.env, QA_DIST: DIST, AGENTS_BACKEND: '1', QA_AGENT_STATES: '1', QA_WORKSPACES: 'novies-place', QA_NOVIE_TAB: '1' },
    stdio: 'ignore',
  });
  const base = `http://localhost:${port}`;
  for (let i = 0; i < 100; i += 1) {
    try { if ((await fetch(`${base}/api/ready`)).status < 500) return { child, base }; } catch { /* wait */ }
    await new Promise((r) => setTimeout(r, 100));
  }
  child.kill();
  throw new Error('stub server did not start');
}

const door = async (base, set) => (await fetch(`${base}/api/qa-novie-tab`, {
  method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify(set ? { set } : {}),
})).json();

async function signIn(page) {
  await page.locator('.slim-menu, textarea, input[autocomplete^="username"], [data-novie-tab], button[type="button"]:not([disabled])').first().waitFor({ timeout: 30000 });
  if (await page.locator('.slim-menu, textarea, [data-novie-tab]').count()) return;
  if (!(await page.locator('input[autocomplete="current-password"]').count())) {
    const use = page.locator('main button[type="button"], [data-sign-in] button[type="button"], button:has-text("Use a password instead"), button:has-text("Passwort")');
    for (let i = 0; i < await use.count(); i += 1) {
      const text = (await use.nth(i).textContent() || '').toLowerCase();
      if (/password|passwort|mot de passe|contraseña|wachtwoord|passord|lösenord|senha/.test(text)) {
        await use.nth(i).click();
        break;
      }
    }
  }
  await page.locator('input[autocomplete^="username"]').waitFor({ timeout: 10000 });
  await page.locator('input[autocomplete^="username"]').fill('qa-v2');
  await page.locator('input[autocomplete="current-password"]').fill('qa-v2-password');
  await page.locator('button[type=submit]').click();
  await page.waitForTimeout(800);
  const later = page.getByRole('button', { name: /Set up later|Später/i });
  if (await later.count()) await later.click();
}

async function passkey(ctx, page, base) {
  const { key } = await door(base);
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

async function unlock(ctx, page, base) {
  await passkey(ctx, page, base);
  await page.goto(`${base}/#/agents`);
  await signIn(page);
  if (!page.url().endsWith('#/agents')) await page.goto(`${base}/#/agents`);
  await page.locator('[data-novie-tab="locked"]').waitFor({ timeout: 20000 });
  await page.locator('[data-novie-unlock]').click();
  await page.locator('[data-novie-tab="open"]').waitFor({ timeout: 20000 });
}

function make150WithLinks(extraLinks = 0) {
  const clusters = [
    { hub: 'Balcony garden', hubKind: 'project', names: ['Lemon tree', 'Terracotta pots', 'Watering routine', 'Spring compost', 'Seed calendar', 'Basil cuttings', 'Rosemary hedge', 'Tomato trellis', 'Rain barrel', 'Potting bench', 'Clay saucers', 'Morning shade', 'Winter fleece', 'Soil moisture', 'Pruning shears', 'Mint planter', 'Strawberry box', 'Feed schedule', 'Window sill', 'Old pot plan', 'Drip valve'] },
    { hub: 'Sourdough pantry', hubKind: 'concept', names: ['Rye starter', 'Cold proofing', 'Dutch oven', 'Crumb notes', 'Hydration ratio', 'Whole wheat loaf', 'Olive oil cake', 'Herb focaccia', 'Cast iron pan', 'Spice tin', 'Pickled fennel', 'Apple chutney', 'Tea cupboard', 'Matcha whisk', 'Roasting tray', 'Tomato sauce', 'Soup stock', 'Lemon curd', 'Oat granola', 'Pancake batter'] },
    { hub: 'Reading shelf', hubKind: 'source', names: ['Botanical atlas', 'Field notebooks', 'Short essays', 'Map making', 'Color theory', 'Quiet cities', 'Woodcraft guide', 'Bird songs', 'Ocean tides', 'Stargazing log', 'Old letters', 'Paper bindings', 'Poetry chapbook', 'Travel journals', 'Typography notes', 'Ink samples', 'Book club list', 'Winter novel', 'Library card', 'Margin marks'] },
    { hub: 'Home workshop', hubKind: 'system', names: ['Hand plane', 'Chisel roll', 'Oak shelf', 'Beeswax finish', 'Tool pegboard', 'Glue clamps', 'Dovetail jig', 'Sandpaper grit', 'Workbench vice', 'Brass hinges', 'Cedar crate', 'Corner bracket', 'Measuring tape', 'Sharpening stone', 'Dust brush', 'Small lamp', 'Picture frame', 'Stool legs', 'Oil rag tin'] },
    { hub: 'Cycling loops', hubKind: 'project', names: ['River towpath', 'Hill climb', 'Harbour loop', 'Pine ridge', 'Old canal', 'Puncture kit', 'Tyre pressure', 'Chain wax', 'Rain jacket', 'Evening lights', 'Cafe stop', 'Bridge crossing', 'Wind direction', 'Spare tube', 'Bell mount', 'Ferry timetable', 'Autumn route', 'Pannier rack', 'Old route map'] },
    { hub: 'Guitar practice', hubKind: 'preference', names: ['Fingerpicking', 'Capo chart', 'Open tuning', 'Folk chords', 'Warm strings', 'Metronome set', 'Slow tempo', 'Bridge riff', 'Morning scale', 'Songbook tab', 'Picks tray', 'Humming melody', 'Chord changes', 'Acoustic stand', 'Hygrometer', 'Evening tune', 'Old tab sheet', 'Duet notes', 'Chorus idea'] },
    { hub: 'Weekend trips', hubKind: 'idea', names: ['Coast train', 'Cedar cabin', 'Lake jetty', 'Bakery town', 'Lighthouse walk', 'Packing list', 'Thermos flask', 'Wool blanket', 'Ferry deck', 'Trail map', 'Early bus', 'Rainy plan', 'Cliff path', 'Harbour bench', 'Bookshop stop', 'Stone wall', 'Meadow picnic', 'Sunset point', 'Camera roll'] },
  ];
  const kinds = ['project', 'person', 'decision', 'preference', 'system', 'concept', 'source', 'question', 'idea', 'thing', 'lesson'];
  const notes = [];
  let seq = 0;
  const hubIds = [];
  for (let h = 0; h < clusters.length; h += 1) {
    const cl = clusters[h];
    const hubId = `n_${String(seq++).padStart(3, '0')}`;
    hubIds.push(hubId);
    const members = cl.names.map((title) => ({ id: `n_${String(seq++).padStart(3, '0')}`, title }));
    notes.push({
      id: hubId, title: cl.hub, kind: cl.hubKind, line: `Summary for ${cl.hub}.`,
      changed: '2026-12-20T17:03:00Z', links: members.slice(0, 7).map((m) => m.id), replaced_by: null,
    });
    members.forEach((m, mi) => {
      const links = [];
      if (mi < 10 || mi % 2 === 0) links.push(hubId);
      if (mi > 0 && mi % 3 === 0) links.push(members[mi - 1].id);
      notes.push({
        id: m.id, title: m.title, kind: kinds[(h * 3 + mi * 5) % kinds.length],
        line: `Notes on ${m.title}.`, changed: '2026-12-20T17:03:00Z', links,
        replaced_by: m.title.startsWith('Old ') ? hubId : null,
      });
    });
  }
  for (let i = 0; i < hubIds.length; i += 1) notes.find((n) => n.id === hubIds[i]).links.push(hubIds[(i + 1) % hubIds.length]);
  notes.push({ id: `n_${String(seq++).padStart(3, '0')}`, title: 'Novie', kind: 'person', line: null, changed: '2026-12-20T17:03:00Z', links: [hubIds[0]], replaced_by: null });
  const extras = ['Maya', 'Sam', 'Jon', 'Quiet bench', 'Spare key', 'Rain gauge', 'Warm scarf', 'Oak table'];
  let ei = 0;
  while (notes.length < 150) {
    notes.push({ id: `n_${String(seq++).padStart(3, '0')}`, title: extras[ei % extras.length], kind: ei < 3 ? 'person' : 'none', line: null, changed: '2026-12-20T17:03:00Z', links: [], replaced_by: null });
    ei += 1;
  }
  const out = notes.slice(0, 150);
  let added = 0;
  for (let i = 0; i < out.length && added < extraLinks; i += 1) {
    const j = (i * 7 + 13) % out.length;
    if (i !== j && !out[i].links.includes(out[j].id)) { out[i].links.push(out[j].id); added += 1; }
  }
  return out;
}

async function measureIdleRaf(page, ms = 5000) {
  return page.evaluate(async (waitMs) => {
    const orig = window.requestAnimationFrame;
    let count = 0;
    window.requestAnimationFrame = (cb) => { count += 1; return orig.call(window, cb); };
    await new Promise((r) => setTimeout(r, waitMs));
    window.requestAnimationFrame = orig;
    return count;
  }, ms);
}

function makeNoteTexts(notes) {
  const byId = new Map(notes.map((n) => [n.id, n]));
  const texts = {};
  for (const n of notes) {
    const linked = (n.links || []).slice(0, 4).map((id) => byId.get(id)?.title).filter(Boolean);
    const linkLine = linked.length ? `\n\nRelated: ${linked.map((t) => `[[${t}]]`).join(', ')}.` : '';
    texts[n.id] = {
      title: n.title,
      text: `${n.line || `Notes on ${n.title}.`}\n\nKept locally as part of this made-up QA set.${linkLine}`,
      cut: false,
    };
  }
  return texts;
}

function make14() {
  return [
    ['n01', 'Balcony garden', 'project', ['n02', 'n03', 'n04', 'n05', 'n06', 'n11']],
    ['n02', 'Lemon tree', 'thing', ['n01', 'n03', 'n07', 'n08']],
    ['n03', 'Terracotta pots', 'preference', ['n01', 'n02', 'n04']],
    ['n04', 'Watering routine', 'system', ['n01', 'n03', 'n05', 'n12']],
    ['n05', 'Spring compost', 'decision', ['n01', 'n04', 'n06']],
    ['n06', 'Seed calendar', 'source', ['n01', 'n05', 'n09']],
    ['n07', 'Novie', 'person', ['n02', 'n10']],
    ['n08', 'Winter light', 'question', ['n02', 'n09']],
    ['n09', 'Shelf lamp', 'idea', ['n06', 'n08']],
    ['n10', 'Herb tea', 'concept', ['n07', 'n12']],
    ['n11', 'Old pot plan', 'decision', ['n01'], 'n03'],
    ['n12', 'Soil check', 'lesson', ['n04', 'n10']],
    ['n13', 'Saturday market', 'thing', []],
    ['n14', 'Drip irrigation', 'idea', []],
  ].map(([id, title, kind, links, replaced_by = null]) => ({
    id, title, kind, line: `Summary for ${title}.`, changed: '2026-12-20T17:03:00Z', links, replaced_by,
  }));
}

async function buildContactSheet(browser, title, items, outPath, cols = 2, imgHeight = 360) {
  const ctx = await browser.newContext({ viewport: { width: cols === 5 ? 1680 : 1400, height: 1080 }, deviceScaleFactor: 1 });
  const sp = await ctx.newPage();
  const cards = items.map(({ label, file }) => {
    const b64 = fs.readFileSync(file).toString('base64');
    return `<div class="card"><img src="data:image/png;base64,${b64}" style="height:${imgHeight}px"/><div>${label}</div></div>`;
  }).join('');
  await sp.setContent(`<!doctype html><html><head><meta charset="utf-8"><style>
    body{margin:0;padding:20px;background:#111113;color:#f3f3f4;font-family:system-ui,sans-serif}
    h1{margin:0 0 14px;font-size:18px}
    .grid{display:grid;grid-template-columns:repeat(${cols},1fr);gap:12px}
    .card{background:#1b1b1f;border:1px solid #2e2e34;border-radius:8px;overflow:hidden}
    .card img{display:block;width:100%;object-fit:contain;background:#0a0a0c}
    .card div{padding:6px 10px;font-size:12px;color:#e4e4e7}
  </style></head><body><h1>${title}</h1><div class="grid">${cards}</div></body></html>`);
  await sp.waitForTimeout(150);
  await sp.screenshot({ path: outPath, fullPage: true });
  await ctx.close();
}

async function runMain(browser) {
  const { child, base } = await stub();
  const ctx = await browser.newContext({ viewport: { width: 1280, height: 720 }, colorScheme: 'dark', reducedMotion: 'no-preference', locale: 'en-GB' });
  try {
    await ctx.addInitScript(() => {
      Document.prototype.hasFocus = () => false;
      localStorage.setItem('noevia.v2.theme', '"dark"');
      localStorage.setItem('noevia.v2.appearance', JSON.stringify({ trueBlack: false }));
    });
    const page = await ctx.newPage();
    const notes150 = make150WithLinks(0);
    await door(base, { notes: notes150, noteTexts: makeNoteTexts(notes150) });
    await unlock(ctx, page, base);
    await page.goto(`${base}/#/agents/notes`);
    await page.locator('[data-notes-view-btn="map"]').waitFor({ timeout: 20000 });
    // Default view is list (screen-reader friendly).
    check((await page.locator('[data-notes-view="list"]').count()) === 1, 'default view is list');

    // Switch to map and verify canvas renders + only word 'map' is stored.
    await page.locator('[data-notes-view-btn="map"]').click();
    await page.locator('[data-map-canvas]').waitFor({ timeout: 20000 });
    await page.waitForTimeout(600);
    const stored = await page.evaluate(() => localStorage.getItem('noevia.v2.notesView'));
    check(stored === 'map', 'storage remembers only word "map"', stored);
    const allStored = await page.evaluate(() => JSON.stringify([Object.entries(localStorage), Object.entries(sessionStorage)]));
    const leaked = /Balcony garden|Sourdough pantry|Reading shelf|Home workshop|Cycling loops|Guitar practice|Weekend trips|n_000|n_001/.exec(allStored);
    check(!leaked, 'no note titles/ids in browser storage', leaked?.[0]);

    // Idle rAF check: zero running requestAnimationFrame at rest for 5 full seconds!
    const idleRafs = await measureIdleRaf(page, 5000);
    check(idleRafs === 0, 'zero requestAnimationFrame calls at rest (5 s)', { idleRafs });

    // Legend kind filter button works (toggle on/off).
    await page.locator('[data-map-kind="project"]').click();
    await page.waitForTimeout(100);
    check((await page.locator('[data-map-kind="project"]').getAttribute('aria-pressed')) === 'true', 'legend toggles kind filter on');
    await page.locator('[data-map-kind="project"]').click();

    // Keyboard arrow focuses a note and announces its title, kind and link count.
    await page.locator('[data-map-stage]').focus();
    await page.keyboard.press('ArrowRight');
    await page.waitForTimeout(200);
    const ann = (await page.locator('[data-map-announce]').textContent() || '').trim();
    check(ann.length > 0 && /link/i.test(ann), 'keyboard arrow announces note and link count', ann);

    // Search updates match count on map.
    await page.locator('[data-notes-search]').fill('Balcony');
    await page.waitForTimeout(150);
    const matchText = (await page.locator('[data-map-matches]').textContent() || '').trim();
    check(/\d+ of 150/.test(matchText), 'map search reports matches of total', matchText);
    await page.locator('[data-notes-search]').fill('');
    await page.locator('[data-map-whole]').click();
    await page.waitForTimeout(350);

    // Base desktop dark (burgundy), true black (OLED #000), and light (cream paper) shots.
    await page.evaluate(() => {
      const r = document.documentElement;
      r.setAttribute('data-theme', 'dark');
      r.removeAttribute('data-oled');
    });
    await page.waitForTimeout(150);
    await page.screenshot({ path: path.join(OUT, 'qa-150-1280-dark.png') });
    await page.evaluate(() => { document.documentElement.setAttribute('data-theme', 'dark'); document.documentElement.setAttribute('data-oled', 'on'); });
    await page.waitForTimeout(150);
    await page.screenshot({ path: path.join(OUT, 'qa-150-1280-trueblack.png') });
    await page.evaluate(() => { document.documentElement.setAttribute('data-theme', 'light'); document.documentElement.removeAttribute('data-oled'); });
    await page.waitForTimeout(150);
    await page.screenshot({ path: path.join(OUT, 'qa-150-1280-light.png') });

    // Open a note via keyboard Enter -> split pane opens -> layout revision MUST NOT change (no re-layout, no jump!).
    await page.evaluate(() => {
      const r = document.documentElement;
      r.setAttribute('data-theme', 'dark');
      r.removeAttribute('data-oled');
    });
    const revBeforeOpen = await page.locator('[data-map-canvas]').getAttribute('data-map-layout-rev');
    await page.locator('[data-map-stage]').focus();
    await page.keyboard.press('Enter');
    await page.locator('aside.nn-detail-pane').waitFor({ timeout: 10000 });
    await page.waitForTimeout(300);
    const revAfterOpen = await page.locator('[data-map-canvas]').getAttribute('data-map-layout-rev');
    check(revBeforeOpen === revAfterOpen, 'opening desktop split pane keeps exact layout (no re-layout)', { revBeforeOpen, revAfterOpen });
    const firstTitle = (await page.locator('aside.nn-detail-pane h2, aside.nn-detail-pane h3').first().textContent() || '').trim();
    check(firstTitle.length > 0, 'desktop Enter opens note split pane', firstTitle);
    await page.screenshot({ path: path.join(OUT, 'qa-150-1280-open-dark.png') });
    const linkChip = page.locator('aside.nn-detail-pane a[href*="#/agents/notes/"], aside.nn-detail-pane button[data-note-link]').first();
    if (await linkChip.count()) {
      const prevUrl = page.url();
      await linkChip.click();
      await page.waitForTimeout(350);
      check(page.url() !== prevUrl, 'desktop link chip navigates to linked note', { prevUrl, now: page.url() });
    }
    const backBtn = page.locator('aside.nn-detail-pane a[href="#/agents/notes"], aside.nn-detail-pane button:has-text("Back")').first();
    if (await backBtn.count()) {
      await backBtn.click();
      await page.waitForTimeout(250);
    } else {
      await page.goto(`${base}/#/agents/notes`);
      await page.waitForTimeout(250);
    }
    check((await page.locator('aside.nn-detail-pane').count()) === 0, 'desktop Back closes split pane');

    // Mouse click on canvas must NOT show keyboard focus ring.
    const box = await page.locator('[data-map-canvas]').boundingBox();
    if (box) await page.mouse.click(box.x + 16, box.y + 16);
    const focusVisibleAfterClick = await page.evaluate(() => Boolean(document.querySelector('[data-map-stage]')?.matches(':focus-visible')));
    check(!focusVisibleAfterClick, 'no :focus-visible frame after mouse click on map', { focusVisibleAfterClick });

    // Close map (switch to List) and come back -> STILL zero rAF at rest for 5 full seconds!
    await page.locator('[data-notes-view-btn="list"]').click();
    await page.locator('[data-notes-view="list"]').waitFor({ timeout: 10000 });
    await page.waitForTimeout(300);
    await page.locator('[data-notes-view-btn="map"]').click();
    await page.locator('[data-map-canvas]').waitFor({ timeout: 10000 });
    await page.waitForTimeout(600);
    const reopenIdleRafs = await measureIdleRaf(page, 5000);
    check(reopenIdleRafs === 0, 'zero requestAnimationFrame calls at rest after close+reopen (5 s)', { reopenIdleRafs });

    // All 10 theme presets contact sheet!
    const presetImgs = [];
    for (const preset of PRESETS) {
      await page.evaluate((p) => {
        const r = document.documentElement;
        r.setAttribute('data-theme', 'dark');
        r.removeAttribute('data-oled');
        r.setAttribute('data-preset', p);
      }, preset);
      await page.waitForTimeout(100);
      const buf = await page.locator('[data-map-stage]').screenshot();
      presetImgs.push({ preset, b64: buf.toString('base64') });
    }
    const sheetCtx = await browser.newContext({ viewport: { width: 1680, height: 1080 }, deviceScaleFactor: 1 });
    const sp = await sheetCtx.newPage();
    await sp.setContent(`<!doctype html><html><head><meta charset="utf-8"><style>
      body{margin:0;padding:20px;background:#111113;color:#f3f3f4;font-family:system-ui,sans-serif}
      h1{margin:0 0 14px;font-size:18px}
      .grid{display:grid;grid-template-columns:repeat(5,1fr);gap:12px}
      .card{background:#1b1b1f;border:1px solid #2e2e34;border-radius:8px;overflow:hidden}
      .card img{display:block;width:100%;height:190px;object-fit:cover}
      .card div{padding:6px 10px;font-size:12px;text-transform:capitalize;color:#e4e4e7}
    </style></head><body><h1>Her notes map — All 10 theme presets</h1><div class="grid">
      ${presetImgs.map((p) => `<div class="card"><img src="data:image/png;base64,${p.b64}"/><div>${p.preset}</div></div>`).join('')}
    </div></body></html>`);
    await sp.waitForTimeout(150);
    await sp.screenshot({ path: path.join(OUT, 'all-10-themes.png'), fullPage: true });
    await sheetCtx.close();

    // 14-note desktop dark screenshot.
    const notes14 = make14();
    await door(base, { notes: notes14, noteTexts: makeNoteTexts(notes14) });
    await page.goto(`${base}/#/agents`);
    await page.waitForTimeout(100);
    await page.goto(`${base}/#/agents/notes`);
    await page.locator('[data-map-canvas]').waitFor({ timeout: 20000 });
    await page.waitForTimeout(600);
    await page.evaluate(() => {
      const r = document.documentElement;
      r.setAttribute('data-theme', 'dark');
      r.removeAttribute('data-oled');
      r.setAttribute('data-preset', 'burgundy');
    });
    await page.waitForTimeout(150);
    await page.screenshot({ path: path.join(OUT, 'qa-14-1280-dark.png') });

    // 150-note / ~400-link desktop dark screenshot.
    const notes400d = make150WithLinks(210);
    await door(base, { notes: notes400d, noteTexts: makeNoteTexts(notes400d) });
    await page.goto(`${base}/#/agents`);
    await page.waitForTimeout(100);
    await page.goto(`${base}/#/agents/notes`);
    await page.locator('[data-map-canvas]').waitFor({ timeout: 20000 });
    await page.waitForTimeout(600);
    await page.evaluate(() => {
      const r = document.documentElement;
      r.setAttribute('data-theme', 'dark');
      r.removeAttribute('data-oled');
      r.setAttribute('data-preset', 'burgundy');
    });
    await page.waitForTimeout(150);
    await page.screenshot({ path: path.join(OUT, 'qa-400links-1280-dark.png') });
  } finally {
    await ctx.close();
    child.kill();
  }
}

async function runPerfAndPhone(browser) {
  const { child, base } = await stub();
  const ctx = await browser.newContext({ viewport: { width: 393, height: 844 }, isMobile: true, hasTouch: true, colorScheme: 'dark', locale: 'en-GB' });
  try {
    await ctx.addInitScript(() => {
      Document.prototype.hasFocus = () => false;
      localStorage.setItem('noevia.v2.notesView', 'map');
      localStorage.setItem('noevia.v2.theme', '"dark"');
      localStorage.setItem('noevia.v2.appearance', JSON.stringify({ trueBlack: false }));
    });
    const page = await ctx.newPage();
    // 150 notes with ~400 links under 4x slower CPU.
    const notes400 = make150WithLinks(210);
    await door(base, { notes: notes400, noteTexts: makeNoteTexts(notes400) });
    await unlock(ctx, page, base);
    const cdp = await ctx.newCDPSession(page);
    await cdp.send('Emulation.setCPUThrottlingRate', { rate: 4 });
    const t0 = Date.now();
    await page.goto(`${base}/#/agents/notes`);
    await page.locator('[data-map-canvas]').waitFor({ timeout: 20000 });
    await page.waitForTimeout(50);
    const layoutMs = Date.now() - t0;
    console.log(`PERF: 150 notes / ~400 links load+layout = ${layoutMs} ms (4x CPU throttle)`);
    check(layoutMs < 1000, `perf: 150 notes / 400 links < 1000 ms (${layoutMs} ms)`);
    await page.waitForTimeout(500);

    // Phone room check: map gets >= 65% of height between title bar and tab bar at 393x844!
    const room393 = await page.evaluate(() => {
      const top = document.querySelector('header.top')?.getBoundingClientRect().bottom ?? 0;
      const tab = document.querySelector('nav[aria-label], .mobile-nav, .tab-bar, [data-mobile-nav]')?.getBoundingClientRect().top ?? window.innerHeight;
      const map = document.querySelector('[data-map-stage]')?.getBoundingClientRect().height ?? 0;
      const avail = Math.max(1, tab - top);
      return { map: Math.round(map), avail: Math.round(avail), pct: Math.round((map / avail) * 100) };
    });
    check(room393.pct >= 65, `393x844: map gets >= 65% of height (${room393.pct}%)`, room393);

    // Capture clean 150-note true black phone shot BEFORE dragging!
    const notes150p = make150WithLinks(0);
    await page.evaluate(() => { document.documentElement.setAttribute('data-theme', 'dark'); document.documentElement.setAttribute('data-oled', 'on'); });
    await page.waitForTimeout(150);
    await door(base, { notes: notes150p, noteTexts: makeNoteTexts(notes150p) });
    await page.goto(`${base}/#/agents`);
    await page.waitForTimeout(100);
    await page.goto(`${base}/#/agents/notes`);
    await page.locator('[data-map-canvas]').waitFor({ timeout: 20000 });
    await page.waitForTimeout(450);
    await page.evaluate(() => { document.documentElement.setAttribute('data-theme', 'dark'); document.documentElement.setAttribute('data-oled', 'on'); });
    await page.waitForTimeout(150);
    await page.screenshot({ path: path.join(OUT, 'qa-150-393-trueblack.png') });

    // 14-note phone dark shot.
    const notes14p = make14();
    await door(base, { notes: notes14p, noteTexts: makeNoteTexts(notes14p) });
    await page.goto(`${base}/#/agents`);
    await page.waitForTimeout(100);
    await page.goto(`${base}/#/agents/notes`);
    await page.locator('[data-map-canvas]').waitFor({ timeout: 20000 });
    await page.waitForTimeout(350);
    await page.evaluate(() => { document.documentElement.setAttribute('data-theme', 'dark'); document.documentElement.removeAttribute('data-oled'); });
    await page.waitForTimeout(100);
    await page.screenshot({ path: path.join(OUT, 'qa-14-393-dark.png') });

    // Reload 400 links for drag measurement.
    await door(base, { notes: notes400, noteTexts: makeNoteTexts(notes400) });
    await page.goto(`${base}/#/agents`);
    await page.waitForTimeout(100);
    await page.goto(`${base}/#/agents/notes`);
    await page.locator('[data-map-canvas]').waitFor({ timeout: 20000 });
    await page.waitForTimeout(400);

    // Phone floating Search button opens search overlay with hint and closes cleanly.
    // Also verify stage keyboard handler does NOT steal Space/Arrow keys typed in search input or Enter on FABs!
    await page.locator('[data-map-stage]').focus();
    await page.keyboard.press('ArrowRight');
    await page.waitForTimeout(120);
    await page.locator('[data-map-search-toggle]').focus();
    await page.keyboard.press('Enter');
    await page.locator('[data-map-search-overlay]').waitFor({ timeout: 5000 });
    const searchInput = page.locator('[data-map-search-overlay] input[data-notes-search]');
    await searchInput.focus();
    await searchInput.fill('a');
    await page.keyboard.press('Space');
    await page.keyboard.type('b');
    await page.keyboard.press('ArrowLeft');
    const typedVal = await searchInput.inputValue();
    check(typedVal === 'a b', 'phone search input keeps Space and ArrowLeft (stage does not hijack)', { typedVal });
    check((await page.locator('[role="dialog"]').count()) === 0, 'Space in search input did not open focused planet sheet');
    const hintText = await page.locator('#nn-map-search-hint-m').textContent();
    check(/names and lines/i.test(hintText || ''), 'phone search overlay shows hint only when open', hintText);
    await page.locator('[data-map-search-overlay] .nn-clear').click();
    await page.waitForTimeout(100);
    await page.locator('[data-map-search-overlay] .nn-clear').click();
    await page.waitForTimeout(150);

    // Coarse-pointer Map | List switch buttons meet 44x44 px touch target minimum.
    const viewBtnSizes = await page.evaluate(() => (
      [...document.querySelectorAll('.nn-view-btn')].map((b) => {
        const r = b.getBoundingClientRect();
        return { text: b.textContent, w: Math.round(r.width), h: Math.round(r.height) };
      })
    ));
    check(viewBtnSizes.length === 2 && viewBtnSizes.every((b) => b.w >= 44 && b.h >= 44), '393x844: Map | List toggle buttons are >= 44x44 px', viewBtnSizes);

    // Phone legend button Enter toggles filter instead of opening focused planet!
    await page.locator('[data-map-stage]').focus();
    await page.keyboard.press('ArrowRight');
    await page.waitForTimeout(100);
    const legendBtn = page.locator('[data-map-legend] button').first();
    await legendBtn.focus();
    await page.keyboard.press('Enter');
    await page.waitForTimeout(100);
    check((await legendBtn.getAttribute('aria-pressed')) === 'true', 'Enter on legend button toggles filter (not hijacked by stage)');
    check((await page.locator('[role="dialog"]').count()) === 0, 'Enter on legend button did not open focused planet');
    await page.keyboard.press('Enter');
    await page.waitForTimeout(100);

    // Measure drag frame time under 4x CPU throttle (< 8 ms/frame) using real mouse events (view: window) that move __zoom.
    // Also verify: (1) fast snapshot blits are used during drag (0 full redraws mid-drag),
    // (2) whole redraw stays < 16 ms at 4x CPU throttle,
    // (3) canvas pixels immediately before settle vs after settle match within 1 px (no flash, no jump).
    const dragInfo = await page.evaluate(async () => {
      const c = document.querySelector('[data-map-canvas]');
      const r = c.getBoundingClientRect();
      const x0 = r.left + r.width / 2;
      const y0 = r.top + r.height / 2;
      const zBefore = c.__zoom ? `${Math.round(c.__zoom.x)},${Math.round(c.__zoom.y)}` : 'none';
      const blitsBefore = Number(c.dataset.mapDragBlits || '0');
      const redrawsBefore = Number(c.dataset.mapFullRedraws || '0');
      const lastRedrawMs = Number(c.dataset.mapLastRedrawMs || '0');
      const samples = [];
      c.dispatchEvent(new MouseEvent('mousedown', { view: window, clientX: x0, clientY: y0, button: 0, buttons: 1, bubbles: true, cancelable: true }));
      for (let i = 1; i <= 10; i += 1) {
        const s0 = performance.now();
        window.dispatchEvent(new MouseEvent('mousemove', { view: window, clientX: x0 + i * 8, clientY: y0 + i * 4, button: 0, buttons: 1, bubbles: true, cancelable: true }));
        samples.push(performance.now() - s0);
      }
      const snapBeforeSettle = (() => {
        const tmp = document.createElement('canvas');
        tmp.width = c.width; tmp.height = c.height;
        tmp.getContext('2d').drawImage(c, 0, 0);
        return tmp.getContext('2d').getImageData(0, 0, c.width, c.height).data;
      })();
      const redrawsDuringDrag = Number(c.dataset.mapFullRedraws || '0') - redrawsBefore;
      const blitsDuringDrag = Number(c.dataset.mapDragBlits || '0') - blitsBefore;
      window.dispatchEvent(new MouseEvent('mouseup', { view: window, clientX: x0 + 80, clientY: y0 + 40, button: 0, bubbles: true, cancelable: true }));
      await new Promise((res) => setTimeout(res, 220));
      const snapAfterSettle = (() => {
        const tmp = document.createElement('canvas');
        tmp.width = c.width; tmp.height = c.height;
        tmp.getContext('2d').drawImage(c, 0, 0);
        return tmp.getContext('2d').getImageData(0, 0, c.width, c.height).data;
      })();
      let maxDiff = 0;
      let diffPxOver1 = 0;
      for (let i = 0; i < snapBeforeSettle.length; i += 4) {
        const d = Math.max(
          Math.abs(snapBeforeSettle[i] - snapAfterSettle[i]),
          Math.abs(snapBeforeSettle[i + 1] - snapAfterSettle[i + 1]),
          Math.abs(snapBeforeSettle[i + 2] - snapAfterSettle[i + 2]),
        );
        if (d > maxDiff) maxDiff = d;
        if (d > 1) diffPxOver1 += 1;
      }
      const zAfter = c.__zoom ? `${Math.round(c.__zoom.x)},${Math.round(c.__zoom.y)}` : 'none';
      const snapBytes = Number(c.dataset.mapSnapBytes || '0');
      const snapDpr = Number(c.dataset.mapSnapDpr || '0');
      return {
        avg: Math.round((samples.reduce((a, b) => a + b, 0) / samples.length) * 10) / 10,
        moved: zBefore !== zAfter,
        zBefore, zAfter,
        blitsDuringDrag,
        redrawsDuringDrag,
        lastRedrawMs,
        maxDiff,
        diffPxOver1,
        snapBytes,
        snapDpr,
      };
    });
    console.log(`PERF: drag avg frame = ${dragInfo.avg} ms (4x CPU throttle, moved=${dragInfo.moved}: ${dragInfo.zBefore} -> ${dragInfo.zAfter}, blits=${dragInfo.blitsDuringDrag}, fullRedrawsMidDrag=${dragInfo.redrawsDuringDrag})`);
    console.log(`PERF: whole redraw = ${dragInfo.lastRedrawMs} ms (4x CPU throttle), settle diff max=${dragInfo.maxDiff}/255 (>1: ${dragInfo.diffPxOver1} px), snap=${(dragInfo.snapBytes / (1024 * 1024)).toFixed(2)} MB @ ${dragInfo.snapDpr}x`);
    check(dragInfo.moved, 'perf: drag actually moved map', dragInfo);
    check(dragInfo.avg < 8, `perf: drag frame < 8 ms (${dragInfo.avg} ms)`, dragInfo);
    check(dragInfo.blitsDuringDrag >= 10 && dragInfo.redrawsDuringDrag === 0, 'perf: drag used cached snapshot blits with 0 mid-drag full redraws', { blits: dragInfo.blitsDuringDrag, fullRedraws: dragInfo.redrawsDuringDrag });
    check(dragInfo.lastRedrawMs > 0 && dragInfo.lastRedrawMs < 16, `perf: whole redraw < 16 ms at 4x (${dragInfo.lastRedrawMs} ms)`, { lastRedrawMs: dragInfo.lastRedrawMs });
    check(dragInfo.diffPxOver1 === 0, `perf: drag before/after settle pixel-identical (max diff ${dragInfo.maxDiff}/255, ${dragInfo.diffPxOver1} px > 1)`, { maxDiff: dragInfo.maxDiff, diffPxOver1: dragInfo.diffPxOver1 });
    await page.screenshot({ path: path.join(OUT, 'qa-150-393-dark.png') });

    // Cross the snapshot margin (+180, +250 px on 393x844 where margin is ~98x211 px) and confirm
    // the snapshot refreshes sharply without leaving blank edges and stays < 16 ms at 4x.
    const marginInfo = await page.evaluate(async () => {
      const c = document.querySelector('[data-map-canvas]');
      const r = c.getBoundingClientRect();
      const x0 = r.left + r.width / 2;
      const y0 = r.top + r.height / 2;
      const redrawsBefore = Number(c.dataset.mapFullRedraws || '0');
      c.dispatchEvent(new MouseEvent('mousedown', { view: window, clientX: x0, clientY: y0, button: 0, buttons: 1, bubbles: true, cancelable: true }));
      for (let i = 1; i <= 5; i += 1) {
        window.dispatchEvent(new MouseEvent('mousemove', { view: window, clientX: x0 + i * 36, clientY: y0 + i * 50, button: 0, buttons: 1, bubbles: true, cancelable: true }));
      }
      window.dispatchEvent(new MouseEvent('mouseup', { view: window, clientX: x0 + 180, clientY: y0 + 250, button: 0, bubbles: true, cancelable: true }));
      await new Promise((res) => setTimeout(res, 220));
      const redrawsAfter = Number(c.dataset.mapFullRedraws || '0');
      const lastRedrawMs = Number(c.dataset.mapLastRedrawMs || '0');
      return { refreshed: redrawsAfter > redrawsBefore, deltaRedraws: redrawsAfter - redrawsBefore, lastRedrawMs };
    });
    console.log(`PERF: margin-crossing refresh = ${marginInfo.deltaRedraws} redraw(s), last = ${marginInfo.lastRedrawMs} ms (4x CPU throttle)`);
    check(marginInfo.refreshed, 'perf: crossing snapshot margin triggers sharp redraw', marginInfo);
    check(marginInfo.lastRedrawMs > 0 && marginInfo.lastRedrawMs < 16, `perf: margin-crossing redraw < 16 ms at 4x (${marginInfo.lastRedrawMs} ms)`, marginInfo);

    // Tap planet via keyboard Enter -> phone sheet opens -> link chip -> close sheet.
    await page.locator('[data-map-stage]').focus();
    await page.keyboard.press('ArrowRight');
    await page.waitForTimeout(150);
    await page.keyboard.press('Enter');
    await page.locator('[role="dialog"]').first().waitFor({ timeout: 10000 });
    await page.waitForTimeout(250);
    await page.screenshot({ path: path.join(OUT, 'qa-150-393-sheet.png') });
    check(true, 'phone Enter opens note sheet');
    await page.keyboard.press('Escape');
    await page.waitForTimeout(200);

    // 2,000-note neighbourhood: map's own work (pick + neighbourhood + layout) < 300 ms at 4x,
    // whole navigation until [data-map-showing] visible < 1000 ms at 4x.
    const big = Array.from({ length: 2000 }, (_, i) => ({
      id: `b_${String(i).padStart(4, '0')}`,
      title: `Big note ${i}`,
      kind: i === 0 ? 'project' : 'thing',
      line: `Summary ${i}`,
      changed: '2026-12-20T17:03:00Z',
      links: i === 0 ? Array.from({ length: 12 }, (_, k) => `b_${String(k + 1).padStart(4, '0')}`) : i < 100 ? [`b_${String(Math.floor(i / 2)).padStart(4, '0')}`] : [`b_${String(i - 1).padStart(4, '0')}`],
      replaced_by: null,
    }));
    await door(base, { notes: big });
    await page.goto(`${base}/#/agents`);
    await page.waitForTimeout(100);
    await page.evaluate(() => {
      performance.clearMarks('nn-map:pick-s');
      performance.clearMeasures('nn-map:pick');
      performance.clearMarks('nn-map:nb-s');
      performance.clearMeasures('nn-map:nb');
      performance.clearMarks('nn-map:layout-s');
      performance.clearMeasures('nn-map:layout');
    });
    const nbStart = Date.now();
    await page.goto(`${base}/#/agents/notes`);
    await page.locator('[data-map-showing]').waitFor({ timeout: 15000 });
    const nbMs = Date.now() - nbStart;
    await page.waitForFunction(() => performance.getEntriesByName('nn-map:layout').length > 0, { timeout: 5000 });
    const nbParts = await page.evaluate(() => {
      const last = (name) => {
        const list = performance.getEntriesByName(name);
        return list.length ? Math.round(list[list.length - 1].duration * 10) / 10 : 0;
      };
      const pickMs = last('nn-map:pick');
      const chooseMs = last('nn-map:nb');
      const layoutMs = last('nn-map:layout');
      return { pickMs, chooseMs, layoutMs, mapWorkMs: Math.round((pickMs + chooseMs + layoutMs) * 10) / 10 };
    });
    console.log(`PERF: 2000-note visible = ${nbMs} ms (limit < 1000 ms), mapWork = ${nbParts.mapWorkMs} ms (limit < 300 ms: pick=${nbParts.pickMs}, nb=${nbParts.chooseMs}, layout=${nbParts.layoutMs}) (4x CPU throttle)`);
    check(nbParts.mapWorkMs > 0 && nbParts.mapWorkMs < 300, `perf: 2000-note map work < 300 ms at 4x (${nbParts.mapWorkMs} ms)`, nbParts);
    check(nbMs < 1000, `perf: 2000-note visible < 1000 ms at 4x (${nbMs} ms)`, { nbMs, ...nbParts });
    const showingText = (await page.locator('[data-map-showing]').textContent() || '').trim();
    check(/Showing \d+ of 2000/.test(showingText), '2000-note map shows "Showing X of 2000"', showingText);
    check((await page.locator('[data-map-show-more]').count()) === 1, '2000-note map shows "Show more" button');
    await page.waitForTimeout(300);
    await page.screenshot({ path: path.join(OUT, 'qa-2000-393-dark.png') });
    await page.locator('[data-map-show-more]').click();
    await page.waitForTimeout(300);
    const showingAfter = (await page.locator('[data-map-showing]').textContent() || '').trim();
    check(showingAfter !== showingText, 'Show more increases visible neighbourhood count', { before: showingText, after: showingAfter });

    // Phone empty map with left_out > 0 must show the left-out status (not a blank screen).
    await door(base, { notes: [], leftOut: 4 });
    await page.goto(`${base}/#/agents`);
    await page.waitForTimeout(100);
    await page.goto(`${base}/#/agents/notes`);
    await page.locator('[data-novie-notes-state="empty"] [data-left-out]').waitFor({ timeout: 10000 });
    const emptyLeftOutText = (await page.locator('[data-novie-notes-state="empty"] [data-left-out]').textContent() || '').trim();
    check(/4/.test(emptyLeftOutText), 'phone empty map with left_out > 0 displays status text', emptyLeftOutText);
  } finally {
    await ctx.close();
    child.kill();
  }
}

async function runDe320(browser) {
  const { child, base } = await stub();
  const ctx = await browser.newContext({ viewport: { width: 320, height: 640 }, isMobile: true, hasTouch: true, colorScheme: 'light', locale: 'de-DE' });
  try {
    await ctx.addInitScript(() => {
      Document.prototype.hasFocus = () => false;
      localStorage.setItem('noevia.v2.notesView', 'map');
      localStorage.setItem('noevia.v2.theme', '"light"');
      localStorage.setItem('noevia.v2.appearance', JSON.stringify({ trueBlack: false }));
    });
    const page = await ctx.newPage();
    const notes150 = make150WithLinks(0);
    await door(base, { notes: notes150, noteTexts: makeNoteTexts(notes150) });
    await unlock(ctx, page, base);
    await page.goto(`${base}/#/agents/notes`);
    await page.locator('[data-map-canvas]').waitFor({ timeout: 20000 });
    await page.waitForTimeout(800);
    await page.locator('[data-map-whole]').click();
    await page.waitForTimeout(300);
    const over = await page.evaluate(() => document.documentElement.scrollWidth - document.documentElement.clientWidth);
    check(over <= 1, '320-de-light: no horizontal overflow', { over });
    const room320 = await page.evaluate(() => {
      const top = document.querySelector('header.top')?.getBoundingClientRect().bottom ?? 0;
      const tab = document.querySelector('nav[aria-label], .mobile-nav, .tab-bar, [data-mobile-nav]')?.getBoundingClientRect().top ?? window.innerHeight;
      const map = document.querySelector('[data-map-stage]')?.getBoundingClientRect().height ?? 0;
      const avail = Math.max(1, tab - top);
      return { map: Math.round(map), avail: Math.round(avail), pct: Math.round((map / avail) * 100) };
    });
    check(room320.pct >= 60, `320x640: map gets >= 60% of height (${room320.pct}%)`, room320);
    const fabs = await page.locator('.nn-map-fab').count();
    check(fabs === 2, '320-de-light: two round floating buttons (Search + Whole map)', { fabs });
    const nearText = await page.locator('.nn-legend-near').textContent();
    check(/verknüpft/i.test(nearText || ''), '320-de-light: "Near means linked" present on phone legend', nearText);
    await page.screenshot({ path: path.join(OUT, 'qa-150-320-de-light.png') });
  } finally {
    await ctx.close();
    child.kill();
  }
}

async function runMem3x(browser) {
  const { child, base } = await stub();
  const ctx = await browser.newContext({ viewport: { width: 393, height: 844 }, deviceScaleFactor: 3, isMobile: true, hasTouch: true, colorScheme: 'dark', locale: 'en-GB' });
  try {
    await ctx.addInitScript(() => {
      Document.prototype.hasFocus = () => false;
      localStorage.setItem('noevia.v2.notesView', 'map');
      localStorage.setItem('noevia.v2.theme', '"dark"');
      localStorage.setItem('noevia.v2.appearance', JSON.stringify({ trueBlack: false }));
    });
    const page = await ctx.newPage();
    const notes150 = make150WithLinks(210);
    await door(base, { notes: notes150, noteTexts: makeNoteTexts(notes150) });
    await unlock(ctx, page, base);
    await page.goto(`${base}/#/agents/notes`);
    await page.locator('[data-map-canvas]').waitFor({ timeout: 20000 });
    await page.waitForTimeout(600);
    const mem = await page.evaluate(() => {
      const c = document.querySelector('[data-map-canvas]');
      return {
        bytes: Number(c?.dataset.mapSnapBytes || '0'),
        dpr: Number(c?.dataset.mapSnapDpr || '0'),
        w: Math.round(c?.getBoundingClientRect().width || 0),
        h: Math.round(c?.getBoundingClientRect().height || 0),
      };
    });
    const mb = mem.bytes / (1024 * 1024);
    const uncapped3xMb = (mem.w * 1.5 * 3) * (mem.h * 1.5 * 3) * 4 / (1024 * 1024);
    console.log(`MEM 3x phone (${mem.w}x${mem.h}, deviceScaleFactor=3): actual snap = ${mb.toFixed(2)} MB @ ${mem.dpr}x (uncapped 3x theoretical = ${uncapped3xMb.toFixed(2)} MB)`);
    check(mem.bytes > 0 && mb <= 30, `mem: 3x phone snapshot <= 30 MB (${mb.toFixed(2)} MB actual @ ${mem.dpr}x)`, mem);
    check(uncapped3xMb <= 30, `mem: theoretical uncapped 3x snapshot <= 30 MB (${uncapped3xMb.toFixed(2)} MB)`, { uncapped3xMb });
    // Close map (switch to list) and confirm canvas is unmounted (snapshot released on unmount).
    await page.locator('[data-notes-view-btn="list"]').click();
    await page.locator('[data-notes-view="list"]').waitFor({ timeout: 10000 });
    check((await page.locator('[data-map-canvas]').count()) === 0, 'mem: closing map unmounts canvas and releases snapshot');
  } finally {
    await ctx.close();
    child.kill();
  }
}

async function runGestureAndHitTests(browser) {
  const { child, base } = await stub();
  const ctx = await browser.newContext({ viewport: { width: 1280, height: 720 }, colorScheme: 'dark', reducedMotion: 'no-preference', locale: 'en-GB' });
  try {
    await ctx.addInitScript(() => {
      Document.prototype.hasFocus = () => false;
      localStorage.setItem('noevia.v2.notesView', 'map');
      localStorage.setItem('noevia.v2.theme', '"dark"');
      localStorage.setItem('noevia.v2.appearance', JSON.stringify({ trueBlack: false }));
    });
    const page = await ctx.newPage();
    const notes150 = make150WithLinks(0);
    await door(base, { notes: notes150, noteTexts: makeNoteTexts(notes150) });
    await unlock(ctx, page, base);
    await page.goto(`${base}/#/agents/notes`);
    await page.locator('[data-map-canvas]').waitFor({ timeout: 20000 });
    await page.waitForTimeout(600);

    const readProbeAndInk = async () => page.evaluate(() => {
      const c = document.querySelector('[data-map-canvas]');
      const r = c.getBoundingClientRect();
      const [px, py, pr] = (c.dataset.mapProbe || '').split(',').map(Number);
      const dpr = c.width / Math.max(1, r.width);
      const ctx2 = document.createElement('canvas').getContext('2d');
      ctx2.canvas.width = c.width;
      ctx2.canvas.height = c.height;
      ctx2.drawImage(c, 0, 0);
      const bg = ctx2.getImageData(4, 4, 1, 1).data;
      const bgLum = Math.round(0.2126 * bg[0] + 0.7152 * bg[1] + 0.0722 * bg[2]);
      let maxContrast = 0;
      for (let dy = -2; dy <= 2; dy += 1) {
        for (let dx = -2; dx <= 2; dx += 1) {
          const sx = Math.max(0, Math.min(c.width - 1, Math.round((px + dx * 2) * dpr)));
          const sy = Math.max(0, Math.min(c.height - 1, Math.round((py + dy * 2) * dpr)));
          const p = ctx2.getImageData(sx, sy, 1, 1).data;
          const diff = Math.abs(p[0] - bg[0]) + Math.abs(p[1] - bg[1]) + Math.abs(p[2] - bg[2]);
          if (diff > maxContrast) maxContrast = diff;
        }
      }
      return { x: r.left + px, y: r.top + py, px, py, pr, bgLum, maxContrast };
    });

    const closePane = async () => {
      const backBtn = page.locator('aside.nn-detail-pane a[href="#/agents/notes"], aside.nn-detail-pane button:has-text("Back")').first();
      if (await backBtn.count()) await backBtn.click();
      else await page.goto(`${base}/#/agents/notes`);
      await page.waitForTimeout(250);
    };

    // 1. Baseline tap on largest sun planet at rest.
    const baseProbe = await readProbeAndInk();
    check(baseProbe.maxContrast > 40, 'hit-check: planet pixels drawn at baseline probe position', baseProbe);
    await page.mouse.click(baseProbe.x, baseProbe.y);
    await page.locator('aside.nn-detail-pane h2').first().waitFor({ timeout: 10000 });
    const baseTitle = (await page.locator('aside.nn-detail-pane h2').first().textContent() || '').trim();
    check(baseTitle.length > 0, 'hit-check: baseline click opens sun note', baseTitle);
    await closePane();

    // 2. Drag map (+64, +38 px) and tap the planet IMMEDIATELY after dragging (while snapshot blit is active).
    await page.evaluate(() => {
      const c = document.querySelector('[data-map-canvas]');
      const r = c.getBoundingClientRect();
      const x0 = r.left + r.width / 2;
      const y0 = r.top + r.height / 2;
      c.dispatchEvent(new MouseEvent('mousedown', { view: window, clientX: x0, clientY: y0, button: 0, buttons: 1, bubbles: true, cancelable: true }));
      for (let i = 1; i <= 4; i += 1) {
        window.dispatchEvent(new MouseEvent('mousemove', { view: window, clientX: x0 + i * 16, clientY: y0 + i * 9.5, button: 0, buttons: 1, bubbles: true, cancelable: true }));
      }
      window.dispatchEvent(new MouseEvent('mouseup', { view: window, clientX: x0 + 64, clientY: y0 + 38, button: 0, bubbles: true, cancelable: true }));
    });
    const dragProbe = await readProbeAndInk();
    check(Math.abs(dragProbe.px - baseProbe.px) >= 40, 'hit-check: drag shifted probe coordinates', { before: baseProbe.px, after: dragProbe.px });
    check(dragProbe.maxContrast > 40, 'hit-check: planet pixels drawn at post-drag probe position', dragProbe);
    await page.mouse.click(dragProbe.x, dragProbe.y);
    await page.locator('aside.nn-detail-pane h2').first().waitFor({ timeout: 10000 });
    const dragTitle = (await page.locator('aside.nn-detail-pane h2').first().textContent() || '').trim();
    check(dragTitle === baseTitle, 'hit-check: tap right after drag hits SAME drawn planet', { baseTitle, dragTitle });
    await closePane();

    // 3. Wheel-zoom / pinch in (~1.5x) and immediately tap the zoomed planet.
    await page.mouse.move(dragProbe.x, dragProbe.y);
    await page.mouse.wheel(0, -320);
    await page.waitForTimeout(40);
    const zoomProbe = await readProbeAndInk();
    check(zoomProbe.maxContrast > 40, 'hit-check: planet pixels drawn at zoomed probe position', zoomProbe);
    await page.mouse.click(zoomProbe.x, zoomProbe.y);
    await page.locator('aside.nn-detail-pane h2').first().waitFor({ timeout: 10000 });
    const zoomTitle = (await page.locator('aside.nn-detail-pane h2').first().textContent() || '').trim();
    check(zoomTitle === baseTitle, 'hit-check: tap right after zoom hits SAME drawn planet', { baseTitle, zoomTitle });
    await closePane();

    // 4. Choose by keyboard while picture is still being moved (mid-drag).
    await page.locator('[data-map-stage]').focus();
    await page.evaluate(() => {
      const c = document.querySelector('[data-map-canvas]');
      const r = c.getBoundingClientRect();
      const x0 = r.left + r.width / 2;
      const y0 = r.top + r.height / 2;
      c.dispatchEvent(new MouseEvent('mousedown', { view: window, clientX: x0, clientY: y0, button: 0, buttons: 1, bubbles: true, cancelable: true }));
      window.dispatchEvent(new MouseEvent('mousemove', { view: window, clientX: x0 + 25, clientY: y0 + 15, button: 0, buttons: 1, bubbles: true, cancelable: true }));
    });
    await page.keyboard.press('ArrowRight');
    await page.waitForTimeout(80);
    const annMoving = (await page.locator('[data-map-announce]').textContent() || '').trim();
    check(annMoving.length > 0 && /link/i.test(annMoving), 'gesture: keyboard ArrowRight announces while moving', annMoving);
    await page.keyboard.press('Enter');
    await page.locator('aside.nn-detail-pane h2').first().waitFor({ timeout: 10000 });
    await page.evaluate(() => window.dispatchEvent(new MouseEvent('mouseup', { view: window, clientX: 400, clientY: 300, button: 0, bubbles: true, cancelable: true })));
    check(true, 'gesture: Enter opens note cleanly while moving');
    await closePane();

    // 5. Theme change (dark -> light -> dark) while dragging updates backdrop cleanly without losing planets.
    await page.evaluate(() => {
      const c = document.querySelector('[data-map-canvas]');
      const r = c.getBoundingClientRect();
      const x0 = r.left + r.width / 2;
      const y0 = r.top + r.height / 2;
      c.dispatchEvent(new MouseEvent('mousedown', { view: window, clientX: x0, clientY: y0, button: 0, buttons: 1, bubbles: true, cancelable: true }));
      window.dispatchEvent(new MouseEvent('mousemove', { view: window, clientX: x0 + 20, clientY: y0 + 10, button: 0, buttons: 1, bubbles: true, cancelable: true }));
      document.documentElement.setAttribute('data-theme', 'light');
      document.documentElement.removeAttribute('data-oled');
    });
    await page.waitForTimeout(120);
    await page.evaluate(() => {
      window.dispatchEvent(new MouseEvent('mousemove', { view: window, clientX: 690, clientY: 390, button: 0, buttons: 1, bubbles: true, cancelable: true }));
    });
    const lightMidDrag = await readProbeAndInk();
    await page.evaluate(() => {
      document.documentElement.setAttribute('data-theme', 'dark');
      window.dispatchEvent(new MouseEvent('mouseup', { view: window, clientX: 690, clientY: 390, button: 0, bubbles: true, cancelable: true }));
    });
    await page.waitForTimeout(150);
    const darkAfterDrag = await readProbeAndInk();
    check(lightMidDrag.bgLum > 180 && lightMidDrag.maxContrast > 40, 'gesture: theme change to light mid-drag repaints light sky & planet', lightMidDrag);
    check(darkAfterDrag.bgLum < 60 && darkAfterDrag.maxContrast > 40, 'gesture: theme change back to dark after drag repaints dark sky & planet', darkAfterDrag);

    // 6. Direct open on #/agents/notes/<id> announces that note once layout finishes (focusedNode depends on layoutRev).
    await page.goto(`${base}/#/agents`);
    await page.waitForTimeout(100);
    await page.goto(`${base}/#/agents/notes/n_000`);
    await page.locator('[data-map-canvas]').waitFor({ timeout: 20000 });
    await page.waitForFunction(() => (document.querySelector('[data-map-announce]')?.textContent || '').trim().length > 0, { timeout: 10000 });
    const directAnn = (await page.locator('[data-map-announce]').textContent() || '').trim();
    check(/Balcony garden/i.test(directAnn) && /link/i.test(directAnn), 'direct open announces focused note after layout', directAnn);
    await closePane();

    // 7. Same-ID note update (changed title, kind, replaced_by) updates live announcement/canvas without stale cache.
    const renamed = notes150.map((n) => (n.id === 'n_000' ? { ...n, title: 'Renamed conservatory' } : n));
    await door(base, { notes: renamed, noteTexts: makeNoteTexts(renamed) });
    await page.goto(`${base}/#/agents`);
    await page.waitForTimeout(100);
    await page.goto(`${base}/#/agents/notes/n_000`);
    await page.locator('[data-map-canvas]').waitFor({ timeout: 20000 });
    await page.waitForFunction(() => /Renamed conservatory/i.test(document.querySelector('[data-map-announce]')?.textContent || ''), { timeout: 10000 });
    check(true, 'same-ID note update refreshes map node metadata and announcement');
    await closePane();
  } finally {
    await ctx.close();
    child.kill();
  }
}

(async () => {
  fs.mkdirSync(OUT, { recursive: true });
  const browser = await chromium.launch({ headless: true, ...(process.env.QA_CHROME_PATH ? { executablePath: process.env.QA_CHROME_PATH } : {}) });
  try {
    await runMain(browser);
    await runGestureAndHitTests(browser);
    await runPerfAndPhone(browser);
    await runMem3x(browser);
    await runDe320(browser);
    await buildContactSheet(browser, 'Her notes map — Desktop', [
      { label: '150 notes — Dark (1280)', file: path.join(OUT, 'qa-150-1280-dark.png') },
      { label: '150 notes — True black (1280)', file: path.join(OUT, 'qa-150-1280-trueblack.png') },
      { label: '150 notes — Light (1280)', file: path.join(OUT, 'qa-150-1280-light.png') },
      { label: '150 notes — Split pane open (1280)', file: path.join(OUT, 'qa-150-1280-open-dark.png') },
      { label: '150 notes / ~400 links — Dark (1280)', file: path.join(OUT, 'qa-400links-1280-dark.png') },
      { label: '14 notes — Dark (1280)', file: path.join(OUT, 'qa-14-1280-dark.png') },
    ], path.join(OUT, 'contact-desktop.png'), 2, 300);
    await buildContactSheet(browser, 'Her notes map — Phone', [
      { label: '150 notes — True black (393)', file: path.join(OUT, 'qa-150-393-trueblack.png') },
      { label: '14 notes — Dark (393)', file: path.join(OUT, 'qa-14-393-dark.png') },
      { label: '2,000 notes — Neighbourhood (393)', file: path.join(OUT, 'qa-2000-393-dark.png') },
      { label: '150 notes — German light (320)', file: path.join(OUT, 'qa-150-320-de-light.png') },
    ], path.join(OUT, 'contact-phone.png'), 4, 420);
    const previewDesktop = path.resolve(OUT, '..', 'map-v2-150-1280-dark.png');
    const previewPhone = path.resolve(OUT, '..', 'map-v2-150-393-dark.png');
    if (fs.existsSync(previewDesktop) && fs.existsSync(previewPhone)) {
      await buildContactSheet(browser, 'Preview vs Real page (MAP-LOOK-3)', [
        { label: 'Preview — 150 notes (1280)', file: previewDesktop },
        { label: 'Real page — 150 notes (1280)', file: path.join(OUT, 'qa-150-1280-dark.png') },
        { label: 'Preview — 150 notes (393)', file: previewPhone },
        { label: 'Real page — 150 notes true black (393)', file: path.join(OUT, 'qa-150-393-trueblack.png') },
      ], path.join(OUT, 'preview-vs-real.png'), 2, 380);
    }
  } finally {
    await browser.close();
  }
  console.log(`\nSUMMARY: ${passed} passed, ${failed} failed`);
  process.exit(failed ? 1 : 0);
})().catch((err) => { console.error(err); process.exit(1); });
