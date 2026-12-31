#!/usr/bin/env node
// #/continue in a real browser: Noevia (the stub, under the front's own headers) and a second address over TLS that only writes down what arrives. What jsdom
// cannot show: which Origin the browser sends, that the form policy lets the post through or stops it, the address bar, the history, Back and a reload.
//   npm run build && QA_ENGINES="chromium webkit" QA_SHOTS=<dir> node qa/v2-continue.cjs        (needs openssl for a certificate that lives as long as the run)
'use strict';
const fs = require('node:fs'); const os = require('node:os'); const path = require('node:path'); const http = require('node:http'); const https = require('node:https'); const { randomBytes } = require('node:crypto'); const { spawn, execFileSync } = require('node:child_process');
const { takePort } = require('./ports.cjs');
const DIST = path.resolve(process.env.QA_DIST || path.join(__dirname, '..', 'dist')); const SHOTS = process.env.QA_SHOTS || '';
const N = (c) => c.repeat(43);
let failed = 0; const check = (ok, m) => { if (!ok) failed++; console.log(`${ok ? 'PASS' : 'FAIL'}: ${m}`); };
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

(async () => {
  const tmp = fs.mkdtempSync(path.join(os.tmpdir(), 'qa-continue-'));
  const [key, cert] = ['key.pem', 'cert.pem'].map((f) => path.join(tmp, f));
  execFileSync('openssl', ['req', '-x509', '-newkey', 'rsa:2048', '-nodes', '-days', '2', '-subj', '/CN=localhost', '-addext', 'subjectAltName=DNS:localhost,IP:127.0.0.1', '-keyout', key, '-out', cert], { stdio: 'ignore' });
  const DOOR_PORT = takePort(); const DOOR = `https://127.0.0.1:${DOOR_PORT}`; const arrived = [];
  const door = https.createServer({ key: fs.readFileSync(key), cert: fs.readFileSync(cert) }, (req, res) => {
    let body = ''; req.on('data', (d) => { body += d; }); req.on('end', () => {
      if (req.url !== '/favicon.ico') arrived.push({ url: req.url, method: req.method, origin: req.headers.origin ?? null, referer: req.headers.referer ?? null, type: req.headers['content-type'] ?? null, body, sent: `${req.headers.cookie ?? ''} ${req.headers['x-csrf-token'] ?? ''}`.trim() });
      if (req.url === '/_door/exchange') { res.writeHead(303, { location: '/' }); return res.end(); }
      res.writeHead(200, { 'content-type': 'text/html' }); return res.end(`<!doctype html><title>There</title><p id="there">${req.url}</p>`);
    });
  }).listen(DOOR_PORT);
  const stubs = []; const fronts = []; const plain = {}; const tokens = []; let csrf = ['', ''];
  const stub = async (env = {}) => {
    const port = takePort(); const front = takePort(); const base = `https://localhost:${front}`; plain[base] = `http://127.0.0.1:${port}`;
    stubs.push(spawn(process.execPath, [path.join(__dirname, 'v2-stub-server.cjs'), String(port)], { env: { ...process.env, QA_DIST: DIST, QA_CODE: '1', QA_MAIL: '1', QA_CONTINUE: DOOR, ...env }, stdio: 'ignore' }));
    for (let i = 0; i < 200; i++) { try { if ((await fetch(`http://127.0.0.1:${port}/api/ready`)).status < 500) break; } catch { /* not yet */ } await sleep(100); }
    // Noevia is behind TLS too, as it really is.
    fronts.push(https.createServer({ key: fs.readFileSync(key), cert: fs.readFileSync(cert) }, (req, res) => {
      // The sign-in's cookies as the server sets them over HTTPS, new ones at every sign-in; the ticket is refused with 404 unless the locked token comes with it.
      const login = req.url === '/api/auth/login/password'; if (login) csrf = [randomBytes(32), randomBytes(32)].map((x) => x.toString('base64url'));
      if (req.url === '/api/continue/ticket') { tokens.push(req.headers['x-csrf-token'] === csrf[0] ? 'new' : req.headers['x-csrf-token'] === csrf[1] ? 'old' : req.headers['x-csrf-token'] ? 'other' : 'none'); if (tokens.at(-1) !== 'new') { req.resume(); res.writeHead(404, { 'content-type': 'application/json' }); return res.end('{"error":"not found"}'); } }
      const set = login ? { 'set-cookie': [`__Host-noevia_session=${'s'.repeat(43)}; Path=/; HttpOnly; Secure; SameSite=Lax`, `__Host-noevia_csrf=${csrf[0]}; Path=/; Secure; SameSite=Lax`, `cowork_csrf=${csrf[1]}; Path=/; Secure; SameSite=Lax`] } : {};
      req.pipe(http.request({ host: '127.0.0.1', port, path: req.url, method: req.method, headers: req.headers }, (x) => { res.writeHead(x.statusCode, { ...x.headers, ...set }); x.pipe(res); }).on('error', () => res.destroy()));
    }).listen(front));
    return base;
  };
  try {
    for (const engine of (process.env.QA_ENGINES || 'chromium').split(' ')) {
      const other = engine !== 'chromium';
      const pw = require((other && process.env.QA_OTHER_MODULE) || process.env.PLAYWRIGHT_MODULE || 'playwright');
      const browser = await pw[engine].launch({ ...(!other && process.env.QA_CHROME_PATH ? { executablePath: process.env.QA_CHROME_PATH } : {}), ...(other && process.env.QA_OTHER_LIBS ? { env: { ...process.env, LD_LIBRARY_PATH: process.env.QA_OTHER_LIBS } } : {}) });
      /** `at`: signed in there, with the cookies that come with it. */
      const open = async ({ at = '', ...o } = {}) => {
        const ctx = await browser.newContext({ ignoreHTTPSErrors: true, viewport: { width: 1280, height: 800 }, locale: 'en-GB', ...o }); if (at) await ctx.request.post(`${at}/api/auth/login/password`, { data: { username: 'qa-v2', password: 'qa-v2-password' } }); const page = await ctx.newPage(); const said = []; const seen = []; const log = [];
        page.on('console', (m) => said.push(m.text())); page.on('request', (r) => seen.push(r.url())); page.on('framenavigated', (f) => { seen.push(f.url()); log.push(`at ${f.url()}`); });
        page.on('request', (r) => log.push(`${r.method()} ${r.url()}`)); page.on('requestfailed', (r) => log.push(`failed ${r.url()} ${r.failure()?.errorText}`)); page.on('console', (m) => log.push(m.text())); page.on('pageerror', (e) => log.push(`error ${e.message}`));
        // The page says itself when what happened: a tool's own waiting around a stopped navigation is not the page's.
      await page.addInitScript(() => {
        const at = (what) => console.log(`qa-at ${what} ${Math.round(performance.now())}`);
        const submit = HTMLFormElement.prototype.submit; HTMLFormElement.prototype.submit = function () { at('submit'); return submit.call(this); };
        document.addEventListener('securitypolicyviolation', (e) => at(`refused:${e.effectiveDirective}`));
        let last = ''; new MutationObserver(() => { const now = document.querySelector('[data-continue]')?.dataset.continue ?? ''; if (now !== last) { last = now; at(`shows:${now}`); } }).observe(document, { subtree: true, childList: true, attributes: true, attributeFilter: ['data-continue'] });
      });

        return { ctx, page, said, seen, log };
      };
      const shot = async (page, name) => { if (SHOTS) await page.screenshot({ path: path.join(SHOTS, `continue-${engine}-${name}.png`) }); };
      const base = await stub(); const root = `${base}/#/continue`;
      arrived.length = 0; tokens.length = 0;

      // Signed out, then in.
      let t = await open();
      await t.page.goto(`${root}?n=${N('a')}`); await t.page.locator('form input').first().waitFor();
      check(t.page.url() === root, `${engine}: signed out, the value is off the address (${t.page.url()})`);
      check(/Sign in to continue\./.test(await t.page.innerText('body')), `${engine}: it says "Sign in to continue."`);
      check(!(await t.page.content()).includes(String(DOOR_PORT)) && await t.page.title() === 'Noevia', `${engine}: neither the page nor its title names what follows`);
      await shot(t.page, 'signed-out');
      const byPassword = t.page.getByRole('button', { name: 'Use a password instead' }); if (await byPassword.count()) await byPassword.click();
      await t.page.locator('input[autocomplete^="username"]').fill('qa-v2'); await t.page.locator('input[autocomplete="current-password"]').fill('qa-v2-password'); await t.page.keyboard.press('Enter');
      // Where the browser can make a passkey, the usual offer comes first, as after any sign-in with a password.
      await Promise.race([t.page.locator('#there').waitFor({ timeout: 20000 }), t.page.getByRole('button', { name: /not now|later|skip/i }).first().waitFor({ timeout: 20000 }).then(() => t.page.getByRole('button', { name: /not now|later|skip/i }).first().click())]).catch(() => {});
      await t.page.locator('#there').waitFor({ timeout: 20000 }).catch(() => {});
      const post = arrived.find((x) => x.method === 'POST');
      if (!post) { console.log(`${engine}: no post. The page says: ${(await t.page.innerText('body').catch(() => '')).replace(/\s+/g, ' ')}\n  ${t.log.filter((x) => !/v2-assets|icon/.test(x)).join('\n  ')}`); await shot(t.page, 'no-post'); }
      check(post?.url === '/_door/exchange' && post.body === 'ticket=qa-ticket-1' && post.type === 'application/x-www-form-urlencoded', `${engine}: the ticket arrives as a form with one field (${JSON.stringify(post)})`);
      check(post?.origin === base, `${engine}: the Origin that arrives is Noevia's, not null (${post?.origin})`);
      check(tokens.length === 1 && tokens[0] === 'new', `${engine}: the ticket is asked for with the token of the locked cookie (${tokens})`);
      check(post && post.sent === '', `${engine}: neither Noevia's cookies nor its token reach the other address (${post?.sent.replace(/=[^;]*/g, '=…')})`);
      check(!post?.referer || post.referer === `${base}/`, `${engine}: no more than the bare address is told as referrer (${post?.referer})`);
      check(t.page.url() === `${DOOR}/`, `${engine}: the browser follows on to the other address (${t.page.url()})`);
      check(!t.seen.some((u) => u.includes('qa-ticket')), `${engine}: the ticket is in no address`);
      check(t.seen.filter((u) => u.includes(N('a'))).every((u) => u === `${root}?n=${N('a')}`), `${engine}: the value is in no address but the one it came with`);
      check(!t.said.join('\n').match(/qa-ticket|a{43}/), `${engine}: neither is in the console`);

      // Back, and a reload there: nothing goes out a second time.
      await t.page.goBack().catch(() => {}); await t.page.locator('[data-continue="none"]').waitFor({ timeout: 20000 }).catch(() => {});
      check(await t.page.locator('[data-continue="none"]').count() === 1, `${engine}: Back shows "This page only works once."`);
      await shot(t.page, 'back');
      await t.page.reload(); await t.page.locator('[data-continue="none"]').waitFor({ timeout: 20000 }).catch(() => {});
      check(arrived.filter((x) => x.method === 'POST').length === 1 && (await (await fetch(`${plain[base]}/api/qa-continue`)).json()).asked.length === 1, `${engine}: after Back and a reload still one ticket and one post`);
      check(await t.page.evaluate(() => !JSON.stringify({ ...localStorage, ...sessionStorage }).match(/qa-ticket|a{43}|127\.0\.0\.1/)).catch(() => false), `${engine}: nothing of it is stored`);
      await t.page.getByRole('link', { name: 'Start again' }).click({ timeout: 5000 }).catch(() => {}); await t.page.locator('#there').waitFor({ timeout: 10000 }).catch(() => {});
      check(t.page.url() === `${DOOR}/_door/start`, `${engine}: "Start again" opens the start`);
      await t.ctx.close();

      // Already signed in, on a phone; the same value a second time is refused.
      t = await open({ at: base, viewport: { width: 390, height: 844 } });
      let slow = true; await t.page.route('**/api/continue/ticket', async (r) => { if (slow) { slow = false; await shot(t.page, 'opening-phone'); check((await t.page.innerText('body')).trim() === 'Opening…', `${engine}: meanwhile only "Opening…"`); } await r.continue(); });
      await t.page.goto(`${root}?n=${N('b')}`); await t.page.waitForURL(`${DOOR}/`, { timeout: 20000 }).catch(() => {});
      check(t.page.url() === `${DOOR}/`, `${engine}: signed in, straight on`);
      await t.page.goto(`${root}?n=${N('b')}`); await t.page.locator('[data-continue="failed"]').waitFor({ timeout: 20000 }).catch(() => {});
      check(await t.page.locator('[data-continue="failed"] a').count() === 1, `${engine}: refused, one sentence and one link`);
      await shot(t.page, 'refused-phone');
      // The link in the phone's menu of Code.
      await t.page.goto(`${base}/ui-v2.html#/code`); await t.page.locator('[data-phone-tab="code"]').click().catch(() => {}); await sleep(600);
      check(await t.page.locator('[data-next-link]').getAttribute('href').catch(() => '') === `${DOOR}/_door/start`, `${engine}: the phone's Code menu has the link`);
      await shot(t.page, 'menu-phone'); await t.ctx.close();

      // From one address to the other in an open tab: the page loads anew, nothing of either is left in the address, and no second ticket is asked for.
      t = await open({ at: base }); const askedFor = async () => (await (await fetch(`${plain[base]}/api/qa-continue`)).json()).asked.length; const before = await askedFor();
      await t.page.goto(root); await t.page.locator('[data-continue="none"]').waitFor({ timeout: 20000 }).catch(() => {});
      const told = t.page.getByText('You pressed Cancel at Google.').first();
      await t.page.evaluate(() => { sessionStorage.setItem('noevia.v2.mail.return', JSON.stringify({ by: 'u-qa' })); location.hash = '#/settings/accounts-ai?mail=his&result=cancelled'; }); await told.waitFor({ timeout: 20000 }).catch(() => {});
      check(t.page.url() === `${base}/#/settings/mail` && await told.count() === 1, `${engine}: from #/continue to the way back from Google: clean, and the result is said (${t.page.url()})`);
      await t.page.evaluate((n) => { location.hash = `#/continue?n=${n}`; }, N('e')); await t.page.locator('[data-continue="none"]').waitFor({ timeout: 20000 }).catch(() => {});
      check(t.page.url() === root && await t.page.locator('[data-continue="none"]').count() === 1 && await askedFor() === before, `${engine}: and from the app to #/continue: clean, and no ticket (${t.page.url()})`);
      await t.page.goBack().catch(() => {}); await sleep(600);
      check(!/mail=|result=|[?&]n=/.test(t.page.url()), `${engine}: Back finds neither in the history (${t.page.url()})`);
      await t.ctx.close();

      // A tab whose token is gone: refused with 404, one sentence, one link, nothing posted, no second try.
      t = await open(); arrived.length = 0; tokens.length = 0; await t.page.goto(`${root}?n=${N('f')}`); await t.page.locator('[data-continue="failed"]').waitFor({ timeout: 20000 }).catch(() => {}); await sleep(500);
      check(tokens.join() === 'none' && arrived.length === 0 && await t.page.locator('[data-continue="failed"] a').count() === 1 && /^Could not continue\.\s*Try again$/.test((await t.page.innerText('body')).trim()), `${engine}: a refused token, one sentence, one link, one try (${tokens})`);
      await t.ctx.close();

      // The link beside the page, in the languages with the longest words.
      for (const [locale, name] of [['en-GB', 'New Chat and Code'], ['de-DE', 'Neuer Chat und Code'], ['fr-FR', 'Nouveau Chat et Code']]) {
        t = await open({ at: base, locale }); await t.page.goto(`${base}/ui-v2.html#/chat`); const link = t.page.locator('.slim-menu [data-next-link]'); await link.waitFor({ timeout: 20000 }).catch(() => {});
        const fits = await link.evaluate((e) => ({ text: e.textContent, wide: e.scrollWidth <= e.clientWidth, before: e.previousElementSibling?.dataset.mode })).catch(() => ({}));
        check(fits.wide && fits.before === 'code', `${engine} ${locale}: the link fits and stands after Code (${JSON.stringify(fits)})`);
        check(locale === 'en-GB' ? fits.text === name : true, `${engine} ${locale}: named "${fits.text}"`);
        await shot(t.page, `menu-${locale}`); await t.ctx.close();
      }

      // A server that forgot to allow the address for forms: the browser stops the post, and the page says so instead of hanging.
      const bare = await stub({ QA_CONTINUE_POLICY: '0' }); arrived.length = 0;
      t = await open({ at: bare });
      const said = {}; t.page.on('console', (m) => { const x = /^qa-at (\S+) (\d+)$/.exec(m.text()); if (x) said[x[1]] ??= Number(x[2]); });
      t.page.goto(`${bare}/#/continue?n=${N('c')}`).catch(() => {});
      for (let i = 0; i < 200 && said['shows:failed'] === undefined; i++) await sleep(100);
      const took = said['shows:failed'] - said.submit;
      check(took < 2000, `${engine}: without the form policy the sentence comes at once (${took} ms after the post; ${JSON.stringify(said)})`);
      await shot(t.page, 'post-refused');
      check(arrived.length === 0, `${engine}: and nothing was posted`);
      await t.ctx.close();

      // The switch off, as on every server before that day: no link, the usual headers, and #/continue is Noevia's start like any address it does not know.
      const off = await stub({ QA_CONTINUE: '' }); arrived.length = 0;
      t = await open({ at: off }); await t.page.goto(`${off}/ui-v2.html#/chat`); await t.page.locator('.slim-menu a').first().waitFor(); await sleep(800);
      check(await t.page.locator('[data-next-link]').count() === 0, `${engine}: off, no link beside the page`);
      await t.page.goto(`${off}/#/continue?n=${N('d')}`); await t.page.locator('.slim-menu a').first().waitFor({ timeout: 20000 }).catch(() => {});
      check(await t.page.locator('.slim-menu a').count() > 0 && await t.page.locator('[data-continue]').count() === 0 && !/continue/.test(t.page.url()), `${engine}: off, #/continue opens Noevia (${t.page.url()})`);
      check((await (await fetch(`${plain[off]}/api/qa-continue`)).status) === 404 && arrived.length === 0 && !t.seen.some((u) => u.includes('/api/continue')), `${engine}: off, no ticket is asked for and nothing is posted`);
      await t.ctx.close();
      t = await open({ at: off, viewport: { width: 390, height: 844 } }); await t.page.goto(`${off}/ui-v2.html#/code`); await t.page.locator('[data-phone-tab="code"]').click().catch(() => {}); await sleep(600);
      check(await t.page.locator('[data-next-link]').count() === 0, `${engine}: off, no link in the phone's menu`);
      await t.ctx.close(); await browser.close();
    }
  } finally { for (const s of stubs) s.kill(); for (const f of fronts) { f.close(); f.closeAllConnections?.(); } door.close(); door.closeAllConnections?.(); fs.rmSync(tmp, { recursive: true, force: true }); }
  console.log(failed ? `${failed} failed` : 'all passed'); process.exit(failed ? 1 : 0);
})().catch((e) => { console.log(`FAIL: ${e.stack}`); process.exit(1); });
