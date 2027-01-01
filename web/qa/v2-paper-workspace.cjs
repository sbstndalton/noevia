#!/usr/bin/env node
// Chromium QA for Round 1 L36 (Paper light zero-glow & contrast) + L33 (Projects, Spaces, Assistants, Models & menu sheets).
// Verifies the real built /ui-next.html page using localStorage key noevia.v2.themeNext (confirms light mode is genuinely light!).
'use strict';
const fs = require('node:fs');
const path = require('node:path');
const { spawn } = require('node:child_process');
const { takePort } = require('./ports.cjs');

const DIST = path.resolve(process.env.QA_DIST || path.join(__dirname, '..', 'dist'));
const OUT = path.resolve(process.env.QA_SHOTS || path.join(__dirname, '..', '..', 'reports', 'paper-workspace-qa'));
const { chromium } = require(process.env.PLAYWRIGHT_MODULE || 'playwright-core');

const PROFILES = [
  { id: 'paper-light', theme: 'light', preset: 'burgundy', nxOwn: null, oled: false, glowMore: true },
  { id: 'burgundy-light', theme: 'light', preset: 'burgundy', nxOwn: null, oled: false, glowMore: false },
  { id: 'slate-light', theme: 'light', preset: 'slate', nxOwn: null, oled: false, glowMore: true },
  { id: 'own-light', theme: 'light', preset: 'burgundy', nxOwn: '#2f7d5b', oled: false, glowMore: true },
  { id: 'burgundy-dark', theme: 'dark', preset: 'burgundy', nxOwn: null, oled: true, glowMore: false },
  { id: 'slate-dark', theme: 'dark', preset: 'slate', nxOwn: null, oled: true, glowMore: false },
  { id: 'graphite-dark', theme: 'dark', preset: 'graphite', nxOwn: null, oled: true, glowMore: false },
];

const ROOMS = [
  { id: 'projects', hash: '#/projects', wait: '[data-column="page"] h1, [data-projects-new], [data-column="page"]' },
  { id: 'spaces', hash: '#/spaces', wait: '[data-column="page"] h1, [data-spaces-new], [data-column="page"]' },
  { id: 'assistants', hash: '#/assistants', wait: '[data-column="page"] h1, [data-assistants-new], [data-column="page"]' },
  { id: 'models', hash: '#/ai', wait: '[data-models-home], [data-ai-models], main' },
];

function parseRgb(str) {
  const m = /rgba?\(([\d.]+),\s*([\d.]+),\s*([\d.]+)(?:,\s*([\d.]+))?\)/.exec(String(str || ''));
  if (!m) return null;
  return { r: Number(m[1]), g: Number(m[2]), b: Number(m[3]), a: m[4] === undefined ? 1 : Number(m[4]) };
}

function relLum({ r, g, b }) {
  const ch = (v) => {
    const x = v / 255;
    return x <= 0.03928 ? x / 12.92 : ((x + 0.055) / 1.055) ** 2.4;
  };
  return 0.2126 * ch(r) + 0.7152 * ch(g) + 0.0722 * ch(b);
}

function blend(fg, bg) {
  const a = fg.a ?? 1;
  return { r: fg.r * a + bg.r * (1 - a), g: fg.g * a + bg.g * (1 - a), b: fg.b * a + bg.b * (1 - a), a: 1 };
}

function contrast(fg, bg) {
  const l1 = relLum(fg);
  const l2 = relLum(bg);
  return (Math.max(l1, l2) + 0.05) / (Math.min(l1, l2) + 0.05);
}

