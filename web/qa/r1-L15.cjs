#!/usr/bin/env node
// Run after npm run build. Sample the built chat's actual ring and halo pixels
// against an independent CSS accent, including neutral graphite (no hue angle).
'use strict';
const assert = require('node:assert/strict');
const path = require('node:path');
const { spawn } = require('node:child_process');
const { setTimeout: wait } = require('node:timers/promises');
const { chromium } = require(process.env.PLAYWRIGHT_MODULE || 'playwright');
const { takePort } = require('./ports.cjs');

async function sample({ theme, preset, reduce }) {
  const root = document.documentElement;
  const host = document.querySelector('[data-sky-canvas]');
  const dots = host.querySelector('[data-dots="back"]');
  const glow = host.querySelector('[data-dots="glow"]');
  const marker = document.createElement('span');
  marker.dataset.accentMarker = '';
  marker.style.color = 'var(--accent)';
  document.body.append(marker);
  const frame = () => new Promise(requestAnimationFrame);
  const pixels = (canvas) => canvas.getContext('2d').getImageData(0, 0, canvas.width, canvas.height).data;
  const css = () => getComputedStyle(marker).color.match(/\d+/g).slice(0, 3).map(Number);
  const from = root.dataset.theme + '/' + root.dataset.preset;
  const before = css();
  // Locate the ring once from the dark ellipse. Keep the same bounds on Paper,
  // where the glow must be hidden AND fully transparent throughout the switch.
  if (!window.ring) {
    const d = pixels(glow);
    let n = 0, x = 0, y = 0;
    for (let i = 0; i < d.length; i += 4) {
      if (d[i + 3] < 30) continue;
      x += (i / 4) % glow.width;
      y += Math.floor(i / 4 / glow.width);
      n++;
    }
    if (!n) throw new Error('missing initial glow');
    window.ring = { cx: x / n, cy: y / n, r: (glow.height - 2 - y / n) / 1.85 };
  }
  const { cx, cy, r } = window.ring;
  function read(canvas, halo) {
    const d = pixels(canvas);
    let n = 0, red = 0, green = 0, blue = 0;
    for (let i = 0; i < d.length; i += 4) {
      const a = d[i + 3];
      if (halo && glow.hidden && a) throw new Error('hidden glow retained pixels');
      if (a < (halo ? 18 : 150)) continue;
      if (!halo) {
        // Beyond the planet's body (0.8 R), the bright beads are pure accent.
        const x = Math.abs((i / 4) % canvas.width - cx);
        const y = Math.abs(Math.floor(i / 4 / canvas.width) - cy);
        if (x < 0.87 * r || x > 1.3 * r || y > 0.65 * r) continue;
      }
      red += d[i]; green += d[i + 1]; blue += d[i + 2]; n++;
    }
    return n ? [red / n, green / n, blue / n] : null;
  }
  const frames = [];
  const take = (ms) => {
    if (!host.isConnected || !dots.getClientRects().length) throw new Error('sky disappeared');
    frames.push({ ms: Math.round(ms), page: css(), dots: read(dots, false), glow: read(glow, true), hidden: glow.hidden });
  };
  const start = await frame();
  take(0);
  if (!reduce) root.dataset.colourFade = 'on';
  root.dataset.theme = theme;
  root.dataset.preset = preset;
  if (theme === 'dark') root.dataset.oled = 'on'; else delete root.dataset.oled;
  // Queue the observer's repaint before our next rAF sample.
  await Promise.resolve();
  let elapsed = 0;
  do {
    elapsed = (await frame()) - start;
    take(elapsed);
  } while (elapsed < 260 || (elapsed < 1000 && marker.getAnimations().length));
  delete root.dataset.colourFade;
  await frame();
  const after = css();
  marker.remove();
  return { from, to: theme + '/' + preset, before, after, frames };
}

