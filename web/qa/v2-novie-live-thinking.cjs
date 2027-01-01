#!/usr/bin/env node
// Chromium QA for Stage 2 Points #5-#7 (NV-1, NV-2, NV-3):
// Live status line readability/contrast (>=7:1 Dark trueBlack & Paper light, 0 animation, 0 Paper-light glow),
// thinking picture canvas on her page & Tasks/task pages, privacy clearing (private/sleep/Stop/Diary),
// and zero console/page errors or HTML injection.
// Sizes: 390x844 (dark & light), 1440x900 (dark), 320x568 de-DE 200% (dark).
'use strict';
const fs = require('node:fs');
const path = require('node:path');
const { spawn } = require('node:child_process');
const { takePort } = require('./ports.cjs');

const ROOT = path.resolve(__dirname, '..');
const DIST = path.resolve(process.env.QA_DIST || path.join(ROOT, 'dist'));
const OUT = path.resolve(process.env.QA_SHOTS || path.join(ROOT, 'qa-out', 'v2-novie-live-thinking'));
const { chromium } = require(process.env.PLAYWRIGHT_MODULE || 'playwright');

let passed = 0;
let failed = 0;
const check = (ok, what, seen) => {
  if (ok) passed += 1;
  else failed += 1;
  console.log(`${ok ? 'PASS' : 'FAIL'}: ${what}${ok || seen === undefined ? '' : ` (${JSON.stringify(seen)})`}`);
  return ok;
};
const wait = (ms) => new Promise((r) => { setTimeout(r, ms); });

const parseRgb = (s) => {
  const m = /rgba?\(\s*([\d.]+)[,\s]+([\d.]+)[,\s]+([\d.]+)(?:[,\s/]+([\d.]+))?\s*\)/.exec(String(s || ''));
  if (!m) return null;
  return [Number(m[1]), Number(m[2]), Number(m[3]), m[4] === undefined ? 1 : Number(m[4])];
};
const lum = ([r, g, b]) => {
  const c = [r, g, b].map((v) => {
    const x = v / 255;
    return x <= 0.03928 ? x / 12.92 : Math.pow((x + 0.055) / 1.055, 2.4);
  });
  return 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2];
};
const contrast = (fg, bg) => {
  const l1 = lum(fg), l2 = lum(bg);
  return (Math.max(l1, l2) + 0.05) / (Math.min(l1, l2) + 0.05);
};

const SIZES = [
  { name: '390-dark', w: 390, h: 844, locale: 'en-GB', phone: true, light: false, letters: 0 },
  { name: '390-light', w: 390, h: 844, locale: 'en-GB', phone: true, light: true, letters: 0 },
  { name: '1440-dark', w: 1440, h: 900, locale: 'en-GB', phone: false, light: false, letters: 0 },
  { name: '320-de-200', w: 320, h: 568, locale: 'de-DE', phone: true, light: false, letters: 200 },
];

async function unlockNovie(ctx, page, base) {
  const door = async (set) => (await fetch(`${base}/api/qa-novie-tab`, {
    method: 'POST',
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify(set ? { set } : {}),
  })).json();
  const cdp = await ctx.newCDPSession(page);
  const { key } = await door();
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
  await page.goto(`${base}/ui-next.html#/agents`);
  const unlock = page.locator('[data-novie-unlock]');
  const box = page.locator('[data-novie-box]');
  await unlock.or(box).first().waitFor({ timeout: 15000 });
  if (await unlock.count()) await unlock.first().click({ timeout: 4000 }).catch(() => {});
  await box.waitFor({ timeout: 15000 });
  return door;
}

