#!/usr/bin/env node
// Chromium QA suite for Stage 2 SB-1, SB-2, SB-3 (massive sidebar overhaul + channels per type).
// Checks:
// - Dark trueBlack AND Paper Light (matcha light) at 1440x900 desktop, 390x844 phone sheet, 320x568 de-DE 200%
// - Desktop sidebar default width 252 px, slim 60 px, resizer 216–360 px, compact footer (<= 56 px)
// - >= 7:1 body contrast & >= 4.5:1 note contrast
// - 0 horizontal overflow, 0 clipped text/buttons
// - >= 44 px desktop / >= 48 px phone touch targets
// - 0 px layout shift on place switcher, footer, and outer width across ALL 7 places
// - Zero ghost-gutter regression (data-no-icon labels align flush with .nx-cat)
// - Channels grouped by type when unlocked + ZERO Diary channels anywhere
// - Locked Novie: 0 channel names, 0 channel groups, 0 counts, 0 mood footer, 0 /api/channels requests
// - Saves screenshots to QA_SHOTS (default: qa-shots/)
'use strict';

const fs = require('node:fs');
const path = require('node:path');
const { spawn } = require('node:child_process');
const { takePort } = require('./ports.cjs');

const DIST = path.resolve(process.env.QA_DIST || path.join(__dirname, '..', 'dist'));
const OUT = path.resolve(process.env.QA_SHOTS || path.join(__dirname, '..', '..', 'reports', 'ui-s2-sidebar-overhaul'));
const { chromium } = require(process.env.PLAYWRIGHT_MODULE || 'playwright-core');

let passed = 0;
let failed = 0;
const check = (ok, what, seen) => {
  if (ok) passed += 1;
  else failed += 1;
  console.log(`${ok ? 'PASS' : 'FAIL'}: ${what}${ok || seen === undefined ? '' : ` ${JSON.stringify(seen)}`}`);
  return ok;
};

const parseRgb = (s) => {
  const m = String(s).match(/rgba?\((\d+),\s*(\d+),\s*(\d+)(?:,\s*([\d.]+))?\)/);
  if (!m) return null;
  return { r: +m[1], g: +m[2], b: +m[3], a: m[4] === undefined ? 1 : +m[4] };
};
const lum = ({ r, g, b }) => {
  const c = (v) => { const n = v / 255; return n <= 0.03928 ? n / 12.92 : ((n + 0.055) / 1.055) ** 2.4; };
  return 0.2126 * c(r) + 0.7152 * c(g) + 0.0722 * c(b);
};
const ratio = (a, b) => {
  const l1 = lum(a);
  const l2 = lum(b);
  return (Math.max(l1, l2) + 0.05) / (Math.min(l1, l2) + 0.05);
};
const blend = (fg, bg, a) => ({
  r: Math.round(fg.r * a + bg.r * (1 - a)),
  g: Math.round(fg.g * a + bg.g * (1 - a)),
  b: Math.round(fg.b * a + bg.b * (1 - a)),
  a: 1,
});

const SAMPLE_CHANNELS = [
  { id: 'ch-code-1', name: 'backend-api', createdAt: 1, projectId: 'cp1', memoryNamespace: 'chan:self:1', personaPrompt: '', workerLane: 'lane_1' },
  { id: 'ch-code-2', name: 'workbench', createdAt: 2, projectId: 'cp2', memoryNamespace: 'chan:self:2', personaPrompt: '[code] Repository automation', workerLane: 'lane_2', kind: 'code' },
  { id: 'ch-task-1', name: 'ops-alerts', createdAt: 3, projectId: 'cp3', memoryNamespace: 'chan:self:3', personaPrompt: '', workerLane: 'lane_3' },
  { id: 'ch-chat-1', name: 'ideas-chat', createdAt: 4, projectId: 'cp4', memoryNamespace: 'chan:self:4', personaPrompt: '', workerLane: 'lane_4' },
  { id: 'ch-novie-1', name: 'novie-home', createdAt: 5, projectId: 'cp5', memoryNamespace: 'chan:self:5', personaPrompt: '', workerLane: 'lane_5' },
  { id: 'ch-gen-1', name: 'sandbox', createdAt: 6, projectId: 'cp6', memoryNamespace: 'chan:self:6', personaPrompt: '', workerLane: 'lane_6' },
  // Sealed Diary channels — MUST NEVER appear in the sidebar DOM!
  { id: 'ch-diary-1', name: 'daily-diary', createdAt: 7, projectId: 'cp7', memoryNamespace: 'chan:self:7', personaPrompt: '', workerLane: 'lane_7' },
  { id: 'ch-diary-2', name: 'private-notes', createdAt: 8, projectId: 'cp8', memoryNamespace: 'chan:self:8', personaPrompt: 'type: diary\nPrivate', workerLane: 'lane_8', type: 'diary' },
];

