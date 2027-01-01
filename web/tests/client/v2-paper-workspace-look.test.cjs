'use strict';
// Paper light zero-glow (L36) and workspace/menu/Models room glass & disabled-control contrast (L33).
// Reads only stylesheets under web/src/v2/ so the test runs identically in checkouts and release images.
const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const postcss = require('postcss');
const { resolve, over, contrastOf } = require('./css-color-eval.cjs');

const V2 = path.join(__dirname, '..', '..', 'src', 'v2');
const readRaw = (rel) => fs.readFileSync(path.join(V2, rel), 'utf8');
const parse = (rel) => postcss.parse(readRaw(rel));

const tokensRaw = readRaw('tokens.css');
const lookCss = parse('next/look.css');
const workspaceCss = parse('next/rooms/workspace.css');
const menuCss = parse('next/menu/menu.css');
const NEXT = /^html\[data-front="next"\]/;

const PRESETS = ['burgundy', 'slate', 'cobalt', 'terracotta', 'pine', 'violet', 'espresso', 'rose', 'graphite', 'matcha'];
const OWN_SAMPLES = ['#2f7d5b', '#000000', '#ffffff', '#ff0000', '#7000ff', '#005e00'];

function fullSelectors(rule) {
  let sels = rule.selectors;
  for (let p = rule.parent; p; p = p.parent) {
    if (p.type === 'rule') sels = p.selectors.flatMap((a) => sels.map((b) => (b.includes('&') ? b.replaceAll('&', a) : `${a} ${b}`)));
  }
  return sels;
}

function customPropRules(css) {
  const bare = css.replace(/\/\*[\s\S]*?\*\//g, '').replace(/@[\w-]+[^;{}]*;/g, '');
  const out = [];
  const re = /([^{}]+)\{([^{}]*)\}/g;
  let m;
  while ((m = re.exec(bare))) {
    const selectors = m[1].split(',').map((s) => s.replace(/\s+/g, ' ').trim());
    const decls = {};
    for (const d of m[2].split(';')) {
      const i = d.indexOf(':');
      if (i < 0) continue;
      const prop = d.slice(0, i).trim();
      if (prop.startsWith('--')) decls[prop] = d.slice(i + 1).trim();
    }
    out.push({ selectors, decls });
  }
  return out;
}

const TOKEN_RULES = customPropRules(tokensRaw);
const LOOK_RULES = customPropRules(readRaw('next/look.css'));

function lumOf(h) {
  const c = [0, 2, 4]
    .map((i) => parseInt(h.slice(1 + i, 3 + i), 16) / 255)
    .map((v) => (v <= 0.03928 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4));
  return 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2];
}

