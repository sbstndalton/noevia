'use strict';
// Engine > Live memory bar (R3 of the review of #197): the two segments must be told apart from each other, not only from the track. WCAG 1.4.11 asks
// 3:1 for the parts of a graphic, so every pair is measured: model files vs other in use, each against the track the bar sits on (the --field wash over the
// card) and against the card (where the legend swatch sits). Dark, light and true black, on every curated preset. The colours are the ones tokens.css
// computes (color-mix in oklab, evaluated by css-color-eval.cjs); the same pairs are measured again in a real browser during the release check.
// A Theme Studio palette (the person's own bg, surface, text and accent) is measured too, in the second half of this file: a deterministic battery that
// includes the pathological picks (grey on grey, text equal to the surface, an accent equal to the text, a mid-grey card, true black with a custom text),
// applied through the same function the shell uses (customRootState in theme.ts, which sets the bar tones from src/v2/lib/seg-tones.ts).
const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const { rootVars, resolve, over, contrastOf, luminance } = require('./css-color-eval.cjs');
const { startServer, withDom } = require('./v2-dom-harness.cjs');

const V2 = path.join(__dirname, '..', '..', 'src', 'v2');
const presetIds = () => {
  const themeTs = fs.readFileSync(path.join(V2, 'shell', 'theme.ts'), 'utf8');
  const list = themeTs.slice(themeTs.indexOf('export const PRESETS'), themeTs.indexOf('] as const;', themeTs.indexOf('export const PRESETS')));
  return [...list.matchAll(/id: '([a-z]+)'/g)].map((m) => m[1]);
};
const THEMES = [['dark', false], ['dark', true], ['light', false]];
const NAME = (mode, oled, preset) => `${oled ? 'true black' : mode}/${preset}`;

function measure(mode, oled, preset) {
  const vars = rootVars({ mode, oled, preset });
  const card = resolve('var(--surface)', vars);
  const track = over(resolve('var(--field)', vars), card);
  const files = resolve('var(--seg-model)', vars);
  const other = resolve('var(--seg-kv)', vars);
  return {
    filesVsOther: contrastOf(files, other),
    filesVsTrack: contrastOf(files, track), otherVsTrack: contrastOf(other, track),
    filesVsCard: contrastOf(files, card), otherVsCard: contrastOf(other, card),
    mutedVsCard: contrastOf(resolve('var(--text-muted)', vars), card), mutedVsTrack: contrastOf(resolve('var(--text-muted)', vars), track),
  };
}

test('every preset, dark / light / true black: the two bar segments are 3:1 apart, and 3:1 from the track and from the card', () => {
  const ids = presetIds();
  assert.ok(ids.length >= 10, `expected at least 10 presets, got ${ids.length}`);
  let checked = 0;
  for (const [mode, oled] of THEMES) {
    for (const preset of ids) {
      const m = measure(mode, oled, preset);
      const name = NAME(mode, oled, preset);
      assert.ok(m.filesVsOther >= 3, `${name}: model files vs other in use ${m.filesVsOther.toFixed(2)}:1`);
      assert.ok(m.filesVsTrack >= 3, `${name}: model files vs track ${m.filesVsTrack.toFixed(2)}:1`);
      assert.ok(m.otherVsTrack >= 3, `${name}: other in use vs track ${m.otherVsTrack.toFixed(2)}:1`);
      assert.ok(m.filesVsCard >= 3, `${name}: model files swatch vs card ${m.filesVsCard.toFixed(2)}:1`);
      assert.ok(m.otherVsCard >= 3, `${name}: other in use swatch vs card ${m.otherVsCard.toFixed(2)}:1`);
      checked += 1;
    }
  }
  assert.equal(checked, ids.length * 3, 'every palette in all three themes was measured');
});

test('the legend and row text (text-fg-muted) stays 4.5:1 on the card and on the field wash in every palette', () => {
  for (const [mode, oled] of THEMES) {
    for (const preset of presetIds()) {
      const m = measure(mode, oled, preset);
      assert.ok(m.mutedVsCard >= 4.5, `${NAME(mode, oled, preset)}: muted text on the card ${m.mutedVsCard.toFixed(2)}:1`);
      assert.ok(m.mutedVsTrack >= 4.5, `${NAME(mode, oled, preset)}: muted text on the field wash ${m.mutedVsTrack.toFixed(2)}:1`);
    }
  }
});