function startStub(envExtra = {}) {
  const port = takePort();
  const base = `http://localhost:${port}`;
  const child = spawn(process.execPath, [path.join(__dirname, 'v2-stub-server.cjs'), String(port)], {
    env: {
      ...process.env,
      QA_DIST: DIST,
      AGENTS_BACKEND: '1',
      QA_AGENT_STATES: '1',
      QA_CODE: '1',
      QA_TRY_NEW: '1',
      QA_NEXT: '1',
      QA_NOVIE_TAB: '1',
      QA_NOVIE_SCREEN: 'live',
      QA_WORKSPACES: 'novies-place',
      QA_FRAMING: '1',
      ...envExtra,
    },
    stdio: 'ignore',
  });
  return { port, base, child };
}

async function waitUp(base) {
  for (let i = 0; i < 100; i += 1) {
    try { if ((await fetch(`${base}/api/ready`)).status < 500) return; } catch { /* wait */ }
    await new Promise((r) => setTimeout(r, 100));
  }
  throw new Error('stub did not start');
}

async function unlockWithPasskey(ctx, page, base) {
  const { key } = await (await fetch(`${base}/api/qa-novie-tab`, {
    method: 'POST',
    headers: { 'content-type': 'application/json' },
    body: '{}',
  })).json();
  const cdp = await ctx.newCDPSession(page);
  await cdp.send('WebAuthn.enable');
  const { authenticatorId } = await cdp.send('WebAuthn.addVirtualAuthenticator', {
    options: { protocol: 'ctap2', transport: 'internal', hasResidentKey: true, hasUserVerification: true, isUserVerified: true, automaticPresenceSimulation: true },
  });
  await cdp.send('WebAuthn.addCredential', {
    authenticatorId,
    credential: {
      credentialId: Buffer.from(key.id, 'base64url').toString('base64'),
      isResidentCredential: false,
      rpId: 'localhost',
      privateKey: key.privateKey,
      signCount: 0,
    },
  });
  await page.reload({ waitUntil: 'domcontentloaded' });
  await page.waitForTimeout(800);
  const lock = page.locator('[data-novie-unlock]');
  if ((await lock.count()) && (await lock.last().isEnabled().catch(() => false))) {
    await lock.last().click({ timeout: 5000 }).catch(() => {});
  }
  await page.locator('[data-novie-tab="open"]').first().waitFor({ timeout: 15000 });
  await page.waitForTimeout(500);
}

