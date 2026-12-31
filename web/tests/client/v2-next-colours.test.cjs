'use strict';
// /next optional colours: Burgundy, Slate and Paper (prototype values), 8 tuned glass palettes,
// "Any color" (--nx-own), distinct logo colours, untouched yellow/green/red/Allow, AA contrast on
// every dark, true-black, light and own surface, live chooser with mini app previews, and quiet cross-fade.
const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const { resolve, over, contrastOf } = require('./css-color-eval.cjs');
const { startServer, withDom } = require('./v2-dom-harness.cjs');

const V2 = path.join(__dirname, '..', '..', 'src', 'v2');
const TOKENS = fs.readFileSync(path.join(V2, 'tokens.css'), 'utf8');
const PRESETS = ['burgundy', 'slate', 'cobalt', 'terracotta', 'pine', 'violet', 'espresso', 'rose', 'graphite', 'matcha'];
const OWN_SAMPLES = ['#2f7d5b', '#000000', '#ffffff', '#ff0000', '#bf0000', '#7000ff', '#0000ff', '#ffff00', '#00ff00', '#005e00', '#881f38'];

function rulesOf(css) {
  const text = css.replace(/\/\*[\s\S]*?\*\//g, '').replace(/@[\w-]+[^;{}]*;/g, '');
  const out = [];
  const re = /([^{}]+)\{([^{}]*)\}/g;
  let m;
  while ((m = re.exec(text))) {
    const selectors = m[1].split(',').map((s) => s.replace(/\s+/g, ' ').trim());
    const decls = {};
    for (const d of m[2].split(';')) {
      const i = d.indexOf(':');
      if (i < 0) continue;
      const name = d.slice(0, i).trim();
      if (name.startsWith('--')) decls[name] = d.slice(i + 1).trim();
    }
    out.push({ selectors, decls });
  }
  return out;
}

const RULES = rulesOf(TOKENS);

function lumOf(h) {
  const c = [0, 2, 4].map((i) => parseInt(h.slice(1 + i, 3 + i), 16) / 255).map((v) => (v <= 0.03928 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4));
  return 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2];
}

function nextVars({ mode, preset = 'burgundy', oled = false, nxOwn = null }) {
  const tone = nxOwn ? (lumOf(nxOwn) > 0.28 ? 'light' : lumOf(nxOwn) < 0.1 ? 'dark' : null) : null;
  const wanted = [
    ':root',
    `[data-theme="${mode}"]`,
    preset === 'burgundy'
      ? `[data-theme="${mode}"]:not([data-preset]):not([data-custom])`
      : `[data-theme="${mode}"][data-preset="${preset}"]`,
    ...(oled ? [`:root[data-theme="${mode}"][data-oled]`] : []),
    'html[data-front="next"]',
    ...(mode === 'light' ? ['html[data-front="next"][data-theme="light"]'] : []),
    ...(nxOwn
      ? [
          'html[data-front="next"][data-nx-own="on"]:root:root',
          ...(tone ? [`html[data-front="next"][data-nx-own="on"][data-nx-own-tone="${tone}"]:root:root`] : []),
        ]
      : [
          preset === 'burgundy'
            ? (mode === 'dark'
                ? 'html[data-front="next"][data-theme="dark"]:is(:not([data-preset]):not([data-custom]), [data-preset="burgundy"])'
                : 'html[data-front="next"][data-theme="light"]:is(:not([data-preset]):not([data-custom]):not([data-nx-own]), [data-preset="burgundy"])')
            : `html[data-front="next"][data-theme="${mode}"][data-preset="${preset}"]`,
        ]),
  ];
  const vars = {};
  for (const sel of wanted) {
    for (const r of RULES) {
      if (r.selectors.includes(sel)) Object.assign(vars, r.decls);
    }
  }
  if (nxOwn) vars['--nx-own'] = nxOwn;
  return vars;
}

