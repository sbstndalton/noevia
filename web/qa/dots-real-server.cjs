#!/usr/bin/env node
'use strict';
// Real-server browser check for the moving dots behind Novie's page (round 1: states 1, 2, 5, 6, 7).
// Starts the built server binary (SERVER_BIN) with the made-up door (MADE_UP_DOOR), a made-up account and web/dist,
// signs in over HTTPS, opens #/agents, flips "Moving background" on in Settings > Appearance, and checks that the
// rendered canvas follows what the real server reports — no fake data or replaced answers in the browser.
//
// Env:
//   SERVER_BIN         path to the built noevia-server binary (required)
//   MADE_UP_DOOR       path to rs/contracts/novie-door/made-up-door.cjs (default: repo-relative)
//   QA_DIST            path to web/dist (default: web/dist)
//   QA_SHOTS           directory for screenshots (default: web/qa-out/dots-real-server)
//   QA_ENGINE          chromium | webkit (default: chromium)
//   QA_CHROME_PATH     optional chromium executable path
//   PLAYWRIGHT_MODULE  module path for playwright (default: playwright)
//   TLS_KEY, TLS_CERT  optional PEM key/cert for https://localhost; generated with openssl if omitted
//   QA_PLACE           optional scratch dir for data/socket/logs (default: temp dir, removed on exit)
//   QA_REST_MS         how long to confirm zero redraws after settling in state 7 (default: 5000)

const crypto = require('node:crypto');
const fs = require('node:fs');
const http = require('node:http');
const https = require('node:https');
const net = require('node:net');
const os = require('node:os');
const path = require('node:path');
const { spawn, spawnSync } = require('node:child_process');

const BIN = process.env.SERVER_BIN;
const DOOR = path.resolve(process.env.MADE_UP_DOOR || path.join(__dirname, '..', '..', 'rs', 'contracts', 'novie-door', 'made-up-door.cjs'));
const DIST = path.resolve(process.env.QA_DIST || path.join(__dirname, '..', 'dist'));
const SHOTS = path.resolve(process.env.QA_SHOTS || path.join(__dirname, '..', 'qa-out', 'dots-real-server'));
const ENG = process.env.QA_ENGINE || 'chromium';
const REST_MS = Number(process.env.QA_REST_MS || 5_000);
const { [ENG]: browserType } = require(process.env.PLAYWRIGHT_MODULE || 'playwright');

if (!BIN) {
  console.error('FAIL SERVER_BIN is required');
  process.exit(2);
}
if (!browserType) {
  console.error(`FAIL unknown QA_ENGINE: ${ENG}`);
  process.exit(2);
}

let passed = 0;
let failed = 0;
const check = (ok, what, seen) => {
  if (ok) passed += 1;
  else failed += 1;
  console.log(`${ok ? 'PASS' : 'FAIL'} ${what}${ok || seen === undefined ? '' : ` ${JSON.stringify(seen).slice(0, 360)}`}`);
};
const wait = (ms) => new Promise((r) => { setTimeout(r, ms); });
const sha = (x) => crypto.createHash('sha256').update(x).digest('hex');
const free = () => new Promise((r) => {
  const s = net.createServer().listen(0, '127.0.0.1', () => {
    const { port } = s.address();
    s.close(() => r(port));
  });
});
const shQuote = (v) => `'${String(v).replace(/'/g, "'\\''")}'`;
const sql = (data, q, args = []) => {
  const r = spawnSync('python3', [
    '-I', '-c',
    'import sqlite3,sys,json\nc=sqlite3.connect(sys.argv[1]);r=c.execute(sys.argv[2],json.loads(sys.argv[3])).fetchall();c.commit();print(json.dumps(r))',
    path.join(data, 'cowork.db'), q, JSON.stringify(args),
  ], { encoding: 'utf8' });
  if (r.status) throw new Error(r.stderr || 'sqlite failed');
  return JSON.parse(r.stdout);
};