async function measureContrast(page, mode, preset) {
  const info = await page.evaluate(({ mode, preset }) => {
    const html = document.documentElement;
    html.dataset.theme = mode;
    html.dataset.preset = preset;
    const resolveColor = (raw) => {
      const c = document.createElement('canvas');
      c.width = 1;
      c.height = 1;
      const g = c.getContext('2d');
      g.fillStyle = raw;
      g.fillRect(0, 0, 1, 1);
      const d = g.getImageData(0, 0, 1, 1).data;
      return `rgba(${d[0]}, ${d[1]}, ${d[2]}, ${(d[3] / 255).toFixed(3)})`;
    };
    const rootCs = getComputedStyle(html);
    const panel = document.querySelector('.nx-menu-panel') || document.querySelector('[data-next-side]');
    const line = panel?.querySelector('.nx-side-line, .nx-line');
    const note = panel?.querySelector('.nx-cat, .nx-ch-group-label');
    return {
      bg: resolveColor(rootCs.getPropertyValue('--bg').trim()),
      surface: resolveColor(rootCs.getPropertyValue('--surface').trim()),
      elevated: resolveColor(rootCs.getPropertyValue('--elevated').trim()),
      text: resolveColor(line ? getComputedStyle(line).color : rootCs.getPropertyValue('--text').trim()),
      note: resolveColor(note ? getComputedStyle(note).color : rootCs.getPropertyValue('--text-muted').trim()),
      alphaVar: rootCs.getPropertyValue('--nx-side-alpha').trim(),
      shadow: panel ? getComputedStyle(panel).boxShadow : 'none',
    };
  }, { mode, preset });
  const alpha = (parseFloat(info.alphaVar) || (mode === 'dark' ? 48 : 60)) / 100;
  const surface = parseRgb(info.surface);
  const bg = parseRgb(info.bg);
  const elevated = parseRgb(info.elevated);
  const text = parseRgb(info.text);
  const note = parseRgb(info.note);
  const base = mode === 'dark' ? blend(surface, bg, 0.45) : blend(surface, elevated, 0.25);
  const dot = mode === 'dark' ? { r: 107, g: 107, b: 107 } : { r: 72, g: 72, b: 72 };
  const effBg = blend(base, dot, alpha);
  return {
    bodyR: ratio(text, effBg),
    noteR: ratio(note, effBg),
    shadow: info.shadow,
  };
}