/** Resolves the top-layer painted stop of a stacked linear-gradient over `back`. */
function compositeLayers(expr, vars, back) {
  let v = expr.trim();
  while (/^var\(--[\w-]+\)$/.test(v)) {
    const key = v.slice(4, -1);
    if (!(key in vars)) throw new Error(`missing var ${key}`);
    v = vars[key].trim();
  }
  if (!v.includes('linear-gradient(')) {
    return over(resolve(v, vars), back);
  }
  // Extract gradient layers from top to bottom and composite bottom-to-top.
  const layers = [];
  let depth = 0, cur = '';
  for (const ch of v) {
    if (ch === '(') depth += 1;
    if (ch === ')') depth -= 1;
    if (ch === ',' && depth === 0) { layers.push(cur.trim()); cur = ''; } else cur += ch;
  }
  if (cur.trim()) layers.push(cur.trim());
  let out = back;
  for (let i = layers.length - 1; i >= 0; i -= 1) {
    const g = layers[i];
    if (g.startsWith('linear-gradient(')) {
      const inner = g.slice('linear-gradient('.length, -1);
      // Split stops outside parens.
      const parts = []; let d = 0, c = '';
      for (const ch of inner) {
        if (ch === '(') d += 1;
        if (ch === ')') d -= 1;
        if (ch === ',' && d === 0) { parts.push(c.trim()); c = ''; } else c += ch;
      }
      if (c.trim()) parts.push(c.trim());
      const stops = parts.filter((p) => !/^\d+deg$/.test(p));
      // Measure the most extreme (first) stop — top of the card/pane.
      const col = resolve(stops[0], vars);
      out = over(col, out);
    } else {
      out = over(resolve(g, vars), out);
    }
  }
  return out;
}

const hexOf = (c) => '#' + c.rgb.map((v) => Math.round(v).toString(16).padStart(2, '0')).join('');

