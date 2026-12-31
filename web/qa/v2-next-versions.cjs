#!/usr/bin/env node
// Browser QA suite for piece G (result versions, "Not quite", and reopening a done task).
// Mounts web/src/v2/next/tasks/versions.tsx directly in Chromium via Vite middleware against made-up-versions.cjs.
// Checks 390, 390-light, 320-de, 390-de-200, 1280, 1280-light, 1440-de, reduced motion, no outlines, 44px targets, and no overflow.
'use strict';
const fs = require('node:fs');
const http = require('node:http');
const os = require('node:os');
const path = require('node:path');
const { madeUpVersions } = require('./made-up-versions.cjs');
const { takePort } = require('./ports.cjs');

const ROOT = path.resolve(__dirname, '..');
const OUT = path.resolve(process.env.QA_SHOTS || path.join(ROOT, '..', 'reports', 'next-versions'));
const { chromium } = require(process.env.PLAYWRIGHT_MODULE || 'playwright-core');

const SIZES = [
  { name: '390', width: 390, height: 844, phone: true },
  { name: '390-light', width: 390, height: 844, phone: true, scheme: 'light' },
  { name: '320-de', width: 320, height: 640, phone: true, locale: 'de-DE' },
  { name: '390-de-200', width: 390, height: 844, phone: true, locale: 'de-DE', letters: 200 },
  { name: '1280', width: 1280, height: 800 },
  { name: '1280-light', width: 1280, height: 800, scheme: 'light' },
  { name: '1440-de', width: 1440, height: 900, locale: 'de-DE' },
];

let passed = 0;
let failed = 0;
const check = (ok, label, detail) => {
  if (ok) passed += 1;
  else failed += 1;
  console.log(`${ok ? 'PASS' : 'FAIL'}: ${label}${ok || detail === undefined ? '' : ` ${JSON.stringify(detail)}`}`);
};

const HARNESS_ENTRY = `
import React, { useEffect, useState } from 'react';
import { createRoot } from 'react-dom/client';
import { TaskVersionsStore } from '/src/v2/next/tasks/versions-model.ts';
import { TaskVersionsSection, TaskVersionActions } from '/src/v2/next/tasks/versions.tsx';
import '/src/v2/next/look.css';
import '/src/v2/next/tasks/versions.css';

async function api(method, path, body) {
  const res = await fetch('/api/novie-tab' + path, {
    method,
    headers: body ? { 'content-type': 'application/json' } : undefined,
    body: body ? JSON.stringify(body) : undefined,
  });
  const data = await res.json();
  if (!res.ok) {
    const err = new Error(data.code || 'error');
    err.code = data.code || 'lost';
    throw err;
  }
  return data;
}

function App() {
  const [task, setTask] = useState(null);
  const [doneCount, setDoneCount] = useState(0);
  const [store] = useState(() => new TaskVersionsStore({
    ask: api,
    uuid: () => crypto.randomUUID(),
    locked: () => {},
    onTaskUpdated: (raw) => setTask(raw),
  }));

  const refresh = async () => {
    const list = await api('GET', '/tasks');
    store.tellSupported(list);
    if (list.tasks[0]) {
      const detail = await api('GET', '/task?task=' + encodeURIComponent(list.tasks[0].task));
      store.ingestTask(detail.task);
      setTask(detail.task);
    }
  };

  useEffect(() => {
    window.__qaRefresh = refresh;
    window.__qaDoneCount = () => doneCount;
    void refresh();
  }, []);

  if (!task) return null;
  return React.createElement(
    'main',
    { className: 'nx-page', style: { maxWidth: 720, margin: '0 auto' } },
    React.createElement('h1', { className: 'nx-title' }, task.title),
    React.createElement(TaskVersionsSection, {
      taskId: task.task,
      taskTitle: task.title,
      state: task.state,
      store,
      onOpenFile: () => {},
      onSaveFile: () => {},
    }),
    React.createElement(TaskVersionActions, {
      taskId: task.task,
      state: task.state,
      store,
      onDone: async () => {
        setDoneCount((n) => n + 1);
        const res = await api('POST', '/task', { act: 'done', write: crypto.randomUUID(), task: task.task });
        store.ingestTask(res.task);
        setTask(res.task);
      },
      onStop: async () => {
        const res = await api('POST', '/task', { act: 'stop', write: crypto.randomUUID(), task: task.task });
        store.ingestTask(res.task);
        setTask(res.task);
      },
    }),
  );
}

createRoot(document.getElementById('root')).render(React.createElement(App));
`;