async function runDesktop(browser) {
  const { base, child } = startStub({ QA_RUNNING_AGENTS: '1' });
  let ctx;
  try {
    await waitUp(base);
    ctx = await browser.newContext({ viewport: { width: 1440, height: 900 }, colorScheme: 'dark', reducedMotion: 'reduce', locale: 'en-GB' });
    await ctx.request.post(`${base}/api/auth/login/password`, { data: { username: 'qa-v2', password: 'qa-v2-password' } });
    await ctx.route(/\/api\/channels(?:\?|$)/, (r) => r.fulfill({ json: { channels: SAMPLE_CHANNELS } }));

    const page = await ctx.newPage();
    page.on('pageerror', (e) => check(false, `desktop pageerror: ${e.message}`));

    // Configure Dark trueBlack explicitly.
    await page.addInitScript(() => {
      try {
        localStorage.setItem('noevia.v2.themeNext', 'dark');
        localStorage.setItem('noevia.v2.appearanceNext', JSON.stringify({ preset: 'burgundy', trueBlack: true }));
      } catch { /* ignore */ }
    });

    // 1. LOCKED Novie check BEFORE unlock: 0 channels, 0 groups, 0 mood foot, 0 /api/channels calls.
    let channelRequestsWhileLocked = 0;
    const onReq = (req) => { if (/\/api\/channels(?:\?|$)/.test(req.url())) channelRequestsWhileLocked += 1; };
    page.on('request', onReq);
    await page.goto(`${base}/next#/agents`);
    await page.locator('[data-next-side]').waitFor({ timeout: 20000 });
    await page.waitForTimeout(450);
    const lockedLeak = await page.evaluate(() => ({
      groups: document.querySelectorAll('[data-next-side] [data-channel-group-label]').length,
      channels: document.querySelectorAll('[data-next-side] [data-next-line^="channel:"]').length,
      foot: document.querySelectorAll('[data-next-side] [data-next-menu-foot]').length,
      text: document.querySelector('[data-next-side]')?.innerText || '',
    }));
    check(
      lockedLeak.groups === 0 && lockedLeak.channels === 0 && lockedLeak.foot === 0 &&
      !lockedLeak.text.includes('backend-api') && !lockedLeak.text.includes('daily-diary'),
      'desktop locked Novie renders 0 channels, 0 channel groups, 0 mood footer',
      lockedLeak,
    );
    check(channelRequestsWhileLocked === 0, 'desktop locked Novie makes 0 /api/channels requests', channelRequestsWhileLocked);
    await page.screenshot({ path: path.join(OUT, 'desktop-novie-locked-trueblack.png') });
    page.off('request', onReq);

    // 2. Unlock and verify SB-1 / SB-2 / SB-3 measurements.
    await unlockWithPasskey(ctx, page, base);
    await page.evaluate(() => { location.hash = '#/agents'; });
    await page.locator('[data-next-side] [data-channel-groups]').waitFor({ timeout: 10000 });
    await page.waitForTimeout(400);

    const geom = await page.evaluate(() => {
      const side = document.querySelector('[data-next-side]');
      const modes = side.querySelector('.nx-side-modes');
      const foot = side.querySelector('.nx-side-foot');
      const places = side.querySelector('.nx-side-places');
      const placeBtns = [...side.querySelectorAll('.nx-side-place-btn')];
      const footControls = [...side.querySelectorAll('.nx-side-foot :is(a, button)')];
      const searchLabel = side.querySelector('[data-side-search]');
      const brand = side.querySelector('.nx-side-brand');
      const resizer = side.querySelector('[data-side-resizer]');
      const sr = side.getBoundingClientRect();
      return {
        sideW: Math.round(sr.width),
        brandText: brand?.textContent?.trim() || '',
        hasLogoSvg: Boolean(brand?.querySelector('svg.nx-logo')),
        modesCount: modes ? modes.querySelectorAll('[data-side-mode]').length : 0,
        footH: Math.round(foot.getBoundingClientRect().height),
        placesOverflow: places.scrollWidth - places.clientWidth,
        placeHeights: placeBtns.map((b) => Math.round(b.getBoundingClientRect().height)),
        placeLabels: placeBtns.map((b) => b.querySelector('.nx-side-place-label')?.textContent?.trim() || ''),
        footHeights: footControls.map((b) => Math.round(b.getBoundingClientRect().height)),
        searchH: searchLabel ? Math.round(searchLabel.getBoundingClientRect().height) : null,
        overflowX: side.scrollWidth - side.clientWidth,
        resizerMin: resizer?.getAttribute('aria-valuemin') || null,
        resizerMax: resizer?.getAttribute('aria-valuemax') || null,
      };
    });

    check(geom.sideW === 252, 'desktop sidebar default width is 252 px (v44)', geom.sideW);
    check(geom.brandText === 'Noevia' && geom.hasLogoSvg, 'brand row shows Noevia + new beaded-Saturn NextLogo', geom);
    check(geom.modesCount === 2, 'desktop sidebar shows Novie | Code mode pill', geom.modesCount);
    check(geom.footH > 0 && geom.footH <= 56, 'desktop sidebar footer height <= 56 px', geom.footH);
    check(geom.placesOverflow <= 1, 'desktop primary nav has 0 horizontal overflow', geom.placesOverflow);
    check(geom.overflowX <= 1, 'desktop sidebar has 0 horizontal overflow', geom.overflowX);
    check(geom.placeLabels.length === 4 && geom.placeLabels.every(Boolean), 'desktop vertical nav shows readable labels on all 4 Novie-mode places', geom.placeLabels);
    check(geom.placeHeights.every((h) => h >= 34), 'desktop v44 vertical nav rows are >= 34 px tall', geom.placeHeights);
    check(geom.footHeights.every((h) => h >= 36), 'desktop footer controls are >= 36 px tall', geom.footHeights);
    check(geom.searchH === null || geom.searchH >= 34, 'desktop inline search is >= 34 px tall', geom.searchH);
    check(geom.resizerMin === '216' && geom.resizerMax === '360', 'drag-resize handle bounds are 216–360 px', geom);

    // Channels grouped by type when unlocked + ZERO Diary channels!
    const chInfo = await page.evaluate(() => {
      const side = document.querySelector('[data-next-side]');
      const groups = [...side.querySelectorAll('[data-channel-type]')].map((g) => ({
        type: g.getAttribute('data-channel-type'),
        label: g.querySelector('[data-channel-group-label] span')?.textContent?.trim() || '',
        names: [...g.querySelectorAll('[data-next-line^="channel:"]')].map((e) => e.textContent.trim()),
      }));
      const fullText = side.innerText;
      const talkDump = side.querySelectorAll('[data-next-line^="talk:"]').length;
      return { groups, hasDailyDiary: fullText.includes('daily-diary'), hasPrivateNotes: fullText.includes('private-notes'), talkDump };
    });
    check(
      JSON.stringify(chInfo.groups.map((g) => g.type)) === JSON.stringify(['code', 'tasks', 'chat', 'novie', 'general']),
      'unlocked Novie groups channels by type (code, tasks, chat, novie, general)',
      chInfo.groups,
    );
    check(!chInfo.hasDailyDiary && !chInfo.hasPrivateNotes, 'sealed Diary channels never appear in unlocked sidebar', chInfo);
    check(chInfo.talkDump === 0, 'Novie sidebar stops dumping generic Chat-with-a-model talks', chInfo.talkDump);

    await page.screenshot({ path: path.join(OUT, 'desktop-novie-trueblack.png') });

    // Slim icon-rail toggle (~60 px), persisted preference, and screenshot.
    await page.locator('[data-side-fold]').click();
    await page.waitForTimeout(250);
    const slimInfo = await page.evaluate(() => {
      const side = document.querySelector('[data-next-side]');
      return {
        w: Math.round(side.getBoundingClientRect().width),
        slimClass: side.classList.contains('nx-side-slim'),
        expanded: side.querySelector('[data-side-fold]')?.getAttribute('aria-expanded'),
        stored: localStorage.getItem('noevia.v2.sideSlim'),
      };
    });
    check(slimInfo.w === 60 && slimInfo.slimClass && slimInfo.expanded === 'false' && slimInfo.stored === '1', 'fold toggle collapses sidebar to 60 px slim icon rail and persists', slimInfo);
    await page.screenshot({ path: path.join(OUT, 'desktop-novie-slim-trueblack.png') });
    await page.locator('[data-side-fold]').click();
    await page.waitForTimeout(250);
    const expandedW = await page.locator('[data-next-side]').evaluate((e) => Math.round(e.getBoundingClientRect().width));
    check(expandedW === 252, 'fold toggle expands sidebar cleanly back to 252 px', expandedW);

    // Contrast check: Dark trueBlack + Paper Light (matcha light)
    const darkC = await measureContrast(page, 'dark', 'burgundy');
    check(darkC.bodyR >= 7 && darkC.noteR >= 4.5, `dark trueBlack contrast body ${darkC.bodyR.toFixed(2)}:1 note ${darkC.noteR.toFixed(2)}:1`, darkC);

    await page.evaluate(() => {
      localStorage.setItem('noevia.v2.themeNext', 'light');
      localStorage.setItem('noevia.v2.appearanceNext', JSON.stringify({ preset: 'matcha', trueBlack: false }));
      document.documentElement.dataset.theme = 'light';
      document.documentElement.dataset.preset = 'matcha';
    });
    await page.waitForTimeout(300);
    const lightC = await measureContrast(page, 'light', 'matcha');
    check(lightC.bodyR >= 7 && lightC.noteR >= 4.5, `Paper light (matcha) contrast body ${lightC.bodyR.toFixed(2)}:1 note ${lightC.noteR.toFixed(2)}:1`, lightC);
    await page.screenshot({ path: path.join(OUT, 'desktop-novie-paper-light.png') });

    // Restore dark for remaining shots & layout-shift sweep.
    await page.evaluate(() => {
      document.documentElement.dataset.theme = 'dark';
      document.documentElement.dataset.preset = 'burgundy';
    });
    await page.waitForTimeout(200);

    // 3. Zero layout shift across ALL 7 places!
    const samples = [];
    for (const [name, hash] of [
      ['diary', '#/diary'],
      ['chat', '#/chat'],
      ['novie', '#/agents'],
      ['tasks', '#/agents/our-tasks'],
      ['code', '#/agents/more/code'],
      ['settings', '#/settings'],
      ['search', '#/agents/more/search'],
    ]) {
      await page.evaluate((h) => { location.hash = h; }, hash);
      await page.waitForTimeout(250);
      const s = await page.evaluate(() => {
        const side = document.querySelector('[data-next-side]');
        const places = side.querySelector('.nx-side-places');
        const foot = side.querySelector('.nx-side-foot');
        const sr = side.getBoundingClientRect();
        const pr = places.getBoundingClientRect();
        const fr = foot.getBoundingClientRect();
        return {
          sideW: Math.round(sr.width),
          placesTop: Math.round(pr.top),
          placesH: Math.round(pr.height),
          footTop: Math.round(fr.top),
          footH: Math.round(fr.height),
        };
      });
      samples.push({ name, ...s });
      if (name === 'chat') await page.screenshot({ path: path.join(OUT, 'desktop-chat-trueblack.png') });
      if (name === 'tasks') await page.screenshot({ path: path.join(OUT, 'desktop-tasks-trueblack.png') });
      if (name === 'settings') {
        await page.locator('[data-settings-modal] .settings').waitFor({ timeout: 5000 }).catch(() => {});
        const align = await page.evaluate(() => {
          const cat = document.querySelector('[data-side-body="settings"] .nx-cat');
          const row = document.querySelector('[data-side-body="settings"] [data-no-icon] .nx-side-label');
          const chevCount = document.querySelectorAll('[data-side-body="settings"] .nx-side-chev').length;
          const subCount = document.querySelectorAll('[data-side-body="settings"] .nx-side-set-sub').length;
          if (!cat || !row) return null;
          const catPad = parseFloat(getComputedStyle(cat).paddingInlineStart) || 0;
          const catLeft = cat.getBoundingClientRect().left + catPad;
          const rowLeft = row.getBoundingClientRect().left;
          const settingsEl = document.querySelector('[data-settings-modal] .settings');
          const maxW = settingsEl ? getComputedStyle(settingsEl).maxWidth : null;
          return { diff: Math.abs(rowLeft - catLeft), catLeft, rowLeft, chevCount, subCount, maxW };
        });
        check(align !== null && align.diff <= 2, 'zero ghost-gutter: iconless Settings row aligns flush with .nx-cat', align);
        check(align !== null && align.chevCount >= 5 && align.subCount >= 3, 'Settings sidebar shows v44 group subtitles and trailing chevrons', align);
        check(align !== null && align.maxW === '900px', 'desktop Settings widens to 900px at >= 1300px viewport', align);

        // Blocking #1: Settings modal MUST NEVER overlap the sidebar across default (252px), resized (320px+), and slim (60px) modes!
        const checkModalClear = async (label) => {
          const r = await page.evaluate(() => {
            const side = document.querySelector('[data-next-side]');
            const modal = document.querySelector('[data-slot="dialog-content"][data-settings-modal]');
            const gear = document.querySelector('[data-next-side] [data-next-line="settings"]');
            if (!side || !modal) return null;
            const sr = side.getBoundingClientRect();
            const mr = modal.getBoundingClientRect();
            const gr = gear?.getBoundingClientRect();
            return {
              sideW: Math.round(sr.width),
              sideRight: Math.round(sr.right),
              modalLeft: Math.round(mr.left),
              gearRight: gr ? Math.round(gr.right) : null,
              gap: Math.round(mr.left - sr.right),
            };
          });
          check(
            r !== null && r.modalLeft >= r.sideRight - 1 && (r.gearRight === null || r.modalLeft >= r.gearRight - 1),
            `desktop Settings clears sidebar cleanly (${label})`,
            r,
          );
          return r;
        };
        await checkModalClear('default 252px');

        await page.screenshot({ path: path.join(OUT, 'desktop-settings-trueblack.png') });
        await page.evaluate(() => {
          document.documentElement.dataset.theme = 'light';
          document.documentElement.dataset.preset = 'matcha';
        });
        await page.waitForTimeout(250);
        await page.screenshot({ path: path.join(OUT, 'desktop-settings-paper-light.png') });
        await page.evaluate(() => {
          document.documentElement.dataset.theme = 'dark';
          document.documentElement.dataset.preset = 'burgundy';
        });
        await page.waitForTimeout(200);

        // Test resize persistence + Settings clearance at >= 320px via localStorage + direct keyboard check when no dialog focus trap is active.
        await page.evaluate(() => { location.hash = '#/agents'; });
        await page.waitForTimeout(150);
        const resizer = page.locator('[data-side-resizer]');
        await resizer.focus();
        for (let i = 0; i < 6; i += 1) await page.keyboard.press('ArrowRight');
        await page.waitForTimeout(150);
        await page.evaluate(() => { location.hash = '#/settings'; });
        await page.locator('[data-settings-modal] .settings').waitFor({ timeout: 5000 }).catch(() => {});
        await page.waitForTimeout(150);
        const resizedR = await checkModalClear('resized 324px');
        check(resizedR !== null && resizedR.sideW >= 320, 'keyboard resizer widens sidebar to >= 320px', resizedR);

        // Slim 60px mode: verify Settings pulls in flush beside the 60px slim rail (no 176px empty gap!).
        await page.locator('[data-side-fold]').click();
        await page.waitForTimeout(200);
        const slimR = await checkModalClear('slim 60px');
        check(slimR !== null && slimR.sideW === 60 && slimR.gap <= 12, 'Settings pulls flush beside 60px slim rail with no wide gap', slimR);

        // Restore expanded 252px width before continuing 0px shift sweep.
        await page.locator('[data-side-fold]').click();
        await page.waitForTimeout(150);
        await page.evaluate(() => { location.hash = '#/agents'; });
        await page.waitForTimeout(150);
        await page.locator('[data-side-resizer]').dblclick();
        await page.waitForTimeout(150);
      }
    }
    const baseSample = samples[0];
    const maxShift = samples.reduce((acc, s) => Math.max(
      acc,
      Math.abs(s.sideW - baseSample.sideW),
      Math.abs(s.placesTop - baseSample.placesTop),
      Math.abs(s.placesH - baseSample.placesH),
      Math.abs(s.footTop - baseSample.footTop),
      Math.abs(s.footH - baseSample.footH),
    ), 0);
    check(maxShift === 0, '0 px layout shift on sidebar width, switcher, and footer across all 7 places', { maxShift, samples });
  } finally {
    child.kill();
    await ctx?.close().catch(() => {});
  }
}

