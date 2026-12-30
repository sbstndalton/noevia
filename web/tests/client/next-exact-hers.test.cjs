'use strict';
// Exact-concept look and layout checks for Novie's pages in the next front end (piece F, next/exact-hers).
// Covers The talk, What she made, Her screen, Her place, Channels, Earlier, and What opens her (looks only).
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const test = require('node:test');
const postcss = require('postcss');

const root = path.resolve(__dirname, '../..');
const read = (rel) => fs.readFileSync(path.join(root, rel), 'utf8');
const parse = (rel) => postcss.parse(read(rel));

function declsFor(sheet, selector) {
  const out = {};
  const want = selector.replace(/\s+/g, ' ').trim();
  sheet.walkRules((rule) => {
    const matches = rule.selectors.some((s) => s.replace(/\s+/g, ' ').trim() === want);
    if (!matches) return;
    rule.each((node) => {
      if (node.type === 'decl') out[node.prop] = node.value.replace(/\s+/g, ' ').trim();
    });
  });
  return out;
}

test('talk: empty .nt-sky collapses so messages start at --start without a 40 px gap', () => {
  const css = parse('src/v2/next/chat/chat.css');
  assert.equal(declsFor(css, 'html[data-front="next"] .nt > .nt-sky:empty')['min-height'], '0');
});

test('what opens her: .nx-group matches concept margin-inline (-4px) and padding-inline (14px)', () => {
  const css = parse('src/v2/next/menu/opens/opens.css');
  const d = declsFor(css, 'html[data-front="next"] .nx-opens .nx-group');
  assert.equal(d['margin-inline'], '-4px');
  assert.equal(d['padding-inline'], '14px');
});

test('her place: uses useMenuSky(null) instead of inheriting previous page picture, and matches concept column padding and drop shadow', () => {
  const src = read('src/v2/next/menu/place/index.tsx');
  assert.doesNotMatch(src, /<Sky\s+picture="last"/);
  assert.match(src, /useMenuSky\(null\)/);
  assert.match(src, /<Sky\s+\{\.\.\.sky\}\s*\/>/);

  const css = parse('src/v2/next/menu/hers.css');
  assert.equal(declsFor(css, 'html[data-front="next"] .nx-place-head')['padding-bottom'], '0');
  assert.equal(declsFor(css, 'html[data-front="next"] [data-workspace-sandbox="novies-place"]').padding, '0 max(16px, calc((100% - 680px) / 2)) var(--sp-2)');
  assert.equal(declsFor(css, 'html[data-front="next"] [data-workspace-frame="novies-place"]')['box-shadow'], 'var(--nx-edge), var(--nx-drop)');
  let widePadding = null;
  css.walkAtRules('media', (at) => {
    if (!/min-width:\s*900px/.test(at.params)) return;
    at.walkRules((r) => {
      if (r.selector === 'html[data-front="next"] [data-workspace-sandbox="novies-place"]') {
        r.walkDecls('padding-inline', (d) => { widePadding = d.value.replace(/\s+/g, ' ').trim(); });
      }
    });
  });
  assert.equal(widePadding, 'max(24px, calc((100% - 720px) / 2))');
});

test('her screen: matches concept column padding, 14px button radius, left alignment, hides round status dot, and keeps warning before buttons', () => {
  const css = parse('src/v2/next/menu/hers.css');
  const go = declsFor(css, 'html[data-front="next"] .her-screen-act .her-screen-go');
  assert.equal(go['border-radius'], 'var(--nx-radius-chip)');
  assert.equal(go['min-width'], '0');
  assert.equal(go.padding, '0 14px');
  assert.equal(declsFor(css, 'html[data-front="next"] .her-screen[data-framed] .her-screen-line > .contents').display, 'none');
  assert.equal(declsFor(css, 'html[data-front="next"] .her-screen[data-framed]:not([data-full], [data-has-it="mine"])')['padding-inline'], 'max(16px, calc((100% - 680px) / 2))');
  assert.equal(declsFor(css, 'html[data-front="next"] .her-screen[data-framed]:not([data-full], [data-has-it="mine"]) .her-screen-act')['justify-content'], 'flex-start');
  assert.equal(declsFor(css, 'html[data-front="next"] .her-screen[data-framed]:not([data-full], [data-has-it="mine"]) :is(.her-screen-before, .her-screen-note)')['text-align'], 'start');
  assert.equal(declsFor(css, 'html[data-front="next"] .her-screen[data-framed]:not([data-full], [data-has-it="mine"]) :is(.her-screen-act, .her-screen-note)').order, '1');
  let wideScreenPadding = null;
  css.walkAtRules('media', (at) => {
    if (!/min-width:\s*900px/.test(at.params)) return;
    at.walkRules((r) => {
      if (r.selector === 'html[data-front="next"] .her-screen[data-framed]:not([data-full], [data-has-it="mine"])') {
        r.walkDecls('padding-inline', (d) => { wideScreenPadding = d.value.replace(/\s+/g, ' ').trim(); });
      }
    });
  });
  assert.equal(wideScreenPadding, 'max(24px, calc((100% - 860px) / 2))');
});

test('made & menu pages: subtitle uses dark-bg halo token; tile art matches concept 18px radius, drop shadow, min-height 0 and 1.45 line height', () => {
  const css = parse('src/v2/next/menu/menu.css');
  assert.equal(declsFor(css, 'html[data-front="next"] .nx-page > .nx-subtitle')['text-shadow'], 'var(--nx-text-halo)');
  assert.equal(declsFor(css, 'html[data-front="next"] .nxm-tile')['min-height'], '0');
  assert.equal(declsFor(css, 'html[data-front="next"] .nxm-tile > b')['line-height'], '1.45');
  assert.equal(declsFor(css, 'html[data-front="next"] :is(.nxm-tile > small, .nxm-tile-status)')['line-height'], '1.45');
  const art = declsFor(css, 'html[data-front="next"] .nxm-art');
  assert.equal(art['border-radius'], 'var(--nx-radius-art)');
  assert.equal(art['box-shadow'], 'var(--nx-edge), var(--nx-drop)');
});