// Same canvas-draw counter and pixel/contrast reader as web/qa/v2-dots.cjs (no new hooks on the page).
const COUNT = () => {
  window.qa = { pictures: 0 };
  const clear = CanvasRenderingContext2D.prototype.clearRect;
  CanvasRenderingContext2D.prototype.clearRect = function counted(...a) {
    if (this.canvas.dataset.dots === 'back') window.qa.pictures += 1;
    return clear.apply(this, a);
  };
};

const LOOK = () => {
  const here = document.querySelector('[data-moving-background]');
  const c = document.querySelector('[data-dots="back"]');
  if (!here || !c) return null;
  const nt = here.parentElement;
  const scroll = nt.querySelector('.nt-scroll');
  const header = nt.querySelector('.nt-up') ?? nt.querySelector('header.nt-bar') ?? document.querySelector('.top');
  const out = {
    picture: here.dataset.movingBackground,
    works: here.hasAttribute('data-works'),
    free: Math.max(0, Math.round((parseFloat(getComputedStyle(nt).getPropertyValue('--dots-top')) || 0) - 40)),
    gap: header ? Math.round(scroll.getBoundingClientRect().top - header.getBoundingClientRect().bottom) : 0,
    room: Math.round(here.getBoundingClientRect().height),
    drawn: !!c.getClientRects().length,
    over: document.documentElement.scrollWidth - innerWidth,
    lines: 0,
    strong: [],
    inside: 0,
    bright: 0,
    yellow: 0,
  };
  if (!out.drawn) return out;
  const at = c.getBoundingClientRect();
  const dpr = c.width / at.width;
  const W = c.width;
  const H = c.height;
  const d = c.getContext('2d', { willReadFrequently: true }).getImageData(0, 0, W, H).data;
  for (let i = 0; i < d.length; i += 4) {
    const a = d[i + 3];
    if (!a) continue;
    out.inside += 1;
    if (a > 90) out.bright += 1;
    if (a > 130 && d[i] - d[i + 2] > 60 && d[i + 1] - d[i + 2] > 30) out.yellow += 1;
  }
  const ground = (e) => {
    for (let x = e; x && x !== nt; x = x.parentElement) {
      const s = getComputedStyle(x);
      if (!/rgba\(.*, 0\)|transparent/.test(s.backgroundColor)) return false;
    }
    return true;
  };
  const walk = document.createTreeWalker(nt, NodeFilter.SHOW_TEXT);
  const range = document.createRange();
  const footEl = nt.querySelector('.nt-foot-run');
  if (!footEl) return out;
  const foot = footEl.getBoundingClientRect();
  const view = scroll.getBoundingClientRect();
  while (walk.nextNode()) {
    const n = walk.currentNode;
    const e = n.parentElement;
    if (!n.nodeValue.trim() || e.closest('.sr-only, .nt-foot-run') || !ground(e)) continue;
    const scrolls = scroll.contains(e);
    range.selectNodeContents(n);
    for (const w of range.getClientRects()) {
      const top = scrolls ? Math.max(w.top, view.top) : w.top;
      const bottom = scrolls ? Math.min(w.bottom, foot.top) : w.bottom;
      if (w.width < 2 || bottom - top < 3) continue;
      out.lines += 1;
      let most = 0;
      const y0 = Math.max(0, Math.ceil((top - at.top) * dpr));
      const y1 = Math.min(H, Math.floor((bottom - at.top) * dpr));
      const x0 = Math.max(0, Math.ceil((w.left - at.left) * dpr));
      const x1 = Math.min(W, Math.floor((w.right - at.left) * dpr));
      for (let y = y0; y < y1; y += 1) {
        for (let x = x0; x < x1; x += 1) {
          most = Math.max(most, d[(y * W + x) * 4 + 3] || 0);
        }
      }
      if (most > 32) out.strong.push([n.nodeValue.trim().slice(0, 24), most]);
    }
  }
  return out;
};