test('the evaluator agrees with the old tokens: the two old segments really were about 1.1:1 apart (the finding the new tones fix)', () => {
  const vars = rootVars({ mode: 'dark', preset: 'burgundy' });
  vars['--old-a'] = 'color-mix(in oklab, var(--accent) 100%, var(--surface))';
  vars['--old-b'] = 'color-mix(in oklab, var(--accent) 92%, var(--surface))';
  const apart = contrastOf(resolve('var(--old-a)', vars), resolve('var(--old-b)', vars));
  assert.ok(apart < 1.3, `old tones ${apart.toFixed(2)}:1`);
  assert.ok(measure('dark', false, 'burgundy').filesVsOther >= 3, 'and the new ones are at least 3:1 apart');
});

test('tokens.css keeps exactly the two segment tones (tone only: no outline, no blur) and the bar track, and Tailwind exposes all three', () => {
  const css = fs.readFileSync(path.join(V2, 'tokens.css'), 'utf8');
  assert.equal([...css.matchAll(/^\s*--seg-[a-z]+:/gm)].length, 5, 'two tones in the dark block, two in the light block, and the track (the --field wash) once');
  assert.match(css, /--color-seg-track: var\(--seg-track\);/);
  assert.match(css, /--color-seg-model: var\(--seg-model\);/);
  assert.match(css, /--color-seg-kv: var\(--seg-kv\);/);
  assert.doesNotMatch(css, /--seg-(compute|spill)/, 'no unused segment tokens');
});

// ---------- Theme Studio palettes ----------
// The tones of a custom palette are applied inline by theme.ts (src/v2/lib/seg-tones.ts), so the palette goes through customRootState exactly as the
// shell applies it, and the colours are then read from the stylesheet's cascade (css-color-eval.cjs) with those inline properties on top.

const PICKS = [
  ['default dark', '#151515', '#1b1b1a', '#f0efec', '#d97a8b'],
  ['default light', '#faf9f5', '#f3f2ec', '#1f1e1b', '#8a2a3b'],
  ['very low contrast, dark', '#202020', '#222222', '#2a2a2a', '#303030'],
  ['very low contrast, light', '#f0f0f0', '#ededed', '#e6e6e6', '#e0e0e0'],
  ['text equals surface, dark', '#1b1b1a', '#1b1b1a', '#1b1b1a', '#d97a8b'],
  ['text equals surface, light', '#f3f2ec', '#f3f2ec', '#f3f2ec', '#8a2a3b'],
  ['text one step off the surface, dark', '#151515', '#1b1b1a', '#222221', '#d97a8b'],
  ['text one step off the surface, light', '#faf9f5', '#f3f2ec', '#ebeae4', '#8a2a3b'],
  ['saturated accent equals text, dark', '#101010', '#181818', '#ff0066', '#ff0066'],
  ['saturated accent equals text, light', '#ffffff', '#f3f3f3', '#ff0066', '#ff0066'],
  ['accent equals surface, dark', '#101010', '#181818', '#e8e8e8', '#181818'],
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
  ['true black, text white and accent white', '#000000', '#111111', '#ffffff', '#ffffff'],
];
// A ramp of greys for the card, across both pages and five kinds of text: none of the luminance bands where two tones fit badly is skipped.
const grey = (n) => '#' + n.toString(16).padStart(2, '0').repeat(3);
const RAMP = [];
for (let n = 0; n <= 255; n += 5) {
  for (const [page, pageName] of [[16, 'dark'], [245, 'light']]) {
    for (const [textName, text] of [['text = card', grey(n)], ['text near card', grey(Math.min(255, Math.max(0, n + (n < 128 ? 10 : -10))))], ['black text', '#000000'], ['white text', '#ffffff'], ['mid text', '#808080']]) {
      RAMP.push([`${pageName} page, grey card ${grey(n)}, ${textName}`, grey(page), grey(n), text, textName === 'white text' || textName === 'text = card' ? '#ff0066' : text]);
    }
  }
}
const palettes = () => {
  const out = [];
  for (const [name, bg, surface, text, accent] of [...PICKS, ...RAMP]) {
    out.push({ name, custom: { bg, surface, text, accent }, trueBlack: false });
    // True black is a dark-page setting: on a light page the toggle changes nothing, so it is not counted twice.
    const light = luminance({ rgb: [0, 2, 4].map((i) => parseInt(bg.slice(1 + i, 3 + i), 16)) }) > 0.4;
    if (!light) out.push({ name: `${name}, true black`, custom: { bg, surface, text, accent }, trueBlack: true });
  }
  return out;
};