async function runPhoneAnd320(browser) {
  const { base, child } = startStub();
  let ctxPhone;
  let ctx320;
  try {
    await waitUp(base);
    ctxPhone = await browser.newContext({ viewport: { width: 390, height: 844 }, isMobile: true, hasTouch: true, deviceScaleFactor: 2, colorScheme: 'dark', reducedMotion: 'reduce', locale: 'en-GB' });
    await ctxPhone.request.post(`${base}/api/auth/login/password`, { data: { username: 'qa-v2', password: 'qa-v2-password' } });
    await ctxPhone.route(/\/api\/channels(?:\?|$)/, (r) => r.fulfill({ json: { channels: SAMPLE_CHANNELS } }));

    const page = await ctxPhone.newPage();
    page.on('pageerror', (e) => check(false, `phone pageerror: ${e.message}`));
    await page.goto(`${base}/next#/agents`);
    await page.locator('[data-menu-button]').waitFor({ timeout: 20000 });
    await unlockWithPasskey(ctxPhone, page, base);
    await page.locator('[data-menu-button]').click();
    await page.locator('.nx-menu-panel [data-channel-groups]').waitFor({ timeout: 10000 });
    await page.waitForTimeout(350);

    const phoneMetrics = await page.evaluate(() => {
      const panel = document.querySelector('.nx-menu-panel');
      const rows = [...panel.querySelectorAll('.nx-side-line, .nx-side-foot button, .nx-side-foot a, .nx-side-close, .nx-side-brand')].filter((e) => e.getClientRects().length > 0);
      const small = rows.filter((e) => e.getBoundingClientRect().height < 47.5).map((e) => `${e.dataset.nextLine || e.className}:${Math.round(e.getBoundingClientRect().height)}`);
      const overflow = document.documentElement.scrollWidth - window.innerWidth;
      const groups = panel.querySelectorAll('[data-channel-type]').length;
      const avatar = panel.querySelector('.nx-side-foot .nx-side-account-avatar');
      const acctName = panel.querySelector('.nx-side-foot .nx-side-account-name');
      const avatarCenterDiff = avatar && acctName
        ? Math.abs((avatar.getBoundingClientRect().left + avatar.getBoundingClientRect().width / 2) - (acctName.getBoundingClientRect().left + acctName.getBoundingClientRect().width / 2))
        : null;
      return { small, overflow, groups, avatarCenterDiff, hasDiaryLeak: panel.innerText.includes('daily-diary') || panel.innerText.includes('private-notes') };
    });
    check(phoneMetrics.overflow <= 0, 'phone 390x844 sheet has 0 horizontal overflow', phoneMetrics.overflow);
    check(phoneMetrics.small.length === 0, 'phone 390x844 sheet targets are >= 48 px tall', phoneMetrics.small);
    check(phoneMetrics.avatarCenterDiff !== null && phoneMetrics.avatarCenterDiff <= 2, 'phone 390x844 footer avatar centered over account label (<= 2 px)', phoneMetrics.avatarCenterDiff);
    check(phoneMetrics.groups === 5 && !phoneMetrics.hasDiaryLeak, 'phone sheet shows 5 channel groups and 0 Diary leaks', phoneMetrics);
    await page.screenshot({ path: path.join(OUT, 'phone-sheet-novie-trueblack.png') });

    await page.evaluate(() => {
      document.documentElement.dataset.theme = 'light';
      document.documentElement.dataset.preset = 'matcha';
    });
    await page.waitForTimeout(300);
    await page.screenshot({ path: path.join(OUT, 'phone-sheet-novie-paper-light.png') });

    // 320x568 de-DE 200%
    ctx320 = await browser.newContext({ viewport: { width: 320, height: 568 }, isMobile: true, hasTouch: true, deviceScaleFactor: 2, colorScheme: 'dark', reducedMotion: 'reduce', locale: 'de-DE' });
    await ctx320.request.post(`${base}/api/auth/login/password`, { data: { username: 'qa-v2', password: 'qa-v2-password' } });
    await ctx320.route(/\/api\/channels(?:\?|$)/, (r) => r.fulfill({ json: { channels: SAMPLE_CHANNELS } }));
    const p320 = await ctx320.newPage();
    p320.on('pageerror', (e) => check(false, `320 pageerror: ${e.message}`));
    await p320.goto(`${base}/next#/agents`);
    await p320.locator('[data-menu-button]').waitFor({ timeout: 20000 });
    await p320.evaluate(() => { document.documentElement.style.fontSize = '200%'; });
    await p320.waitForTimeout(250);
    await p320.locator('[data-menu-button]').click();
    await p320.waitForTimeout(400);
    const overflow320 = await p320.evaluate(() => {
      const panel = document.querySelector('.nx-menu-panel');
      const avatar = panel?.querySelector('.nx-side-foot .nx-side-account-avatar');
      const acctName = panel?.querySelector('.nx-side-foot .nx-side-account-name');
      const avatarCenterDiff = avatar && acctName
        ? Math.abs((avatar.getBoundingClientRect().left + avatar.getBoundingClientRect().width / 2) - (acctName.getBoundingClientRect().left + acctName.getBoundingClientRect().width / 2))
        : null;
      return { overflow: document.documentElement.scrollWidth - window.innerWidth, avatarCenterDiff };
    });
    check(overflow320.overflow <= 0, '320x568 de-DE 200% phone sheet has 0 horizontal overflow', overflow320.overflow);
    check(overflow320.avatarCenterDiff !== null && overflow320.avatarCenterDiff <= 2, '320x568 de-DE 200% footer avatar centered over account label (<= 2 px)', overflow320.avatarCenterDiff);
    await p320.screenshot({ path: path.join(OUT, 'phone-320-de-200-sheet.png') });
  } finally {
    child.kill();
    await ctxPhone?.close().catch(() => {});
    await ctx320?.close().catch(() => {});
  }
}

(async () => {
  fs.mkdirSync(OUT, { recursive: true });
  const browser = await chromium.launch(process.env.QA_CHROME_PATH ? { executablePath: process.env.QA_CHROME_PATH } : {});
  try {
    await Promise.all([runDesktop(browser), runPhoneAnd320(browser)]);
  } finally {
    await browser.close();
  }
  console.log(`${passed} passed, ${failed} failed`);
  process.exit(failed ? 1 : 0);
})();
