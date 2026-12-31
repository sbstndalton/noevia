#!/usr/bin/env node
// Side-by-side comparison of the concept (QA_CONCEPT) and Novie's pages in the next front end (ui-next.html on v2-stub-server.cjs).
// Covers: talk, made, made-files, screen, place, channels, earlier, opens — burgundy, dark, 390x844 and 1440x900.
// Made-up content only; zero extra packages (stitches pairs using an offscreen canvas in Chromium).
'use strict';
const fs = require('node:fs');
const path = require('node:path');
const { spawn } = require('node:child_process');
const { pathToFileURL } = require('node:url');
const { takePort } = require('./ports.cjs');

const CONCEPT = process.env.QA_CONCEPT ? path.resolve(process.env.QA_CONCEPT) : '';
const DIST = path.resolve(process.env.QA_DIST || path.join(__dirname, '..', 'dist'));
const OUT = path.resolve(process.env.QA_SHOTS || path.join(__dirname, '..', 'qa-out', 'v2-next-exact-hers'));
const { chromium } = require(process.env.PLAYWRIGHT_MODULE || 'playwright');

if (!CONCEPT || !fs.existsSync(CONCEPT)) {
  console.error('Set QA_CONCEPT to the concept index.html path before running.');
  process.exit(2);
}

const wait = (ms) => new Promise((r) => setTimeout(r, ms));
const SIZES = [
  { name: '390x844', w: 390, h: 844, phone: true },
  { name: '1440x900', w: 1440, h: 900, phone: false },
];

const PAGES = [
  { id: 'talk', hash: '#/agents', conceptMode: 'chat', ready: '[data-novie-tab="open"]' },
  { id: 'made', hash: '#/agents/more/made', conceptMode: 'made', ready: '[data-next-page="made"]' },
  { id: 'made-files', hash: '#/agents/more/made', conceptMode: 'made', ready: '.nxm-made', files: true },
  { id: 'screen', hash: '#/workspace/novie-computer', conceptMode: 'screen', ready: '[data-novie-computer]' },
  { id: 'place', hash: '#/workspace/novies-place', conceptMode: 'place', conceptPlace: 'place', ready: '[data-workspace-sandbox="novies-place"]' },
  { id: 'channels', hash: '#/agents/more/channels', conceptMode: 'find', ready: '[data-next-page="channels"]' },
  { id: 'earlier', hash: '#/agents/more/earlier', conceptMode: 'find', ready: '[data-next-page="earlier"]' },
  { id: 'opens', hash: '#/agents/more/opens', conceptMode: 'place', conceptPlace: 'keys', ready: '[data-nx-opens-rows]' },
];

async function measureBoxes(page, isConcept) {
  return page.evaluate((concept) => {
    const pick = (sel) => {
      const el = document.querySelector(sel);
      if (!el || !el.getClientRects().length) return null;
      const r = el.getBoundingClientRect();
      const s = getComputedStyle(el);
      return {
        x: Math.round(r.x * 10) / 10,
        y: Math.round(r.y * 10) / 10,
        w: Math.round(r.width * 10) / 10,
        h: Math.round(r.height * 10) / 10,
        margin: s.margin,
        padding: s.padding,
        radius: s.borderRadius,
        textShadow: s.textShadow,
        boxShadow: s.boxShadow,
      };
    };
    if (concept) {
      return {
        headerTitle: pick('header .word'),
        pageTitle: pick('#page .big'),
        pageSubtitle: pick('#page .big + p'),
        group: pick('#page .group'),
        row: pick('#page .group .row'),
        msgBubble: pick('#page .me'),
        box: pick('#box'),
        tileArt: pick('#page .pic svg.art'),
      };
    }
    return {
      headerTitle: pick('.nx-word'),
      pageTitle: pick('.nx-page .nx-title'),
      pageSubtitle: pick('.nx-page .nx-subtitle'),
      group: pick('.nx-page .nx-group'),
      row: pick('.nx-page .nx-group .nx-row'),
      msgBubble: pick('.nt-col .msg-u'),
      box: pick('.nx-box'),
      tileArt: pick('.nxm-art'),
    };
  }, isConcept);
}