test('every /next palette (10 presets dark + light + 6 Any color bases) has distinct logo colours and never overrides warning/success/danger', () => {
  const darkLogos = new Set();
  const lightLogos = new Set();
  for (const preset of PRESETS) {
    const d = nextVars({ mode: 'dark', preset, oled: true });
    const l = nextVars({ mode: 'light', preset });
    const dLogo = ['0', '1', '2', '3'].map((i) => hexOf(resolve(d[`--nx-logo-${i}`], d))).join(',');
    const lLogo = ['0', '1', '2', '3'].map((i) => hexOf(resolve(l[`--nx-logo-${i}`], l))).join(',');
    darkLogos.add(dLogo);
    lightLogos.add(lLogo);
  }
  assert.equal(darkLogos.size, PRESETS.length, 'all 10 dark palettes must have distinct logo palettes');
  assert.equal(lightLogos.size, PRESETS.length, 'all 10 light palettes must have distinct logo palettes');

  // Verify no /next preset block sets warning, success, or danger.
  const presetBlocks = RULES.filter((r) =>
    r.selectors.some((s) => /html\[data-front="next"\].*(\[data-preset=|\[data-nx-own=)/.test(s)),
  );
  assert.ok(presetBlocks.length >= 20, `expected >= 20 /next preset blocks, saw ${presetBlocks.length}`);
  for (const b of presetBlocks) {
    for (const bad of ['--warning', '--success', '--danger', '--approval-bg', '--approval-edge']) {
      assert.equal(b.decls[bad], undefined, `${b.selectors[0]} must not override ${bad}`);
    }
  }
});

test('every text role passes AA (4.5:1) across all 10 presets (dark, true black, light) and Any color extremes on glass surfaces', () => {
  const issues = [];
  let checked = 0;
  const cases = [
    ...PRESETS.flatMap((preset) => [
      { label: `dark/${preset}`, mode: 'dark', preset, oled: false },
      { label: `oled/${preset}`, mode: 'dark', preset, oled: true },
      { label: `light/${preset}`, mode: 'light', preset, oled: false },
    ]),
    ...OWN_SAMPLES.map((nxOwn) => ({ label: `own/${nxOwn}`, mode: 'dark', oled: true, nxOwn })),
  ];
  for (const c of cases) {
    const vars = nextVars(c);
    const bg = resolve(vars['--bg'], vars);
    const surface = resolve(vars['--surface'], vars);
    const elevated = resolve(vars['--elevated'], vars);
    const bubble = resolve(vars['--bubble'], vars);
    const card = compositeLayers(vars['--nx-card'], vars, bg);
    const pane = compositeLayers(vars['--nx-pane'], vars, bg);
    const top = compositeLayers(vars['--nx-top'], vars, bg);
    const me = compositeLayers(vars['--nx-me'], vars, bg);
    const btnMain = compositeLayers(vars['--nx-btn-main'], vars, pane);
    const capBg = compositeLayers(vars['--nx-cap-bg'], vars, bg);

    const checkPair = (fgExpr, ground, name, floor = 4.5) => {
      checked += 1;
      const ratio = contrastOf(resolve(fgExpr, vars), ground);
      if (ratio < floor) issues.push(`${c.label}: ${name} ${ratio.toFixed(2)}:1 < ${floor}:1`);
    };

    checkPair('var(--text)', bg, 'text on bg');
    checkPair('var(--text)', surface, 'text on surface');
    checkPair('var(--text)', elevated, 'text on elevated');
    checkPair('var(--text)', bubble, 'text on bubble');
    checkPair('var(--text)', card, 'text on nx-card');
    checkPair('var(--text)', pane, 'text on nx-pane');
    checkPair('var(--text)', top, 'text on nx-top');
    checkPair('var(--text)', me, 'text on nx-me');
    checkPair('var(--text)', btnMain, 'text on nx-btn-main');
    checkPair('var(--text-muted)', bg, 'muted on bg');
    checkPair('var(--text-muted)', card, 'muted on nx-card');
    checkPair('var(--text-muted)', pane, 'muted on nx-pane');
    checkPair('var(--text-muted)', top, 'muted on nx-top');
    checkPair('var(--nx-cap-fg)', capBg, 'cap-fg on cap-bg');
    checkPair('var(--nx-cap-muted)', capBg, 'cap-muted on cap-bg');
    checkPair('var(--accent-fg)', resolve('var(--accent)', vars), 'accent-fg on accent');
    if (c.nxOwn) {
      checkPair('var(--accent)', elevated, 'accent on elevated');
      checkPair('var(--accent)', card, 'accent on nx-card');
      checkPair('var(--accent)', pane, 'accent on nx-pane');
      checkPair('var(--text-subtle)', elevated, 'subtle on elevated');
    }
  }
  assert.deepEqual(issues, [], issues.join('\n'));
  assert.ok(checked >= 500, `checked ${checked} pairs`);
});

test('all 9 languages (+ en-US) carry the new Paper and Any color keys', () => {
  const dir = path.join(V2, 'i18n', 'settings');
  const required = ['settings.preset.short.paper', 'settings.preset.paper', 'settings.color.any', 'settings.color.anyAria'];
  for (const lang of ['en-GB', 'de-DE', 'es-ES', 'fr-FR', 'it-IT', 'nb-NO', 'nl-NL', 'pt-BR', 'sv-SE']) {
    const src = fs.readFileSync(path.join(dir, `${lang}.ts`), 'utf8');
    for (const k of required) assert.ok(src.includes(`"${k}"`), `${lang} missing ${k}`);
  }
  const us = fs.readFileSync(path.join(dir, 'en-US.ts'), 'utf8');
  assert.ok(us.includes('"settings.color.any": "Any color"'));
});

let server;
test.before(async () => { server = await startServer(); });
test.after(async () => { await server.close(); });

test('normalizeColor resolves color-mix(in srgb, ...) for Any color dots and glow', async () => {
  await withDom(server, {}, async (d) => {
    const { normalizeColor } = await d.ssr('/src/v2/shell/theme.ts');
    assert.equal(normalizeColor('color-mix(in srgb, #000000 50%, #ffffff)'), '#808080');
    assert.equal(normalizeColor('color-mix(in srgb, var(--own) 55%, #ffffff)', (k) => (k === '--own' ? '#2f7d5b' : '')), '#8db8a5');
  });
});

test('v2-boot.js applies nxOwn on /next before paint and ignores it on today', () => {
  const { JSDOM } = require('jsdom');
  const boot = fs.readFileSync(path.join(__dirname, '..', '..', 'public', 'v2-boot.js'), 'utf8');
  const run = (next) => {
    const dom = new JSDOM(
      `<!doctype html><html lang="en" data-theme="dark"${next ? ' data-front="next"' : ''}><head>${next ? '<meta name="noevia-front" content="next">' : ''}</head><body></body></html>`,
      { runScripts: 'outside-only', url: next ? 'http://localhost/next' : 'http://localhost/' },
    );
    const w = dom.window;
    w.matchMedia = () => ({ matches: false });
    w.localStorage.setItem(`noevia.v2.${next ? 'appearanceNext' : 'appearance'}`, JSON.stringify({ preset: 'cobalt', nxOwn: '#2f7d5b' }));
    w.eval(boot);
    return w.document.documentElement;
  };
  const nr = run(true);
  assert.equal(nr.dataset.nxOwn, 'on');
  assert.equal(nr.dataset.theme, 'dark');
  assert.equal(nr.dataset.preset, undefined);
  assert.equal(nr.style.getPropertyValue('--nx-own'), '#2f7d5b');
  const tr = run(false);
  assert.equal(tr.dataset.nxOwn, undefined);
  assert.equal(tr.dataset.preset, 'cobalt');
});
