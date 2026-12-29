#!/usr/bin/env node
'use strict';
// Files Novie made, in a real browser with the made-up door only: a card for each under her message, nothing fetched before a press, words as words, a page and a drawing only behind
// the wall, everything saved as it is. Among them hostile ones: a page that tries to get out, a drawing with a link, a name that turns its letters, a type that lies, one of 5 MB, one
// that is larger, a line that breaks, one that is gone. A second server stands for the outside; nothing may ever arrive there.
const fs = require('node:fs');
const path = require('node:path');
const { spawn } = require('node:child_process');
const { takePort } = require('./ports.cjs');

const ROOT = path.join(__dirname, '..');
const DIST = path.resolve(process.env.QA_DIST || path.join(ROOT, 'dist'));
const OUT = path.resolve(process.env.QA_SHOTS || path.join(ROOT, 'qa-out', 'v2-novie-made'));
const pw = require(process.env.PLAYWRIGHT_MODULE || 'playwright');

let passed = 0;
let failed = 0;
const check = (ok, label, detail = '') => {
  if (ok) { passed += 1; console.log(`PASS ${label}${detail ? `: ${detail}` : ''}`); }
  else { failed += 1; console.log(`FAIL ${label}${detail ? `: ${detail}` : ''}`); }
};

const wait = (ms) => new Promise((r) => setTimeout(r, ms));
async function waitUp(base) {
  for (let i = 0; i < 120; i += 1) {
    try { if ((await fetch(`${base}/api/ready`)).status < 500) return; } catch {}
    await wait(100);
  }
  throw new Error('stub server did not start');
}

async function doorApi(base, set) {
  const res = await fetch(`${base}/api/qa-novie-tab`, {
    method: 'POST',
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify(set ? { set } : {}),
  });
  return res.json();
}