async function stitchPair(browser, leftBuf, rightBuf, outPath, width, height) {
  const ctx = await browser.newContext({ viewport: { width: width * 2 + 8, height } });
  try {
    const page = await ctx.newPage();
    await page.setContent('<canvas id="c"></canvas>');
    const dataUrl = await page.evaluate(async ([a, b, w, h]) => {
      const load = (b64) => new Promise((res, rej) => {
        const img = new Image();
        img.onload = () => res(img);
        img.onerror = rej;
        img.src = `data:image/png;base64,${b64}`;
      });
      const [imgA, imgB] = await Promise.all([load(a), load(b)]);
      const c = document.getElementById('c');
      c.width = w * 2 + 8;
      c.height = h;
      const g = c.getContext('2d');
      g.fillStyle = '#000';
      g.fillRect(0, 0, c.width, c.height);
      g.drawImage(imgA, 0, 0, w, h);
      g.drawImage(imgB, w + 8, 0, w, h);
      return c.toDataURL('image/png');
    }, [leftBuf.toString('base64'), rightBuf.toString('base64'), width, height]);
    fs.writeFileSync(outPath, Buffer.from(dataUrl.split(',')[1], 'base64'));
  } finally {
    await ctx.close();
  }
}

async function captureConcept(browser, spec, size) {
  const ctx = await browser.newContext({
    viewport: { width: size.w, height: size.h },
    isMobile: size.phone,
    hasTouch: size.phone,
    colorScheme: 'dark',
    reducedMotion: 'reduce',
    deviceScaleFactor: 2,
  });
  try {
    const page = await ctx.newPage();
    await page.goto(`${pathToFileURL(CONCEPT).href}#${spec.conceptMode}`);
    await page.waitForTimeout(300);
    if (spec.conceptPlace) {
      await page.evaluate((place) => {
        const btn = document.querySelector(`[data-act="go2"][data-arg="${place}"]`);
        if (btn) btn.click();
      }, spec.conceptPlace);
      await page.waitForTimeout(250);
    }
    const buf = await page.screenshot({ type: 'png' });
    const boxes = await measureBoxes(page, true);
    return { buf, boxes };
  } finally {
    await ctx.close();
  }
}

