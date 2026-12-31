'use strict';
// Focused static & contrast checks for Round 1 L35 (Diary page look, pure CSS).
// Reads only files inside web/src/v2/ — never touches any real Diary path or data.
const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');

const V2 = path.join(__dirname, '..', '..', 'src', 'v2');
const FILES = {
  next: path.join(V2, 'next', 'diary', 'diary-next.css'),
  calendar: path.join(V2, 'surfaces', 'diary-calendar.css'),
  talk: path.join(V2, 'surfaces', 'diary-talk.css'),
};
const TOKENS = path.join(V2, 'tokens.css');

const read = (p) => fs.readFileSync(p, 'utf8');
const stripComments = (s) => s.replace(/\/\*[\s\S]*?\*\//g, '');

const parseHex = (hex) => {
  const h = hex.replace('#', '');
  const full = h.length === 3 ? h.split('').map((c) => c + c).join('') : h;
  return [0, 2, 4].map((i) => parseInt(full.slice(i, i + 2), 16) / 255);
};
const blend = (top, bottom, alpha) => top.map((c, i) => c * alpha + bottom[i] * (1 - alpha));
const srgbToLin = (c) => (c <= 0.04045 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4);
const lum = (rgb) => 0.2126 * srgbToLin(rgb[0]) + 0.7152 * srgbToLin(rgb[1]) + 0.0722 * srgbToLin(rgb[2]);
const contrast = (a, b) => {
  const [l1, l2] = [lum(a), lum(b)].sort((x, y) => y - x);
  return (l1 + 0.05) / (l2 + 0.05);
};

test('all three owned Diary CSS files exist and pass Diary Seal invariants', () => {
  for (const [name, file] of Object.entries(FILES)) {
    const raw = read(file);
    const css = stripComments(raw);
    assert.ok(css.length > 0, `${name} CSS should not be empty`);

    // Zero task-light or wash classes / tokens
    for (const forbidden of ['.nx-wash', '.nx-card-needs', '.nx-card-ready', '.nx-mark', '--nx-state-wash', '--nx-mark-glow-']) {
      assert.equal(css.includes(forbidden), false, `${name} must not reference task-light/wash symbol ${forbidden}`);
    }

    // Zero T3 imports or references
    assert.equal(/@import\b/.test(css), false, `${name} must not import external stylesheets`);
    assert.equal(/\bt3[-_]/i.test(css), false, `${name} must not reference T3`);

    // Zero hardcoded colour literals (tokens-only)
    assert.equal(/(:\s*|\[)#[0-9a-fA-F]{3,8}\b/.test(css), false, `${name} must not hardcode hex colours`);
    assert.equal(/\b(?:rgba?|hsla?|oklch)\(/.test(css), false, `${name} must not hardcode functional colours`);

    // Zero blur/backdrop-filter, !important, z-index, position: fixed, 100vh, transition: all
    assert.equal(/backdrop-filter|backdrop-blur|filter:\s*blur/i.test(css), false, `${name} must not declare blur`);
    assert.equal(/!important/.test(css), false, `${name} must not use !important`);
    assert.equal(/z-index/.test(css), false, `${name} must not use z-index`);
    assert.equal(/position:\s*fixed/.test(css), false, `${name} must not use position: fixed`);
    assert.equal(/100vh/.test(css), false, `${name} must not use 100vh`);
    assert.equal(/transition:\s*all|transition-property:\s*all/.test(css), false, `${name} must not use transition: all`);

    // Public repo hygiene: no private LAN IPs or home paths
    assert.equal(/\b(?:10\.\d{1,3}|192\.168|172\.(?:1[6-9]|2\d|3[01])|100\.(?:6[4-9]|[7-9]\d|1[01]\d|12[0-7]))\.\d{1,3}\.\d{1,3}\b/.test(raw), false, `${name} must not contain private IPs`);
    assert.equal(/\/Users\/|\/home\/|\/var\/lib\/noevia-diary|\/mnt\/docker/.test(raw), false, `${name} must not contain host paths`);
  }
});

test('Diary uses v62 tinted glass tokens across calendar, list/search, On This Day, files, and talk/composer', () => {
  const nextCss = stripComments(read(FILES.next));
  const calCss = stripComments(read(FILES.calendar));
  const talkCss = stripComments(read(FILES.talk));

  for (const tok of ['--nx-card', '--nx-edge', '--nx-drop', '--nx-on', '--nx-on2', '--nx-line', '--nx-focus-ring', '--nx-placeholder']) {
    assert.ok(nextCss.includes(tok), `diary-next.css should use ${tok}`);
  }
  for (const sel of ['[data-diary-on-this-day]', '[data-otd-card]', '[data-diary-search]', '[data-diary-section="files"]', '[data-diary-section="journal"] article']) {
    assert.ok(nextCss.includes(sel), `diary-next.css should style ${sel}`);
  }
  for (const tok of ['--nx-card', '--nx-edge', '--nx-on', '--nx-on2', '--nx-focus-ring', '--nx-placeholder', '--nx-top']) {
    assert.ok(calCss.includes(tok), `diary-calendar.css should use ${tok}`);
  }
  for (const tok of ['--nx-card', '--nx-edge', '--nx-pane', '--nx-line', '--nx-placeholder', '--nx-group-meta']) {
    assert.ok(talkCss.includes(tok), `diary-talk.css should use ${tok}`);
  }
});

test('Paper light enforces zero glow, and true-black ground stays transparent', () => {
  const nextCss = stripComments(read(FILES.next));
  const calCss = stripComments(read(FILES.calendar));
  const talkCss = stripComments(read(FILES.talk));
  const tokensCss = stripComments(read(TOKENS));

  // .nd-ground must stay transparent so the moon and true-black OLED #000 show through
  const groundRule = nextCss.match(/\.nd-ground\s*\{([^}]*)\}/);
  assert.ok(groundRule, '.nd-ground rule must exist');
  assert.equal(/\bbackground(?:-color|-image)?\s*:/.test(groundRule[1]), false, '.nd-ground must not paint a background');

  // Every owned stylesheet must neutralize glow under Paper light
  for (const [name, css] of [['diary-next.css', nextCss], ['diary-calendar.css', calCss], ['diary-talk.css', talkCss]]) {
    assert.match(css, /html\[data-front="next"\]\[data-theme="light"\][^{]*\{[^}]*text-shadow:\s*none/, `${name} must disable text-shadow in Paper light`);
  }
  assert.match(nextCss, /html\[data-front="next"\]\[data-theme="light"\]\s+\[data-diary-section="files"\][^{]*\{[^}]*box-shadow:\s*var\(--nx-edge\)/, 'diary-next.css must remove button glow in Paper light');

  // Confirm tokens.css keeps Paper light glow tokens completely off
  const lightGlowBlock = tokensCss.match(/html\[data-front="next"\]:is\(\[data-glow="off"\],\s*\[data-theme="light"\]\)\s*\{([^}]*)\}/);
  assert.ok(lightGlowBlock, 'tokens.css Paper light glow-off block must exist');
  assert.match(lightGlowBlock[1], /--nx-text-glow:\s*none/);
  assert.match(lightGlowBlock[1], /--nx-btn-glow:\s*none/);
  assert.match(lightGlowBlock[1], /--nx-glow-r1:\s*0px/);
  assert.match(lightGlowBlock[1], /--nx-glow-r2:\s*0px/);
  assert.match(lightGlowBlock[1], /--nx-glow-halo:\s*#0000/);
  assert.match(lightGlowBlock[1], /--nx-glow-ink:\s*transparent/);
});

test('touch targets stay >= 44 px, forced-colors and reduced-motion are handled, and 320 px layout has no forced overflow', () => {
  const nextCss = stripComments(read(FILES.next));
  const calCss = stripComments(read(FILES.calendar));
  const talkCss = stripComments(read(FILES.talk));

  for (const [name, css] of [['diary-next.css', nextCss], ['diary-calendar.css', calCss], ['diary-talk.css', talkCss]]) {
    assert.match(css, /@media\s*\(forced-colors:\s*active\)/, `${name} must include forced-colors: active rules`);
    assert.match(css, /@media\s*\(prefers-reduced-motion:\s*reduce\)/, `${name} must include prefers-reduced-motion: reduce rules`);
    assert.match(css, /\[data-motion="reduce"\]/, `${name} must include [data-motion="reduce"] rules`);

    // No fixed wide min-width / width declarations (> 320 px) that would force horizontal overflow at 320 px.
    // Strip @media / @container query preludes so responsive breakpoints are not mistaken for declarations.
    const declOnly = css.replace(/@(?:media|container)[^{]*/g, '');
    for (const m of declOnly.matchAll(/(?<![-\w])min-width\s*:\s*(\d+)px/g)) {
      assert.ok(Number(m[1]) <= 320, `${name} has min-width: ${m[1]}px > 320px`);
    }
    for (const m of declOnly.matchAll(/(?<![-\w])width\s*:\s*(\d+)px/g)) {
      assert.ok(Number(m[1]) <= 320, `${name} has fixed width: ${m[1]}px > 320px`);
    }
  }

  // Calendar day cells & toolbar keep >= 44 px height and fit 7 x 44 px inside 320 px
  assert.match(calCss, /html\[data-front="next"\]\s+\.journal-days\s+button\s*\{[^}]*height:\s*auto[^}]*min-height:\s*var\(--tap\)/);
  assert.match(calCss, /@media\s*\(max-width:\s*359px\)\s*\{[^}]*html\[data-front="next"\]\s+\.journal-calendar\s*\{[^}]*margin-inline:\s*-12px/);

  // OTD open link, list radio pills, journal article button, and files tree buttons keep >= 44 px touch target
  assert.match(nextCss, /\[data-diary-on-this-day\]\s+\[data-otd-card\]\s+a\s*\{[^}]*min-height:\s*var\(--tap\)/);
  assert.match(nextCss, /\[role="radiogroup"\]\s+\[role="radio"\]\s*\{[^}]*min-height:\s*var\(--tap\)/);
  assert.match(nextCss, /\[data-diary-section="files"\]\s+nav\s+ul\s+li\s+button\s*\{[^}]*min-height:\s*var\(--tap\)/);
});

test('Diary readable text tokens achieve >= 7:1 contrast in Dark true-black and Paper light burgundy', () => {
  // Exact burgundy values from web/src/v2/tokens.css
  const darkBg = parseHex('#000000'); // trueBlack OLED
  const darkSurface = parseHex('#290c13'); // --black-surface
  const darkBubble = parseHex('#68132d'); // --bubble
  const darkText = parseHex('#f7f2f3');
  const darkMuted = parseHex('#cbb8bb');
  const darkPlaceholder = blend(darkText, darkMuted, 0.9);
  const darkGroupMeta = blend(darkText, darkMuted, 0.55);
  const darkAccent = parseHex('#df7b90');
  const darkBase = blend(darkSurface, darkBg, 0.46);
  const darkC1 = blend(darkBase, darkBg, 0.48);
  const darkCardTop = blend(darkBubble, darkC1, 0.26);
  const darkCardBot = blend(darkSurface, darkC1, 0.34);
  const darkOn = blend(blend(darkAccent, parseHex('#ffffff'), 0.32), darkCardTop, 0.12);
  const darkOn2 = blend(blend(darkAccent, parseHex('#ffffff'), 0.36), darkCardTop, 0.19);

  for (const [label, fg, bg] of [
    ['dark text on #000', darkText, darkBg],
    ['dark text on card top', darkText, darkCardTop],
    ['dark text on card bot', darkText, darkCardBot],
    ['dark text on nx-on', darkText, darkOn],
    ['dark text on nx-on2', darkText, darkOn2],
    ['dark placeholder on #000', darkPlaceholder, darkBg],
    ['dark placeholder on card top', darkPlaceholder, darkCardTop],
    ['dark group-meta on card top', darkGroupMeta, darkCardTop],
  ]) {
    const ratio = contrast(fg, bg);
    assert.ok(ratio >= 7, `${label} contrast ${ratio.toFixed(2)}:1 < 7:1`);
  }

  const lightBg = parseHex('#fff8f9');
  const lightSurface = parseHex('#fbdbe0');
  const lightText = parseHex('#261c1e');
  const lightMuted = parseHex('#5b4b4d');
  const lightPlaceholder = blend(lightText, lightMuted, 0.9);
  const lightGroupMeta = blend(lightText, lightMuted, 0.55);
  const lightWhite = parseHex('#ffffff');
  const lightCardTop = blend(lightWhite, lightBg, 0.66);
  const lightCardBot = blend(lightSurface, lightBg, 0.44);
  const lightOn = blend(lightWhite, lightCardBot, 0.62);
  const lightOn2 = lightWhite;

  for (const [label, fg, bg] of [
    ['light text on bg', lightText, lightBg],
    ['light text on card top', lightText, lightCardTop],
    ['light text on card bot', lightText, lightCardBot],
    ['light text on nx-on', lightText, lightOn],
    ['light text on nx-on2', lightText, lightOn2],
    ['light placeholder on bg', lightPlaceholder, lightBg],
    ['light placeholder on card bot', lightPlaceholder, lightCardBot],
    ['light group-meta on card bot', lightGroupMeta, lightCardBot],
  ]) {
    const ratio = contrast(fg, bg);
    assert.ok(ratio >= 7, `${label} contrast ${ratio.toFixed(2)}:1 < 7:1`);
  }
});