const settled = async (page, most = 15_000) => {
  for (let last = -1, same = 0, t = 0; t < most; t += 250) {
    const n = await page.evaluate(() => window.qa.pictures);
    same = n === last ? same + 1 : 0;
    last = n;
    if (same >= 4) return true;
    await wait(250);
  }
  return false;
};

const SIZES = [
  { name: '390x844', w: 390, h: 844, phone: true },
  { name: '1440x900', w: 1440, h: 900, phone: false },
];

(async () => {
  const tempPlace = !process.env.QA_PLACE;
  const place = tempPlace
    ? fs.mkdtempSync(path.join(os.tmpdir(), 'dots-real-'))
    : path.resolve(process.env.QA_PLACE);
  if (!tempPlace) fs.rmSync(place, { recursive: true, force: true });
  fs.mkdirSync(SHOTS, { recursive: true });
  const data = path.join(place, 'data');
  const side = path.join(place, 'side');
  const bin = path.join(place, 'bin');
  const sock = path.join(place, 'door.sock');
  for (const d of [data, side, bin]) fs.mkdirSync(d, { recursive: true });

  let tlsKey = process.env.TLS_KEY;
  let tlsCert = process.env.TLS_CERT;
  if (!tlsKey || !tlsCert) {
    tlsKey = path.join(place, 'k.pem');
    tlsCert = path.join(place, 'c.pem');
    const r = spawnSync('openssl', [
      'req', '-x509', '-newkey', 'rsa:2048', '-nodes',
      '-keyout', tlsKey, '-out', tlsCert, '-days', '2',
      '-subj', '/CN=localhost', '-addext', 'subjectAltName=DNS:localhost',
    ], { stdio: 'ignore' });
    if (r.status) throw new Error('openssl failed to generate a local TLS certificate');
  }

  const uiPort = await free();
  const port = await free();
  const ORIGIN = `https://localhost:${port}`;
  const kids = [];
  fs.writeFileSync(
    path.join(bin, 'ssh'),
    `#!/bin/sh\nexec ${shQuote(process.execPath)} ${shQuote(DOOR)} --ask ${shQuote(sock)}\n`,
    { mode: 0o755 },
  );
  fs.writeFileSync(
    path.join(side, 'door_key'),
    '-----BEGIN OPENSSH PRIVATE KEY-----\nmade up\n-----END OPENSSH PRIVATE KEY-----\n',
    { mode: 0o600 },
  );
  fs.writeFileSync(
    path.join(side, 'door_host'),
    `novie-door ssh-ed25519 ${'A'.repeat(68)}\n`,
    { mode: 0o644 },
  );

  const env = {
    PATH: `${bin}:${process.env.PATH}`,
    HOME: side,
    UI_HOST: '127.0.0.1',
    UI_PORT: String(uiPort),
    UI_DATA_DIR: data,
    NOEVIA_LEGACY_UPSTREAM: 'http://127.0.0.1:9',
    NOEVIA_FRONT_ONLY: '1',
    NOEVIA_START_ID: '0123456789abcdef0123456789abcdef',
    NOEVIA_WEB_DIST: DIST,
    PUBLIC_ORIGIN: ORIGIN,
  };
  for (const flag of ['--ensure-schema', '--ensure-secrets-key']) {
    const r = spawnSync(BIN, [flag], { env, encoding: 'utf8' });
    if (r.status) throw new Error(`${flag}: ${r.stderr}`);
  }

  const log = fs.openSync(path.join(place, 'server.log'), 'a');
  const start = async (more = {}) => {
    const c = spawn(BIN, [], { env: { ...env, ...more }, stdio: ['ignore', log, log] });
    kids.push(c);
    for (let i = 0; i < 100; i += 1) {
      if (c.exitCode !== null) {
        throw new Error(`the server ended: ${fs.readFileSync(path.join(place, 'server.log'), 'utf8').slice(-900)}`);
      }
      try {
        if ((await fetch(`http://127.0.0.1:${uiPort}/api/setup/status`)).ok) return c;
      } catch { /* not yet */ }
      await wait(150);
    }
    throw new Error('the server did not answer');
  };

  let lines = [];
  const front = https.createServer(
    { key: fs.readFileSync(tlsKey), cert: fs.readFileSync(tlsCert) },
    (q, r) => {
      if (q.url === '/made-up-sign-in') {
        r.writeHead(200, { 'content-type': 'text/html', 'set-cookie': lines });
        r.end('<p>in</p>');
        return;
      }
      const up = http.request({
        host: '127.0.0.1',
        port: uiPort,
        method: q.method,
        path: q.url,
        headers: { ...q.headers, 'x-forwarded-proto': 'https', 'x-forwarded-host': q.headers.host },
      }, (a) => {
        r.writeHead(a.statusCode, a.headers);
        a.pipe(r);
      });
      up.on('error', () => { r.writeHead(502); r.end(); });
      q.pipe(up);
    },
  );
  await new Promise((r) => front.listen(port, '127.0.0.1', r));

  let br;
  try {
    let srv = await start();
    sql(data, "INSERT OR REPLACE INTO settings(key,value) VALUES('setup_code_hash',?)", [sha('made-up-code')]);
    const call = async (p, body, jar = '', csrf = '') => {
      const res = await fetch(`http://127.0.0.1:${uiPort}${p}`, {
        method: 'POST',
        headers: {
          'content-type': 'application/json',
          origin: ORIGIN,
          'sec-fetch-site': 'same-origin',
          'x-forwarded-proto': 'https',
          cookie: jar,
          'x-csrf-token': csrf,
        },
        body: JSON.stringify(body),
      });
      const own = res.headers.getSetCookie();
      if (own.length) lines.push(...own);
      return { status: res.status, cookies: own.map((c) => c.split(';')[0]), text: await res.text() };
    };
    const done = await call('/api/setup/complete', {
      setupCode: 'made-up-code',
      username: 'person',
      password: 'a made-up password, long enough',
      diaryEnabled: false,
    });
    if (done.status !== 201) throw new Error(`set-up: ${done.status} ${done.text.slice(0, 200)}`);
    const csrf = done.cookies.find((c) => /csrf/.test(c)).split('=').slice(1).join('=');
    const user = sql(data, 'SELECT id FROM users')[0][0];
    let jar = done.cookies.join('; ');
    const welcomed = await call('/api/profile/onboarding', {}, jar, csrf);
    if (welcomed.status !== 200) throw new Error(`onboarding: ${welcomed.status} ${welcomed.text.slice(0, 200)}`);

    // Restart with Novie's page enabled for this account and the made-up door behind it.
    srv.kill();
    await new Promise((r) => srv.once('exit', r));
    const door = spawn(process.execPath, [DOOR, '--serve', sock, 'localhost', ORIGIN], { stdio: ['ignore', 'pipe', log] });
    kids.push(door);
    await new Promise((r, rej) => {
      door.stdout.once('data', r);
      door.once('exit', (code) => rej(new Error(`door exited ${code}`)));
    });
    const ask = (x) => new Promise((ok, no) => {
      let got = '';
      const s = net.connect(sock, () => s.write(`${JSON.stringify(x)}\n`));
      s.on('data', (d) => { got += d; });
      s.on('end', () => { try { ok(JSON.parse(got)); } catch (e) { no(e); } });
      s.on('error', no);
    });
    // Allow "Allow once" without a platform passkey touch via the door's own once_touch: false mode.
    await ask({ test: 'set', byTap: true });

    srv = await start({
      NOEVIA_NOVIE_TAB: '1',
      NOEVIA_NOVIE_TAB_ACCOUNT: user,
      NOEVIA_NOVIE_TAB_DOOR: 'novie@127.0.0.1:22',
      NOEVIA_NOVIE_TAB_KEY_FILE: path.join(side, 'door_key'),
      NOEVIA_NOVIE_TAB_HOST_KEY_FILE: path.join(side, 'door_host'),
    });
    const begin = await call('/api/novie-tab/unlock', { step: 'begin' }, jar, csrf);
    const b = JSON.parse(begin.text);
    const open = await call('/api/novie-tab/unlock', {
      step: 'answer',
      challenge_id: b.challenge_id,
      credential: await ask({ test: 'touch', options: b.options, origin: ORIGIN }),
    }, jar, csrf);
    const pass = open.cookies.find((c) => /novie_pass/.test(c));
    if (!pass) throw new Error(`unlock: ${begin.status} ${open.status} ${open.text.slice(0, 200)}`);
    jar += `; ${pass}`;

    br = await browserType.launch(
      process.env.QA_CHROME_PATH && ENG === 'chromium' ? { executablePath: process.env.QA_CHROME_PATH } : {},
    );

    const runViewport = async (size) => {
      const at = `${size.name}, ${ENG}`;
      const ctx = await br.newContext({
        ignoreHTTPSErrors: true,
        viewport: { width: size.w, height: size.h },
        deviceScaleFactor: 2,
        colorScheme: 'dark',
        isMobile: size.phone,
        hasTouch: size.phone,
        locale: 'en-GB',
      });
      await ctx.addInitScript(COUNT);
      const page = await ctx.newPage();
      const wrong = [];
      page.on('pageerror', (e) => wrong.push(String(e)));
      const look = () => page.evaluate(LOOK);
      const shot = (n) => page.screenshot({ path: path.join(SHOTS, `${size.name}-${n}.png`) });
      const say = async (words) => {
        await page.locator('[data-novie-box]').fill(words);
        await page.locator('[data-novie-send]').click();
      };
      const waitLightOut = async (tClick) => {
        await page.locator('[data-novie-ask]').waitFor({ state: 'detached', timeout: 15_000 });
        const tDetach = Date.now();
        let l = await look();
        while (l && l.yellow > 0 && Date.now() - tDetach < 3_000) {
          await wait(50);
          l = await look();
        }
        const tOut = Date.now();
        return { yellow: l?.yellow ?? -1, detachMs: tOut - tDetach, clickMs: tOut - tClick };
      };

      try {
        // Sign in via the server's own Set-Cookie lines, open #/agents, then turn "Moving background" on in Settings > Appearance.
        await page.goto(`${ORIGIN}/made-up-sign-in`);
        await page.goto(`${ORIGIN}/ui-v2.html#/agents`);
        await page.locator('[data-novie-tab="open"]').waitFor({ timeout: 20_000 });
        check(await page.locator('[data-moving-background], [data-dots]').count() === 0, `${at}: setup: off before switching on in Settings`);

        await page.evaluate(() => { window.location.hash = '#/settings/appearance'; });
        const sw = page.locator('[data-testid="settings-moving-background"]');
        await sw.waitFor({ timeout: 15_000 });
        await sw.scrollIntoViewIfNeeded();
        await sw.click();
        check(await sw.getAttribute('aria-checked') === 'true', `${at}: setup: Moving background switch turned on in Settings`);

        await page.evaluate(() => { window.location.hash = '#/agents'; });
        await page.locator('[data-novie-tab="open"]').waitFor({ timeout: 20_000 });
        await page.locator('[data-dots="back"]').waitFor({ state: 'attached', timeout: 15_000 });
        await wait(600);

        // State 1: nothing runs -> the sun, still.
        check(await settled(page), `${at}: state 1: sun stops drawing`);
        const s1 = await look();
        check(s1?.picture === 'rest' && !s1.works && s1.drawn && s1.bright > 100, `${at}: state 1: nothing runs shows still sun`, s1);
        check(s1?.over <= 0 && s1?.room === 0, `${at}: state 1: takes no layout room and does not overflow`, s1);
        check(s1?.lines > 0 && !s1.strong.length, `${at}: state 1: behind ${s1?.lines} line(s) dots stay faint`, s1?.strong);
        await shot('1-sun');

        // State 2: he sends, she starts with a step -> picture of that step within 2 s of the words.
        await say('#tillstop please');
        await page.locator('[data-novie-now]').filter({ hasText: /running a command/i }).waitFor({ timeout: 20_000 });
        const wordsAt = Date.now();
        const sawCode = await page.locator('[data-moving-background="code"][data-works]').waitFor({ state: 'attached', timeout: 5_000 }).then(() => true, () => false);
        const took = Date.now() - wordsAt;
        check(sawCode && took < 2_000, `${at}: state 2: terminal step picture within 2 s of words (${took} ms)`, { sawCode, took });
        await wait(1_200);
        const s2 = await look();
        check(s2?.picture === 'code' && s2.works && s2.drawn && s2.bright > 100, `${at}: state 2: terminal step shows moving "code"`, s2);
        check(s2?.over <= 0 && s2?.room === 0, `${at}: state 2: takes no layout room and does not overflow`, s2);
        check(s2?.lines > 0 && !s2.strong.length, `${at}: state 2: behind ${s2?.lines} line(s) dots stay faint`, s2?.strong);
        const picsStart = await page.evaluate(() => window.qa.pictures);
        const moved = await page.waitForFunction((n) => window.qa.pictures > n + 8, picsStart, { timeout: 5_000 }).then(() => true, () => false);
        check(moved, `${at}: state 2: "code" picture moves`, { picsStart });
        await shot('2-step');

        await page.locator('[data-novie-stop]').click();
        await page.locator('[data-novie-live]').waitFor({ state: 'detached', timeout: 15_000 });
        await page.locator('[data-moving-background="rest"]').waitFor({ state: 'attached', timeout: 10_000 });
        check(await settled(page), `${at}: state 2: after Stop returns to still sun`);

        // State 5: she asks to run something -> one yellow light, picture still, 2,400 dots.
        await say('#command please');
        await page.locator('[data-novie-ask]').waitFor({ timeout: 15_000 });
        await wait(2_200);
        const s5 = await look();
        check(s5?.drawn && s5.bright > 100 && s5.yellow > 30 && s5.yellow < 1_200, `${at}: state 5: one yellow light`, s5);
        check(s5?.picture === 'rest' && !s5.works, `${at}: state 5: picture stands still while asking`, s5);
        check(s5?.lines > 0 && !s5.strong.length, `${at}: state 5: behind ${s5?.lines} line(s) dots stay faint`, s5?.strong);
        const cardBg = await page.locator('[data-novie-ask]').evaluate((e) => getComputedStyle(e).backgroundColor);
        check(/^rgb\(/.test(cardBg), `${at}: state 5: question card has a solid ground`, cardBg);
        await shot('5-ask');

        await page.evaluate(() => { window.location.hash = '#/settings/appearance'; });
        const row = page.locator('[data-ap-dots]');
        await row.waitFor({ timeout: 15_000 });
        if (!(await row.locator('[data-dots-counted]').count())) await row.locator('[data-count-dots]').click();
        const countedText = await row.locator('[data-dots-counted]').innerText();
        check(/2,400.*2,400/.test(countedText) && !/yellow/i.test(countedText), `${at}: state 5: dot count reports 2,400 (${countedText})`, countedText);

        await page.evaluate(() => { window.location.hash = '#/agents'; });
        await page.locator('[data-novie-ask]').waitFor({ timeout: 15_000 });
        await page.locator('[data-dots="back"]').waitFor({ state: 'attached', timeout: 15_000 });
        await wait(1_200);
        const s5Back = await look();
        check(s5Back?.yellow > 30 && s5Back.yellow < 1_200, `${at}: state 5: yellow light present after returning from Settings`, s5Back);

        // State 6a: he denies -> light out within a second, then next real state (still sun after reply ends).
        const denyBtn = page.locator('[data-novie-deny]');
        await denyBtn.scrollIntoViewIfNeeded();
        const tDenyClick = Date.now();
        await denyBtn.click();
        const denyOut = await waitLightOut(tDenyClick);
        check(denyOut.yellow === 0 && denyOut.detachMs <= 1_000, `${at}: state 6 (deny): light out in ${denyOut.detachMs} ms after card closed (${denyOut.clickMs} ms from click)`, denyOut);
        await page.locator('[data-novie-answered="deny"]').last().waitFor({ timeout: 10_000 });
        await page.locator('[data-novie-live]').waitFor({ state: 'detached', timeout: 15_000 });
        await page.locator('[data-moving-background="rest"]').waitFor({ state: 'attached', timeout: 10_000 });
        check(await settled(page), `${at}: state 6 (deny): settles back to still sun`);
        const s6Deny = await look();
        check(s6Deny?.picture === 'rest' && !s6Deny.works && s6Deny.yellow === 0 && s6Deny.drawn, `${at}: state 6 (deny): next real state is still sun`, s6Deny);
        await shot('6-denied');

        // State 6b: he allows once -> light out within a second, then next real state.
        await say('#command allow please');
        await page.locator('[data-novie-ask]').waitFor({ timeout: 15_000 });
        await wait(2_200);
        const s6Ask = await look();
        check(s6Ask?.yellow > 30 && s6Ask.yellow < 1_200 && !s6Ask.works, `${at}: state 6 (allow): yellow light and still picture before allow`, s6Ask);
        const allowBtn = page.locator('[data-novie-allow]');
        await allowBtn.scrollIntoViewIfNeeded();
        const tAllowClick = Date.now();
        await allowBtn.click();
        const allowOut = await waitLightOut(tAllowClick);
        check(allowOut.yellow === 0 && allowOut.detachMs <= 1_000, `${at}: state 6 (allow): light out in ${allowOut.detachMs} ms after card closed (${allowOut.clickMs} ms from click)`, allowOut);
        await page.locator('[data-novie-answered="once"]').last().waitFor({ timeout: 10_000 });
        await page.locator('[data-novie-live]').waitFor({ state: 'detached', timeout: 15_000 });
        await shot('6-allowed');

        // State 7: the answer ends -> sun, then still: the loop stops.
        await page.locator('[data-moving-background="rest"]').waitFor({ state: 'attached', timeout: 10_000 });
        check(await settled(page), `${at}: state 7: after answer ends it settles`);
        const beforeRest = await page.evaluate(() => window.qa.pictures);
        await wait(REST_MS);
        const afterRest = await page.evaluate(() => window.qa.pictures);
        check(afterRest === beforeRest, `${at}: state 7: loop stopped (${afterRest - beforeRest} drawings in ${REST_MS / 1_000} s)`, { beforeRest, afterRest });
        const s7 = await look();
        check(s7?.picture === 'rest' && !s7.works && s7.yellow === 0 && s7.drawn && s7.bright > 100 && !s7.strong.length, `${at}: state 7: sun stays still and legible`, s7);
        await shot('7-end');

        check(!wrong.length, `${at}: no page errors`, wrong);
      } catch (e) {
        check(false, `${at}: stopped: ${String(e.message).slice(0, 600)}`);
        await shot('error').catch(() => {});
      } finally {
        await ctx.close();
      }
    };

    for (const size of SIZES) {
      await runViewport(size);
    }
  } finally {
    await Promise.race([br?.close().catch(() => {}), wait(4_000)]);
    for (const k of kids) k.kill();
    front.close();
    if (tempPlace) fs.rmSync(place, { recursive: true, force: true });
    else fs.rmSync(data, { recursive: true, force: true });
  }

  console.log(`${passed} passed, ${failed} failed`);
  process.exit(failed ? 1 : 0);
})();