async function stub() {
  const port = takePort();
  const child = spawn(process.execPath, [path.join(__dirname, 'v2-stub-server.cjs'), String(port)], {
    env: { ...process.env, QA_DIST: DIST, QA_TRY_NEW: '1', QA_NEXT: '1' },
    stdio: ['ignore', 'ignore', 'pipe'],
  });
  let stderr = '';
  child.stderr.setEncoding('utf8').on('data', (chunk) => { stderr = (stderr + chunk).slice(-4096); });
  let startupError;
  child.once('error', (err) => { startupError = err; });
  const base = `http://127.0.0.1:${port}`;
  for (let i = 0; i < 300; i += 1) {
    if (startupError || child.exitCode !== null || child.signalCode !== null) break;
    try { if ((await fetch(`${base}/api/ready`, { signal: AbortSignal.timeout(1000) })).status < 500) return { child, base }; } catch { /* wait */ }
    await new Promise((r) => setTimeout(r, 100));
  }
  child.kill();
  throw new Error(`stub server did not start: ${startupError?.message || stderr.trim() || child.signalCode || child.exitCode || 'timeout'}`);
}

async function waitPaint(page) {
  await page.waitForTimeout(350);
  await page.evaluate(() => new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r))));
}

async function measureSurface(page, expectLight) {
  return page.evaluate(({ expectLight }) => {
    const parse = (str) => {
      const m = /rgba?\(([\d.]+),\s*([\d.]+),\s*([\d.]+)(?:,\s*([\d.]+))?\)/.exec(String(str || ''));
      return m ? { r: Number(m[1]), g: Number(m[2]), b: Number(m[3]), a: m[4] === undefined ? 1 : Number(m[4]) } : null;
    };
    const lum = (c) => {
      const ch = (v) => { const x = v / 255; return x <= 0.03928 ? x / 12.92 : ((x + 0.055) / 1.055) ** 2.4; };
      return 0.2126 * ch(c.r) + 0.7152 * ch(c.g) + 0.0722 * ch(c.b);
    };
    const over = (fg, bg) => {
      const a = fg.a ?? 1;
      return { r: fg.r * a + bg.r * (1 - a), g: fg.g * a + bg.g * (1 - a), b: fg.b * a + bg.b * (1 - a), a: 1 };
    };
    const ratio = (a, b) => {
      const x = lum(a);
      const y = lum(b);
      return (Math.max(x, y) + 0.05) / (Math.min(x, y) + 0.05);
    };
    const root = document.documentElement;
    const cs = getComputedStyle(root);
    const bodyBg = parse(getComputedStyle(document.body).backgroundColor) || parse(cs.getPropertyValue('--bg')) || { r: 0, g: 0, b: 0, a: 1 };
    const effectiveBg = (el) => {
      const stack = [];
      for (let n = el; n; n = n.parentElement) {
        const c = parse(getComputedStyle(n).backgroundColor);
        if (c && c.a > 0) stack.push(c);
        if (c && c.a >= 1) break;
      }
      let out = bodyBg;
      for (let i = stack.length - 1; i >= 0; i -= 1) out = over(stack[i], out);
      return out;
    };
    const probe = document.createElement('div');
    probe.className = 'nx-card nx-card-needs';
    probe.style.position = 'absolute';
    probe.style.left = '-9999px';
    probe.innerHTML = '<h2 class="nx-heading">Heading</h2><button type="button" class="nx-btn nx-btn-main" disabled>Disabled action</button>';
    document.body.appendChild(probe);
    const beforeCs = getComputedStyle(probe, '::before');
    const cardShadow = getComputedStyle(probe).boxShadow;
    const probeH2 = probe.querySelector('h2');
    const probeBtn = probe.querySelector('button');
    const headingRatio = ratio(parse(getComputedStyle(probeH2).color), effectiveBg(probeH2));
    const btnRatio = ratio(parse(getComputedStyle(probeBtn).color), effectiveBg(probeBtn));
    const beforeOpacity = Number(beforeCs.opacity);
    const beforeBgImg = beforeCs.backgroundImage;
    probe.remove();

    // Probe a disabled brand button inside workspace chrome when present or via temporary fixture.
    const host = document.createElement('div');
    host.className = 'nxm-ground';
    host.style.position = 'absolute';
    host.style.left = '-9999px';
    host.innerHTML = '<div data-column="page"><button type="button" class="bg-brand" disabled>Save</button><button type="button" disabled>Other</button></div>';
    document.body.appendChild(host);
    const brandBtn = host.querySelector('.bg-brand');
    const otherBtn = host.querySelectorAll('button')[1];
    const wsBrandRatio = ratio(parse(getComputedStyle(brandBtn).color), effectiveBg(brandBtn));
    const wsBrandOpacity = Number(getComputedStyle(brandBtn).opacity);
    const wsOtherRatio = ratio(parse(getComputedStyle(otherBtn).color), effectiveBg(otherBtn));
    const wsOtherOpacity = Number(getComputedStyle(otherBtn).opacity);
    host.remove();

    // Check real visible card shadows & heading contrast if present.
    const realCard = document.querySelector('[data-slot="card"], .pcard, .mh-hero, .nx-card');
    const realCardShadow = realCard ? getComputedStyle(realCard).boxShadow : cardShadow;
    const realCardBgImg = realCard ? getComputedStyle(realCard).backgroundImage : 'none';
    const hasZeroZeroHalo = (sh) => {
      const raw = String(sh || '').trim();
      if (!raw || raw === 'none') return false;
      const layers = [];
      let depth = 0;
      let start = 0;
      for (let i = 0; i < raw.length; i += 1) {
        if (raw[i] === '(') depth += 1;
        else if (raw[i] === ')') depth -= 1;
        else if (raw[i] === ',' && depth === 0) {
          layers.push(raw.slice(start, i).trim());
          start = i + 1;
        }
      }
      layers.push(raw.slice(start).trim());
      return layers.some((layer) => {
        // Strip color functions (rgba(...), color(srgb ...), etc.) and "inset" so only length tokens remain.
        const lengths = layer.replace(/\b[a-z-]+\([^)]*\)/gi, '').match(/-?[\d.]+(?:px|em|rem)?/g) || [];
        const x = parseFloat(lengths[0] || '0');
        const y = parseFloat(lengths[1] || '0');
        const blur = parseFloat(lengths[2] || '0');
        return x === 0 && y === 0 && blur > 0;
      });
    };

    const out = {
      theme: root.dataset.theme || '',
      front: root.dataset.front || '',
      preset: root.dataset.preset || '',
      nxOwn: root.dataset.nxOwn || '',
      bodyBgLum: Number(lum(bodyBg).toFixed(4)),
      expectLight,
      glow: {
        r1: cs.getPropertyValue('--nx-glow-r1').trim(),
        r2: cs.getPropertyValue('--nx-glow-r2').trim(),
        halo: cs.getPropertyValue('--nx-glow-halo').trim(),
        ink: cs.getPropertyValue('--nx-glow-ink').trim(),
        nxGlow: cs.getPropertyValue('--nx-glow').trim(),
        textGlow: cs.getPropertyValue('--nx-text-glow').trim(),
        btnGlow: cs.getPropertyValue('--nx-btn-glow').trim(),
        sendGlowPct: cs.getPropertyValue('--send-glow-pct').trim(),
        ambientPct: cs.getPropertyValue('--ambient-pct').trim(),
        stateWashOpacity: beforeOpacity,
        stateWashBgImage: beforeBgImg,
        cardShadow,
        realCardShadow,
        realCardBgImg,
        cardHasGlowHalo: hasZeroZeroHalo(cardShadow) || hasZeroZeroHalo(realCardShadow),
      },
      contrast: {
        headingRatio: Number(headingRatio.toFixed(2)),
        nxBtnDisabledRatio: Number(btnRatio.toFixed(2)),
        wsBrandDisabledRatio: Number(wsBrandRatio.toFixed(2)),
        wsBrandDisabledOpacity: wsBrandOpacity,
        wsOtherDisabledRatio: Number(wsOtherRatio.toFixed(2)),
        wsOtherDisabledOpacity: wsOtherOpacity,
      },
    };
    return out;
  }, { expectLight });
}