// The reach of a card: two solid tones can be 3:1 from it and from each other only when its relative luminance is at most 0.067, between 0.1 and 0.3, or
// at least 0.4 (the bands are narrower at the 3.05:1 the code aims for, hence the wider margin below). In between, no colour pair exists, so only the bar (not the legend swatch) is promised. The margin keeps the edges of those bands out.
const cardReachable = (lum) => lum <= 0.055 || (lum >= 0.11 && lum <= 0.28) || lum >= 0.43;

function applyPalette(theme, { custom, trueBlack }) {
  const state = theme.customRootState(custom, trueBlack);
  const vars = rootVars({ mode: state.mode, custom: true, oled: state.oled, accentFgDark: state.accentFg === 'dark', inline: state.vars });
  const card = resolve('var(--surface)', vars);
  const track = over(resolve('var(--seg-track)', vars), card);
  const model = resolve('var(--seg-model)', vars);
  const kv = resolve('var(--seg-kv)', vars);
  return { state, vars, card, track, model, kv, cardLum: luminance(card) };
}

test('the battery covers what it says: pathological picks, a ramp over both pages, and true black', () => {
  const all = palettes();
  assert.ok(all.length >= 700, `${all.length} palettes`);
  assert.ok(all.some((p) => p.custom.text === p.custom.surface), 'text equal to the surface is in it');
  assert.ok(all.some((p) => p.custom.accent === p.custom.text && p.custom.accent !== p.custom.surface), 'an accent equal to the text is in it');
  assert.ok(all.some((p) => p.trueBlack), 'true black is in it');
  console.log(`# palettes in the battery: ${all.length}`);
});

test('every custom palette, light / dark / true black: the two bar segments are 3:1 apart and 3:1 from the bar track (and from the card wherever a colour can be)', async () => {
  const theme = await server.ssrLoadModule('/src/v2/shell/theme.ts');
  const failures = [];
  let cardChecked = 0;
  const all = palettes();
  for (const p of all) {
    const m = applyPalette(theme, p);
    const ratios = { 'files vs other': contrastOf(m.model, m.kv), 'files vs track': contrastOf(m.model, m.track), 'other vs track': contrastOf(m.kv, m.track) };
    if (cardReachable(m.cardLum)) {
      cardChecked += 1;
      Object.assign(ratios, { 'files swatch vs card': contrastOf(m.model, m.card), 'other swatch vs card': contrastOf(m.kv, m.card) });
    }
    const bad = Object.entries(ratios).filter(([, r]) => r < 3);
    if (bad.length) failures.push(`${p.name} [${m.state.mode}${m.state.oled ? ', true black' : ''}]: ${bad.map(([k, r]) => `${k} ${r.toFixed(2)}:1`).join(', ')}`);
  }
  console.log(`# palettes measured: ${all.length}; with the legend swatch measured against the card too: ${cardChecked}; failing: ${failures.length}`);
  for (const f of failures.slice(0, 12)) console.log(`#   ${f}`);
  assert.equal(failures.length, 0, `${failures.length} of ${all.length} palettes fail:\n${failures.slice(0, 20).join('\n')}`);
});

test('the pathological picks by name, each with its measured ratios (the failing-before list)', async () => {
  const theme = await server.ssrLoadModule('/src/v2/shell/theme.ts');
  const lines = [];
  for (const [name, bg, surface, text, accent] of PICKS) {
    for (const trueBlack of [false, true]) {
      const m = applyPalette(theme, { custom: { bg, surface, text, accent }, trueBlack });
      if (trueBlack && !m.state.oled) continue;
      const [a, b, c] = [contrastOf(m.model, m.kv), contrastOf(m.model, m.track), contrastOf(m.kv, m.track)];
      lines.push(`${name}${m.state.oled ? ' (true black)' : ''}: files/other ${a.toFixed(2)}, files/track ${b.toFixed(2)}, other/track ${c.toFixed(2)}`);
      assert.ok(Math.min(a, b, c) >= 3, `${name}${m.state.oled ? ' (true black)' : ''}: ${Math.min(a, b, c).toFixed(2)}:1`);
    }
  }
  console.log(`# named palettes measured: ${lines.length}`);
});

