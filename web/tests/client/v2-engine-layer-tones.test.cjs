'use strict';
// Engine > Live layer strip (W7): the tones of the six devices. WCAG 1.4.11 (3:1 for the parts of a graphic) is measured for every tone against the track the strip
// sits on and against the card (the legend swatch), in dark, light and true black, on every curated preset and on a battery of Theme Studio palettes (the same
// approach as v2-engine-seg-contrast.test.cjs). Devices 1 and 2 are the proven pair (3:1 from each other too). No third tone can be 3:1 from two others on both sides
// of a card, so devices 3 to 6 are told apart by hue and by the mark cut into their cells; this file measures how far apart the hues are and that every device has its
// own tone class and mark. Colours are the ones tokens.css computes (css-color-eval.cjs); the same pairs are measured again in a real browser during the release check.
const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const { rootVars, resolve, over, contrastOf, luminance } = require('./css-color-eval.cjs');
const { startServer } = require('./v2-dom-harness.cjs');

const V2 = path.join(__dirname, '..', '..', 'src', 'v2');
const presetIds = () => {
  const themeTs = fs.readFileSync(path.join(V2, 'shell', 'theme.ts'), 'utf8');
  const list = themeTs.slice(themeTs.indexOf('export const PRESETS'), themeTs.indexOf('] as const;', themeTs.indexOf('export const PRESETS')));
  return [...list.matchAll(/id: '([a-z]+)'/g)].map((m) => m[1]);
};
const THEMES = [['dark', false], ['dark', true], ['light', false]];
const NAME = (mode, oled, preset) => `${oled ? 'true black' : mode}/${preset}`;
const TOKENS = ['--seg-model', '--seg-kv', '--seg-dev-3', '--seg-dev-4', '--seg-dev-5', '--seg-dev-6'];

// oklab, for how far apart two tones are as a person sees them (the hue and lightness together).
const lin = (c) => { const v = c / 255; return v <= 0.04045 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4; };
function oklab({ rgb }) {
  const [R, G, B] = rgb.map(lin);
  const l = Math.cbrt(0.4122214708 * R + 0.5363325363 * G + 0.0514459929 * B);
  const m = Math.cbrt(0.2119034982 * R + 0.6806995451 * G + 0.1073969566 * B);
  const s = Math.cbrt(0.0883024619 * R + 0.2817188376 * G + 0.6299787005 * B);
  return [0.2104542553 * l + 0.793617785 * m - 0.0040720468 * s, 1.9779984951 * l - 2.428592205 * m + 0.4505937099 * s, 0.0259040371 * l + 0.7827717662 * m - 0.808675766 * s];
}
const apart = (a, b) => { const [x, y] = [oklab(a), oklab(b)]; return Math.hypot(x[0] - y[0], x[1] - y[1], x[2] - y[2]); };
const hex = (h) => ({ rgb: [1, 3, 5].map((i) => parseInt(h.slice(i, i + 2), 16)), alpha: 1 });

function measure(mode, oled, preset) {
  const vars = rootVars({ mode, oled, preset });
  const card = resolve('var(--surface)', vars);
  const track = over(resolve('var(--field)', vars), card);
  const tones = TOKENS.map((t) => resolve(`var(${t})`, vars));
  return { card, track, tones };
}

test('every preset, dark / light / true black: each of the six device tones is 3:1 from the track and from the card, and devices 1 and 2 are 3:1 from each other', () => {
  const ids = presetIds();
  assert.ok(ids.length >= 10);
  let checked = 0;
  const worst = { track: Infinity, card: Infinity };
  for (const [mode, oled] of THEMES) {
    for (const preset of ids) {
      const m = measure(mode, oled, preset);
      const name = NAME(mode, oled, preset);
      m.tones.forEach((tone, i) => {
        const [vt, vc] = [contrastOf(tone, m.track), contrastOf(tone, m.card)];
        worst.track = Math.min(worst.track, vt); worst.card = Math.min(worst.card, vc);
        assert.ok(vt >= 3, `${name}: device ${i + 1} vs track ${vt.toFixed(2)}:1`);
        assert.ok(vc >= 3, `${name}: device ${i + 1} swatch vs card ${vc.toFixed(2)}:1`);
      });
      assert.ok(contrastOf(m.tones[0], m.tones[1]) >= 3, `${name}: devices 1 and 2 ${contrastOf(m.tones[0], m.tones[1]).toFixed(2)}:1`);
      checked += 1;
    }
  }
  assert.equal(checked, ids.length * 3);
  console.log(`# preset palettes measured: ${checked}; weakest tone vs track ${worst.track.toFixed(2)}:1, vs card ${worst.card.toFixed(2)}:1`);
});