function check({ from, to, before, after, frames }, reduce, focused) {
  const delta = after.map((v, i) => v - before[i]);
  const span = delta.reduce((sum, v) => sum + v * v, 0);
  assert.ok(span > 100, 'page accent did not change');
  // Projection along the actual endpoint colours works for grey as well as saturated palettes.
  const progress = (rgb) => rgb && rgb.reduce((sum, v, i) => sum + (v - before[i]) * delta[i], 0) / span;
  const dark = to.startsWith('dark/');
  const layers = dark && from.startsWith('dark/') ? ['page', 'dots', 'glow'] : ['page', 'dots'];
  const empty = frames.filter((f, i) => !f.dots || ((i ? dark : from.startsWith('dark/')) && !f.glow)).length;
  assert.equal(empty, 0, 'empty frames');
  assert.ok(frames.slice(1).every((f) => f.hidden === !dark && Boolean(f.glow) === dark), 'wrong glow visibility');
  const crossings = [0.1, 0.5, 0.9].map((threshold) =>
    layers.map((layer) => frames.findIndex((f) => progress(f[layer]) >= threshold)));
  const skew = Math.max(...crossings.map((row) => Math.max(...row) - Math.min(...row)));
  console.log(JSON.stringify({ from, to, reduce, focused, layers, crossings, skew, empty, samples: frames.length,
    trace: frames.map((f) => [f.ms, ...layers.map((k) => +progress(f[k]).toFixed(3))]) }));
  if (focused) assert.ok(frames.length >= 6, 'too few samples to detect delayed paint');
  assert.ok(crossings.flat().every((i) => i > 0), 'missing or premature accent crossing');
  assert.ok(skew <= 1, 'accent skew exceeds one frame');
  for (const layer of layers) {
    // Each colour must also be close to one of the three neighbouring page
    // samples. A pause or reversal between thresholds must not escape detection.
    for (let i = 0; i < frames.length; i++) {
      const nearby = frames.slice(Math.max(0, i - 1), i + 2);
      assert.ok(nearby.some((f) => Math.abs(progress(frames[i][layer]) - progress(f.page)) < 0.05),
        layer + ' out of sync at frame ' + i);
    }
    assert.ok(Math.abs(progress(frames[0][layer])) < 0.06, layer + ' initial colour');
    assert.ok(Math.abs(progress(frames.at(-1)[layer]) - 1) < 0.06, layer + ' final colour');
    if (reduce) assert.ok(frames.slice(1).every((f) => Math.abs(progress(f[layer]) - 1) < 0.06), layer + ' reduced motion');
    else if (focused) assert.ok(frames.some((f) => progress(f[layer]) > 0.15 && progress(f[layer]) < 0.85), layer + ' snapped');
  }
}

(async () => {
  const port = takePort(), base = 'http://localhost:' + port;
  const stub = spawn(process.execPath, [path.join(__dirname, 'v2-stub-server.cjs'), String(port)], {
    env: { ...process.env, QA_DIST: path.resolve(__dirname, '../dist'), AGENTS_BACKEND: '1', QA_NEXT: '1', QA_TRY_NEW: '1' },
    stdio: ['ignore', 'ignore', 'inherit'],
  });
  const errors = [], failures = [];
  let browser;
  try {
    for (let i = 0; i < 100; i++) {
      if (stub.exitCode !== null) throw new Error('stub exited');
      if (await fetch(base + '/api/ready').then((r) => r.status < 500, () => false)) break;
      await wait(100);
    }
    browser = await chromium.launch({ executablePath: process.env.QA_CHROME_PATH });
    const page = await browser.newPage({ viewport: { width: 390, height: 844 }, colorScheme: 'dark', reducedMotion: 'no-preference' });
    page.on('pageerror', (e) => errors.push(e.message));
    assert.ok((await page.request.post(base + '/api/auth/login/password', { data: { username: 'qa-v2', password: 'qa-v2-password' } })).ok());
    await page.addInitScript(() => {
      localStorage.setItem('noevia.v2.themeNext', '"dark"');
      localStorage.setItem('noevia.v2.appearanceNext', JSON.stringify({ preset: 'espresso', trueBlack: true }));
    });
    await page.goto(base + '/next#/chat');
    await page.locator('[data-sky-canvas] [data-dots="glow"]').waitFor({ state: 'visible' });
    await page.waitForTimeout(1100);
    let focused = false;
    const run = async (theme, preset, reduce = false) => {
      const row = await page.evaluate(sample, { theme, preset, reduce });
      try { check(row, reduce, focused); } catch (error) { failures.push(row.from + ' -> ' + row.to + ' ' + error.message); }
    };
    // Also run with unrelated controls' transitions suppressed. Under software
    // rendering a busy full page can skip most of a 260 ms fade. Keep the real
    // page, marker, sky and CSS timing, and require dense samples on this pass.
    for (focused of [false, true]) {
      if (focused) await page.addStyleTag({ content:
        'html[data-colour-fade] body :not([data-moving-background] *, [data-sky-canvas] *, [data-accent-marker]) { transition: none !important; }',
      });
      for (const theme of ['dark', 'light']) {
        if (theme === 'light') await run(theme, 'espresso');
        for (const preset of ['matcha', 'rose', 'graphite']) await run(theme, preset);
      }
      await run('dark', 'espresso');
    }
    await page.emulateMedia({ reducedMotion: 'reduce' });
    await run('dark', 'matcha', true);
    console.log('page errors', errors.length, 'failed switches', failures.length);
    assert.deepEqual(errors, []);
    assert.deepEqual(failures, []);
    console.log('PASS: r1-L15 synchronized dots and glow transitions');
  } finally {
    await browser?.close();
    stub.kill();
  }
})().catch((err) => { console.error(err); process.exitCode = 1; });