(async () => {
  fs.mkdirSync(OUT, { recursive: true });
  const { child, base } = await stub();
  let browser;
  const report = [];
  const failures = [];
  try {
    browser = await chromium.launch({ executablePath: process.env.QA_CHROME_PATH });
    for (const p of PROFILES) {
      const ctx = await browser.newContext({
        viewport: { width: 1280, height: 800 },
        colorScheme: p.theme,
        deviceScaleFactor: 1,
        reducedMotion: 'no-preference',
      });
      const login = await ctx.request.post(`${base}/api/auth/login/password`, {
        data: { username: 'qa-v2', password: 'qa-v2-password' },
      });
      if (!login.ok()) throw new Error(`login failed for ${p.id}`);
      const { user } = await (await ctx.request.get(`${base}/api/auth/session`)).json();
      await ctx.addInitScript(({ prof, uid }) => {
        localStorage.setItem('noevia.v2.themeNext', JSON.stringify(prof.theme));
        localStorage.setItem(`noevia.v2.tryNew.tasks.${uid}`, 'true');
        localStorage.setItem('noevia.v2.appearanceNext', JSON.stringify({
          preset: prof.preset,
          custom: null,
          nxOwn: prof.nxOwn,
          glass: 'tinted',
          ambient: prof.glowMore ? 'vivid' : 'subtle',
          trueBlack: prof.oled,
          reduceMotion: false,
          font: 'soft',
          radius: 'default',
        }));
      }, { prof: p, uid: user.id });

      const page = await ctx.newPage();
      await page.goto(`${base}/ui-next.html#/projects`);
      await page.locator('[data-column="page"], main').first().waitFor({ timeout: 15000 });
      await waitPaint(page);

      // Force explicit theme/own/glow attributes when verifying light+own edge case (theme.ts normally maps nxOwn to dark).
      if (p.nxOwn && p.theme === 'light') {
        await page.evaluate((hex) => {
          const r = document.documentElement;
          r.dataset.theme = 'light';
          r.dataset.nxOwn = 'on';
          r.style.setProperty('--nx-own', hex);
          r.dataset.glow = 'more';
          r.dataset.ambient = 'vivid';
        }, p.nxOwn);
        await waitPaint(page);
      } else if (p.glowMore) {
        await page.evaluate(() => {
          document.documentElement.dataset.glow = 'more';
          document.documentElement.dataset.ambient = 'vivid';
        });
        await waitPaint(page);
      }

      const realTheme = await page.evaluate(() => document.documentElement.dataset.theme);
      const isLightExpected = p.theme === 'light';
      if (isLightExpected && realTheme !== 'light') {
        failures.push(`${p.id}: expected data-theme="light", got "${realTheme}"`);
      }

      const m = await measureSurface(page, isLightExpected);
      if (isLightExpected) {
        if (m.bodyBgLum < 0.7) failures.push(`${p.id}: expected light bodyBgLum >= 0.7, got ${m.bodyBgLum}`);
        if (m.glow.r1 !== '0px' || m.glow.r2 !== '0px') failures.push(`${p.id}: expected glow radii 0px, got ${m.glow.r1}/${m.glow.r2}`);
        if (m.glow.nxGlow !== '0%') failures.push(`${p.id}: expected --nx-glow 0%, got ${m.glow.nxGlow}`);
        if (m.glow.textGlow !== 'none' || m.glow.btnGlow !== 'none') failures.push(`${p.id}: expected text/btn glow none, got ${m.glow.textGlow}/${m.glow.btnGlow}`);
        if (m.glow.stateWashOpacity !== 0) failures.push(`${p.id}: expected state-wash opacity 0, got ${m.glow.stateWashOpacity}`);
        if (m.glow.cardHasGlowHalo) failures.push(`${p.id}: card box-shadow still contains a 0 0 glow halo: ${m.glow.cardShadow}`);
        if (m.glow.sendGlowPct !== '0%' || m.glow.ambientPct !== '0%') failures.push(`${p.id}: expected send/ambient glow 0%, got ${m.glow.sendGlowPct}/${m.glow.ambientPct}`);
      }

      if (!p.nxOwn) {
        if (m.contrast.headingRatio < 7.0) failures.push(`${p.id}: heading contrast ${m.contrast.headingRatio}:1 < 7.0:1`);
        if (m.contrast.nxBtnDisabledRatio < 6.5) failures.push(`${p.id}: nx-btn disabled contrast ${m.contrast.nxBtnDisabledRatio}:1 < 6.5:1`);
        if (m.contrast.wsBrandDisabledRatio < 6.5) failures.push(`${p.id}: ws bg-brand disabled contrast ${m.contrast.wsBrandDisabledRatio}:1 < 6.5:1`);
        if (m.contrast.wsOtherDisabledRatio < 6.5) failures.push(`${p.id}: ws other disabled contrast ${m.contrast.wsOtherDisabledRatio}:1 < 6.5:1`);
        if (m.contrast.wsBrandDisabledOpacity !== 1 || m.contrast.wsOtherDisabledOpacity !== 1) {
          failures.push(`${p.id}: disabled buttons must keep opacity 1 (got ${m.contrast.wsBrandDisabledOpacity}/${m.contrast.wsOtherDisabledOpacity})`);
        }
      }

      report.push({ profile: p.id, ...m });
      console.log(`${failures.length ? 'CHECK' : 'OK'} ${p.id}: theme=${m.theme} lum=${m.bodyBgLum} glow=${m.glow.r1}/${m.glow.nxGlow}/wash=${m.glow.stateWashOpacity} heading=${m.contrast.headingRatio}:1 disabled=${m.contrast.wsBrandDisabledRatio}/${m.contrast.wsOtherDisabledRatio}/${m.contrast.nxBtnDisabledRatio}:1`);

      if (p.id === 'paper-light' || p.id === 'burgundy-dark') {
        for (const room of ROOMS) {
          await page.evaluate((h) => { location.hash = h; }, room.hash);
          await page.locator(room.wait).first().waitFor({ timeout: 15000 });
          await waitPaint(page);
          await page.screenshot({ path: path.join(OUT, `${p.id}-${room.id}.png`) });
        }
        if (p.id === 'paper-light') {
          // Verify forced-colors emulation clears card box-shadow.
          await page.emulateMedia({ forcedColors: 'active', reducedMotion: 'reduce' });
          await waitPaint(page);
          const fcShadow = await page.evaluate(() => {
            const el = document.createElement('div');
            el.className = 'nx-card';
            el.style.position = 'absolute';
            el.style.left = '-9999px';
            document.body.appendChild(el);
            const s = getComputedStyle(el).boxShadow;
            el.remove();
            return s;
          });
          if (fcShadow !== 'none') failures.push(`paper-light forced-colors: expected .nx-card boxShadow none, got ${fcShadow}`);
          await page.emulateMedia({ forcedColors: 'none', reducedMotion: 'no-preference' });
        }
      }
      await ctx.close();
    }

    // Also verify mobile phone menu sheet in real Paper light (390x844).
    const mCtx = await browser.newContext({ viewport: { width: 390, height: 844 }, colorScheme: 'light', isMobile: true, hasTouch: true, deviceScaleFactor: 1 });
    await mCtx.request.post(`${base}/api/auth/login/password`, { data: { username: 'qa-v2', password: 'qa-v2-password' } });
    await mCtx.addInitScript(() => {
      localStorage.setItem('noevia.v2.themeNext', JSON.stringify('light'));
      localStorage.setItem('noevia.v2.appearanceNext', JSON.stringify({ preset: 'burgundy', custom: null, nxOwn: null, glass: 'tinted', ambient: 'subtle', trueBlack: false, reduceMotion: false, font: 'soft', radius: 'default' }));
    });
    const mPage = await mCtx.newPage();
    await mPage.goto(`${base}/ui-next.html#/projects`);
    await mPage.locator('[data-column="page"], main').first().waitFor({ timeout: 15000 });
    await waitPaint(mPage);
    await mPage.screenshot({ path: path.join(OUT, 'paper-light-mobile-390-projects.png') });
    await mCtx.close();

    fs.writeFileSync(path.join(OUT, 'report.json'), JSON.stringify({ report, failures }, null, 2));
    if (failures.length) {
      console.error('FAILURES:\n' + failures.join('\n'));
      process.exitCode = 1;
    } else {
      console.log(`PASS: ${report.length} profiles verified cleanly (report in ${OUT})`);
    }
  } finally {
    child.kill();
    await browser?.close();
  }
})();