function evalVars({ mode, preset = 'burgundy', oled = false, nxOwn = null, glowMore = false, ambientVivid = false }) {
  const tone = nxOwn ? (lumOf(nxOwn) > 0.28 ? 'light' : lumOf(nxOwn) < 0.1 ? 'dark' : null) : null;
  const apply = (rules, sel) => {
    for (const r of rules) if (r.selectors.includes(sel)) Object.assign(vars, r.decls);
  };
  const vars = {};
  const wanted = [
    ':root',
    `[data-theme="${mode}"]`,
    preset === 'burgundy'
      ? `[data-theme="${mode}"]:not([data-preset]):not([data-custom])`
      : `[data-theme="${mode}"][data-preset="${preset}"]`,
    ...(oled ? [`:root[data-theme="${mode}"][data-oled]`] : []),
    ...(ambientVivid ? [':root[data-ambient="vivid"]'] : []),
    ...(ambientVivid && mode === 'light' ? [':root[data-ambient="vivid"][data-theme="light"]'] : []),
    'html[data-front="next"]',
    ...(glowMore ? ['html[data-front="next"][data-glow="more"]'] : []),
    ...(mode === 'light' ? ['html[data-front="next"]:is([data-glow="off"], [data-theme="light"])', 'html[data-front="next"][data-theme="light"]'] : []),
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
  for (const sel of wanted) apply(TOKEN_RULES, sel);
  if (nxOwn) vars['--nx-own'] = nxOwn;
  if (mode === 'light') apply(LOOK_RULES, 'html[data-front="next"][data-theme="light"]:root:root:root:root');
  return vars;
}

function topLevelSplit(s) {
  const out = [];
  let depth = 0;
  let cur = '';
  for (const ch of s) {
    if (ch === '(') depth += 1;
    if (ch === ')') depth -= 1;
    if (ch === ',' && depth === 0) { out.push(cur.trim()); cur = ''; } else cur += ch;
  }
  if (cur.trim()) out.push(cur.trim());
  return out;
}

function paintStops(expr, vars, back) {
  let v = expr.trim();
  while (/^var\(--[\w-]+\)$/.test(v)) v = vars[v.slice(4, -1)].trim();
  if (!v.includes('linear-gradient(')) return [over(resolve(v, vars), back)];
  const layers = topLevelSplit(v);
  return [0, 1].map((end) => {
    let out = back;
    for (let i = layers.length - 1; i >= 0; i -= 1) {
      const g = layers[i];
      if (g.startsWith('linear-gradient(')) {
        const stops = topLevelSplit(g.slice('linear-gradient('.length, -1)).filter((p) => !/deg$/.test(p));
        out = over(resolve(stops[end ? stops.length - 1 : 0], vars), out);
      } else {
        out = over(resolve(g, vars), out);
      }
    }
    return out;
  });
}

function declsFor(sheet, selector, mediaRe = null) {
  const out = {};
  const want = selector.replace(/\s+/g, ' ').trim();
  sheet.walkRules((r) => {
    if (mediaRe) {
      if (r.parent?.type !== 'atrule' || r.parent.name !== 'media' || !mediaRe.test(r.parent.params)) return;
    } else if (r.parent && r.parent.type !== 'root') {
      return;
    }
    if (!r.selectors.some((s) => s.replace(/\s+/g, ' ').trim() === want)) return;
    r.each((d) => { if (d.type === 'decl') out[d.prop] = d.value.replace(/\s+/g, ' ').trim(); });
  });
  return out;
}

test('look.css, workspace.css and menu.css stay scoped under html[data-front="next"] with zero raw glass, z-index, fixed, !important or literal colours', () => {
  for (const [name, sheet] of [['look.css', lookCss], ['workspace.css', workspaceCss], ['menu.css', menuCss]]) {
    sheet.walkRules((r) => {
      if (r.parent?.name === 'keyframes') return;
      for (const s of fullSelectors(r)) {
        assert.match(s, NEXT, `${name}: selector must start with html[data-front="next"]: ${s}`);
        assert.doesNotMatch(s, /:(?:is|where)\([^()]*::/, `${name}: pseudo-element inside :is()/:where(): ${s}`);
      }
    });
    sheet.walkDecls((d) => {
      assert.doesNotMatch(d.prop, /backdrop-filter|^z-index$|^filter$/, `${name}: ${d}`);
      assert.ok(!d.important, `${name}: unexpected !important in ${d}`);
      assert.ok(!(d.prop === 'position' && d.value === 'fixed'), `${name}: unexpected position:fixed`);
      assert.doesNotMatch(d.value, /#[0-9a-f]{3,8}\b|\b(rgb|hsl|oklch|oklab)a?\(|blur\(/i, `${name}: literal colour/blur in ${d}`);
    });
  }
});

test('Paper light enforces zero glow across Burgundy, Slate, Paper, all presets and Own (even with glow="more" and ambient="vivid")', () => {
  const zeroTokens = {
    '--nx-glow-halo': 'transparent',
    '--nx-glow-ink': 'transparent',
    '--nx-glow-r1': '0px',
    '--nx-glow-r2': '0px',
    '--nx-glow': '0%',
    '--nx-text-glow': 'none',
    '--nx-btn-glow': 'none',
    '--nx-mark-glow-needs': 'none',
    '--nx-mark-glow-ready': 'none',
    '--nx-badge-glow': 'none',
    '--send-glow': 'transparent',
    '--send-glow-pct': '0%',
    '--ambient-pct': '0%',
  };
  const cases = [
    ...PRESETS.map((preset) => ({ label: `light/${preset}`, mode: 'light', preset })),
    { label: 'light/burgundy+glowMore+vivid', mode: 'light', preset: 'burgundy', glowMore: true, ambientVivid: true },
    { label: 'light/slate+glowMore+vivid', mode: 'light', preset: 'slate', glowMore: true, ambientVivid: true },
    { label: 'light/own/#2f7d5b', mode: 'light', nxOwn: '#2f7d5b', glowMore: true, ambientVivid: true },
    { label: 'light/own/#ffffff', mode: 'light', nxOwn: '#ffffff', glowMore: true, ambientVivid: true },
  ];
  for (const c of cases) {
    const vars = evalVars(c);
    for (const [tok, want] of Object.entries(zeroTokens)) {
      assert.equal(vars[tok], want, `${c.label}: ${tok} must be ${want}, got ${vars[tok]}`);
    }
  }

  // State pool pseudo-elements (card/box/wash glow) must be completely off in light mode.
  for (const selector of [
    'html[data-front="next"][data-theme="light"] :is(.nx-card-needs, .nx-card-ready, .nx-box)::before',
    'html[data-front="next"][data-theme="light"] .nx-wash::after',
  ]) {
    const glow = declsFor(lookCss, selector);
    assert.equal(glow.opacity, '0', `${selector} opacity must be 0`);
    assert.equal(glow.background, 'none', `${selector} background must be none`);
    assert.equal(glow.animation, 'none', `${selector} animation must be none`);
  }

  // Models hero radial gradient glow is stripped in light mode (both glass and solid fallbacks).
  assert.equal(declsFor(lookCss, 'html[data-front="next"][data-theme="light"] [data-models-home] .mh-hero').background, 'var(--nx-card)');
  assert.equal(declsFor(lookCss, 'html[data-front="next"][data-theme="light"]:is([data-transparency="off"], [data-glass="solid"]) [data-models-home] .mh-hero').background, 'var(--surface)');

  // Workspace headings & muted text, menu h1 and made-empty text explicitly clear text-shadow in light mode.
  assert.equal(declsFor(workspaceCss, 'html[data-front="next"][data-theme="light"] .nxm-ground [data-column="page"] :is(h2, h3, .text-fg-muted:not([data-approval] *))')['text-shadow'], 'none');
  assert.equal(declsFor(menuCss, 'html[data-front="next"][data-theme="light"] .nxm-ground [data-column="page"] h1')['text-shadow'], 'none');
  assert.equal(declsFor(menuCss, 'html[data-front="next"][data-theme="light"] [data-next-page="made"] [data-next-made-nothing]')['text-shadow'], 'none');

  // Workspace composer beats tokens.css classic radial send-glow rule inside /next.
  const composerSend = declsFor(
    workspaceCss,
    'html[data-front="next"][data-front="next"][data-front="next"] .nxm-ground [data-column="page"] .composer:has([data-control="send"]:enabled):not(:has(.stop))',
    /not \(forced-colors: active\)/,
  );
  assert.equal(composerSend.background, 'var(--nx-pane)');
});

test('primary words reach >= 7:1 and disabled controls reach >= 6.5:1 across all 10 presets (dark, true black, Paper light) and Own', () => {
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
    const vars = evalVars(c);
    const bg = resolve(vars['--bg'], vars);
    const text = resolve(vars['--text'], vars);
    const cards = paintStops(vars['--nx-card'], vars, bg);
    const panes = paintStops(vars['--nx-pane'], vars, bg);
    const tops = paintStops(vars['--nx-top'], vars, bg);
    const mes = paintStops(vars['--nx-me'], vars, bg);
    const btnMainPane = panes.flatMap((g) => paintStops(vars['--nx-btn-main'], vars, g));
    const btnMainCard = cards.flatMap((g) => paintStops(vars['--nx-btn-main'], vars, g));
    const onBg = over(resolve(vars['--nx-on'], vars), bg);
    const onCards = cards.map((g) => over(resolve(vars['--nx-on'], vars), g));
    const onPanes = panes.map((g) => over(resolve(vars['--nx-on-pane'], vars), g));

    const check = (name, grounds, floor) => {
      for (const g of grounds) {
        checked += 1;
        const r = contrastOf(over(text, g), g);
        if (r < floor) issues.push(`${c.label}: ${name} ${r.toFixed(2)}:1 < ${floor}:1`);
      }
    };

    // Primary words >= 7:1 across page, cards, composer/panes, menu sheets and main buttons.
    check('text/bg', [bg], 7.0);
    check('text/nx-card', cards, 7.0);
    check('text/nx-pane', panes, 7.0);
    check('text/nx-top', tops, 7.0);
    check('text/nx-btn-main(pane)', btnMainPane, 7.0);
    check('text/nx-btn-main(card)', btnMainCard, 7.0);

    // User bubbles use the AA normal-text floor.
    check('text/nx-me', mes, 4.5);

    // Disabled controls (opacity: 1, color: var(--text) on --nx-on / --nx-on-pane / transparent) >= 6.5:1.
    check('disabled/nx-on(bg)', [onBg], 6.5);
    check('disabled/nx-on(card)', onCards, 6.5);
    check('disabled/nx-on-pane(pane)', onPanes, 6.5);
  }
  assert.deepEqual(issues, [], issues.join('\n'));
  assert.ok(checked >= 500, `expected >= 500 contrast checks, ran ${checked}`);
});

test('disabled buttons and tiles keep full opacity and --text ink, Models room uses /next glass, and forced-colors + reduced-motion stay intact', () => {
  // Workspace disabled buttons & composer send
  for (const sel of [
    'html[data-front="next"] .nxm-ground [data-column="page"] button.bg-brand:disabled:not([data-approval] *, [data-testid="specialist-run-interrupt"] *)',
    'html[data-front="next"] .nxm-ground [data-column="page"] :is(button:disabled, button[aria-disabled="true"]):not(.bg-brand, .send, [data-approval] *, [data-testid="specialist-run-interrupt"] *)',
    'html[data-front="next"] .nxm-ground [data-column="page"] .composer .send:disabled',
  ]) {
    const d = declsFor(workspaceCss, sel);
    assert.equal(d.opacity, '1', `${sel} must keep opacity: 1`);
    assert.equal(d.color, 'var(--text)', `${sel} must use var(--text) for >= 6.5:1 contrast`);
  }

  // Shared look disabled buttons & Models room glass
  const nxDisabled = declsFor(lookCss, 'html[data-front="next"] :is(.nx-btn, .nx-chip):is(:disabled, [aria-disabled="true"])');
  assert.equal(nxDisabled.opacity, '1');
  assert.equal(nxDisabled.color, 'var(--text)');
  const modelsDisabled = declsFor(lookCss, 'html[data-front="next"] :is([data-models-home], [data-ai-models]) button:is(:disabled, [aria-disabled="true"]):not([data-approval] *)');
  assert.equal(modelsDisabled.opacity, '1');
  assert.equal(modelsDisabled.color, 'var(--text)');

  const modelsCards = declsFor(
    lookCss,
    'html[data-front="next"]:not([data-transparency="off"], [data-glass="solid"]) [data-models-home] :is(.mh-hero, .mh-act, .mh-panel)',
    /not \(forced-colors: active\)/,
  );
  assert.equal(modelsCards.background, 'var(--nx-card)');
  assert.equal(modelsCards['box-shadow'], 'var(--nx-edge), var(--nx-drop)');
  assert.equal(modelsCards.border, '0');

  const modelsTabs = declsFor(
    lookCss,
    'html[data-front="next"]:not([data-transparency="off"], [data-glass="solid"]) [data-ai-models] [role="group"]',
    /not \(forced-colors: active\)/,
  );
  assert.equal(modelsTabs.background, 'var(--nx-card)');

  // Menu disabled tile keeps label opacity at 1 while dimming only thumbnail art.
  assert.equal(declsFor(menuCss, 'html[data-front="next"] .nxm-tile[aria-disabled="true"]').opacity, '1');
  assert.equal(declsFor(menuCss, 'html[data-front="next"] .nxm-tile[aria-disabled="true"] > .nxm-art').opacity, '0.65');
  const menuNewDisabled = declsFor(menuCss, 'html[data-front="next"] .nxm-ground :is([data-projects-new], [data-spaces-new], [data-assistants-new]):is(:disabled, [aria-disabled="true"])');
  assert.equal(menuNewDisabled.opacity, '1');
  assert.equal(menuNewDisabled.color, 'var(--text)');

  // Forced-colors and reduced-motion safeguards stay present in all three stylesheets.
  for (const [name, raw] of [['look.css', readRaw('next/look.css')], ['workspace.css', readRaw('next/rooms/workspace.css')], ['menu.css', readRaw('next/menu/menu.css')]]) {
    assert.match(raw, /@media\s*\(forced-colors:\s*active\)/, `${name} must retain forced-colors: active`);
  }
  for (const [name, raw] of [['look.css', readRaw('next/look.css')], ['workspace.css', readRaw('next/rooms/workspace.css')]]) {
    assert.match(raw, /@media\s*\(prefers-reduced-motion:\s*reduce\)/, `${name} must retain prefers-reduced-motion: reduce`);
    assert.match(raw, /\[data-motion="reduce"\]/, `${name} must retain data-motion="reduce"`);
  }
});