test('every preset: the six tones are six different colours, each a visible step (hue and lightness) from every other', () => {
  const found = [];
  for (const [mode, oled] of THEMES) {
    for (const preset of presetIds()) {
      const m = measure(mode, oled, preset);
      for (let i = 0; i < 6; i += 1) for (let j = i + 1; j < 6; j += 1) found.push({ name: `${NAME(mode, oled, preset)}: ${i + 1} vs ${j + 1}`, d: apart(m.tones[i], m.tones[j]) });
    }
  }
  const least = found.reduce((a, b) => (b.d < a.d ? b : a));
  console.log(`# least distance between two device tones in a preset (oklab): ${least.d.toFixed(3)} at ${least.name}`);
  assert.ok(least.d >= 0.025, `${least.name} only ${least.d.toFixed(3)} apart`);
});

test('the six device tones are what the strip uses: a tone class and a mark of its own for each, none shared', () => {
  const src = fs.readFileSync(path.join(V2, 'surfaces', 'LayerStrip.tsx'), 'utf8');
  const tone = /const TONE = \[([^\]]*)\]/.exec(src)[1].match(/bg-seg-[a-z0-9-]+/g);
  assert.deepEqual(tone, ['bg-seg-model', 'bg-seg-kv', 'bg-seg-dev-3', 'bg-seg-dev-4', 'bg-seg-dev-5', 'bg-seg-dev-6']);
  const marks = /const MARK: readonly \(string \| null\)\[\] = \[([\s\S]*?)\n\];/.exec(src)[1].split('\n').map((l) => l.trim().replace(/,$/, '')).filter(Boolean);
  assert.equal(marks.length, 6);
  assert.equal(new Set(marks).size, 6, 'six different marks (the first is none)');
  assert.equal(marks[0], 'null');
  const css = fs.readFileSync(path.join(V2, 'tokens.css'), 'utf8');
  for (const n of [3, 4, 5, 6]) {
    assert.equal([...css.matchAll(new RegExp(`--seg-dev-${n}: #[0-9a-f]{6};`, 'g'))].length, 2, `--seg-dev-${n} is defined once for dark and once for light`);
    assert.match(css, new RegExp(`--color-seg-dev-${n}: var\\(--seg-dev-${n}\\);`), `Tailwind exposes bg-seg-dev-${n}`);
  }
  // Tone only: nothing in the strip draws an outline, a shadow or a blur (the lint also checks the glass and colour rules).
  const code = src.replace(/\/\*[\s\S]*?\*\//g, '').replace(/^\s*\/\/.*$/gm, '').replace(/focus-visible:ring-2 focus-visible:ring-ring/g, '');
  assert.doesNotMatch(code, /\bborder\b|shadow|backdrop|\bblur\b|outline-\d/);
});

// ---------- Theme Studio palettes ----------