test('the preset results are unchanged: a preset sets none of the inline bar properties, so tokens.css decides', () => {
  const src = fs.readFileSync(path.join(V2, 'shell', 'theme.ts'), 'utf8');
  assert.match(src, /for \(const k of SEG_KEYS\) root\.style\.removeProperty\(k\);/, 'leaving Theme Studio clears the inline bar properties');
  const css = fs.readFileSync(path.join(V2, 'tokens.css'), 'utf8');
  assert.match(css, /--seg-track: var\(--field\);/, 'a preset bar track is the --field wash, as before');
});

test('seg-tones.ts: a palette that already works keeps the tones tokens.css would derive, a bad one is moved, a colour that is not #rrggbb is ignored', async () => {
  const { segTones } = await server.ssrLoadModule('/src/v2/lib/seg-tones.ts');
  const hexRgb = (h) => [1, 3, 5].map((i) => parseInt(h.slice(i, i + 2), 16));
  // The default dark palette: the tones are what the stylesheet derives for it, and the natural track stays.
  const dark = segTones({ surface: '#1b1b1a', text: '#f0efec', accent: '#d97a8b', dark: true });
  const vars = rootVars({ mode: 'dark', custom: true });
  vars['--text'] = '#f0efec'; vars['--accent'] = '#d97a8b'; vars['--surface'] = '#1b1b1a';
  for (const [got, token] of [[dark.model, '--seg-model'], [dark.kv, '--seg-kv']]) {
    const want = resolve(`var(${token})`, vars).rgb;
    hexRgb(got).forEach((v, i) => assert.ok(Math.abs(v - want[i]) <= 1, `${token}: ${got} vs ${want.map(Math.round)}`));
  }
  assert.equal(dark.track, null);
  // Text equal to the card: the text tone cannot be used, the pair is still 3:1 apart.
  const same = segTones({ surface: '#1b1b1a', text: '#1b1b1a', accent: '#d97a8b', dark: true });
  assert.ok(contrastOf({ rgb: hexRgb(same.model) }, { rgb: hexRgb(same.kv) }) >= 3);
  // A mid-grey card (relative luminance about 0.34): no pair of tones fits on the natural track, so the track moves.
  const mid = segTones({ surface: '#a0a0a0', text: '#000000', accent: '#ff0066', dark: false });
  assert.ok(mid.track && /^#[0-9a-f]{6}$/.test(mid.track), `track ${mid.track}`);
  assert.equal(segTones({ surface: 'red', text: '#000000', accent: '#ff0066', dark: false }), null);
  assert.equal(segTones({ surface: '#101010', text: '#fff', accent: '#ff0066', dark: true }), null);
  // The same palette twice gives the same answer.
  assert.deepEqual(segTones({ surface: '#555555', text: '#666666', accent: '#777777', dark: true }), segTones({ surface: '#555555', text: '#666666', accent: '#777777', dark: true }));
});

test('seg-tones.ts: the card and the track it derives are the ones the stylesheet paints', async () => {
  const { segCard, segTrack } = await server.ssrLoadModule('/src/v2/lib/seg-tones.ts');
  const theme = await server.ssrLoadModule('/src/v2/shell/theme.ts');
  const hex = ({ rgb }) => '#' + rgb.map((v) => Math.round(v).toString(16).padStart(2, '0')).join('');
  let n = 0;
  for (const p of palettes().filter((_, i) => i % 7 === 0)) {
    const state = theme.customRootState(p.custom, p.trueBlack);
    const m = applyPalette(theme, p);
    const dark = state.mode === 'dark';
    const card = segCard({ surface: p.custom.surface, text: p.custom.text, dark, trueBlack: state.oled });
    const ours = parseInt(card.slice(1), 16);
    const theirs = parseInt(hex(m.card).slice(1), 16);
    // One 8-bit step in a channel is the most the two roundings (oklab in the browser, here) may differ by.
    for (const sh of [16, 8, 0]) assert.ok(Math.abs(((ours >> sh) & 255) - ((theirs >> sh) & 255)) <= 1, `${p.name}: card ${card} vs ${hex(m.card)}`);
    const natural = segTrack(card, p.custom.text, dark);
    const field = over(resolve('var(--field)', m.vars), m.card);
    for (const sh of [16, 8, 0]) assert.ok(Math.abs(((parseInt(natural.slice(1), 16) >> sh) & 255) - ((parseInt(hex(field).slice(1), 16) >> sh) & 255)) <= 1, `${p.name}: track ${natural} vs ${hex(field)}`);
    n += 1;
  }
  assert.ok(n > 100, `${n} palettes compared`);
});

// R3 of the review of #202: the memory bar of a stale device reading is drawn muted. A faded tone fell to about 2.1:1 against the track (dark/burgundy), under the
// 3:1 of WCAG 1.4.11, so it is muted by SHAPE (a thin line instead of the full-height bar) and keeps the full tone: the fill must carry no opacity class, and the
// stale words (text-fg on the card) stay 4.5:1 in every palette, dark / light / true black.
test('a muted (stale) device bar is thinner, not faded: it keeps the full tone (3:1 above) and the stale note keeps 4.5:1', () => {
  const src = fs.readFileSync(path.join(V2, 'surfaces', 'EngineDevices.tsx'), 'utf8');
  assert.match(src, /FILL_STALE = 'h-1'/, 'the stale fill is a thin line');
  assert.doesNotMatch(src.slice(src.indexOf('FILL_FULL')), /opacity-/, 'no faded tone on the bar');
  for (const [mode, oled] of THEMES) {
    for (const preset of presetIds()) {
      const vars = rootVars({ mode, oled, preset });
      const card = resolve('var(--surface)', vars);
      const text = contrastOf(resolve('var(--text)', vars), card);
      assert.ok(text >= 4.5, `${NAME(mode, oled, preset)}: stale note text on the card ${text.toFixed(2)}:1`);
    }
  }
});

// ---------- the legend does not rely on colour alone ----------

let server;
test.before(async () => { server = await startServer(); });
test.after(async () => { await server.close(); });

test('the legend swatches differ in shape as well as tone, and each bar segment uses its own token', async () => {
  const handler = (rel) => {
    const p = rel.split('?')[0];
    if (p === '/api/stats') return { up: true, tokensPerSecond: 10, timeToFirstToken: 0.3, requestCount: 1, vramGb: 21.6 };
    if (p === '/api/models/installed') return [{ name: 'synth-chat-big', sizeGB: 17.1, loaded: true, labels: [], maxContext: 8192, suggested: false }];
    if (p === '/api/models/machines') return { machines: [{ id: 'local', builtIn: true, name: null, address: null, services: [] }], services: [], health: { services: {}, machines: { local: 'up' } } };
    if (p === '/api/models/inference-budget') return { budgetGib: 24, source: 'deployment', defaultGib: 24, minGib: 4, maxGib: 96 };
    if (p === '/api/auto-roles') return { configured: true, roles: {} };
    if (p === '/api/models/assignments') return { admin: true, services: [] };
    return undefined;
  };
  await withDom(server, { role: 'admin', hash: '#/engine/live', handler }, async (d) => {
    const { clearRequestCache } = await d.ssr('/src/shared/request-cache.ts');
    clearRequestCache();
    const { EngineLive } = await d.ssr('/src/v2/surfaces/EngineLive.tsx');
    await d.mount(d.React.createElement(EngineLive, { isAdmin: true, models: JSON.parse(JSON.stringify([{ name: 'synth-chat-big', sizeGB: 17.1, loaded: true, labels: [], maxContext: 8192, suggested: false }])), intervals: { stats: 600_000, machines: 600_000, slow: 600_000 } }));
    await d.settle(150);
    const files = d.q('[data-swatch="files"]');
    const other = d.q('[data-swatch="other"]');
    assert.ok(files && other, 'both swatches are in the legend');
    assert.ok(files.className.includes('rounded-none') && other.className.includes('rounded-full'), 'one swatch is square and the other round');
    assert.ok(files.className.includes('bg-seg-model') && other.className.includes('bg-seg-kv'), 'each swatch carries its own segment tone');
    assert.equal(files.getAttribute('aria-hidden'), 'true');
    assert.ok(d.q('[data-seg="files"]').className.includes('bg-seg-model'));
    assert.ok(d.q('[data-seg="other"]').className.includes('bg-seg-kv'));
  });
});