async function runSize(browser, how) {
  const port = takePort();
  const base = `http://localhost:${port}`;
  const child = spawn(process.execPath, [path.join(__dirname, 'v2-stub-server.cjs'), String(port)], {
    env: { ...process.env, QA_DIST: DIST, QA_NOVIE_TAB: '1', QA_TRY_NEW: '1', QA_NEXT: '1' },
    stdio: 'ignore',
  });
  let ctx, page;
  try {
    for (let i = 0; i < 120; i += 1) {
      try { if ((await fetch(`${base}/api/ready`)).status < 500) break; } catch { /* wait */ }
      await wait(100);
    }
    ctx = await browser.newContext({
      viewport: { width: how.w, height: how.h },
      isMobile: how.phone,
      hasTouch: how.phone,
      colorScheme: how.light ? 'light' : 'dark',
      locale: how.locale,
      deviceScaleFactor: 2,
    });
    if (!(await ctx.request.post(`${base}/api/auth/login/password`, { data: { username: 'qa-v2', password: 'qa-v2-password' } })).ok()) {
      throw new Error('login failed');
    }
    await ctx.request.put(`${base}/api/account/preferences`, { data: { locale: how.locale } });
    const { user } = await (await ctx.request.get(`${base}/api/auth/session`)).json();
    await ctx.addInitScript(({ id, light, letters }) => {
      try {
        if (id) localStorage.setItem(`noevia.v2.tryNew.tasks.${id}`, 'true');
        localStorage.setItem('noevia.v2.themeNext', JSON.stringify(light ? 'light' : 'dark'));
        localStorage.setItem('noevia.v2.trueBlack', JSON.stringify(!light));
        localStorage.setItem('noevia.v2.movingBackgroundNext', JSON.stringify(true));
        localStorage.setItem('noevia.v2.movingBackground', JSON.stringify(true));
      } catch { /* ignore */ }
      if (letters) {
        const set = () => { document.documentElement.style.fontSize = `${letters}%`; };
        if (document.documentElement) set(); else document.addEventListener('DOMContentLoaded', set);
      }
    }, { id: user?.id ?? '', light: how.light, letters: how.letters });

    page = await ctx.newPage();
    page.setDefaultTimeout(12000);
    const errors = [];
    page.on('pageerror', (e) => errors.push(e.message));

    const startMs = new Date(2026, 11, 31, 9, 42, 0).getTime();
    let currentDoing = {
      kind: 'elsewhere',
      words: 'Reading notes',
      done: null,
      of: null,
      since: startMs,
      step: 'reading',
      where: 'tab',
      thread: null,
      outline: { parts: [{ p: [[-40, -20], [40, -20], [40, 20], [-40, 20]], close: true, a: 0.9, move: 'bob' }] },
    };
    let currentMood = 'awake';
    let currentWakes = null;
    await page.route('**/api/novie-tab/status', async (route) => {
      const resp = await route.fetch();
      const body = await resp.json();
      if (!body || body.unlocked !== true) {
        await route.fulfill({ response: resp, json: body });
        return;
      }
      await route.fulfill({
        response: resp,
        json: {
          ...body,
          novie: currentMood,
          wakes: currentWakes,
          doing: currentDoing,
        },
      });
    });

    const door = await unlockNovie(ctx, page, base);
    await wait(500);

    // 1) Active non-private round: localized live line shows honest start time + her words, zero animation, >=7:1 contrast, 0 Paper-light glow, non-empty canvas
    const liveLoc = page.locator('[data-novie-live-line="working"]');
    await liveLoc.waitFor({ timeout: 10000 });
    const info = await page.evaluate(() => {
      const el = document.querySelector('[data-novie-live-line]');
      const slot = document.querySelector('[data-novie-live-line-slot]');
      const scroll = document.querySelector('.nt-scroll');
      if (!el) return null;
      const cs = getComputedStyle(el);
      let bg = null;
      let node = el;
      while (node && node !== document.documentElement) {
        const c = getComputedStyle(node).backgroundColor;
        if (c && c !== 'rgba(0, 0, 0, 0)' && c !== 'transparent') { bg = c; break; }
        node = node.parentElement;
      }
      if (!bg) {
        const bodyBg = getComputedStyle(document.body).backgroundColor;
        const htmlBg = getComputedStyle(document.documentElement).backgroundColor;
        bg = (bodyBg && bodyBg !== 'rgba(0, 0, 0, 0)' && bodyBg !== 'transparent') ? bodyBg : htmlBg;
      }
      const canvases = [...document.querySelectorAll('canvas')];
      let drawnDots = 0;
      for (const c of canvases) {
        if (c.width > 0 && c.height > 0) {
          const ctx2d = c.getContext('2d');
          if (ctx2d) {
            const data = ctx2d.getImageData(0, 0, c.width, c.height).data;
            for (let i = 3; i < data.length; i += 64) {
              if (data[i] > 10) { drawnDots += 1; break; }
            }
          }
        }
      }
      return {
        text: el.textContent,
        color: cs.color,
        bg,
        textShadow: cs.textShadow,
        animationName: cs.animationName,
        transitionDuration: cs.transitionDuration,
        slotHeight: slot ? Math.round(slot.getBoundingClientRect().height * 100) / 100 : -1,
        scrollTopPx: scroll ? Math.round(scroll.getBoundingClientRect().top * 100) / 100 : -1,
        overflow: document.documentElement.scrollWidth > window.innerWidth + 1,
        hasCanvas: canvases.length > 0,
        canvasDrawn: drawnDots > 0,
        xss: window.__xss,
        scriptInjected: document.querySelectorAll('.nt script, [data-novie-live-line] svg').length,
      };
    });

    const expectRe = how.locale === 'de-DE'
      ? /Novie arbeitet seit \d{2}:\d{2}/
      : /Novie is working, since \d{2}:\d{2}/;
    check(Boolean(info && expectRe.test(info.text) && info.text.includes('Reading notes')), `${how.name}: live line shows localized honest start time + words`, info?.text);
    if (how.locale === 'de-DE') {
      check(Boolean(info && !info.text.includes('Novie is working')), `${how.name}: German locale has zero English live line fallback`, info?.text);
    }
    const fg = parseRgb(info?.color), bg = parseRgb(info?.bg);
    const ratio = fg && bg ? contrast(fg, bg) : 0;
    check(ratio >= 7, `${how.name}: live line contrast >= 7:1 (${ratio.toFixed(2)}:1)`, { color: info?.color, bg: info?.bg });
    check(info?.animationName === 'none', `${how.name}: live line has zero CSS animation`, info?.animationName);
    check(info?.transitionDuration === '0s', `${how.name}: live line has zero transition duration`, info?.transitionDuration);
    if (how.light) {
      check(info?.textShadow === 'none', `${how.name}: Paper light has zero glow on live line`, info?.textShadow);
    }
    if (how.letters) {
      // At 200% font size (root > 20px), NovieDots intentionally sets picture height to 0 so text stays unobstructed.
      check(info?.hasCanvas === true, `${how.name}: thinking picture canvas mounted (dots height intentionally 0 at ${how.letters}%)`);
    } else {
      check(info?.hasCanvas === true && info?.canvasDrawn === true, `${how.name}: thinking picture canvas mounted with rendered dots`, { hasCanvas: info?.hasCanvas, canvasDrawn: info?.canvasDrawn });
    }
    check(!info?.overflow, `${how.name}: zero horizontal overflow`);
    check(info?.xss === undefined && info?.scriptInjected === 0, `${how.name}: zero script/SVG injection`);
    const baselineScrollTop = info?.scrollTopPx ?? -1;

    fs.mkdirSync(OUT, { recursive: true });
    await page.screenshot({ path: path.join(OUT, `live-${how.name}.png`) });

    // 1b) Adversarial XSS outline payload must NEVER execute or inject DOM nodes
    currentDoing = {
      kind: 'elsewhere',
      words: 'Reading notes',
      done: null,
      of: null,
      since: startMs,
      step: 'reading',
      where: 'tab',
      thread: null,
      outline: '<script>window.__xss=1</script><svg onload="window.__xss=2"></svg>',
    };
    await page.evaluate(() => { window.dispatchEvent(new Event('focus')); });
    await wait(400);
    const xssCheck = await page.evaluate(() => ({ xss: window.__xss, scripts: document.querySelectorAll('.nt script').length }));
    check(xssCheck.xss === undefined && xssCheck.scripts === 0, `${how.name}: adversarial outline rejected with zero XSS`, xssCheck);

    // 2) Private round -> live line MUST disappear completely with 0 px vertical layout shift!
    currentDoing = { kind: 'own', words: 'Private thought', done: null, of: null, since: startMs, step: 'thinking', where: null, thread: null };
    await page.evaluate(() => { window.dispatchEvent(new Event('focus')); });
    await wait(600);
    await page.reload();
    await page.locator('[data-novie-box]').waitFor({ timeout: 15000 }).catch(async () => {
      const unlock = page.locator('[data-novie-unlock]');
      if (await unlock.count()) await unlock.first().click({ timeout: 4000 }).catch(() => {});
      await page.locator('[data-novie-box]').waitFor({ timeout: 15000 });
    });
    await wait(400);
    const privState = await page.evaluate(() => {
      const scroll = document.querySelector('.nt-scroll');
      const slot = document.querySelector('[data-novie-live-line-slot]');
      return {
        liveCount: document.querySelectorAll('[data-novie-live-line]').length,
        slotMode: slot?.getAttribute('data-novie-live-line-slot'),
        slotHeight: slot ? Math.round(slot.getBoundingClientRect().height * 100) / 100 : -1,
        scrollTopPx: scroll ? Math.round(scroll.getBoundingClientRect().top * 100) / 100 : -1,
      };
    });
    check(privState.liveCount === 0 && privState.slotMode === 'empty', `${how.name}: private round hides live line completely`, privState);
    if (how.letters) {
      check(privState.slotHeight >= 44, `${how.name}: reserved live line slot stays non-collapsed when hidden (${privState.slotHeight}px)`, privState);
    } else if (baselineScrollTop >= 0 && privState.scrollTopPx >= 0) {
      const delta = Math.abs(privState.scrollTopPx - baselineScrollTop);
      check(delta <= 0.5, `${how.name}: 0 px vertical layout shift when private round hides live line (delta=${delta}px)`, { baselineScrollTop, privScrollTop: privState.scrollTopPx });
    }

    // 3) Sleep hour -> live line MUST stay hidden with 0 px vertical layout shift!
    currentMood = 'asleep';
    currentWakes = new Date(Date.now() + 3600_000).toISOString();
    currentDoing = null;
    await page.reload();
    await page.locator('[data-novie-box]').waitFor({ timeout: 15000 }).catch(async () => {
      const unlock = page.locator('[data-novie-unlock]');
      if (await unlock.count()) await unlock.first().click({ timeout: 4000 }).catch(() => {});
      await page.locator('[data-novie-box]').waitFor({ timeout: 15000 });
    });
    await wait(400);
    const sleepState = await page.evaluate(() => {
      const scroll = document.querySelector('.nt-scroll');
      const slot = document.querySelector('[data-novie-live-line-slot]');
      return {
        liveCount: document.querySelectorAll('[data-novie-live-line]').length,
        slotHeight: slot ? Math.round(slot.getBoundingClientRect().height * 100) / 100 : -1,
        scrollTopPx: scroll ? Math.round(scroll.getBoundingClientRect().top * 100) / 100 : -1,
      };
    });
    check(sleepState.liveCount === 0, `${how.name}: sleep hour hides live line completely`);
    if (how.letters) {
      check(sleepState.slotHeight >= 44, `${how.name}: reserved live line slot stays non-collapsed during sleep hour (${sleepState.slotHeight}px)`, sleepState);
    } else if (baselineScrollTop >= 0 && sleepState.scrollTopPx >= 0) {
      const delta = Math.abs(sleepState.scrollTopPx - baselineScrollTop);
      check(delta <= 0.5, `${how.name}: 0 px vertical layout shift during sleep hour (delta=${delta}px)`, { baselineScrollTop, sleepScrollTop: sleepState.scrollTopPx });
    }

    // 4) Tasks page with a real active helper/agent task (`why: 'helpers'`, `step: 'reading'`) -> then stopped transition
    if (how.name === '390-dark' || how.name === '1440-dark') {
      currentMood = 'awake';
      currentWakes = null;
      currentDoing = null;
      const seeded = await door({
        tasks: [
          ['add', 'Helper reading draft'],
          ['is', 'Helper reading draft', 'working', { why: 'helpers', step: 'reading' }],
        ],
      });
      const taskId = seeded.tasks?.[0]?.task;
      if (!taskId) throw new Error(`Failed to seed helper task: ${JSON.stringify(seeded.tasks)}`);
      const seenReqs = [];
      page.on('request', (r) => { if (r.url().includes('novie-tab')) seenReqs.push(`${r.method()} ${new URL(r.url()).pathname}${new URL(r.url()).search}`); });
      await page.goto('about:blank');
      await page.goto(`${base}/ui-next.html#/agents/our-tasks`);
      await page.locator(`[data-task="${taskId}"]`).waitFor({ timeout: 10000 }).catch(async () => {
        const unlock = page.locator('[data-novie-unlock]');
        if (await unlock.count()) await unlock.first().click({ timeout: 4000 }).catch(() => {});
        await page.locator(`[data-task="${taskId}"]`).waitFor({ timeout: 10000 }).catch(async (err) => {
          const diag = await page.evaluate(() => ({ url: location.href, text: (document.body.innerText || '').slice(0, 400) })).catch(() => ({}));
          console.log('DIAG tasks wait failed:', JSON.stringify({ diag, seenReqs, errors }));
          throw err;
        });
      });
      await wait(400);
      const taskCanvasOk = await page.evaluate(() => {
        const cs = [...document.querySelectorAll('canvas')];
        return cs.some((c) => {
          if (!c.width || !c.height) return false;
          const ctx2d = c.getContext('2d');
          if (!ctx2d) return false;
          const data = ctx2d.getImageData(0, 0, c.width, c.height).data;
          for (let i = 3; i < data.length; i += 64) if (data[i] > 10) return true;
          return false;
        });
      });
      check(taskCanvasOk, `${how.name}: Tasks page renders non-empty thinking picture canvas for active helper task`);
      await page.screenshot({ path: path.join(OUT, `tasks-${how.name}.png`) });
      await page.evaluate((id) => { location.hash = `#/agents/our-tasks/${id}`; }, taskId);
      await wait(400);
      check(await page.locator('canvas').count() > 0, `${how.name}: individual task page renders thinking picture canvas for active helper task`);

      // Stop the task and verify UI leaves active working state (no stale working/outline state)
      await door({ tasks: [['is', 'Helper reading draft', 'stopped']] });
      await page.goto(`${base}/ui-next.html#/agents/our-tasks/${taskId}`);
      await page.locator('[data-next-task="here"][data-state="stopped"]').waitFor({ timeout: 10000 });
      await wait(400);
      check(await page.locator('[data-next-task="here"][data-state="stopped"]').count() === 1, `${how.name}: stopped task clears active working state`);
    }

    // 5) Diary route -> live line MUST stay hidden!
    currentMood = 'awake';
    currentWakes = null;
    currentDoing = { kind: 'elsewhere', words: 'Should hide in Diary', done: null, of: null, since: startMs, step: 'reading', where: 'tab', thread: null };
    await page.evaluate(() => { location.hash = '#/diary'; });
    await wait(400);
    check(await page.locator('[data-novie-live-line]').count() === 0, `${how.name}: Diary route hides live line completely`);

    check(errors.length === 0, `${how.name}: zero page errors`, errors);
  } finally {
    await ctx?.close().catch(() => {});
    child.kill('SIGKILL');
  }
}

(async () => {
  const exec = process.env.QA_CHROME_PATH && process.env.QA_CHROME_PATH !== 'none' ? process.env.QA_CHROME_PATH : undefined;
  const browser = await chromium.launch({ headless: true, executablePath: exec });
  try {
    for (const s of SIZES) await runSize(browser, s);
  } finally {
    await browser.close();
  }
  console.log(`\nSummary: ${passed} passed, ${failed} failed`);
  process.exit(failed ? 1 : 0);
})().catch((err) => {
  console.error(err);
  process.exit(1);
});
