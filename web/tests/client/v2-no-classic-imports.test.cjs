// UI v2 must stand on its own once the classic screen is deleted: no file under src/v2 may import from anywhere in src/
// other than src/v2 and src/shared, and src/shared must not reach back into classic-only code (src/components,
// src/App.tsx, src/main.tsx, the classic styles) or into src/v2. The second test is the guard that keeps the first one
// honest: a shared module that imported a classic component would pull the component back into v2's build.
const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');

const SRC = path.resolve(__dirname, '../../src');
const V2 = path.join(SRC, 'v2');
const SHARED = path.join(SRC, 'shared');

function walk(dir, out = []) {
  for (const entry of fs.readdirSync(dir, { withFileTypes: true })) {
    if (entry.name.startsWith('.')) continue;
    const full = path.join(dir, entry.name);
    if (entry.isDirectory()) walk(full, out);
    else if (/\.(ts|tsx)$/.test(entry.name)) out.push(full);
  }
  return out;
}

/** Every module specifier a file names: import ... from, export ... from, bare import 'x', import('x'), require('x'). */
function specifiers(text) {
  const found = new Set();
  const patterns = [
    /\b(?:import|export)\s+(?:type\s+)?(?:[^'"`;]*?\sfrom\s+)?(['"])([^'"\n]+)\1/g,
    /\bimport\(\s*(['"])([^'"\n]+)\1\s*\)/g,
    /\brequire\(\s*(['"])([^'"\n]+)\1\s*\)/g,
  ];
  for (const pattern of patterns) for (const m of text.matchAll(pattern)) found.add(m[2]);
  return [...found];
}

const inside = (file, dir) => file === dir || file.startsWith(dir + path.sep);

/** Relative imports that land outside every allowed folder, as "file -> specifier". A specifier that starts with a
 *  path alias or an absolute path is not allowed to point into src either. */
function offenders(files, allowed) {
  const bad = [];
  for (const file of files) {
    for (const spec of specifiers(fs.readFileSync(file, 'utf8'))) {
      let target = null;
      if (spec.startsWith('.')) target = path.resolve(path.dirname(file), spec.split('?')[0]);
      else if (spec.startsWith('/src/') || spec.startsWith('@/')) target = path.join(SRC, spec.replace(/^\/src\/|^@\//, ''));
      if (!target) continue; // a package (react, katex, ...)
      if (!inside(target, SRC)) continue; // contracts/*.json and the like, read by the server too
      if (!allowed.some((dir) => inside(target, dir))) bad.push(`${path.relative(SRC, file)} -> ${spec}`);
    }
  }
  return bad;
}

test('the scan sees the files it is meant to guard', () => {
  assert.ok(walk(V2).length > 100, 'src/v2 has its files');
  assert.ok(walk(SHARED).length > 100, 'src/shared has its files');
  assert.deepEqual(specifiers(`import a from './a'; import type { B } from "../b"; export * from './c'; const x = await import('./d'); import './e.css';`).sort(), ['../b', './a', './c', './d', './e.css']);
});

test('src/v2 imports only from src/v2 and src/shared', () => {
  assert.deepEqual(offenders(walk(V2), [V2, SHARED]), []);
});

test('src/shared imports only from src/shared, never from classic-only code (src/components, src/App.tsx, src/main.tsx, src/styles) or src/v2', () => {
  assert.deepEqual(offenders(walk(SHARED), [SHARED]), []);
  for (const forbidden of [path.join(SRC, 'components'), path.join(SRC, 'App.tsx'), path.join(SRC, 'main.tsx'), V2]) {
    const bad = walk(SHARED).filter((file) => specifiers(fs.readFileSync(file, 'utf8')).some((spec) => spec.startsWith('.') && inside(path.resolve(path.dirname(file), spec), forbidden)));
    assert.deepEqual(bad.map((f) => path.relative(SRC, f)), [], `no shared file imports ${path.relative(SRC, forbidden)}`);
  }
});

test('no shared module is a re-export shim of another place (a file that only re-exports)', () => {
  const shims = walk(SRC).filter((file) => {
    const body = fs.readFileSync(file, 'utf8').split('\n').map((l) => l.trim()).filter((l) => l && !l.startsWith('//') && !l.startsWith('/*') && !l.startsWith('*'));
    return body.length > 0 && body.every((l) => /^export\s+(\*|\{[^}]*\}|type\s+\{[^}]*\})\s+from\s+['"]/.test(l));
  });
  assert.deepEqual(shims.map((f) => path.relative(SRC, f)), []);
});
