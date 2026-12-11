'use strict';
// Review B1: v2 names "Inter Variable" and loads it itself (src/v2/fonts.css + src/v2/fonts/), not through the classic stylesheet tree.
// The built CSS carries the @font-face rules, with hashed woff2 files that were emitted, font-display: swap, and one preloaded file.
const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const ROOT = path.join(__dirname, '..', '..');
const read = (p) => fs.readFileSync(path.join(ROOT, p), 'utf8');

test('v2/fonts.css declares every family the v2 tokens name first, with swap, and each file exists', () => {
  const css = read('src/v2/fonts.css');
  const tokens = read('src/v2/tokens.css');
  assert.match(tokens, /--ui-font:\s*"Inter Variable"/);
  assert.match(css, /font-family:\s*'Inter Variable'/);
  assert.match(css, /font-family:\s*'Source Serif 4 Variable'/);
  const faces = css.match(/@font-face\s*{[^}]*}/g) || [];
  assert.equal(faces.length, 3);
  for (const face of faces) {
    assert.match(face, /font-display:\s*swap/);
    const file = /url\('\.\/(fonts\/[^']+)'\)/.exec(face)[1];
    assert.ok(fs.existsSync(path.join(ROOT, 'src/v2', file)), file);
  }
  assert.match(read('src/v2/main.tsx'), /import '\.\/fonts\.css'/);
  assert.doesNotMatch(css.replace(/\/\*[\s\S]*?\*\//g, ''), /styles\/system|\.\.\//, 'no rule reaches into the classic style tree');
});

test('the page preloads exactly one font file (the regular Latin face), and it exists', () => {
  const html = read('ui-v2.html');
  const links = html.match(/<link[^>]*rel="preload"[^>]*>/g) || [];
  assert.equal(links.length, 1);
  assert.match(links[0], /as="font"/);
  assert.match(links[0], /crossorigin/);
  const href = /href="\/(src\/v2\/fonts\/[^"]+)"/.exec(links[0])[1];
  assert.ok(fs.existsSync(path.join(ROOT, href)));
  assert.match(href, /inter-latin-wght/);
});

test('the v2 build carries the @font-face rules and emits the woff2 files under hashed names, preloading the regular one', { skip: !fs.existsSync(path.join(ROOT, 'dist/ui-v2.html')) && 'run npm run build first' }, () => {
  const dir = path.join(ROOT, 'dist/v2-assets');
  const css = fs.readdirSync(dir).filter((f) => f.endsWith('.css')).map((f) => fs.readFileSync(path.join(dir, f), 'utf8')).join('\n');
  const faces = (css.match(/@font-face\s*{[^}]*Inter Variable[^}]*}/g) || []);
  assert.equal(faces.length, 2, 'Inter: Latin and Latin Extended');
  for (const face of faces) {
    assert.match(face, /font-display:swap/);
    const file = /url\(\/v2-assets\/(inter-[a-z-]+-wght-[A-Za-z0-9_-]+\.woff2)\)/.exec(face)?.[1];
    assert.ok(file, 'a hashed Inter file: ' + face.slice(0, 120));
    assert.ok(fs.existsSync(path.join(dir, file)), file + ' was emitted');
  }
  assert.match(css, /@font-face\s*{[^}]*Source Serif 4 Variable/);
  const html = fs.readFileSync(path.join(ROOT, 'dist/ui-v2.html'), 'utf8');
  assert.match(html, /<link rel="preload" href="\/v2-assets\/inter-latin-wght-[A-Za-z0-9_-]+\.woff2" as="font"/);
});
