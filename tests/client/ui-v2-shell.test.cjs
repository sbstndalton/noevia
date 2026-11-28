'use strict';
// Noevia UI v2 Phase 1 shell (src/v2): locked token contract and the ⚙ anti-bug lint rules from
// OPUS-DESIGN-SPEC §2 and §6.
const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const { spawnSync } = require('node:child_process');

const ROOT = path.join(__dirname, '..', '..');
const V2 = path.join(ROOT, 'src', 'v2');
const LINT = path.join(ROOT, 'scripts', 'lint-v2.cjs');
const tokens = fs.readFileSync(path.join(V2, 'tokens.css'), 'utf8');

function block(selector) {
  const i = tokens.indexOf(`${selector} {`);
  assert.ok(i >= 0, `missing ${selector} block`);
  return tokens.slice(i, tokens.indexOf('}', i));
}
const value = (css, name) => {
  const m = new RegExp(`${name}:\\s*(#[0-9a-f]{6})\\b`, 'i').exec(css);
  assert.ok(m, `missing ${name}`);
  return m[1];
};
function luminance(hex) {
  const c = [1, 3, 5].map((i) => parseInt(hex.slice(i, i + 2), 16) / 255)
    .map((v) => (v <= 0.03928 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4));
  return 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2];
}
const contrast = (a, b) => {
  const [x, y] = [luminance(a), luminance(b)].sort((p, q) => q - p);
  return (x + 0.05) / (y + 0.05);
};

test('tokens.css holds the locked canvas and burgundy accent for both themes', () => {
  const dark = block('[data-theme="dark"]');
  const light = block('[data-theme="light"]');
  assert.equal(value(dark, '--bg').toLowerCase(), '#151515');
  assert.equal(value(light, '--bg').toLowerCase(), '#faf9f5');
  assert.equal(value(dark, '--accent').toLowerCase(), '#d97a8b');
  assert.equal(value(light, '--accent').toLowerCase(), '#8a2a3b');
});

test('text tokens meet the contrast floors on the canvas in both themes', () => {
  for (const sel of ['[data-theme="dark"]', '[data-theme="light"]']) {
    const css = block(sel);
    const bg = value(css, '--bg');
    assert.ok(contrast(value(css, '--text'), bg) >= 7, `${sel} --text`);
    assert.ok(contrast(value(css, '--text-muted'), bg) >= 4.5, `${sel} --text-muted`);
    assert.ok(contrast(value(css, '--text-subtle'), bg) >= 4.5, `${sel} --text-subtle`);
    assert.ok(contrast(value(css, '--border-strong'), bg) >= 3, `${sel} --border-strong`);
  }
});

test('exactly three elevation steps and no blur or glass', () => {
  const shadows = new Set([...tokens.matchAll(/--shadow-([a-z]+):/g)].map((m) => m[1]));
  assert.deepEqual([...shadows].sort(), ['overlay', 'raised']); // plus the implicit none
  assert.doesNotMatch(tokens, /blur\(|backdrop-filter/);
});

test('lint:v2 passes on the shell', () => {
  const r = spawnSync(process.execPath, [LINT, V2], { encoding: 'utf8' });
  assert.equal(r.status, 0, r.stderr);
});

test('lint:v2 rejects literals, z-index, hand-rolled overlays and glass', () => {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'lint-v2-'));
  fs.writeFileSync(path.join(dir, 'tokens.css'), ':root { --bg: #151515; }\n');
  fs.writeFileSync(path.join(dir, 'Bad.tsx'), [
    "export const A = () => <div className=\"fixed z-50 bg-[#ff0000] w-[13px] backdrop-blur-md transition-all h-screen\" />;",
    "const s = { color: '#ffffff' };",
    "import { createPortal } from 'react-dom';",
  ].join('\n'));
  const r = spawnSync(process.execPath, [LINT, dir], { encoding: 'utf8' });
  assert.equal(r.status, 1);
  for (const rule of ['tokens-only', 'z-index', 'overlay', 'arbitrary-value', 'glass', 'transition-all', '100vh']) {
    assert.match(r.stderr, new RegExp(`\\b${rule}\\b`), `expected ${rule}`);
  }
  fs.rmSync(dir, { recursive: true, force: true });
});

test('the legacy client build is isolated from the v2 shell', () => {
  const legacy = fs.readFileSync(path.join(ROOT, 'vite.config.ts'), 'utf8');
  assert.doesNotMatch(legacy, /tailwind|ui-v2/);
  for (const file of fs.readdirSync(path.join(ROOT, 'src'))) {
    if (!/\.tsx?$/.test(file)) continue;
    assert.doesNotMatch(fs.readFileSync(path.join(ROOT, 'src', file), 'utf8'), /from ['"]\.\/v2\//, file);
  }
});

test('the five surfaces and the mobile tab bar are fixed', () => {
  const routes = fs.readFileSync(path.join(V2, 'shell', 'routes.ts'), 'utf8');
  assert.match(routes, /\['chat', 'agents', 'projects', 'diary', 'engine'\]/);
  const shell = fs.readFileSync(path.join(V2, 'shell', 'AppShell.tsx'), 'utf8');
  assert.match(shell, /const TABS: Surface\[\] = \['chat', 'agents', 'projects', 'diary'\]/);
  assert.match(shell, /More/);
});

test('Diary carries no model chip or agent chrome', () => {
  const diary = fs.readFileSync(path.join(V2, 'surfaces', 'Diary.tsx'), 'utf8');
  assert.doesNotMatch(diary, /ModelPicker|Composer|StatusDot/);
  assert.match(diary, /Save entry/);
});
