#!/usr/bin/env node
// Captures phone screenshots (390x844) of /next Chat and Tasks across every colour (Burgundy, Slate, Paper,
// Cobalt, Terracotta, Pine, Violet, Espresso, Rose, Graphite, Matcha, and Any color #2f7d5b), plus the chooser,
// and builds side-by-side comparison grids inside QA_SHOTS.
'use strict';
const fs = require('node:fs');
const path = require('node:path');
const { spawn } = require('node:child_process');
const { takePort } = require('./ports.cjs');

const DIST = path.resolve(process.env.QA_DIST || path.join(__dirname, '..', 'dist'));
const OUT = path.resolve(process.env.QA_SHOTS || path.join(__dirname, '..', '..', 'reports', 'colours-1'));
const { chromium } = require(process.env.PLAYWRIGHT_MODULE || 'playwright-core');

const COLOURS = [
  { id: 'burgundy', label: 'Burgundy', theme: 'dark', preset: 'burgundy', nxOwn: null },
  { id: 'slate', label: 'Slate', theme: 'dark', preset: 'slate', nxOwn: null },
  { id: 'paper', label: 'Paper', theme: 'light', preset: 'burgundy', nxOwn: null },
  { id: 'cobalt', label: 'Cobalt', theme: 'dark', preset: 'cobalt', nxOwn: null },
  { id: 'terracotta', label: 'Terracotta', theme: 'dark', preset: 'terracotta', nxOwn: null },
  { id: 'pine', label: 'Pine', theme: 'dark', preset: 'pine', nxOwn: null },
  { id: 'violet', label: 'Violet', theme: 'dark', preset: 'violet', nxOwn: null },
  { id: 'espresso', label: 'Espresso', theme: 'dark', preset: 'espresso', nxOwn: null },
  { id: 'rose', label: 'Rose', theme: 'dark', preset: 'rose', nxOwn: null },
  { id: 'graphite', label: 'Graphite', theme: 'dark', preset: 'graphite', nxOwn: null },
  { id: 'matcha', label: 'Matcha', theme: 'dark', preset: 'matcha', nxOwn: null },
  { id: 'own', label: 'Any color (#2f7d5b)', theme: 'dark', preset: 'burgundy', nxOwn: '#2f7d5b' },
];

async function stub() {
  const port = takePort();
  const child = spawn(process.execPath, [path.join(__dirname, 'v2-stub-server.cjs'), String(port)], {
    env: { ...process.env, QA_DIST: DIST, AGENTS_BACKEND: '1', QA_AGENT_STATES: '1', QA_CODE: '1', QA_TRY_NEW: '1', QA_NEXT: '1' },
    stdio: 'ignore',
  });
  const base = `http://localhost:${port}`;
  for (let i = 0; i < 300; i += 1) {
    try { if ((await fetch(`${base}/api/ready`)).status < 500) return { child, base }; } catch { /* wait */ }
    await new Promise((r) => setTimeout(r, 100));
  }
  throw new Error('stub server did not start');
}

async function waitPaint(page) {
  await page.waitForTimeout(400);
  await page.evaluate(() => new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r))));
}

async function stitch(browser, title, items, outFile) {
  const cols = 4;
  const rows = Math.ceil(items.length / cols);
  const w = 390, h = 844, pad = 16, cap = 36;
  const W = cols * (w + pad) + pad;
  const H = 64 + rows * (h + cap + pad) + pad;
  const imgs = items.map((it) => ({
    label: it.label,
    src: `data:image/png;base64,${fs.readFileSync(it.file).toString('base64')}`,
  }));
  const ctx = await browser.newContext({ viewport: { width: W, height: H }, deviceScaleFactor: 1 });
  const page = await ctx.newPage();
  await page.setContent(`<!doctype html><body style="margin:0;background:#111;color:#fff;font-family:system-ui,sans-serif">
    <h1 style="margin:0;padding:16px 20px;font-size:24px">${title}</h1>
    <div style="display:grid;grid-template-columns:repeat(${cols},${w}px);gap:${pad}px;padding:0 ${pad}px ${pad}px">
      ${imgs.map((im) => `<div><div style="font-size:15px;font-weight:600;height:${cap}px;display:flex;align-items:center">${im.label}</div><img src="${im.src}" width="${w}" height="${h}" style="display:block;border-radius:14px;border:1px solid #333"></div>`).join('')}
    </div>
  </body>`);
  await page.waitForTimeout(200);
  await page.screenshot({ path: outFile });
  await ctx.close();
}

(async () => {
  fs.mkdirSync(OUT, { recursive: true });
  const { child, base } = await stub();
  const browser = await chromium.launch({ executablePath: process.env.QA_CHROME_PATH });
  const chatItems = [];
  const taskItems = [];
  try {
    await fetch(`${base}/api/auth/login/password`, { method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify({ username: 'qa-v2', password: 'qa-v2-password' }) });
    for (const c of COLOURS) {
      const ctx = await browser.newContext({ viewport: { width: 390, height: 844 }, colorScheme: c.theme, isMobile: true, deviceScaleFactor: 1, hasTouch: true, reducedMotion: 'reduce' });
      await ctx.addInitScript(({ col }) => {
        localStorage.setItem('noevia.v2.themeNext', JSON.stringify(col.theme));
        localStorage.setItem('noevia.v2.appearanceNext', JSON.stringify({
          preset: col.preset,
          custom: null,
          nxOwn: col.nxOwn,
          glass: 'tinted',
          ambient: 'subtle',
          trueBlack: true,
          reduceMotion: false,
          font: 'soft',
          radius: 'default',
        }));
        localStorage.setItem('noevia.v2.movingBackgroundNext', JSON.stringify(true));
      }, { col: c });
      const page = await ctx.newPage();
      await page.goto(`${base}/next#/agents`, { waitUntil: 'networkidle' });
      await waitPaint(page);
      const chatFile = path.join(OUT, `chat-${c.id}.png`);
      await page.screenshot({ path: chatFile });
      chatItems.push({ label: c.label, file: chatFile });
      console.log(`PASS: captured chat-${c.id}`);

      await page.goto(`${base}/next#/agents/our-tasks`, { waitUntil: 'networkidle' });
      await waitPaint(page);
      const taskFile = path.join(OUT, `tasks-${c.id}.png`);
      await page.screenshot({ path: taskFile });
      taskItems.push({ label: c.label, file: taskFile });
      console.log(`PASS: captured tasks-${c.id}`);

      if (c.id === 'burgundy') {
        await page.goto(`${base}/next#/settings/appearance`, { waitUntil: 'networkidle' });
        await waitPaint(page);
        await page.screenshot({ path: path.join(OUT, 'chooser-burgundy.png') });
        console.log('PASS: captured chooser-burgundy');
      }
      await ctx.close();
    }
    await stitch(browser, '/next Colours — Chat (390×844 phone)', chatItems, path.join(OUT, 'grid-chat-all.png'));
    await stitch(browser, '/next Colours — Tasks (390×844 phone)', taskItems, path.join(OUT, 'grid-tasks-all.png'));
    console.log('PASS: stitched grid-chat-all.png and grid-tasks-all.png');
  } finally {
    await browser.close();
    child.kill();
  }
})();
