'use strict';
// sbstndalton/noevia#2137 (item 1): core sends a "Compacting older messages…" status just before the context meter and nothing when
// compaction is done, so the line stayed on the reply next to the streamed answer until the reply ended. It now ends when the answer
// starts, like the waiting and loading lines (#2115). Offline: a small front streams /api/chat (the compaction status, a pause, the
// context meter and the answer, then done a few seconds later); everything else is the diary fixture. 375 and 1280 px, light and dark.
// Fails on a build of main (the line is still on the reply while the answer streams).
const http = require('node:http'), fs = require('node:fs'), path = require('node:path');
const assert = require('node:assert/strict');
const { chromium } = require(process.env.PLAYWRIGHT_MODULE || 'playwright');
const { createFixture } = require('./diary-fixture.cjs');
const { withLocale } = require('./qa-locale.cjs');

const PORT = Number(process.env.QA_PORT || 32137), INNER = PORT + 1;
const MODEL = 'Synthetic-Route-Smart-Q4';
const freeChats = [{ id: 'fc2137', title: 'QA long chat', updatedAt: 5000, archived: false, pinned: false }];

// The built app, from QA_DIST (any platform's paths); a client route gets the shell.
function serveApp(req, res) {
  const dist = path.resolve(process.env.QA_DIST || path.join(__dirname, '../dist'));
  const pathname = decodeURIComponent(new URL(req.url, 'http://localhost').pathname);
  let file = path.resolve(dist, '.' + (pathname === '/' ? '/index.html' : pathname));
  const inside = path.relative(dist, file);
  if (inside.startsWith('..') || path.isAbsolute(inside)) { res.writeHead(404); return res.end(); }
  if (!fs.existsSync(file) || !fs.statSync(file).isFile()) file = path.join(dist, 'index.html');
  const type = file.endsWith('.js') ? 'text/javascript' : file.endsWith('.css') ? 'text/css' : file.endsWith('.svg') ? 'image/svg+xml' : file.endsWith('.json') || file.endsWith('.webmanifest') ? 'application/json' : file.endsWith('.png') ? 'image/png' : 'text/html';
  res.writeHead(200, { 'Content-Type': type });
  fs.createReadStream(file).pipe(res);
}

// /api/chat streams from here (a status, a pause, then the answer); other API calls go to the fixture.
function front() {
  return http.createServer((req, res) => {
    if (!req.url.startsWith('/api/')) return serveApp(req, res);
    if (req.url === '/api/chat' && req.method === 'POST') {
      req.resume();
      res.writeHead(200, { 'Content-Type': 'text/event-stream', 'Cache-Control': 'no-cache' });
      const ev = (d) => res.write(`data: ${JSON.stringify(d)}\n\n`);
      ev({ type: 'meta', model: MODEL });
      // Core sends the compaction status before the context meter and says nothing when it is done; the answer then streams for a while.
      ev({ type: 'status', id: 'compactingOlder', text: 'Compacting older messages… Your full transcript stays available.' });
      const timer = setTimeout(() => { ev({ type: 'context', used: 1200, limit: 8000 }); ev({ type: 'delta', text: 'Synthetic answer after compaction.' }); }, 2500);
      const finish = setTimeout(() => { ev({ type: 'done', model: MODEL }); res.end(); }, 7000);
      res.on('close', () => { clearTimeout(timer); clearTimeout(finish); });
      return;
    }
    const up = http.request({ host: '127.0.0.1', port: INNER, path: req.url, method: req.method, headers: req.headers }, (r) => { res.writeHead(r.statusCode, r.headers); r.pipe(res); });
    up.on('error', () => { if (!res.headersSent) res.writeHead(502); res.end(); });
    req.pipe(up);
  });
}

async function chatPage(browser, [width, height, theme]) {
  const page = await browser.newPage(withLocale({ viewport: { width, height }, colorScheme: theme }));
  await page.route('**/api/workspace', (r) => r.fulfill({ json: { projects: [], freeChats } }));
  await page.route('**/api/chats/*/history', (r) => r.fulfill({ json: r.request().method() === 'POST' ? { ok: true, revision: `r${Date.now()}` } : { history: [], revision: 'r1' } }));
  await page.goto(`http://localhost:${PORT}/c/fc2137`);
  const box = page.getByRole('textbox', { name: 'Message', exact: true });
  await box.waitFor({ timeout: 20000 });
  return { page, box };
}


(async () => {
  const fixture = createFixture(INNER);
  await fixture.listen();
  const server = front();
  await new Promise((resolve) => server.listen(PORT, '127.0.0.1', resolve));
  const browser = await chromium.launch({ headless: true, ...(process.env.QA_CHROME_PATH ? { executablePath: process.env.QA_CHROME_PATH } : { channel: 'chrome' }) });
  let failed = 0;
  const check = async (name, fn) => {
    try { await fn(); console.log(`PASS compaction-line-2137: ${name}`); }
    catch (e) { failed++; console.log(`FAIL compaction-line-2137: ${name}\n  ${String(e.message).split('\n').slice(0, 6).join('\n  ')}`); }
  };
  try {
    for (const [width, height, theme] of [[375, 812, 'light'], [375, 812, 'dark'], [1280, 900, 'light'], [1280, 900, 'dark']]) {
      await check(`${width} px ${theme}: the compaction line shows while it compacts and is gone once the answer streams, before the reply is done`, async () => {
        const { page, box } = await chatPage(browser, [width, height, theme]);
        try {
          await box.fill('QA-2137 a question in a long chat');
          await box.press('Enter');
          await page.getByText('Compacting older messages… Your full transcript stays available.').first().waitFor({ timeout: 2300 });
          await page.locator('.msg[data-role=assistant] .bubble').filter({ hasText: 'Synthetic answer after compaction.' }).waitFor({ timeout: 10000 });
          // Still streaming here (done is a few seconds away): the compaction line is gone while the answer text is on screen.
          assert.equal(await page.getByText(/Compacting older messages/).count(), 0, 'the compaction line goes once the answer starts, before the reply is done');
          if (process.env.QA_SHOTS) await page.screenshot({ path: `${process.env.QA_SHOTS}/compaction-line-2137-${width}-${theme}.png` });
          await page.locator('.msg-meta').filter({ hasText: 'generating…' }).waitFor({ state: 'detached', timeout: 10000 });
          assert.equal(await page.getByText(/Compacting older messages/).count(), 0, 'and it stays gone after done');
        } finally { await page.close(); }
      });
    }
  } finally { await browser.close(); server.close(); await fixture.close(); }
  if (failed) process.exitCode = 1;
})().catch((e) => { console.error(e); process.exitCode = 1; });