const HARNESS_HTML = `<!doctype html>
<html data-front="next" data-look="burgundy">
<head>
<meta charset="utf-8" />
<meta name="viewport" content="width=device-width,initial-scale=1" />
<title>Task versions QA</title>
<style>
  :root {
    --text: #f6ecef;
    --text-muted: #c9b5bd;
    --accent: #df7b90;
    --warning: #f0c36d;
    --success: #7fd4a8;
    --display-font: system-ui, sans-serif;
    --nx-font-ui: system-ui, sans-serif;
    --nx-font-display: system-ui, sans-serif;
    --nx-card: rgba(74, 24, 39, 0.42);
    --nx-on2: rgba(114, 42, 64, 0.52);
    --nx-edge: inset 0 1px 0 rgba(255, 255, 255, 0.12);
    --nx-drop: 0 10px 30px rgba(0, 0, 0, 0.28);
    --nx-line: rgba(255, 255, 255, 0.12);
    --nx-radius-card: 20px;
    --nx-radius-chip: 999px;
    --nx-text-glow: none;
  }
  html[data-scheme="light"] {
    --text: #2a1219;
    --text-muted: #64434d;
    --accent: #8f1d3e;
    --warning: #7a4c00;
    --success: #16653c;
    --nx-card: rgba(255, 246, 249, 0.85);
    --nx-on2: rgba(242, 218, 226, 0.9);
    --nx-edge: inset 0 1px 0 rgba(255, 255, 255, 0.7);
    --nx-drop: 0 6px 20px rgba(42, 18, 25, 0.1);
    --nx-line: rgba(42, 18, 25, 0.12);
  }
  body { margin: 0; background: #1c0b10; color: var(--text); font-family: system-ui, sans-serif; }
  html[data-scheme="light"] body { background: #f8f0f2; }
</style>
</head>
<body>
<div id="root"></div>
<script type="module" src="/__qa_versions_entry.js"></script>
</body>
</html>`;

async function startServer() {
  const cacheDir = path.join(os.tmpdir(), `noevia-qa-versions-${process.pid}`);
  const viteMod = await import('vite');
  const reactPlugin = (await import('@vitejs/plugin-react')).default;
  const stub = madeUpVersions();
  const t = stub.addTask('Balcony planter plan');
  stub.finishVersion(t.task, 'Version one: terracotta pots with thyme and rosemary.', {
    summary: null,
    fileCount: 2,
    files: [{ made: 'f1', name: 'plan-v1.html', type: 'text/html', size: 2048 }],
  });
  t.round = 2;
  stub.finishVersion(t.task, 'Version two: cedar boxes with frost cloth and drip line.', {
    files: [{ made: 'f3', name: 'plan-v2.html', type: 'text/html', size: 2560, gone: false }],
  });

  const qaEntryPlugin = {
    name: 'qa-versions-entry',
    resolveId(id) {
      if (id === '/__qa_versions_entry.js' || id === 'virtual:qa-versions-entry') return '\0virtual:qa-versions-entry';
      return null;
    },
    load(id) {
      if (id === '\0virtual:qa-versions-entry') return HARNESS_ENTRY;
      return null;
    },
  };

  const vite = await viteMod.createServer({
    configFile: false,
    root: ROOT,
    cacheDir,
    plugins: [qaEntryPlugin, reactPlugin()],
    server: { middlewareMode: true, hmr: false, ws: false, watch: null },
    optimizeDeps: { noDiscovery: true, include: [] },
    appType: 'custom',
  });

  const server = http.createServer(async (req, res) => {
    const u = new URL(req.url, 'http://localhost');
    if (u.pathname === '/') {
      res.writeHead(200, { 'content-type': 'text/html; charset=utf-8' });
      res.end(HARNESS_HTML);
      return;
    }
    if (u.pathname === '/__qa_versions_entry.js') {
      const out = await vite.transformRequest('/__qa_versions_entry.js');
      if (!out) {
        res.writeHead(500);
        res.end('transform failed');
        return;
      }
      res.writeHead(200, { 'content-type': 'application/javascript; charset=utf-8' });
      res.end(out.code);
      return;
    }
    if (u.pathname.startsWith('/api/novie-tab/')) {
      const chunks = [];
      for await (const c of req) chunks.push(c);
      const raw = Buffer.concat(chunks).toString('utf8');
      const body = raw ? JSON.parse(raw) : {};
      const apiPath = u.pathname.slice('/api/novie-tab'.length);
      const query = Object.fromEntries(u.searchParams);
      const [status, data] = stub.handle(req.method, apiPath, query, body);
      res.writeHead(status, { 'content-type': 'application/json' });
      res.end(JSON.stringify(data));
      return;
    }
    vite.middlewares(req, res, () => {
      res.writeHead(404);
      res.end('not found');
    });
  });

  const port = takePort();
  await new Promise((resolve) => server.listen(port, '127.0.0.1', resolve));
  const close = async () => {
    await new Promise((resolve) => server.close(resolve));
    await vite.close();
    try { fs.rmSync(cacheDir, { recursive: true, force: true }); } catch { /* ignore */ }
  };
  return { base: `http://127.0.0.1:${port}`, stub, task: t, close };
}