const PICKS = [
  ['default dark', '#151515', '#1b1b1a', '#f0efec', '#d97a8b'],
  ['default light', '#faf9f5', '#f3f2ec', '#1f1e1b', '#8a2a3b'],
  ['very low contrast, dark', '#202020', '#222222', '#2a2a2a', '#303030'],
  ['very low contrast, light', '#f0f0f0', '#ededed', '#e6e6e6', '#e0e0e0'],
  ['text equals surface, dark', '#1b1b1a', '#1b1b1a', '#1b1b1a', '#d97a8b'],
  ['text equals surface, light', '#f3f2ec', '#f3f2ec', '#f3f2ec', '#8a2a3b'],
  ['saturated accent equals text, dark', '#101010', '#181818', '#ff0066', '#ff0066'],
  ['saturated accent equals text, light', '#ffffff', '#f3f3f3', '#ff0066', '#ff0066'],
  ['accent is a fixed hue (green), dark', '#101010', '#181818', '#e8e8e8', '#33cc66'],
  ['accent is a fixed hue (amber), light', '#ffffff', '#f3f3f3', '#202020', '#cc8800'],
  ['all grey, dark (#808080)', '#808080', '#808080', '#808080', '#808080'],
  ['all grey, light (#c8c8c8)', '#c8c8c8', '#c8c8c8', '#c8c8c8', '#c8c8c8'],
  ['pure black everywhere', '#000000', '#000000', '#000000', '#000000'],
  ['pure white everywhere', '#ffffff', '#ffffff', '#ffffff', '#ffffff'],
  ['white text on black', '#000000', '#000000', '#ffffff', '#ffffff'],
  ['black text on white', '#ffffff', '#ffffff', '#000000', '#000000'],
  ['mid-grey surface on a dark page', '#101010', '#555555', '#666666', '#777777'],
  ['mid-grey surface on a light page', '#f5f5f5', '#999999', '#aaaaaa', '#bbbbbb'],
  ['light surface on a dark page', '#101010', '#f0f0f0', '#fafafa', '#ff3366'],
  ['dark surface on a light page', '#fafafa', '#202020', '#1a1a1a', '#3366ff'],
  ['neon on near black', '#0a0a0a', '#101010', '#39ff14', '#39ff14'],
  ['violet and yellow', '#1e0050', '#2a0080', '#ffee00', '#00ffff'],
  ['solarized dark', '#002b36', '#073642', '#839496', '#b58900'],
  ['solarized light', '#fdf6e3', '#eee8d5', '#657b83', '#cb4b16'],
  ['sepia', '#f4ecd8', '#eadfc2', '#5b4636', '#8b5a2b'],
  ['page just under the light threshold', '#a9a9a9', '#a0a0a0', '#303030', '#802020'],
  ['page just over the light threshold', '#aaaaaa', '#a0a0a0', '#303030', '#802020'],
  ['true black, dim custom text', '#000000', '#111111', '#888888', '#00ff88'],
  ['true black, text barely above black', '#000000', '#111111', '#1a1a1a', '#00ff88'],
  ['true black, text black', '#000000', '#111111', '#000000', '#00ff88'],
];
const grey = (n) => '#' + n.toString(16).padStart(2, '0').repeat(3);
const RAMP = [];
for (let n = 0; n <= 255; n += 5) {
  for (const [page, pageName] of [[16, 'dark'], [245, 'light']]) {
    for (const [textName, text] of [['text = card', grey(n)], ['black text', '#000000'], ['white text', '#ffffff'], ['mid text', '#808080']]) {
      RAMP.push([`${pageName} page, grey card ${grey(n)}, ${textName}`, grey(page), grey(n), text, textName === 'white text' || textName === 'text = card' ? '#ff0066' : text]);
    }
  }
}
const palettes = () => {
  const out = [];
  for (const [name, bg, surface, text, accent] of [...PICKS, ...RAMP]) {
    out.push({ name, custom: { bg, surface, text, accent }, trueBlack: false });
    const light = luminance({ rgb: [0, 2, 4].map((i) => parseInt(bg.slice(1 + i, 3 + i), 16)) }) > 0.4;
    if (!light) out.push({ name: `${name}, true black`, custom: { bg, surface, text, accent }, trueBlack: true });
  }
  return out;
};

// Where two solid tones can be 3:1 from a card and from each other (v2-engine-seg-contrast.test.cjs: the bands in between have no such pair).
const cardReachable = (lum) => lum <= 0.055 || (lum >= 0.11 && lum <= 0.28) || lum >= 0.43;

function applyPalette(theme, { custom, trueBlack }) {
  const state = theme.customRootState(custom, trueBlack);
  const vars = rootVars({ mode: state.mode, custom: true, oled: state.oled, accentFgDark: state.accentFg === 'dark', inline: state.vars });
  const card = resolve('var(--surface)', vars);
  const track = over(resolve('var(--seg-track)', vars), card);
  return { state, vars, card, track, tones: TOKENS.map((t) => resolve(`var(${t})`, vars)) };
}

let server;
test.before(async () => { server = await startServer(); });
test.after(async () => { await server.close(); });

