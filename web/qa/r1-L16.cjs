#!/usr/bin/env node
// Focused Playwright QA for Loop 16 (r1/l16-logo-fade):
// Proves against the REAL built /next page (no injected style overrides) that:
//   - All three <g class="nx-lit-*"> SVG groups exist and keep exact === DOM node identity across all 8 data-lit combos
//   - Opacity transitions over 300ms CSS ease (var(--nx-dur-lit, 300ms) ease)
//   - At 150ms midpoint, fading opacity is strictly between 0 and 1 for every light (both on and off)
//   - Reduced motion (OS prefers-reduced-motion: reduce AND app data-motion="reduce") snaps immediately (0s)
//   - Pending protection ([data-approval="open"], [data-novie-ask], [data-armed]) snaps immediately (0s)
'use strict';
const path = require('node:path');
const { spawn } = require('node:child_process');
const { takePort } = require('./ports.cjs');

const DIST = path.resolve(process.env.QA_DIST || path.join(__dirname, '..', 'dist'));
const { chromium } = require(process.env.PLAYWRIGHT_MODULE || 'playwright');

let passed = 0;
let failed = 0;
const check = (ok, label, detail) => {
  if (ok) passed += 1; else failed += 1;
  console.log(`${ok ? 'PASS' : 'FAIL'}: ${label}${detail === undefined ? '' : ` ${JSON.stringify(detail)}`}`);
};

async function stub() {
  const port = takePort();
  const child = spawn(process.execPath, [path.join(__dirname, 'v2-stub-server.cjs'), String(port)], {
    env: { ...process.env, QA_DIST: DIST, AGENTS_BACKEND: '1', QA_AGENT_STATES: '1', QA_CODE: '1', QA_TRY_NEW: '1', QA_NEXT: '1', QA_NOVIE_TAB: '1', QA_NOVIE_SCREEN: 'live' },
    stdio: 'ignore',
  });
  const base = `http://localhost:${port}`;
  for (let i = 0; i < 300; i += 1) {
    try { if ((await fetch(`${base}/api/ready`)).status < 500) return { child, base }; } catch { /* wait */ }
    await new Promise((r) => setTimeout(r, 100));
  }
  child.kill();
  throw new Error('stub server did not start');
}

const COMBOS = [
  [false, false, false],
  [true, false, false],
  [true, true, false],
  [true, true, true],
  [false, true, true],
  [false, false, true],
  [true, false, true],
  [false, true, false],
  [false, false, false],
];