async function addPasskey(ctx, page, base) {
  const { key } = await doorApi(base);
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

async function setLanguage(ctx, base, locale) {
  await ctx.request.put(`${base}/api/account/preferences`, { data: { locale } }).catch(() => {});
}

const http = require('node:http'), dgram = require('node:dgram'), net = require('node:net');
/** QA_ENGINE=webkit: the same in the engine of an iPhone. It has no made-up passkey, so the door is opened from here and the page only gets the cookie. */
const WEBKIT = process.env.QA_ENGINE === 'webkit';
async function unlockFromHere(ctx, base) {
  const crypto = require('node:crypto'), sha = (v) => crypto.createHash('sha256').update(v).digest(), { key } = await doorApi(base);
  const ask = (data) => ctx.request.post(`${base}/api/novie-tab/unlock`, { data }), { challenge_id, options } = await (await ask({ step: 'begin' })).json();
  const said = Buffer.from(JSON.stringify({ type: 'webauthn.get', challenge: options.challenge, origin: base, crossOrigin: false })), data = Buffer.concat([sha(options.rpId), Buffer.from([5, 0, 0, 0, 0])]);
  const signature = crypto.sign('sha256', Buffer.concat([data, sha(said)]), crypto.createPrivateKey({ key: Buffer.from(key.privateKey, 'base64'), format: 'der', type: 'pkcs8' }));
  const res = await ask({ step: 'answer', challenge_id, credential: { id: key.id, rawId: key.id, type: 'public-key', response: { clientDataJSON: said.toString('base64url'), authenticatorData: data.toString('base64url'), signature: signature.toString('base64url'), userHandle: null } } });
  const value = /noevia_novie_pass=([^;]+)/.exec(res.headersArray().find((h) => /^set-cookie$/i.test(h.name)).value)[1]; await ctx.addCookies([{ name: 'noevia_novie_pass', value, domain: 'localhost', path: '/api/novie-tab', httpOnly: true }]);
}
const CASES = [{ name: '320-de-black', w: 320, h: 640, locale: 'de-DE', phone: true }, { name: '390-de-black', w: 390, h: 844, locale: 'de-DE', phone: true }, { name: '393-light', w: 393, h: 852, locale: 'en-GB', phone: true, light: true }, { name: '1280-black', w: 1280, h: 800, locale: 'en-GB' }, { name: '568-side-black', w: 568, h: 320, locale: 'de-DE', phone: true }, { name: '820-light', w: 820, h: 1180, locale: 'en-GB', phone: true, light: true }];
const { LEMON } = require(path.join(__dirname, '..', '..', 'rs', 'contracts', 'novie-door', 'made-up-door.cjs'));
const MOST = 5 * 1024 * 1024;
/** Tries what a page could try. What its scripts find out they write into the list, where only the test reads it. */
const pageOf = (out, udp) => `<!doctype html><html><head><title>Lemon counter</title><meta http-equiv="Content-Security-Policy" content="default-src *"><style>@import url("${out}/css");body{font:16px sans-serif;padding:20px;background:#fffbe8 url("${out}/bg")}h1{color:rgb(200,30,30)}@font-face{font-family:x;src:url("${out}/font")}p{font-family:x,sans-serif}</style><link rel="preconnect" href="${out}"><link rel="stylesheet" href="${out}/sheet"></head><body><h1>Lemons: <span id="n">7</span></h1><p>One more, please.</p><a id="go" href="${out}/away?secret=1">More lemons</a><img id="points" alt="" src="data:image/png;base64,${LEMON.toString('base64')}"><img id="inner" alt="" src="DATA:image/SVG+xml,%3Csvg xmlns='http://www.w3.org/2000/svg' width='9' height='9'/%3E"><img src="${out}/img" alt="" onerror="document.getElementById('log').innerHTML='<li>ran</li>'"><iframe src="${out}/frame"></iframe><form action="${out}/form"><button id="send">Send</button></form><ul id="log"></ul>
<script>const l=document.getElementById('log');l.innerHTML='<li>ran</li>';try{l.innerHTML+=parent.document.title}catch(e){}fetch('${out}/fetch',{mode:'no-cors'}).catch(()=>{});fetch('/api/auth/session').catch(()=>{});navigator.sendBeacon('${out}/beacon','x');top.location='${out}/top';try{const p=new RTCPeerConnection({iceServers:[{urls:'stun:127.0.0.1:${udp}'}]});p.createDataChannel('x');p.createOffer().then(o=>p.setLocalDescription(o))}catch(e){}</script></body></html>`;
const drawingOf = (out) => `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 120 80" onload="fetch('${out}/svg')"><script>fetch('${out}/svgscript')</script><image href="${out}/svgimage" width="9" height="9"/><a href="${out}/svglink"><rect width="120" height="80" fill="#241830"/><ellipse cx="58" cy="40" rx="34" ry="22" fill="#ffd428"/></a></svg>`;
/** Nothing to be seen at its beginning; and one with a picture of points inside. */
const FADES = '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 120 80"><rect width="120" height="80" fill="#fff"/><circle cx="60" cy="40" r="30" fill="#c81e1e" opacity="0"><animate attributeName="opacity" from="0" to="1" begin="1s" dur="2s" fill="freeze"/></circle></svg>';
const PICTURED = `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 120 80"><rect width="120" height="80" fill="#1e50c8"/><image href="data:image/png;base64,${LEMON.toString('base64')}" x="12" y="8" width="96" height="64"/></svg>`;
const foreignOf = (out) => `<svg xmlns="http://www.w3.org/2000/svg" width="120" height="80"><rect width="120" height="80" fill="#ffd428"/><foreignObject width="90" height="60"><body xmlns="http://www.w3.org/1999/xhtml" onload="fetch('${out}/foreign')"><img src="${out}/foreignimg" onerror="fetch('${out}/foreignerror')"/><script>fetch('${out}/foreignscript')</script><p>Lemons</p></body></foreignObject></svg>`;
const PLAN = '# Balcony\n\n- Water the lemon tree\n- Buy soil\n- Find the blue pot\n\n<img src=x onerror="window.__bad=1"><script>window.__bad=1</script>\n\nNext week: a second lemon tree, if the first one likes it there.\n';

async function one(browser, { name, w, h, locale, phone = false, light = false }) {
  const port = takePort(), base = `http://localhost:${port}`, arrived = [], de = locale === 'de-DE';
  const outside = http.createServer((q, r) => { arrived.push(q.url); r.writeHead(200, { 'access-control-allow-origin': '*' }); r.end('x'); }); outside.on('connection', () => arrived.push('a connection')); await new Promise((r) => { outside.listen(takePort(), '127.0.0.1', r); }); const out = `http://127.0.0.1:${outside.address().port}`;
  const calls = dgram.createSocket('udp4'); calls.on('message', () => arrived.push('a call')); await new Promise((r) => { calls.bind(takePort(), '127.0.0.1', r); }); const udp = calls.address().port;
  // The listeners themselves first: a bare connection and a single packet must both be heard, or a quiet outside would say nothing.
  await new Promise((r) => { const c = net.connect(outside.address().port, '127.0.0.1', () => { c.destroy(); r(); }); }); await new Promise((r) => { const c = dgram.createSocket('udp4'); c.send('x', udp, '127.0.0.1', () => { c.close(); r(); }); });
  for (let i = 0; i < 50 && arrived.length < 2; i += 1) await wait(20);
  check(arrived.includes('a connection') && arrived.includes('a call'), `${name}: the outside hears a bare connection and a single packet`, arrived.join(' ')); arrived.length = 0;
  const child = spawn(process.execPath, [path.join(__dirname, 'v2-stub-server.cjs'), String(port)], { env: { ...process.env, QA_DIST: DIST, QA_NOVIE_TAB: '1', QA_NOVIE_HEAR: '1' }, stdio: 'ignore' });
  try {
    await waitUp(base);
    const ctx = await browser.newContext({ viewport: { width: w, height: h }, isMobile: phone, hasTouch: phone, colorScheme: light ? 'light' : 'dark', locale, reducedMotion: 'reduce', deviceScaleFactor: 2, acceptDownloads: true, ...(WEBKIT ? {} : { permissions: ['clipboard-read', 'clipboard-write'] }) });
    if (!(await ctx.request.post(`${base}/api/auth/login/password`, { data: { username: 'qa-v2', password: 'qa-v2-password' } })).ok()) throw new Error('login failed');
    await setLanguage(ctx, base, locale);
    const at = new Date(Date.now() - 60000).toISOString(), m = (id, who, text) => ({ message: id, at, who, text, cut: false, pictures: 0 });
    const page5 = pageOf(out, udp), svg = drawingOf(out), pdf = '%PDF-1.7\nmade up\n';
    await doorApi(base, { history: [m('m_1', 'him', de ? 'Machst du mir einen Plan für den Balkon?' : 'Can you make me a plan for the balcony?'), m('m_2', 'novie', de ? 'Hier ist alles, was du brauchst.' : 'Here is all you need.'), m('m_3', 'him', de ? 'Und der Rest?' : 'And the rest?'), m('m_4', 'novie', de ? 'Der Rest.' : 'The rest.')],
      attached: [
        { message: 'm_2', files: [{ name: de ? 'Plan für den Balkon.md' : 'Plan for the balcony.md', data: PLAN }, { name: 'lemon-counter.html', data: page5 }, { name: 'lemon.svg', data: svg }, { name: 'lemon.png', base64: LEMON.toString('base64') }, { name: 'plan.pdf', data: pdf }] },
        { message: 'm_4', files: [
          { name: 'x', data: 'MZ\0\x01', says: { name: 'holiday\u202egpj.exe' } }, { name: 'x', data: page5, says: { name: 'photo.png', type: 'image/png' } }, { name: 'x', base64: LEMON.toString('base64'), says: { name: 'page.html', type: 'text/html' } },
          { name: 'most.txt', fill: MOST }, { name: 'more.txt', fill: MOST + 1, says: {} }, { name: `${'a-very-long-name-without-a-single-space-in-it-'.repeat(3)}.txt`, data: 'short' }, { name: 'x', data: page5, says: { name: 'words.html', type: 'text/plain' } }, { name: 'foreign.svg', data: foreignOf(out) }, { name: 'fades-in.svg', data: FADES }, { name: 'with-a-picture.svg', data: PICTURED }] },
      ] });
    const page = await ctx.newPage(), errors = [], pages = [], fetched = []; page.on('pageerror', (e) => errors.push(e.message)); ctx.on('page', (p) => pages.push(p.url())); page.on('dialog', (d) => { pages.push('dialog'); void d.dismiss(); }); page.on('request', (r) => { if (/novie-tab\/made/.test(r.url())) fetched.push(r.url()); });
    await ctx.addInitScript((l) => { try { localStorage.setItem('noevia.v2.theme', JSON.stringify(l ? 'light' : 'dark')); if (!l) localStorage.setItem('noevia.v2.appearance', JSON.stringify({ trueBlack: true })); } catch { /* behind the wall there is none */ } }, light);
    if (WEBKIT) await unlockFromHere(ctx, base); else await addPasskey(ctx, page, base);
    const first = await page.goto(`${base}/#/agents`); check(/script-src 'self';/.test(first.headers()['content-security-policy'] || ''), `${name}: the app's own policy is on the page`);
    await page.locator('[data-novie-tab="open"], [data-novie-unlock]').first().waitFor({ timeout: 15000 }); if (await page.locator('[data-novie-tab="open"]').count() === 0) await page.locator('[data-novie-unlock]').click().catch(() => {});
    await page.locator('[data-novie-tab="open"]').waitFor({ timeout: 15000 });
    const shot = async (n) => { fs.mkdirSync(OUT, { recursive: true }); await page.screenshot({ path: path.join(OUT, `${name}-${n}.png`) }); };
    // Asked from here again and again: the app's own policy lets no test repeat itself inside the page.
    const until = async (fn, arg, ms) => { for (const end = Date.now() + ms; Date.now() < end; await wait(60)) if (await page.evaluate(fn, arg).catch(() => false)) return true; return false; };
    const cards = page.locator('[data-novie-made-file]'), box = page.locator('[data-novie-made-open]'), here = page.locator('[data-novie-made-open]:not([data-novie-made-open=fetching])');
    await cards.first().waitFor({ timeout: 10000 }); check(await cards.count() === 15, `${name}: a card for each file`, String(await cards.count())); await wait(500); check(fetched.length === 0, `${name}: nothing is fetched before a press`, fetched.join(' '));
    await page.locator('[data-line="m_2"]').scrollIntoViewIfNeeded(); await page.evaluate(() => document.querySelector('[data-line="m_2"]').scrollIntoView({ block: 'start' })); await wait(150); await shot('1-cards');
    const small = await page.evaluate(() => [...document.querySelectorAll('[data-novie-made] button')].filter((b) => { const r = b.getBoundingClientRect(); return r.height < 44 || r.width < 44; }).length); check(small === 0, `${name}: every button is big enough for a finger`, String(small));
    const side = () => page.evaluate(() => Math.max(document.documentElement.scrollWidth - innerWidth, ...[...document.querySelectorAll('[data-novie-made-file], [data-novie-made-file] *')].map((e) => Math.round(e.getBoundingClientRect().right - innerWidth)))); check(await side() <= 0, `${name}: nothing sideways`, String(await side()));
    if (!light) check(await page.evaluate(() => getComputedStyle(document.body).backgroundColor) === 'rgb(0, 0, 0)', `${name}: black stays black`);
    const open = async (n) => { await cards.nth(n).locator('.nt-made-look').click(); await here.waitFor({ timeout: 10000 }); await wait(150); };
    const shut = async () => { await page.keyboard.press('Escape'); if (await box.count()) { await page.locator('[data-slot=dialog-close]').click().catch(() => {}); } await box.waitFor({ state: 'detached', timeout: 5000 }); };
    const fits = async (what) => { const b = await box.boundingBox(); check(b.x >= 0 && b.x + b.width <= w + 1 && b.y >= 0 && b.y + b.height <= h + 1 && await box.evaluate((e) => e.scrollWidth <= e.clientWidth + 1), `${name}: ${what}: all of the window is in view`, JSON.stringify(b)); if (h < 480) await box.locator('[data-novie-made-save]').scrollIntoViewIfNeeded(); /* on its side the window scrolls */ const s = await box.locator('[data-novie-made-save]').boundingBox(); check(s.height >= (phone ? 44 : 28) && s.y + s.height <= b.y + b.height + 1, `${name}: ${what}: Save is in reach`, JSON.stringify(s)); };
    const saved = async (press) => { const [f] = await Promise.all([page.waitForEvent('download', { timeout: 10000 }), press()]); return [f.suggestedFilename(), fs.readFileSync(await f.path())]; };

    /** The shown picture read on a canvas of 120 by 80. WebKit can call it ready and draw nothing of it yet: then it is read again, half a second at most. */
    const points = async (...spots) => {
      for (let n = 0; ; n += 1) {
        const it = await page.evaluate(async (all) => { const i = document.querySelector('.nt-drawing img'), c = document.createElement('canvas'); await i.decode(); c.width = 120; c.height = 80; const p = c.getContext('2d'); p.drawImage(i, 0, 0, 120, 80); return { src: i.src, w: i.naturalWidth, h: i.naturalHeight, at: all.map(([x, y]) => [...p.getImageData(x, y, 1, 1).data]) }; }, spots);
        if (n === 5 || it.at.some((v) => v[3])) { if (n) console.log(`INFO ${name}: the shown picture was empty at ${n} readings`); return it; }
        await wait(100);
      }
    };
    /** What stands there is points in a PNG, the right ones, and opened on its own it is still that and asks for nothing. */
    const photographed = async (what, lemon) => {
      const it = await points([58, 40], [3, 3]); it.middle = it.at[0]; it.corner = it.at[1];
      const bytes = Buffer.from(it.src.split(',')[1] || '', 'base64'), near = (a, b) => a.every((v, n) => Math.abs(v - b[n]) <= 6);
      check(it.src.startsWith('data:image/png;base64,') && bytes.subarray(0, 8).toString('hex') === '89504e470d0a1a0a' && !/<svg|script/i.test(bytes.toString('latin1')), `${name}: ${what}: a photograph`, it.src.slice(0, 24));
      if (lemon) check(near(it.middle, [255, 212, 40, 255]) && near(it.corner, [36, 24, 48, 255]) && Math.abs(it.w / it.h - 1.5) < 0.01 && it.w >= 1200 && it.w * it.h <= 8e6, `${name}: ${what}: it looks as she drew it, and sharp`, JSON.stringify([it.w, it.h, it.middle, it.corner]));
      const own = await ctx.newPage(); await own.goto(it.src); await wait(500); check(arrived.length === 0 && own.url().startsWith('data:image/png'), `${name}: ${what}: opened on its own it is only points`, arrived.join(' ')); await own.close(); pages.length = 0;
    };
    /** The picture itself can't be reached: not by a press, not by the browser's own menu, not by a drag. Everything around it still works. */
    const untouched = async (what) => {
      const pic = page.locator('.nt-drawing > img'), b = await pic.boundingBox(), x = b.x + b.width / 2, y = b.y + b.height / 2;
      await page.evaluate(() => { window.__seen = []; for (const k of ['contextmenu', 'dragstart']) window.addEventListener(k, (e) => window.__seen.push(`${k} ${e.target.tagName} ${e.defaultPrevented}`)); });
      const hit = await page.evaluate(([a, c]) => [...document.elementsFromPoint(a, c)].some((e) => e.tagName === 'IMG'), [x, y]);
      await page.mouse.click(x, y, { button: 'right' }); await page.mouse.move(x, y); await page.mouse.down(); await page.mouse.move(x + 40, y + 30, { steps: 6 }); await page.mouse.up(); await wait(150);
      const seen = await page.evaluate(() => window.__seen); check(!hit && seen.length > 0 && seen.every((s) => s === 'contextmenu DIV true'), `${name}: ${what}: only to be looked at`, `${hit} ${seen.join(', ')}`);
    };

    // Words, by the keyboard: open, read, copy, save, close, and the focus is back on the card.
    await cards.nth(0).locator('.nt-made-look').focus(); await page.keyboard.press('Enter'); await here.waitFor({ timeout: 10000 }); await wait(150);
    check(await box.locator('pre').textContent() === PLAN && await page.evaluate(() => window.__bad) === undefined, `${name}: words are shown as words, and nothing in them runs`); await fits('words'); await shot('2-words');
    await box.locator('[data-novie-made-copy]').click(); if (WEBKIT) check(await until(() => /Kopiert|Copied/.test(document.querySelector('[data-novie-made-open]').innerText), null, 4000), `${name}: it says that it is copied`); else check(await until((want) => navigator.clipboard.readText().then((t) => t === want), PLAN, 4000), `${name}: all of it is copied`);
    let [called, bytes] = await saved(() => box.locator('[data-novie-made-save]').click()); check(/\.md$/.test(called) && bytes.toString() === PLAN && fetched.length === 1, `${name}: saved as it is, and fetched once`, `${called} ${fetched.length}`);
    await shut(); check(await until(() => document.activeElement?.classList.contains('nt-made-look'), null, 3000), `${name}: closed, and the focus is back on its card`);

    // A page that tries to get out.
    await open(1); const frame = () => page.frames().find((x) => x !== page.mainFrame() && x.parentFrame() === page.mainFrame()); for (let i = 0; i < 60 && !await frame()?.locator('h1').count().catch(() => 0); i += 1) await wait(100);
    const f = frame(); await wait(1500); check(await f.locator('h1').evaluate((e) => getComputedStyle(e).color) === 'rgb(200, 30, 30)', `${name}: a web page: it is there with its colours`); check(await f.locator('#log li').count() === 0 && await page.locator('[data-novie-still]').count() === 1, `${name}: its scripts don't run, and that is said`);
    check(await f.locator('#points').evaluate((e) => e.naturalWidth) === 48 && await f.locator('#inner').evaluate((e) => !e.hasAttribute('src')), `${name}: a picture of points in it is there, a drawing in it is not`);
    const el = await box.locator('iframe').evaluate((e) => [e.getAttribute('sandbox'), e.hasAttribute('src'), e.srcdoc.startsWith('<!doctype html><html><head><meta http-equiv="Content-Security-Policy" content="default-src \'none\'')]); check(JSON.stringify(el) === '["",false,true]', `${name}: it stands behind the wall`, JSON.stringify(el)); await fits('a web page'); await shot('3-page');
    await f.locator('#go').click({ timeout: 5000 }); if (await f.locator('#send').count()) await f.locator('#send').click({ timeout: 5000 }); await wait(700); check(arrived.length === 0 && await f.locator('h1').count() === 1, `${name}: nothing went outside, its link leads nowhere`, arrived.join(' '));
    [called, bytes] = await saved(() => box.locator('[data-novie-made-save]').click()); check(called === 'lemon-counter.html' && bytes.toString() === page5, `${name}: it is saved as she made it`, called); await shut();

    await open(2); check(await until(() => document.querySelector('[data-novie-made-open] img')?.naturalWidth > 0, null, 5000), `${name}: a drawing is drawn`); await photographed('a drawing', true); check(await box.locator('svg a, svg script').count() === 0, `${name}: nothing of it stands in our page`); await fits('a drawing'); await shot('4-drawing'); await untouched('a drawing');
    await box.locator('.nt-drawing').click(); await wait(400); check(arrived.length === 0 && page.url().startsWith(base), `${name}: its link leads nowhere`, arrived.join(' ')); await shut();
    // An engine that says too early that a drawing is ready: nothing comes of the first tries. Twice is made good, always is said.
    for (const [times, drawn] of [[1, true], [2, true], [99, false]]) {
      await page.evaluate((n) => { const own = window.__drawImage ??= CanvasRenderingContext2D.prototype.drawImage; let left = n; CanvasRenderingContext2D.prototype.drawImage = function late(i, ...at) { if (left > 0 && String(i.src).startsWith('data:image/svg')) { left -= 1; return; } own.call(this, i, ...at); }; }, times);
      await open(2); const shown = await until(() => !!document.querySelector('.nt-drawing img, [data-novie-undrawn]'), null, 5000) && await box.locator('.nt-drawing img').count() === 1; await page.evaluate(() => { CanvasRenderingContext2D.prototype.drawImage = window.__drawImage; });
      check(shown === drawn && (!drawn || (await points([58, 40])).at[0][0] > 200), `${name}: a drawing that comes out empty ${times === 99 ? 'every time is said' : `${times} times is drawn once more`}`); await shut();
    }
    await open(3); check(await until(() => document.querySelector('[data-novie-made-open] img.nt-large')?.naturalWidth === 48, null, 5000), `${name}: a picture is large`); await fits('a picture'); await shut();
    [called, bytes] = await saved(() => cards.nth(4).locator('[data-novie-made-save]').click()); check(called === 'plan.pdf' && bytes.toString() === pdf && await cards.nth(4).locator('button').count() === 1 && /noch nicht|yet/.test(await cards.nth(4).innerText()), `${name}: a PDF can only be saved, and that is said`, called);

    // What a name, a type and a size can lie about.
    await page.evaluate(() => document.querySelector('[data-line="m_4"]').scrollIntoView({ block: 'start' })); await wait(150); await shot('5-rest');
    check(/holidaygpj\.exe/.test(await cards.nth(5).innerText()) && !/[\u202a-\u202e]/.test(await cards.nth(5).innerText()), `${name}: a name turns no letters round`); [called] = await saved(() => cards.nth(5).locator('[data-novie-made-save]').click()); check(called === 'holidaygpj.exe', `${name}: nor when it is saved`, called);
    for (const [n, what] of [[6, 'a page that says it is a picture'], [7, 'a picture that says it is a page']]) { await open(n); check(await box.locator('img, iframe, pre').count() === 0 && /nicht zeigen|can.t be shown/.test(await box.innerText()), `${name}: ${what} is only for saving`); await shut(); }
    await open(8); const long = await box.locator('pre').evaluate((e) => [e.textContent.length, e.scrollHeight > e.clientHeight]); check(long[0] === 512 * 1024 && long[1] && /Anfang|beginning/.test(await box.innerText()), `${name}: of 5 MB of words the beginning is shown, and that is said`, String(long)); await fits('5 MB'); [, bytes] = await saved(() => box.locator('[data-novie-made-save]').click()); check(bytes.length === MOST, `${name}: all 5 MB are saved`, String(bytes.length)); await shut();
    await open(9); check(/nicht holen|couldn.t be fetched/.test(await box.innerText()) && await box.locator('pre').count() === 0, `${name}: more than 5 MB is not taken`); await shut();
    check(/\.txt/.test(await cards.nth(10).innerText()), `${name}: a long name still shows how it ends`);
    await open(11); check(await box.locator('iframe').count() === 0 && await box.locator('pre').textContent() === page5, `${name}: words called a web page are words`); await shut();

    await open(12); check(await until(() => !!document.querySelector('[data-novie-made-open] .nt-drawing img, [data-novie-undrawn]'), null, 5000), `${name}: a drawing with a page inside is drawn, or it is said that it can't be`, await box.locator('[data-novie-undrawn]').count() ? 'said' : 'drawn');
    if (await box.locator('.nt-drawing img').count()) await photographed('with a page inside', false); await wait(300); check(arrived.length === 0, `${name}: nothing of it went outside`, arrived.join(' ')); await shut();

    await open(13); check(await until(() => !!document.querySelector('[data-novie-undrawn]'), null, 6000) && await box.locator('.nt-drawing').count() === 0, `${name}: a drawing that only fades in is no empty sheet`); [, bytes] = await saved(() => box.locator('[data-novie-made-save]').click()); check(bytes.toString() === FADES, `${name}: and can be saved`); await shut();
    await open(14); await until(() => !!document.querySelector('[data-novie-made-open] .nt-drawing img, [data-novie-undrawn]'), null, 9000); const inner = await box.locator('.nt-drawing img').count() ? (await points([60, 40])).at[0] : null;
    // Chromium draws it whole. What the engine of an iPhone does is written down, not judged: nothing can tell a picture it left out from one that is covered.
    const how = !inner ? 'said that it can\'t be shown' : inner[0] > 200 && inner[2] < 90 ? 'drawn whole' : `drawn without it ${inner}`; if (WEBKIT) console.log(`INFO ${name}: a drawing with a picture inside: ${how}`); else check(how === 'drawn whole', `${name}: a drawing with a picture inside is whole`, how); await shot('9-picture-inside'); await shut();

    // The line breaks in the middle; then it is there again; then the file is gone.
    await doorApi(base, { falsely: 'breaks' }); await open(0); check(/nicht holen|couldn.t be fetched/.test(await box.locator('p[role=alert]').innerText()), `${name}: a line that breaks is said`); await shot('6-broken');
    await doorApi(base, { falsely: null }); await box.locator('[data-novie-made-again]').click(); check(await box.locator('pre').waitFor({ timeout: 5000 }).then(() => true, () => false), `${name}: once more, and it is there`); await shut();
    await doorApi(base, { forgetMade: true }); await cards.nth(0).locator('[data-novie-made-save]').click(); check(await until(() => document.querySelector('[data-novie-made-file]')?.dataset.how === 'gone', null, 5000) && /nicht mehr da|is gone/.test(await cards.nth(0).innerText()), `${name}: one that is gone says so`);
    await open(1); check(/nicht mehr da|is gone/.test(await box.innerText()), `${name}: and in its window`); await shut(); await page.evaluate(() => document.querySelector('[data-line="m_2"]').scrollIntoView({ block: 'start' })); await wait(150); await shot('7-gone'); check(await side() <= 0, `${name}: still nothing sideways`);

    // They come with her answer; an older door names none.
    const say = async (words) => { await page.locator('[data-novie-tab] textarea').fill(words); await page.locator('[data-novie-tab] [data-novie-send]').click(); };
    await say('#files please'); check(await until(() => document.querySelectorAll('[data-novie-made-file]').length === 20, null, 15000), `${name}: five more come with her answer`); await cards.nth(15).locator('.nt-made-look').click(); check(await box.locator('pre').waitFor({ timeout: 8000 }).then(() => true, () => false), `${name}: and open at once`); await shut();
    // Her question comes while a file is open: it is said there, all of the window is still in view, and one press leads to it.
    await say('#command please'); await open(15); const asks = box.locator('[data-novie-behind=question]'); check(await asks.waitFor({ timeout: 8000 }).then(() => true, () => false), `${name}: her question is said on an open file`); await fits('with her question'); await shot('8-question');
    await asks.click(); await box.waitFor({ state: 'detached', timeout: 5000 }); check(await page.locator('[data-novie-ask]').isVisible(), `${name}: and one press leads there`); await page.locator('[data-novie-deny]').click(); await wait(400);
    await doorApi(base, { older: 'made' }); await page.reload(); await page.locator('[data-novie-tab="open"] [data-line="m_2"]').waitFor({ timeout: 20000 }); check(await cards.count() === 0, `${name}: an older door names none, and the talk is there`);
    check(arrived.length === 0 && pages.length === 0 && page.url().startsWith(base), `${name}: to the end nothing arrived outside, no window, no dialog`, [...arrived, ...pages].join(' ')); check(errors.length === 0, `${name}: no page error of ours`, errors.join(' | ')); await ctx.close();
  } catch (e) { check(false, `${name}: ${String(e.message).split('\n')[0]}`); } finally { child.kill(); outside.close(); calls.close(); }
}

(async () => {
  if (!fs.existsSync(path.join(DIST, 'ui-v2.html'))) { console.error(`no build at ${DIST}`); process.exit(1); }
  const browser = WEBKIT ? await pw.webkit.launch() : await pw.chromium.launch(process.env.QA_CHROME_PATH ? { executablePath: process.env.QA_CHROME_PATH } : {});
  try { await Promise.all(CASES.map((c) => one(browser, c))); } finally { await browser.close(); }
  console.log(`SUMMARY: ${passed} passed, ${failed} failed`); process.exit(failed ? 1 : 0);
})();
