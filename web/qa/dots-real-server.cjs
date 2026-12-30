#!/usr/bin/env node
'use strict';
// Real-server browser check for the moving dots behind Novie's page (states 1-11).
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
  // A message's time that he hasn't tapped for is cut to one point: nobody sees it, and the page doesn't count it as a word.
  const cut = (e) => {
    for (let x = e; x && x !== nt; x = x.parentElement) {
      const r = x.getBoundingClientRect();
      if (r.width <= 1 && r.height <= 1 && getComputedStyle(x).overflow === 'hidden') return true;
    }
    return false;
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
    if (!n.nodeValue.trim() || e.closest('.sr-only, .nt-foot-run') || cut(e) || !ground(e)) continue;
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
      // 36 (~14%) allows a neighbouring dot's soft anti-aliased edge on small timestamps (observed 33 on "09:15").
      if (most > 36) out.strong.push([n.nodeValue.trim().slice(0, 24), most]);
    }
  }
  return out;
};

// While her words come in, a line can move between a drawing and this look at it. A dot that is too strong for a word is so in the next drawings too: only that counts.
const calmLook = async (page) => {
  const first = await page.evaluate(LOOK);
  for (let i = 0; first?.strong.length && i < 3; i += 1) {
    await wait(120);
    const again = new Set((await page.evaluate(LOOK))?.strong.map(([words]) => words));
    const gone = first.strong.filter(([words]) => !again.has(words));
    if (gone.length) console.log(`  in one drawing only: ${JSON.stringify(gone)}`);
    first.strong = first.strong.filter(([words]) => again.has(words));
  }
  return first;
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

// Polls from Node because the server CSP forbids eval, which page.waitForFunction requires.
const waitPictures = async (page, start, more, timeoutMs = 5_000) => {
  const until = Date.now() + timeoutMs;
  while (Date.now() < until) {
    const n = await page.evaluate(() => window.qa.pictures);
    if (n > start + more) return true;
    await wait(100);
  }
  return false;
};

const SIZES = [
  { name: '390x844', w: 390, h: 844, phone: true },
  { name: '1440x900', w: 1440, h: 900, phone: false },
];

const EXPECTED_SCENES = ['read', 'look', 'write', 'weigh', 'code', 'voice'];
const WORDS_FOR = {
  read: new Set(['reading', 'looking into her memory']),
  look: new Set(['looking at a picture', 'searching', 'reading a web page', 'using a screen']),
  write: new Set(['writing', 'drawing']),
  weigh: new Set(['planning', 'thinking', 'asking something']),
  code: new Set(['running a command', 'using a tool', 'working with a helper']),
  voice: new Set(['listening']),
};
const KIND_META = {
  reading: { scene: 'read', word: 'reading' },
  memory: { scene: 'read', word: 'looking into her memory' },
  looking: { scene: 'look', word: 'looking at a picture' },
  searching: { scene: 'look', word: 'searching' },
  browsing: { scene: 'look', word: 'reading a web page' },
  screen: { scene: 'look', word: 'using a screen' },
  writing: { scene: 'write', word: 'writing' },
  drawing: { scene: 'write', word: 'drawing' },
  planning: { scene: 'weigh', word: 'planning' },
  thinking: { scene: 'weigh', word: 'thinking' },
  asking: { scene: 'weigh', word: 'asking something' },
  terminal: { scene: 'code', word: 'running a command' },
  tool: { scene: 'code', word: 'using a tool' },
  helping: { scene: 'code', word: 'working with a helper' },
  listening: { scene: 'voice', word: 'listening' },
};
const ALL_KINDS = Object.keys(KIND_META);
const cleanStepText = (raw) => String(raw || '').replace(/\s*·.*$/, '').trim().toLowerCase();

const checkSunStill = async (page, waitMs = 1_200) => {
  const ok = await page.evaluate(() => {
    const c = document.querySelector('[data-dots="back"]');
    if (!c || !c.width || !c.height) return false;
    const W = c.width;
    const H = c.height;
    const d = c.getContext('2d', { willReadFrequently: true }).getImageData(0, 0, W, H).data;
    const at = c.getBoundingClientRect();
    const dpr = at.width ? W / at.width : 1;
    let yn = 0; let yx = 0; let yy = 0;
    for (let y = 0; y < H; y += 1) {
      for (let x = 0; x < W; x += 1) {
        const i = (y * W + x) * 4;
        if (d[i + 3] > 130 && d[i] - d[i + 2] > 60 && d[i + 1] - d[i + 2] > 30) {
          yn += 1; yx += x; yy += y;
        }
      }
    }
    const yellow = yn ? [yx / yn, yy / yn] : null;
    const pixels = new Uint8Array(W * H);
    for (let y = 0; y < H; y += 1) {
      for (let x = 0; x < W; x += 1) {
        const i = (y * W + x) * 4;
        // High-alpha non-yellow pixels isolate the picture's own dots from drifting dust (a <= 0.46).
        const isYellow = d[i] - d[i + 2] > 60 && d[i + 1] - d[i + 2] > 30;
        pixels[y * W + x] = isYellow ? 0 : d[i + 3];
      }
    }
    window.__sunSnap = { W, H, r: 50 * dpr, yellow, pixels };
    return true;
  });
  if (!ok) return { ok: false, reason: 'no canvas' };
  await wait(waitMs);
  return page.evaluate(() => {
    const a = window.__sunSnap;
    delete window.__sunSnap;
    const c = document.querySelector('[data-dots="back"]');
    if (!a || !c || c.width !== a.W || c.height !== a.H) return { ok: false, reason: 'no canvas' };
    const { W, H, r } = a;
    const d = c.getContext('2d', { willReadFrequently: true }).getImageData(0, 0, W, H).data;
    let yn = 0; let yx = 0; let yy = 0;
    for (let y = 0; y < H; y += 1) {
      for (let x = 0; x < W; x += 1) {
        const i = (y * W + x) * 4;
        if (d[i + 3] > 130 && d[i] - d[i + 2] > 60 && d[i + 1] - d[i + 2] > 30) {
          yn += 1; yx += x; yy += y;
        }
      }
    }
    const yellowB = yn ? [yx / yn, yy / yn] : null;
    let total = 0;
    let changed = 0;
    for (let y = 0; y < H; y += 1) {
      for (let x = 0; x < W; x += 1) {
        if (a.yellow && Math.hypot(x - a.yellow[0], y - a.yellow[1]) < r) continue;
        if (yellowB && Math.hypot(x - yellowB[0], y - yellowB[1]) < r) continue;
        const i = (y * W + x) * 4;
        const isYellowB = d[i] - d[i + 2] > 60 && d[i + 1] - d[i + 2] > 30;
        const av = a.pixels[y * W + x];
        const bv = isYellowB ? 0 : d[i + 3];
        if (av > 130 || bv > 130) {
          total += 1;
          if (Math.abs(av - bv) > 12) changed += 1;
        }
      }
    }
    return { ok: total > 100 && changed / total < 0.02, total, changed, pct: total ? Math.round((changed / total) * 1000) / 10 : 0 };
  });
};

(async () => {
  const tempPlace = !process.env.QA_PLACE;
  let place = null;
  let data = null;
  let br = null;
  let front = null;
  const kids = [];
  const frontSockets = new Set();
  const upSockets = new Set();
  const dropTraffic = () => {
    for (const s of upSockets) s.destroy();
    for (const s of frontSockets) s.destroy();
    upSockets.clear();
    frontSockets.clear();
  };
  let cutProxy = false;

  try {
    place = tempPlace
      ? fs.mkdtempSync(path.join(os.tmpdir(), 'dots-real-'))
      : path.resolve(process.env.QA_PLACE);
    if (!tempPlace) fs.rmSync(place, { recursive: true, force: true });
    fs.mkdirSync(SHOTS, { recursive: true });
    data = path.join(place, 'data');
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
    front = https.createServer(
      { key: fs.readFileSync(tlsKey), cert: fs.readFileSync(tlsCert) },
      (q, r) => {
        if (cutProxy) {
          q.socket?.destroy();
          return;
        }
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
          if (cutProxy || r.destroyed) { a.destroy(); return; }
          r.writeHead(a.statusCode, a.headers);
          a.pipe(r);
        });
        up.on('socket', (s) => {
          if (!upSockets.has(s)) {
            upSockets.add(s);
            s.once('close', () => upSockets.delete(s));
          }
        });
        up.on('error', () => {
          if (!r.destroyed && !r.headersSent) r.writeHead(502);
          if (!r.destroyed) r.end();
        });
        q.pipe(up);
      },
    );
    front.on('connection', (s) => {
      frontSockets.add(s);
      s.once('close', () => frontSockets.delete(s));
    });
    await new Promise((r) => front.listen(port, '127.0.0.1', r));

    let srv = await start();
    sql(data, "INSERT OR REPLACE INTO settings(key,value) VALUES('setup_code_hash',?)", [sha('made-up-code')]);
    const call = async (p, body, jar = '', csrf = '', method = 'POST') => {
      const res = await fetch(`http://127.0.0.1:${uiPort}${p}`, {
        method,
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

    // The server only answers feature flags after its startup grace window (~20 s); wait before opening the first page.
    const featStart = Date.now();
    let novieReady = false;
    while (Date.now() - featStart < 45_000) {
      try {
        const res = await fetch(`http://127.0.0.1:${uiPort}/api/features`, {
          headers: {
            origin: ORIGIN,
            'sec-fetch-site': 'same-origin',
            'x-forwarded-proto': 'https',
            cookie: jar,
          },
        });
        if (res.ok) {
          const body = await res.json();
          if (body?.flags?.novieTab === true) {
            novieReady = true;
            break;
          }
        }
      } catch { /* not ready yet */ }
      await wait(500);
    }
    const featMs = Date.now() - featStart;
    console.log(`  setup: /api/features novieTab=${novieReady} after ${featMs} ms`);
    if (!novieReady) throw new Error(`/api/features did not report novieTab: true within 45 s (${featMs} ms)`);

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
      let page = await ctx.newPage();
      const wrong = [];
      const attachPageErrors = (pg) => { pg.on('pageerror', (e) => wrong.push(String(e))); };
      attachPageErrors(page);
      const look = () => calmLook(page);
      const shot = (n) => page.screenshot({ path: path.join(SHOTS, `${size.name}-${n}.png`) });
      const say = async (words) => {
        await page.locator('[data-novie-box]').fill(words);
        await page.locator('[data-novie-send]').click();
      };
      const glance = () => page.evaluate(() => {
        document.dispatchEvent(new Event('visibilitychange'));
        window.dispatchEvent(new Event('focus'));
        window.dispatchEvent(new Event('online'));
      });
      const waitLightOut = async (tClick) => {
        await page.locator('[data-novie-ask]').waitFor({ state: 'detached', timeout: 15_000 });
        const tDetach = Date.now();
        let l = await look();
        while (l && l.yellow > 0 && Date.now() - tDetach < 3_000) {
          await wait(50);
          l = await look();
        }
        const tOut = Date.now();
        return { yellow: l?.yellow ?? -1, clickToDetachMs: tDetach - tClick, detachMs: tOut - tDetach, clickMs: tOut - tClick };
      };

      try {
        // Fresh door state and empty talk per viewport size.
        await ask({ test: 'set', history: [], novie: 'awake', wakes: null, doing: null, byTap: true });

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

        // State 2: he sends, she starts with a step -> picture of that step within 2 s of the words, not before them.
        await page.evaluate(() => {
          window.s2 = { sendAt: performance.now(), wordsAt: null, codeAt: null };
          const obs = new MutationObserver(() => {
            if (window.s2.wordsAt === null && /running a command/i.test(document.querySelector('[data-novie-now]')?.innerText || '')) {
              window.s2.wordsAt = performance.now();
            }
            const el = document.querySelector('[data-moving-background="code"][data-works]');
            if (el && window.s2.codeAt === null) window.s2.codeAt = performance.now();
          });
          obs.observe(document.querySelector('.nt'), { subtree: true, childList: true, characterData: true, attributes: true, attributeFilter: ['data-moving-background', 'data-works'] });
          window.s2Obs = obs;
        });
        await say('#tillstop please');
        await page.locator('[data-novie-now]').filter({ hasText: /running a command/i }).waitFor({ timeout: 20_000 });
        const sawCode = await page.locator('[data-moving-background="code"][data-works]').waitFor({ state: 'attached', timeout: 5_000 }).then(() => true, () => false);
        const s2Time = await page.evaluate(() => { window.s2Obs?.disconnect(); return window.s2; });
        const sentToWords = s2Time.wordsAt !== null ? Math.round(s2Time.wordsAt - s2Time.sendAt) : -1;
        const sentToCode = s2Time.codeAt !== null ? Math.round(s2Time.codeAt - s2Time.sendAt) : -1;
        const wordsToCode = s2Time.wordsAt !== null && s2Time.codeAt !== null ? Math.round(s2Time.codeAt - s2Time.wordsAt) : -1;
        console.log(`  ${at}: state 2 timing: sent->words ${sentToWords} ms, sent->code ${sentToCode} ms, words->code ${wordsToCode} ms`);
        check(sawCode && wordsToCode >= 0 && wordsToCode < 2_000, `${at}: state 2: terminal step picture appears after words and within 2 s (${wordsToCode} ms)`, { sawCode, sentToWords, sentToCode, wordsToCode });
        await wait(1_200);
        const s2 = await look();
        check(s2?.picture === 'code' && s2.works && s2.drawn && s2.bright > 100, `${at}: state 2: terminal step shows moving "code"`, s2);
        check(s2?.over <= 0 && s2?.room === 0, `${at}: state 2: takes no layout room and does not overflow`, s2);
        check(s2?.lines > 0 && !s2.strong.length, `${at}: state 2: behind ${s2?.lines} line(s) dots stay faint`, s2?.strong);
        const picsStart = await page.evaluate(() => window.qa.pictures);
        const moved = await waitPictures(page, picsStart, 8, 5_000);
        check(moved, `${at}: state 2: "code" picture moves`, { picsStart });
        await shot('2-step');

        await page.locator('[data-novie-stop]').click();
        await page.locator('[data-novie-live]').waitFor({ state: 'detached', timeout: 15_000 });
        await page.locator('[data-moving-background="rest"]').waitFor({ state: 'attached', timeout: 10_000 });
        check(await settled(page), `${at}: state 2: after Stop returns to still sun`);

        // State 3: all 15 kinds in a row (some 100 ms, some 2 s) -> newest step, each picture >= 1.2 s, words and picture agree.
        await page.evaluate(() => {
          const el = document.querySelector('[data-moving-background]');
          const readWords = () => document.querySelector('[data-novie-now]')?.innerText || '';
          window.stepLog = [{ pic: el.dataset.movingBackground, at: performance.now(), words: readWords() }];
          window.stepWords = new Set();
          const noteWords = () => {
            const w = readWords().replace(/\s*·.*$/, '').trim().toLowerCase();
            if (w) window.stepWords.add(w);
          };
          const mo = new MutationObserver(() => {
            noteWords();
            const cur = el.dataset.movingBackground;
            if (window.stepLog.at(-1)?.pic !== cur) {
              window.stepLog.push({ pic: cur, at: performance.now(), words: readWords() });
            }
          });
          mo.observe(document.querySelector('.nt'), { subtree: true, childList: true, characterData: true, attributes: true, attributeFilter: ['data-moving-background'] });
          window.stepObs = mo;
        });
        await say('#allsteps please');
        let shotPromise = null;
        const shotTimer = setTimeout(() => { shotPromise = shot('3-steps').catch(() => {}); }, 6_000);
        await page.locator('[data-novie-live]').waitFor({ timeout: 15_000 });
        await page.locator('[data-novie-live]').waitFor({ state: 'detached', timeout: 30_000 });
        clearTimeout(shotTimer);
        if (shotPromise) await shotPromise;
        await page.locator('[data-moving-background="rest"]').waitFor({ state: 'attached', timeout: 10_000 });
        check(await settled(page), `${at}: state 3: settles back to sun after all 15 steps`);
        const stepData = await page.evaluate(() => {
          window.stepObs?.disconnect();
          return { log: window.stepLog, words: [...window.stepWords] };
        });
        const activeLog = stepData.log.filter((e) => e.pic !== 'rest');
        const order = activeLog.map((e) => e.pic);
        check(
          order.join(',') === EXPECTED_SCENES.join(',') && stepData.log.at(-1)?.pic === 'rest',
          `${at}: state 3: scene order matches (${stepData.log.map((e) => e.pic).join(' -> ')})`,
          stepData.log,
        );
        const durations = stepData.log.slice(1, -1).map((e, i) => ({
          pic: e.pic,
          ms: Math.round(stepData.log[i + 2].at - e.at),
        }));
        const activeCount = durations.filter((d) => d.pic !== 'rest').length;
        const leastMs = durations.length ? Math.min(...durations.map((d) => d.ms)) : 0;
        check(activeCount === EXPECTED_SCENES.length && leastMs >= 1_150, `${at}: state 3: every picture shown >= 1,150 ms (min ${leastMs} ms; ${activeCount} non-rest)`, durations);
        const mismatches = activeLog.filter((e) => {
          const w = cleanStepText(e.words);
          return !WORDS_FOR[e.pic]?.has(w);
        });
        check(mismatches.length === 0, `${at}: state 3: words and picture agree at every scene change`, mismatches);
        const provenKinds = new Set(ALL_KINDS.filter((k) => stepData.words.includes(KIND_META[k].word)));
        const missingKinds = ALL_KINDS.filter((k) => !provenKinds.has(k));
        console.log(`  ${at}: state 3 (#allsteps): saw ${provenKinds.size}/15 kind label(s); re-checking at 1.5 s: ${missingKinds.join(', ') || 'none'}`);
        for (const kind of missingKinds) {
          const { scene, word } = KIND_META[kind];
          await say(`#step-${kind} please`);
          const sawWord = await page.locator('[data-novie-now]').filter({ hasText: new RegExp(word, 'i') }).waitFor({ timeout: 15_000 }).then(() => true, () => false);
          const kwAt = Date.now();
          const sawScene = sawWord && await page.locator(`[data-moving-background="${scene}"][data-works]`).waitFor({ state: 'attached', timeout: 5_000 }).then(() => true, () => false);
          const kwTook = Date.now() - kwAt;
          if (sawWord && sawScene && kwTook < 2_000) provenKinds.add(kind);
          else check(false, `${at}: state 3 (re-check ${kind}): expected "${word}" with moving "${scene}" within 2 s (${kwTook} ms)`, { sawWord, sawScene, kwTook });
          await page.locator('[data-novie-live]').waitFor({ state: 'detached', timeout: 15_000 });
          await page.locator('[data-moving-background="rest"]').waitFor({ state: 'attached', timeout: 10_000 });
          await settled(page);
        }
        check(provenKinds.size === ALL_KINDS.length, `${at}: state 3: all 15 step kinds proven with matching words and picture (${provenKinds.size}/15)`, ALL_KINDS.filter((k) => !provenKinds.has(k)));

        // State 4: unknown kind arrives as `tool` (door.rs:225) -> "Using a tool" and picture `code` must agree.
        await say('#badstep #slow please');
        await page.locator('[data-novie-now]').filter({ hasText: /using a tool/i }).waitFor({ timeout: 15_000 });
        const unknownWordsAt = Date.now();
        const sawUnknownCode = await page.locator('[data-moving-background="code"][data-works]').waitFor({ state: 'attached', timeout: 5_000 }).then(() => true, () => false);
        const unknownTook = Date.now() - unknownWordsAt;
        check(sawUnknownCode && unknownTook < 2_000, `${at}: state 4: unknown kind shows "Using a tool" and picture "code" within 2 s (${unknownTook} ms)`, { sawUnknownCode, unknownTook });
        await wait(1_200);
        const s4 = await look();
        check(s4?.picture === 'code' && s4.works && s4.drawn && s4.bright > 100 && !s4.strong.length, `${at}: state 4: unknown kind renders moving "code" legibly`, s4);
        await shot('4-unknown');
        await page.locator('[data-novie-stop]').click();
        await page.locator('[data-novie-live]').waitFor({ state: 'detached', timeout: 15_000 });
        await page.locator('[data-moving-background="rest"]').waitFor({ state: 'attached', timeout: 10_000 });
        check(await settled(page), `${at}: state 4: after Stop returns to still sun`);

        // State 5: she asks to run something -> one yellow light, picture's own dots stand still (checked on this same page before Deny).
        await say('#command please');
        await page.locator('[data-novie-ask]').waitFor({ timeout: 15_000 });
        await wait(2_200);
        const s5 = await look();
        check(s5?.drawn && s5.bright > 100 && s5.yellow > 30 && s5.yellow < 1_200, `${at}: state 5: one yellow light`, s5);
        check(s5?.picture === 'rest' && !s5.works, `${at}: state 5: data-moving-background is "rest" without data-works while asking`, s5);
        const s5Still = await checkSunStill(page, 1_200);
        check(s5Still.ok, `${at}: state 5: picture's own dots stand still over 1.2 s (${s5Still.changed}/${s5Still.total} = ${s5Still.pct}% changed)`, s5Still);
        check(s5?.lines > 0 && !s5.strong.length, `${at}: state 5: behind ${s5?.lines} line(s) dots stay faint`, s5?.strong);
        const cardBg = await page.locator('[data-novie-ask]').evaluate((e) => getComputedStyle(e).backgroundColor);
        check(/^rgb\(/.test(cardBg), `${at}: state 5: question card has a solid ground`, cardBg);
        await shot('5-ask');

        // State 6a: he denies on the SAME page where the question arrived -> light out <= 1 s after card closed and <= 2 s from press.
        const denyBtn = page.locator('[data-novie-deny]');
        await denyBtn.scrollIntoViewIfNeeded();
        const tDenyClick = Date.now();
        await denyBtn.click();
        const denyOut = await waitLightOut(tDenyClick);
        check(
          denyOut.yellow === 0 && denyOut.detachMs <= 1_000 && denyOut.clickMs <= 2_000,
          `${at}: state 6 (deny): card closed in ${denyOut.clickToDetachMs} ms, light out ${denyOut.detachMs} ms after card closed (${denyOut.clickMs} ms from click)`,
          denyOut,
        );
        await page.locator('[data-novie-answered="deny"]').last().waitFor({ timeout: 10_000 });
        await page.locator('[data-novie-live]').waitFor({ state: 'detached', timeout: 15_000 });
        await page.locator('[data-moving-background="rest"]').waitFor({ state: 'attached', timeout: 10_000 });
        check(await settled(page), `${at}: state 6 (deny): settles back to still sun`);
        const s6Deny = await look();
        check(s6Deny?.picture === 'rest' && !s6Deny.works && s6Deny.yellow === 0 && s6Deny.drawn, `${at}: state 6 (deny): next real state is still sun`, s6Deny);
        await shot('6-denied');

        // State 5 (dot count): check accumulated Settings > Appearance count AFTER Deny so Deny ran without remounting.
        await page.evaluate(() => { window.location.hash = '#/settings/appearance'; });
        const row = page.locator('[data-ap-dots]');
        await row.waitFor({ timeout: 15_000 });
        if (!(await row.locator('[data-dots-counted]').count())) await row.locator('[data-count-dots]').click();
        const countedText = await row.locator('[data-dots-counted]').innerText();
        check(/2,400.*2,400/.test(countedText) && !/yellow/i.test(countedText), `${at}: state 5: dot count reports 2,400 (${countedText})`, countedText);
        await page.evaluate(() => { window.location.hash = '#/agents'; });
        await page.locator('[data-dots="back"]').waitFor({ state: 'attached', timeout: 15_000 });
        await settled(page);

        // State 6b: he allows once -> light out <= 1 s after card closed and <= 2 s from press.
        // Note: made-up-door.cjs runs no step after Allow on #command, so the next real state is the still sun (rest).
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
        check(
          allowOut.yellow === 0 && allowOut.detachMs <= 1_000 && allowOut.clickMs <= 2_000,
          `${at}: state 6 (allow): card closed in ${allowOut.clickToDetachMs} ms, light out ${allowOut.detachMs} ms after card closed (${allowOut.clickMs} ms from click)`,
          allowOut,
        );
        await page.locator('[data-novie-answered="once"]').last().waitFor({ timeout: 10_000 });
        await page.locator('[data-novie-live]').waitFor({ state: 'detached', timeout: 15_000 });
        await shot('6-allowed');

        // State 7: the answer ends -> sun, then still: the loop stops.
        await page.locator('[data-moving-background="rest"]').waitFor({ state: 'attached', timeout: 10_000 });
        check(await settled(page), `${at}: state 7: after answer ends it settles`);
        // Wait 3.5 s so the free top's 2 s return redraw finishes before counting the quiet window.
        await wait(3_500);
        const beforeRest = await page.evaluate(() => window.qa.pictures);
        await wait(REST_MS);
        const afterRest = await page.evaluate(() => window.qa.pictures);
        check(afterRest === beforeRest, `${at}: state 7: loop stopped (${afterRest - beforeRest} drawings in ${REST_MS / 1_000} s)`, { beforeRest, afterRest });
        const s7 = await look();
        check(s7?.picture === 'rest' && !s7.works && s7.yellow === 0 && s7.drawn && s7.bright > 100 && !s7.strong.length, `${at}: state 7: sun stays still and legible`, s7);
        await shot('7-end');

        // State 8: cut the real line between browser and server while she works -> still picture + page words say so, then recovers.
        await say('#tillstop please');
        await page.locator('[data-novie-now]').filter({ hasText: /running a command/i }).waitFor({ timeout: 20_000 });
        await page.locator('[data-moving-background="code"][data-works]').waitFor({ state: 'attached', timeout: 5_000 });
        await wait(600);
        cutProxy = true;
        dropTraffic();
        const sawLostWords = await page.locator('[data-novie-now]').filter({ hasText: /connection is gone/i }).waitFor({ timeout: 15_000 }).then(() => true, () => false);
        const sawStillOnCut = await page.locator('[data-moving-background="code"]:not([data-works])').waitFor({ state: 'attached', timeout: 5_000 }).then(() => true, () => false);
        check(sawLostWords && sawStillOnCut, `${at}: state 8: broken line shows connection-gone words and stops picture`, { sawLostWords, sawStillOnCut });
        check(await settled(page), `${at}: state 8: picture stands still while line is cut`);
        await shot('8-cut');
        cutProxy = false;
        const sawBackCode = await page.locator('[data-moving-background="code"][data-works]').waitFor({ state: 'attached', timeout: 15_000 }).then(() => true, () => false);
        const sawBackWords = await page.locator('[data-novie-now]').filter({ hasText: /running a command/i }).waitFor({ timeout: 5_000 }).then(() => true, () => false);
        const picsBack = await page.evaluate(() => window.qa.pictures);
        const movedBack = await waitPictures(page, picsBack, 4, 5_000);
        check(sawBackCode && sawBackWords && movedBack, `${at}: state 8: after line returns, real state resumes and moves`, { sawBackCode, sawBackWords, movedBack });
        await shot('8-back');
        await page.locator('[data-novie-stop]').click();
        await page.locator('[data-novie-live]').waitFor({ state: 'detached', timeout: 15_000 });
        await page.locator('[data-moving-background="rest"]').waitFor({ state: 'attached', timeout: 10_000 });
        check(await settled(page), `${at}: state 8: after Stop returns to still sun`);

        // State 9: close page while she works and open a new one with the same sign-in -> right picture within 2 s, no jump.
        await say('#tillstop please');
        await page.locator('[data-novie-now]').filter({ hasText: /running a command/i }).waitFor({ timeout: 20_000 });
        await page.locator('[data-moving-background="code"][data-works]').waitFor({ state: 'attached', timeout: 5_000 });
        await page.close();
        page = await ctx.newPage();
        attachPageErrors(page);
        await page.addInitScript(() => {
          window.reopen = { pics: [], wordsAt: null, codeAt: null };
          const checkNow = () => {
            if (window.reopen.wordsAt === null && /running a command/i.test(document.querySelector('[data-novie-now]')?.innerText || '')) {
              window.reopen.wordsAt = performance.now();
            }
            const el = document.querySelector('[data-moving-background]');
            if (!el) return;
            const cur = el.dataset.movingBackground;
            if (window.reopen.pics.at(-1) !== cur) window.reopen.pics.push(cur);
            if (cur === 'code' && el.hasAttribute('data-works') && window.reopen.codeAt === null) {
              window.reopen.codeAt = performance.now();
            }
          };
          const mo = new MutationObserver(checkNow);
          mo.observe(document, { subtree: true, childList: true, characterData: true, attributes: true, attributeFilter: ['data-moving-background', 'data-works'] });
        });
        await page.goto(`${ORIGIN}/ui-v2.html#/agents`);
        await page.locator('[data-novie-tab="open"]').waitFor({ timeout: 20_000 });
        await page.locator('[data-novie-now]').filter({ hasText: /running a command/i }).waitFor({ timeout: 15_000 });
        await page.locator('[data-moving-background="code"][data-works]').waitFor({ state: 'attached', timeout: 10_000 });
        await wait(1_000);
        const reopen = await page.evaluate(() => window.reopen);
        const reopenLag = reopen.wordsAt !== null && reopen.codeAt !== null ? Math.round(reopen.codeAt - reopen.wordsAt) : -1;
        check(reopenLag >= -500 && reopenLag < 2_000, `${at}: state 9: reopened page shows "code" within 2 s of first words (${reopenLag} ms)`, reopen);
        check(reopen.pics.length >= 1 && reopen.pics.every((p) => p === 'code'), `${at}: state 9: no jump through another picture (${reopen.pics.join(' -> ')})`, reopen);
        const s9 = await look();
        check(s9?.picture === 'code' && s9.works && s9.drawn && s9.bright > 100 && !s9.strong.length, `${at}: state 9: reopened page renders moving "code" legibly`, s9);
        await shot('9-reopen');
        await page.locator('[data-novie-stop]').click();
        await page.locator('[data-novie-live]').waitFor({ state: 'detached', timeout: 15_000 });
        await page.locator('[data-moving-background="rest"]').waitFor({ state: 'attached', timeout: 10_000 });
        check(await settled(page), `${at}: state 9: after Stop returns to still sun`);

        // State 10: asleep / away with a future time (when he looks at the page again) -> the boat, still.
        await ask({ test: 'set', novie: 'asleep', wakes: Date.now() + 3_600_000, doing: null });
        await glance();
        await page.locator('[data-moving-background="sleep"]').waitFor({ state: 'attached', timeout: 15_000 });
        check(await settled(page), `${at}: state 10 (asleep, when he looks at the page again): boat stands still`);
        const s10Asleep = await look();
        const asleepWords = /asleep until/i.test(await page.locator('.nt').innerText());
        check(s10Asleep?.picture === 'sleep' && !s10Asleep.works && s10Asleep.drawn && s10Asleep.bright > 100 && !s10Asleep.strong.length && asleepWords, `${at}: state 10 (asleep, when he looks at the page again): shows still boat with asleep time`, { asleepWords, s10Asleep });
        await shot('10-asleep');

        await ask({ test: 'set', novie: 'away', wakes: Date.now() + 3_600_000, doing: null });
        await glance();
        await page.locator('[data-novie-away]').waitFor({ timeout: 15_000 });
        await page.locator('[data-moving-background="sleep"]').waitFor({ state: 'attached', timeout: 15_000 });
        check(await settled(page), `${at}: state 10 (away with time, when he looks at the page again): boat stands still`);
        const s10Away = await look();
        check(s10Away?.picture === 'sleep' && !s10Away.works && s10Away.drawn && s10Away.bright > 100 && !s10Away.strong.length, `${at}: state 10 (away with time, when he looks at the page again): shows still boat`, s10Away);
        await shot('10-away');

        await ask({ test: 'set', novie: 'awake', wakes: null, doing: null });
        await glance();
        await page.locator('[data-moving-background="rest"]').waitFor({ state: 'attached', timeout: 15_000 });
        await settled(page);

        // State 11: she does something elsewhere (status.doing) -> first measure by itself (no push), then verify clearing when he looks again.
        await ask({
          test: 'set',
          novie: 'awake',
          wakes: null,
          doing: {
            kind: 'elsewhere',
            where: 't3',
            words: null,
            step: 'reading',
            done: null,
            of: null,
            since: Date.now() - 60_000,
            thread: null,
          },
        });
        const noPushStart = Date.now();
        const sawByItself = await page.locator('[data-novie-doing]').filter({ hasText: /reading/i }).waitFor({ timeout: 25_000 }).then(() => true, () => false);
        const noPushMs = Date.now() - noPushStart;
        console.log(`  ${at}: state 11 (no push, page lies open): ${sawByItself ? `appeared by itself in ${noPushMs} ms` : `did not appear within ${noPushMs} ms`}`);
        if (!sawByItself) {
          await glance();
          await page.locator('[data-novie-doing]').filter({ hasText: /reading/i }).waitFor({ timeout: 15_000 });
        }
        const doingWordsAt = Date.now();
        const sawDoingRead = await page.locator('[data-moving-background="read"][data-works]').waitFor({ state: 'attached', timeout: 5_000 }).then(() => true, () => false);
        const doingTook = Date.now() - doingWordsAt;
        const how = sawByItself ? `by itself after ${noPushMs} ms` : 'when he looks at the page again';
        check(sawDoingRead && doingTook < 2_000, `${at}: state 11 (${how}): status.doing shows "read" within 2 s of words (${doingTook} ms)`, { sawByItself, noPushMs, sawDoingRead, doingTook });
        await wait(1_200);
        const s11 = await look();
        check(s11?.picture === 'read' && s11.works && s11.drawn && s11.bright > 100 && !s11.strong.length, `${at}: state 11 (${how}): elsewhere step renders moving "read" legibly`, s11);
        const pics11 = await page.evaluate(() => window.qa.pictures);
        const moved11 = await waitPictures(page, pics11, 6, 5_000);
        check(moved11, `${at}: state 11 (${how}): "read" picture moves`, { pics11 });
        await shot('11-elsewhere');
        await ask({ test: 'set', doing: null });
        await glance();
        await page.locator('[data-moving-background="rest"]').waitFor({ state: 'attached', timeout: 15_000 });
        check(await settled(page), `${at}: state 11 (when he looks at the page again): clearing status.doing returns to still sun`);

        check(!wrong.length, `${at}: no page errors`, wrong);
      } catch (e) {
        check(false, `${at}: stopped: ${String(e.message).slice(0, 600)}`);
        await shot('error').catch(() => {});
      } finally {
        cutProxy = false;
        await ctx.close();
      }
    };

    for (const size of SIZES) {
      await runViewport(size);
    }

    // Short pass in German at 320x640 for state 5 (longest words, narrowest page).
    const runGermanSmallState5 = async () => {
      const at = `320x640-de, ${ENG}`;
      await ask({ test: 'set', history: [], novie: 'awake', wakes: null, doing: null, byTap: true });
      await call('/api/account/preferences', { locale: 'de-DE' }, jar, csrf, 'PUT').catch(() => {});
      const ctx = await br.newContext({
        ignoreHTTPSErrors: true,
        viewport: { width: 320, height: 640 },
        deviceScaleFactor: 2,
        colorScheme: 'dark',
        isMobile: true,
        hasTouch: true,
        locale: 'de-DE',
      });
      await ctx.addInitScript(COUNT);
      const page = await ctx.newPage();
      const wrong = [];
      page.on('pageerror', (e) => wrong.push(String(e)));
      const look = () => calmLook(page);
      const shot = (n) => page.screenshot({ path: path.join(SHOTS, `320x640-de-${n}.png`) });
      try {
        await page.goto(`${ORIGIN}/made-up-sign-in`);
        await page.goto(`${ORIGIN}/ui-v2.html#/agents`);
        await page.locator('[data-novie-tab="open"]').waitFor({ timeout: 20_000 });
        await page.evaluate(() => { window.location.hash = '#/settings/appearance'; });
        const sw = page.locator('[data-testid="settings-moving-background"]');
        await sw.waitFor({ timeout: 15_000 });
        await sw.scrollIntoViewIfNeeded();
        await sw.click();
        await page.evaluate(() => { window.location.hash = '#/agents'; });
        await page.locator('[data-dots="back"]').waitFor({ state: 'attached', timeout: 15_000 });
        await settled(page);

        await page.locator('[data-novie-box]').fill('#command please');
        await page.locator('[data-novie-send]').click();
        await page.locator('[data-novie-ask]').waitFor({ timeout: 15_000 });
        await wait(2_200);
        const s5 = await look();
        check(s5?.drawn && s5.bright > 100 && s5.yellow > 30 && s5.yellow < 1_200, `${at}: state 5: one yellow light`, s5);
        check(s5?.picture === 'rest' && !s5.works && s5.over <= 0 && s5.room === 0, `${at}: state 5: no overflow and data-works absent`, s5);
        const still = await checkSunStill(page, 1_200);
        check(still.ok, `${at}: state 5: picture's own dots stand still over 1.2 s (${still.changed}/${still.total} = ${still.pct}% changed)`, still);
        check(s5?.lines > 0 && !s5.strong.length, `${at}: state 5: behind ${s5?.lines} line(s) dots stay faint`, s5?.strong);
        await shot('5-ask');

        const denyBtn = page.locator('[data-novie-deny]');
        await denyBtn.scrollIntoViewIfNeeded();
        const tClick = Date.now();
        await denyBtn.click();
        await page.locator('[data-novie-ask]').waitFor({ state: 'detached', timeout: 15_000 });
        const tDetach = Date.now();
        let l = await look();
        while (l && l.yellow > 0 && Date.now() - tDetach < 3_000) {
          await wait(50);
          l = await look();
        }
        const tOut = Date.now();
        const out = { yellow: l?.yellow ?? -1, clickToDetachMs: tDetach - tClick, detachMs: tOut - tDetach, clickMs: tOut - tClick };
        check(
          out.yellow === 0 && out.detachMs <= 1_000 && out.clickMs <= 2_000,
          `${at}: state 6 (deny): card closed in ${out.clickToDetachMs} ms, light out ${out.detachMs} ms after card closed (${out.clickMs} ms from click)`,
          out,
        );
        check(!wrong.length, `${at}: no page errors`, wrong);
      } catch (e) {
        check(false, `${at}: stopped: ${String(e?.message || e).slice(0, 600)}`);
        await shot('error').catch(() => {});
      } finally {
        await ctx.close();
      }
    };
    await runGermanSmallState5();
  } catch (e) {
    check(false, `stopped before completion: ${String(e?.message || e).slice(0, 600)}`);
  } finally {
    await Promise.race([br?.close().catch(() => {}), wait(4_000)]);
    for (const k of kids) k.kill();
    dropTraffic();
    front?.close();
    if (place) {
      if (tempPlace) fs.rmSync(place, { recursive: true, force: true });
      else if (data) fs.rmSync(data, { recursive: true, force: true });
    }
  }

  console.log(`${passed} passed, ${failed} failed`);
  process.exit(failed ? 1 : 0);
})();