(async () => {
  fs.mkdirSync(OUT, { recursive: true });
  const srv = await startServer();
  const browser = await chromium.launch({
    ...(process.env.QA_CHROME_PATH ? { executablePath: process.env.QA_CHROME_PATH } : {}),
  });
  try {
    for (const size of SIZES) {
      const ctx = await browser.newContext({
        viewport: { width: size.width, height: size.height },
        colorScheme: size.scheme || 'dark',
        isMobile: !!size.phone,
        hasTouch: !!size.phone,
        reducedMotion: 'reduce',
        locale: size.locale || 'en-US',
      });
      await ctx.addInitScript(({ scheme, letters }) => {
        document.addEventListener('DOMContentLoaded', () => {
          document.documentElement.dataset.scheme = scheme;
          if (letters) document.documentElement.style.fontSize = `${letters}%`;
        });
      }, { scheme: size.scheme || 'dark', letters: size.letters });

      const page = await ctx.newPage();
      page.on('pageerror', (e) => check(false, `${size.name}: pageerror ${e.message}`));
      await page.goto(srv.base, { waitUntil: 'networkidle' });
      await page.locator('[data-version-card="2"]').waitFor({ timeout: 10000 });

      const metrics = await page.evaluate(() => {
        const overflow = document.documentElement.scrollWidth - window.innerWidth;
        const buttons = [...document.querySelectorAll('button')];
        const small = buttons
          .map((b) => ({ text: b.textContent.trim().slice(0, 24), r: b.getBoundingClientRect() }))
          .filter((x) => x.r.height < 43.5 || x.r.width < 43.5)
          .map((x) => `${x.text} ${Math.round(x.r.width)}x${Math.round(x.r.height)}`);
        const outlined = [...document.querySelectorAll('button, textarea, .nxv-view, .nxv-shot')]
          .filter((e) => {
            const s = getComputedStyle(e);
            return parseFloat(s.borderTopWidth) > 0 && s.borderTopStyle !== 'none' && s.borderTopColor !== 'rgba(0, 0, 0, 0)';
          }).length;
        return { overflow, small, outlined };
      });

      check(metrics.overflow <= 1, `${size.name}: no horizontal overflow`, metrics.overflow);
      check(metrics.small.length === 0, `${size.name}: touch targets >= 44px`, metrics.small);
      check(metrics.outlined === 0, `${size.name}: no outlines`, metrics.outlined);

      await page.screenshot({ path: path.join(OUT, `${size.name}-board.png`), fullPage: true });

      // Open earlier version 1 and verify reader + missing file count (no dropped file names).
      await page.locator('[data-version-open="1"]').click();
      await page.locator('[data-version-viewer="1"]').waitFor({ timeout: 8000 });
      const missingCount = await page.locator('[data-version-files-missing]').getAttribute('data-version-files-missing');
      check(missingCount === '1', `${size.name}: missing file count shown honestly`, missingCount);
      await page.screenshot({ path: path.join(OUT, `${size.name}-viewer-v1.png`), fullPage: true });
      await page.locator('[data-version-close]').click();

      await ctx.close();
    }

    // Interactive flow: Not quite opens required words box -> Stop wins (no new version) -> finish -> Done -> Open again.
    const ctx = await browser.newContext({ viewport: { width: 390, height: 844 }, isMobile: true, hasTouch: true, reducedMotion: 'reduce' });
    const page = await ctx.newPage();
    await page.goto(srv.base, { waitUntil: 'networkidle' });
    await page.locator('[data-version-not-quite]').click();
    await page.locator('[data-version-note]').waitFor({ timeout: 8000 });
    check(srv.task.state === 'ready' && srv.task.versions.length === 2, 'flow: Not quite opens required note without sending');
    await page.locator('[data-version-note]').fill('Use warmer cedar stain');
    await page.locator('[data-version-send]').click();
    await page.locator('[data-version-stop]').waitFor({ timeout: 8000 });
    check(srv.task.versions.length === 2, 'flow: Not quite does not invent a version before completion');
    await page.locator('[data-version-stop]').click();
    await page.waitForTimeout(200);
    check(srv.task.state === 'stopped' && srv.task.versions.length === 2, 'flow: Stop always wins and adds no version');
    srv.finishVersion(srv.task.task, 'Version three after retry.');
    await page.evaluate(() => window.__qaRefresh());
    await page.locator('[data-version-done]').click();
    await page.locator('[data-version-reopen]').waitFor({ timeout: 8000 });
    await page.locator('[data-version-reopen]').click();
    await page.locator('[data-version-note]').fill('Add irrigation notes');
    await page.locator('[data-version-send]').click();
    await page.locator('[data-version-stop]').waitFor({ timeout: 8000 });
    check(srv.task.state === 'waiting' && srv.task.versions.length === 3, 'flow: Open again preserves earlier versions');
    await ctx.close();
  } finally {
    await browser.close();
    await srv.close();
  }

  console.log(`SUMMARY: ${passed} passed, ${failed} failed`);
  process.exit(failed ? 1 : 0);
})();