test('every custom palette, light / dark / true black: each device tone is 3:1 from the bar track and from the card (a single tone always has room), and devices 1 and 2 are 3:1 apart', async () => {
  const theme = await server.ssrLoadModule('/src/v2/shell/theme.ts');
  const all = palettes();
  assert.ok(all.length >= 600, `${all.length} palettes`);
  assert.ok(all.some((p) => p.trueBlack) && all.some((p) => p.custom.text === p.custom.surface));
  const failures = [];
  let closest = Infinity;
  for (const p of all) {
    const m = applyPalette(theme, p);
    const bad = [];
    m.tones.forEach((tone, i) => {
      const [vt, vc] = [contrastOf(tone, m.track), contrastOf(tone, m.card)];
      if (vt < 3) bad.push(`device ${i + 1} vs track ${vt.toFixed(2)}:1`);
      // Devices 1 and 2 are the memory bar's pair, promised against the card only where a pair of colours can be (cardReachable); devices 3 to 6 always.
      if (vc < 3 && (i >= 2 || cardReachable(luminance(m.card)))) bad.push(`device ${i + 1} vs card ${vc.toFixed(2)}:1`);
    });
    const pair = contrastOf(m.tones[0], m.tones[1]);
    // Devices 1 and 2 keep the guarantee the memory bar already has (the legend swatch against the card only where a colour can be: see v2-engine-seg-contrast.test.cjs).
    if (pair < 3) bad.push(`devices 1 and 2 ${pair.toFixed(2)}:1`);
    for (let i = 2; i < 6; i += 1) for (let j = i + 1; j < 6; j += 1) closest = Math.min(closest, apart(m.tones[i], m.tones[j]));
    if (bad.length) failures.push(`${p.name} [${m.state.mode}${m.state.oled ? ', true black' : ''}]: ${bad.join(', ')}`);
  }
  console.log(`# palettes measured: ${all.length}; failing: ${failures.length}; closest two of devices 3 to 6 (oklab): ${closest.toFixed(3)}`);
  for (const f of failures.slice(0, 12)) console.log(`#   ${f}`);
  assert.equal(failures.length, 0, `${failures.length} of ${all.length} palettes fail:\n${failures.slice(0, 20).join('\n')}`);
});

test('segDeviceTones: four tones (blue, green, amber, violet), deterministic, a different hue each, the accent plays no part, null for a colour that is not #rrggbb', async () => {
  const { segDeviceTones } = await server.ssrLoadModule('/src/v2/lib/seg-tones.ts');
  const dark = segDeviceTones({ surface: '#1b1b1a', text: '#f0efec', accent: '#d97a8b', dark: true });
  const light = segDeviceTones({ surface: '#f3f2ec', text: '#1f1e1b', accent: '#8a2a3b', dark: false });
  for (const set of [dark, light]) {
    assert.equal(set.length, 4);
    assert.ok(set.every((h) => /^#[0-9a-f]{6}$/.test(h)));
    for (let i = 0; i < 4; i += 1) for (let j = i + 1; j < 4; j += 1) assert.ok(apart(hex(set[i]), hex(set[j])) >= 0.1, `${set[i]} vs ${set[j]}`);
  }
  assert.deepEqual(segDeviceTones({ surface: '#1b1b1a', text: '#f0efec', accent: '#d97a8b', dark: true }), dark);
  assert.deepEqual(segDeviceTones({ surface: '#1b1b1a', text: '#f0efec', accent: '#33cc66', dark: true }), dark, 'an accent that is itself green gives no two devices one hue');
  assert.deepEqual(segDeviceTones({ surface: '#1b1b1a', text: '#f0efec', accent: '#808080', dark: true }), dark, 'and a grey one changes nothing');
  assert.equal(segDeviceTones({ surface: 'red', text: '#000000', accent: '#ff0066', dark: false }), null);
  assert.equal(segDeviceTones({ surface: '#101010', text: '#fff', accent: '#ff0066', dark: true }), null);
  // The tones tokens.css holds are the ones this works out for the default dark and light palettes (so a preset and Theme Studio agree).
  const css = fs.readFileSync(path.join(V2, 'tokens.css'), 'utf8');
  const held = [3, 4, 5, 6].map((n) => [...css.matchAll(new RegExp(`--seg-dev-${n}: (#[0-9a-f]{6});`, 'g'))].map((m) => m[1]));
  assert.deepEqual(held.map((pair) => pair[0]), dark, 'the dark block');
  assert.deepEqual(held.map((pair) => pair[1]), light, 'the light block');
});

test('theme.ts sets the four device tones for a Theme Studio palette and clears them again for a preset', async () => {
  const theme = await server.ssrLoadModule('/src/v2/shell/theme.ts');
  const state = theme.customRootState({ bg: '#101010', surface: '#181818', text: '#e8e8e8', accent: '#d97a8b' }, false);
  for (const k of ['--seg-dev-3', '--seg-dev-4', '--seg-dev-5', '--seg-dev-6']) assert.match(state.vars[k], /^#[0-9a-f]{6}$/, k);
  const src = fs.readFileSync(path.join(V2, 'shell', 'theme.ts'), 'utf8');
  assert.match(src, /const SEG_KEYS = \[[^\]]*'--seg-dev-3', '--seg-dev-4', '--seg-dev-5', '--seg-dev-6'\] as const;/, 'leaving Theme Studio clears them');
});
