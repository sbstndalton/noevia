#!/usr/bin/env node
// Captures phone screenshots (390x844) of real Novie Chat (with dot sky, glow, user bubble & reply)
// and Tasks across every /next colour (Burgundy, Slate, Paper, Cobalt, Terracotta, Pine, Violet,
// Espresso, Rose, Graphite, Matcha, and Any color #2f7d5b), plus the Settings > Appearance chooser,
// and stitches side-by-side comparison grids inside QA_SHOTS.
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
    env: { ...process.env, QA_DIST: DIST, QA_NOVIE_TAB: '1', QA_TRY_NEW: '1', QA_NEXT: '1' },
    stdio: 'ignore',
  });
  const base = `http://localhost:${port}`;
  for (let i = 0; i < 300; i += 1) {
    try { if ((await fetch(`${base}/api/ready`)).status < 500) return { child, base }; } catch { /* wait */ }
    await new Promise((r) => setTimeout(r, 100));
  }
  throw new Error('stub server did not start');
}

const door = async (base, set) => (await fetch(`${base}/api/qa-novie-tab`, {
  method: 'POST',
  headers: { 'content-type': 'application/json' },
  body: JSON.stringify(set ? { set } : {}),
})).json();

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

async function waitPaint(page) {
  await page.waitForTimeout(600);
  await page.evaluate(() => new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(() => requestAnimationFrame(r)))));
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
    const at = new Date(Date.now() - 60000).toISOString();
    await door(base, {
      withTasks: true,
      history: [
        { message: 'm_1', at, who: 'him', text: 'Compare two backup plans for the home box.', cut: false, pictures: 0 },
        { message: 'm_2', at, who: 'novie', text: 'I am checking both against the disks you already have. One clear pick shortly.', cut: false, pictures: 0 },
      ],
      tasks: [
        ['add', 'Compare two backup plans'],
        ['add', 'Photos for the first listing'],
        ['asks', 'Photos for the first listing', 'Which picture should come first?', ['The dark one', 'The bright one']],
        ['add', 'Reading list for the course'],
        ['ends', 'Reading list for the course', 'Five short texts, easiest first.'],
      ],
    });
    for (const c of COLOURS) {
      const ctx = await browser.newContext({ viewport: { width: 390, height: 844 }, colorScheme: c.theme, isMobile: true, deviceScaleFactor: 1, hasTouch: true, reducedMotion: 'reduce' });
      if (!(await ctx.request.post(`${base}/api/auth/login/password`, { data: { username: 'qa-v2', password: 'qa-v2-password' } })).ok()) throw new Error('login failed');
      const { user } = await (await ctx.request.get(`${base}/api/auth/session`)).json();
      await ctx.addInitScript(({ col, uid }) => {
        localStorage.setItem('noevia.v2.themeNext', JSON.stringify(col.theme));
        localStorage.setItem(`noevia.v2.tryNew.tasks.${uid}`, 'true');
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
      }, { col: c, uid: user.id });
      const page = await ctx.newPage();
      await passkey(ctx, page, base);
      await page.goto(`${base}/ui-next.html#/agents`);
      await page.locator('[data-novie-tab="open"], [data-novie-unlock]').first().waitFor({ timeout: 15000 });
      if (await page.locator('[data-novie-unlock]').count()) {
        await page.locator('[data-novie-unlock]').click({ timeout: 5000 });
      }
      await page.locator('[data-novie-tab="open"]').waitFor({ timeout: 15000 });
      await waitPaint(page);
      const chatFile = path.join(OUT, `chat-${c.id}.png`);
      await page.screenshot({ path: chatFile });
      chatItems.push({ label: c.label, file: chatFile });
      console.log(`PASS: captured chat-${c.id}`);

      await page.evaluate(() => { location.hash = '#/agents/our-tasks'; });
      await page.locator('[data-task]').first().waitFor({ timeout: 15000 });
      await waitPaint(page);
      const taskCount = await page.locator('[data-task]').count();
      if (taskCount < 3) throw new Error(`expected >= 3 tasks for ${c.id}, got ${taskCount}`);
      const taskFile = path.join(OUT, `tasks-${c.id}.png`);
      await page.screenshot({ path: taskFile });
      taskItems.push({ label: c.label, file: taskFile });
      console.log(`PASS: captured tasks-${c.id} (${taskCount} tasks)`);

      if (c.id === 'burgundy') {
        await page.evaluate(() => { location.hash = '#/settings/appearance'; });
        await page.locator('.nx-swatch').first().waitFor({ timeout: 15000 });
        await waitPaint(page);
        const swatchCount = await page.locator('.nx-swatch').count();
        if (swatchCount < 12) throw new Error(`expected 12 swatches (11 presets incl. paper + Any color), got ${swatchCount}`);
        const hasPaper = await page.locator('[data-nx-colour="paper"]').count();
        if (!hasPaper) throw new Error('phone chooser missing Paper swatch');
        const h1Box = await page.locator('.sbody-only .sbody-head h1').boundingBox();
        if (h1Box && h1Box.height > 2) throw new Error(`phone Appearance h1 should be visually hidden (duplicate of top bar), got height ${h1Box.height}`);
        await page.screenshot({ path: path.join(OUT, 'chooser-burgundy.png') });
        console.log(`PASS: captured chooser-burgundy (${swatchCount} swatches, paper present, single title)`);
        await page.locator('[data-ap="transparency"] h3 > button').click();
        await waitPaint(page);
        await page.screenshot({ path: path.join(OUT, 'chooser-phone-390-transparency.png') });
        console.log('PASS: captured chooser-phone-390-transparency');
      }
      await ctx.close();
    }
    await stitch(browser, '/next Colours — Chat (390×844 phone)', chatItems, path.join(OUT, 'grid-chat-all.png'));
    await stitch(browser, '/next Colours — Tasks (390×844 phone)', taskItems, path.join(OUT, 'grid-tasks-all.png'));
    console.log('PASS: stitched grid-chat-all.png and grid-tasks-all.png');

    // Also capture desktop Settings > Appearance (1280x800) to verify next/side's veil behind Settings.
    const dCtx = await browser.newContext({ viewport: { width: 1280, height: 800 }, colorScheme: 'dark', deviceScaleFactor: 1, reducedMotion: 'reduce' });
    if (!(await dCtx.request.post(`${base}/api/auth/login/password`, { data: { username: 'qa-v2', password: 'qa-v2-password' } })).ok()) throw new Error('desktop login failed');
    const { user: dUser } = await (await dCtx.request.get(`${base}/api/auth/session`)).json();
    await dCtx.addInitScript(({ uid }) => {
      localStorage.setItem('noevia.v2.themeNext', JSON.stringify('dark'));
      localStorage.setItem(`noevia.v2.tryNew.tasks.${uid}`, 'true');
      localStorage.setItem('noevia.v2.appearanceNext', JSON.stringify({ preset: 'burgundy', custom: null, nxOwn: null, glass: 'tinted', ambient: 'subtle', trueBlack: true, reduceMotion: false, font: 'soft', radius: 'default' }));
      localStorage.setItem('noevia.v2.movingBackgroundNext', JSON.stringify(true));
    }, { uid: dUser.id });
    const dPage = await dCtx.newPage();
    await passkey(dCtx, dPage, base);
    await dPage.goto(`${base}/ui-next.html#/agents`);
    await dPage.locator('[data-novie-tab="open"], [data-novie-unlock]').first().waitFor({ timeout: 15000 });
    if (await dPage.locator('[data-novie-unlock]').count()) await dPage.locator('[data-novie-unlock]').click({ timeout: 5000 });
    await dPage.locator('[data-novie-tab="open"]').waitFor({ timeout: 15000 });
    await dPage.evaluate(() => { location.hash = '#/settings/appearance'; });
    await dPage.locator('.nx-swatch').first().waitFor({ timeout: 15000 });
    await waitPaint(dPage);
    await dPage.screenshot({ path: path.join(OUT, 'chooser-desktop-burgundy.png') });
    console.log('PASS: captured chooser-desktop-burgundy');
    await dCtx.close();
  } finally {
    await browser.close();
    child.kill();
  }
})();