async function runSize(browser, size, diffs) {
  const port = takePort();
  const base = `http://localhost:${port}`;
  const child = spawn(process.execPath, [path.join(__dirname, 'v2-stub-server.cjs'), String(port)], {
    env: {
      ...process.env,
      QA_DIST: DIST,
      AGENTS_BACKEND: '1',
      QA_AGENT_STATES: '1',
      QA_TRY_NEW: '1',
      QA_NEXT: '1',
      QA_NOVIE_TAB: '1',
      QA_NOVIE_SCREEN: 'live',
      QA_WORKSPACES: 'novies-place',
      QA_FRAMING: '1',
    },
    stdio: 'ignore',
  });
  const door = async (set) => (await fetch(`${base}/api/qa-novie-tab`, {
    method: 'POST',
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify(set ? { set } : {}),
  })).json();
  let ctx;
  try {
    for (let i = 0; i < 120; i += 1) {
      try { if ((await fetch(`${base}/api/ready`)).status < 500) break; } catch { /* wait */ }
      await wait(100);
    }
    const at = (n) => new Date(Date.UTC(2026, 11, 28, 9, n)).toISOString();
    await door({
      history: [
        { message: 'm_1', at: at(1), who: 'him', text: 'Can you find out which backup plan fits the server best?', cut: false, pictures: 0 },
        { message: 'm_2', at: at(2), who: 'novie', text: 'I will check both against what you already have. You will get one clear pick.', cut: false, pictures: 0 },
      ],
    });
    ctx = await browser.newContext({
      viewport: { width: size.w, height: size.h },
      isMobile: size.phone,
      hasTouch: size.phone,
      colorScheme: 'dark',
      locale: 'en-GB',
      reducedMotion: 'reduce',
      deviceScaleFactor: 2,
    });
    if (!(await ctx.request.post(`${base}/api/auth/login/password`, { data: { username: 'qa-v2', password: 'qa-v2-password' } })).ok()) {
      throw new Error('login failed');
    }
    await ctx.addInitScript(() => {
      try {
        localStorage.setItem('noevia.v2.themeNext', JSON.stringify('dark'));
        localStorage.setItem('noevia.v2.presetNext', JSON.stringify('burgundy'));
      } catch { /* no storage */ }
    });
    await ctx.route(/\/api\/channels(\?|$)/, (r) => r.fulfill({
      json: {
        channels: [
          { id: 'c1', name: 'ops', personaPrompt: 'Monitor synthetic backups\nExtra hidden second line', createdAt: 1 },
          { id: 'c2', name: 'research', personaPrompt: 'Summarise synthetic notes', createdAt: 2 },
          { id: 'c3', name: 'plain', personaPrompt: '', createdAt: 3 },
        ],
      },
    }));
    const page = await ctx.newPage();
    page.setDefaultTimeout(15000);
    const { key } = await door();
    const cdp = await ctx.newCDPSession(page);
    await cdp.send('WebAuthn.enable');
    const { authenticatorId } = await cdp.send('WebAuthn.addVirtualAuthenticator', {
      options: { protocol: 'ctap2', transport: 'internal', hasResidentKey: true, hasUserVerification: true, isUserVerified: true, automaticPresenceSimulation: true },
    });
    await cdp.send('WebAuthn.addCredential', {
      authenticatorId,
      credential: { credentialId: Buffer.from(key.id, 'base64url').toString('base64'), isResidentCredential: false, rpId: 'localhost', privateKey: key.privateKey, signCount: 0 },
    });
    await page.goto(`${base}/ui-next.html#/agents`);
    await page.locator('[data-nav="next"]').waitFor({ timeout: 20000 });
    const unlock = page.locator('[data-novie-unlock]');
    await unlock.or(page.locator('[data-novie-tab="open"]')).first().waitFor({ timeout: 15000 });
    if (await unlock.count()) await unlock.first().click({ timeout: 5000 }).catch(() => {});
    await page.locator('[data-novie-tab="open"]').first().waitFor({ timeout: 15000 });

    for (const spec of PAGES) {
      if (spec.files) {
        await door({
          attached: [{
            message: 'm_2',
            files: [
              { name: 'evening-note.txt', data: 'Made up note.' },
              { name: 'listing-draft.md', data: '# Draft\n\nMade up.' },
              { name: 'reading-list.txt', data: 'Five short texts.' },
              { name: 'backup-plan.html', data: '<p>Made up page.</p>' },
            ],
          }],
        });
      }
      await page.evaluate((h) => { location.hash = h; }, spec.hash);
      await page.locator(spec.ready).first().waitFor({ timeout: 15000 });
      await page.waitForTimeout(500);
      const ourBuf = await page.screenshot({ type: 'png' });
      const ourBoxes = await measureBoxes(page, false);
      const concept = await captureConcept(browser, spec, size);
      const pairPath = path.join(OUT, `side-${spec.id}-dark-${size.name}.png`);
      await stitchPair(browser, concept.buf, ourBuf, pairPath, size.w, size.h);
      console.log(`SAVED ${pairPath}`);

      for (const part of Object.keys(concept.boxes)) {
        const c = concept.boxes[part];
        const o = ourBoxes[part];
        if (!c || !o) continue;
        for (const prop of ['y', 'h', 'w', 'x', 'margin', 'padding', 'radius', 'textShadow']) {
          const cv = c[prop];
          const ov = o[prop];
          if (cv === ov) continue;
          if (typeof cv === 'number' && typeof ov === 'number' && Math.abs(cv - ov) < 1) continue;
          diffs.push(`| ${spec.id} | ${size.name} | ${part} | ${prop} | ${cv} | ${ov} |`);
        }
      }
      if (spec.files) await door({ forgetMade: true });
    }
  } finally {
    await ctx?.close().catch(() => {});
    child.kill();
  }
}

(async () => {
  fs.mkdirSync(OUT, { recursive: true });
  const diffs = [];
  const browser = await chromium.launch(process.env.QA_CHROME_PATH ? { executablePath: process.env.QA_CHROME_PATH } : {});
  try {
    for (const size of SIZES) await runSize(browser, size, diffs);
  } finally {
    await browser.close();
  }
  const md = [
    '# Piece F side-by-side comparison (burgundy, dark)',
    '',
    '| Page | Size | Part | Property | Concept | Ours |',
    '|---|---|---|---|---|---|',
    ...diffs,
    '',
  ].join('\n');
  fs.writeFileSync(path.join(OUT, 'table.md'), md);
  console.log(`DONE: ${PAGES.length * SIZES.length} pairs, ${diffs.length} measured differences`);
})();