(async () => {
  const { child, base } = await stub();
  const browser = await chromium.launch(process.env.QA_CHROME_PATH ? { executablePath: process.env.QA_CHROME_PATH } : {});
  try {
    await fetch(`${base}/api/auth/login/password`, {
      method: 'POST',
      headers: { 'content-type': 'application/json' },
      body: JSON.stringify({ username: 'qa-v2', password: 'qa-v2-password' }),
    });
    const ctx = await browser.newContext({ viewport: { width: 390, height: 844 }, deviceScaleFactor: 2, colorScheme: 'dark' });
    await ctx.addInitScript(() => {
      try { localStorage.setItem('noevia.v2.themeNext', JSON.stringify('dark')); } catch { /* ignore */ }
    });
    const page = await ctx.newPage();
    page.on('pageerror', (e) => check(false, 'pageerror', String(e).slice(0, 180)));

    await page.goto(`${base}/next#/agents`);
    await page.waitForSelector('html[data-front="next"] .nx-mark-button .nx-logo', { state: 'visible', timeout: 15000 });
    await page.waitForFunction(() => [...document.styleSheets].some((s) => {
      try { return [...s.cssRules].some((r) => String(r.cssText).includes('nx-lit-working')); } catch { return false; }
    }), { timeout: 15000 });
    await page.waitForTimeout(300);

    // 1. Verify all 3 <g class="nx-lit-*"> groups exist on the real mounted NextLogo SVG and save references.
    const init = await page.evaluate(() => {
      const svg = document.querySelector('.nx-mark-button .nx-logo');
      if (!svg) return { ok: false, reason: 'no .nx-logo' };
      const w = svg.querySelector('.nx-lit-working');
      const n = svg.querySelector('.nx-lit-needs');
      const r = svg.querySelector('.nx-lit-ready');
      window.__r1L16 = { svg, w, n, r };
      const cs = w ? getComputedStyle(w) : null;
      return {
        ok: !!(w && n && r),
        hasW: !!w,
        hasN: !!n,
        hasR: !!r,
        dataLit: svg.getAttribute('data-lit'),
        transitionProperty: cs?.transitionProperty,
        transitionDuration: cs?.transitionDuration,
        transitionTimingFunction: cs?.transitionTimingFunction,
      };
    });
    check(init.ok, 'all 3 <g class="nx-lit-*"> nodes mounted in built /next NextLogo', init);
    if (!init.ok) {
      throw new Error('Cannot proceed with transition checks: missing <g class="nx-lit-*"> nodes');
    }
    check(init.transitionProperty?.includes('opacity'), 'transition-property includes opacity', init.transitionProperty);
    check(init.transitionDuration === '0.3s' || init.transitionDuration?.split(',').every((v) => v.trim() === '0.3s'), 'transition-duration is 300ms (0.3s)', init.transitionDuration);
    check(init.transitionTimingFunction === 'ease' || init.transitionTimingFunction?.split(',').every((v) => v.trim() === 'ease'), 'transition-timing-function is ease', init.transitionTimingFunction);

    // 2. Drive all 8 combinations via data-lit on the exact live <svg class="nx-logo">, checking node identity + 150ms midpoint!
    for (const [w, n, r] of COMBOS) {
      const token = [w && 'working', n && 'needs', r && 'ready'].filter(Boolean).join(' ');
      const step = await page.evaluate(async ({ token, w, n, r }) => {
        const ref = window.__r1L16;
        const beforeOp = {
          working: Number(getComputedStyle(ref.w).opacity),
          needs: Number(getComputedStyle(ref.n).opacity),
          ready: Number(getComputedStyle(ref.r).opacity),
        };
        if (token) ref.svg.setAttribute('data-lit', token);
        else ref.svg.removeAttribute('data-lit');
        // Pause active CSS transitions at exact 150ms midpoint using Web Animations API (fallback to waiting 150ms).
        getComputedStyle(ref.w).opacity; // force style flush
        const anims = ref.svg.getAnimations({ subtree: true }).filter((a) => a instanceof CSSTransition && a.transitionProperty === 'opacity');
        for (const a of anims) {
          a.pause();
          a.currentTime = 150;
        }
        const midOp = {
          working: Number(getComputedStyle(ref.w).opacity),
          needs: Number(getComputedStyle(ref.n).opacity),
          ready: Number(getComputedStyle(ref.r).opacity),
        };
        for (const a of anims) {
          a.currentTime = 300;
          a.finish();
        }
        const endOp = {
          working: Number(getComputedStyle(ref.w).opacity),
          needs: Number(getComputedStyle(ref.n).opacity),
          ready: Number(getComputedStyle(ref.r).opacity),
        };
        const same = {
          working: ref.svg.querySelector('.nx-lit-working') === ref.w,
          needs: ref.svg.querySelector('.nx-lit-needs') === ref.n,
          ready: ref.svg.querySelector('.nx-lit-ready') === ref.r,
        };
        return { token: token || '(none)', beforeOp, midOp, endOp, same, animCount: anims.length };
      }, { token, w, n, r });

      check(step.same.working && step.same.needs && step.same.ready, `combo ${step.token}: same 3 <g> node identities`, step.same);
      for (const [k, target] of [['working', w ? 1 : 0], ['needs', n ? 1 : 0], ['ready', r ? 1 : 0]]) {
        check(step.endOp[k] === target, `combo ${step.token}: ${k} settled opacity === ${target}`, step.endOp[k]);
        if (Math.abs(step.beforeOp[k] - target) > 0.9) {
          const mid = step.midOp[k];
          check(mid > 0.05 && mid < 0.95, `combo ${step.token}: ${k} 150ms midpoint strictly between 0 and 1`, { from: step.beforeOp[k], mid, to: target });
        }
      }
    }

    // 3. Reduced motion: app data-motion="reduce" snaps cleanly.
    const appRM = await page.evaluate(() => {
      const ref = window.__r1L16;
      document.documentElement.dataset.motion = 'reduce';
      ref.svg.removeAttribute('data-lit');
      const dur0 = getComputedStyle(ref.w).transitionDuration;
      ref.svg.setAttribute('data-lit', 'working needs ready');
      const op = { w: Number(getComputedStyle(ref.w).opacity), n: Number(getComputedStyle(ref.n).opacity), r: Number(getComputedStyle(ref.r).opacity) };
      ref.svg.removeAttribute('data-lit');
      delete document.documentElement.dataset.motion;
      return { dur0, op };
    });
    check(appRM.dur0 === '0s' && appRM.op.w === 1 && appRM.op.n === 1 && appRM.op.r === 1, 'app data-motion="reduce" snaps cleanly', appRM);

    // 4. Reduced motion: OS prefers-reduced-motion: reduce snaps cleanly.
    await page.emulateMedia({ reducedMotion: 'reduce' });
    const osRM = await page.evaluate(() => {
      const ref = window.__r1L16;
      const dur0 = getComputedStyle(ref.w).transitionDuration;
      ref.svg.setAttribute('data-lit', 'working needs ready');
      const op = { w: Number(getComputedStyle(ref.w).opacity), n: Number(getComputedStyle(ref.n).opacity), r: Number(getComputedStyle(ref.r).opacity) };
      ref.svg.removeAttribute('data-lit');
      return { dur0, op };
    });
    check(osRM.dur0 === '0s' && osRM.op.w === 1 && osRM.op.n === 1 && osRM.op.r === 1, 'OS prefers-reduced-motion: reduce snaps cleanly', osRM);
    await page.emulateMedia({ reducedMotion: 'no-preference' });

    // 5. Pending protection: [data-approval="open"], [data-novie-ask], [data-armed] snap cleanly.
    for (const [label, attr, val] of [
      ['data-approval="open"', 'data-approval', 'open'],
      ['data-novie-ask', 'data-novie-ask', '1'],
      ['data-armed', 'data-armed', '1'],
    ]) {
      const res = await page.evaluate(({ attr, val }) => {
        const ref = window.__r1L16;
        const guard = document.createElement('div');
        guard.setAttribute(attr, val);
        document.body.append(guard);
        const dur0 = getComputedStyle(ref.w).transitionDuration;
        ref.svg.setAttribute('data-lit', 'working needs ready');
        const op = { w: Number(getComputedStyle(ref.w).opacity), n: Number(getComputedStyle(ref.n).opacity), r: Number(getComputedStyle(ref.r).opacity) };
        const animCount = ref.svg.getAnimations({ subtree: true }).filter((a) => a instanceof CSSTransition).length;
        ref.svg.removeAttribute('data-lit');
        guard.remove();
        return { dur0, op, animCount };
      }, { attr, val });
      check(res.dur0 === '0s' && res.animCount === 0 && res.op.w === 1 && res.op.n === 1 && res.op.r === 1, `pending guard ${label} snaps cleanly`, res);
    }

    await ctx.close();
  } finally {
    await browser.close();
    child.kill();
  }
  console.log(`r1-L16 SUMMARY: ${passed} passed, ${failed} failed`);
  process.exit(failed ? 1 : 0);
})();
