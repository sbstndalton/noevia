'use strict';
// The Noevia mark ("Sculpted Waystone") and the icon files that ship with it: the React mark renders with the right parts and accessible name,
// every icon the page and the manifest point at exists with the pixel size it promises, and the seasonal tab icon still recolours the new favicon
// for every season. jsdom/Vite SSR only; real rendering in light and dark is checked in Chrome (see the PR's screenshots).
const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const { startServer } = require('./v2-dom-harness.cjs');

const ROOT = path.join(__dirname, '..', '..');
const read = (...p) => fs.readFileSync(path.join(ROOT, ...p), 'utf8');

let server;
test.before(async () => { server = await startServer(); });
test.after(async () => { await server.close(); });

/** Width, height and colour type from a PNG's IHDR chunk (2 = RGB with no alpha, 6 = RGBA). */
function png(file) {
  const b = fs.readFileSync(file);
  assert.equal(b.toString('latin1', 1, 4), 'PNG', `${file} is a PNG`);
  return { w: b.readUInt32BE(16), h: b.readUInt32BE(20), colour: b[25] };
}

test('NoeviaMark renders two vaults and one hearthstone, hidden from screen readers unless it has a title', async () => {
  const React = require('react');
  const { renderToStaticMarkup } = require('react-dom/server');
  const { NoeviaMark, NOEVIA_VAULT_TL, NOEVIA_VAULT_BR } = await server.ssrLoadModule('/src/v2/components/NoeviaMark.tsx');
  const decorative = renderToStaticMarkup(React.createElement(NoeviaMark, { className: 'size-9 text-fg' }));
  assert.match(decorative, /viewBox="0 0 24 24"/);
  assert.match(decorative, /aria-hidden="true"/, 'a decorative mark is hidden from screen readers');
  assert.doesNotMatch(decorative, /role="img"|<title>/);
  assert.match(decorative, /class="[^"]*size-9[^"]*text-fg[^"]*"/, 'the caller\'s size and colour classes are kept');
  assert.equal((decorative.match(/<path /g) || []).length, 2, 'two vaults');
  assert.ok(decorative.includes(`d="${NOEVIA_VAULT_TL}"`) && decorative.includes(`d="${NOEVIA_VAULT_BR}"`));
  assert.equal((decorative.match(/class="fill-current"/g) || []).length, 2, 'the vaults follow currentColor');
  assert.match(decorative, /<circle cx="12" cy="12" r="2\.8" class="fill-spark"/, 'the hearthstone takes the season / accent colour');
  const mono = renderToStaticMarkup(React.createElement(NoeviaMark, { tone: 'mono' }));
  assert.match(mono, /<circle[^>]*class="fill-current"/, 'mono: the hearthstone is the ink colour too');
  assert.doesNotMatch(mono, /fill-spark/);
  const named = renderToStaticMarkup(React.createElement(NoeviaMark, { title: 'noevia' }));
  assert.match(named, /role="img"/);
  assert.match(named, /<title>noevia<\/title>/);
  assert.doesNotMatch(named, /aria-hidden/);
});

test('the old N-and-spark drawing is gone from the source, the favicon and the page', () => {
  const OLD_N = 'M4.75 19.25V5.75';
  const OLD_SPARK = 'M17.25 2c.35 2.45';
  for (const f of [['src', 'v2', 'components', 'NoeviaMark.tsx'], ['src', 'v2', 'assets', 'favicon.svg'], ['public', 'icon.svg'], ['public', 'icon-maskable.svg'], ['ui-v2.html'], ['public', 'manifest.webmanifest']]) {
    const text = read(...f);
    assert.ok(!text.includes(OLD_N) && !text.includes(OLD_SPARK), `${f.join('/')} still draws the old mark`);
    assert.ok(!/#4f56ab|#f7f6fd|#9aa0e4/i.test(text), `${f.join('/')} still has an old brand colour`);
  }
});

test('the favicon, the static icon and the maskable icon are valid SVG with the accessible name "noevia" and the two season-swappable accents', () => {
  const { JSDOM } = require('jsdom');
  for (const f of [['src', 'v2', 'assets', 'favicon.svg'], ['public', 'icon.svg'], ['public', 'icon-maskable.svg'], ['docs', 'brand', 'noevia-lockup-light.svg'], ['docs', 'brand', 'noevia-lockup-dark.svg']]) {
    const text = read(...f);
    const doc = new JSDOM(text, { contentType: 'image/svg+xml' }).window.document;
    const svg = doc.documentElement;
    assert.equal(svg.localName, 'svg', `${f.join('/')} parses as SVG`);
    assert.equal(svg.getAttribute('role'), 'img', `${f.join('/')} has a role`);
    assert.match(svg.getAttribute('aria-label') || '', /noevia/i, `${f.join('/')} has an accessible name`);
    assert.ok(!/<text|<image|font-family|href=/.test(text), `${f.join('/')} has no text, raster or external reference`);
  }
  const fav = read('src', 'v2', 'assets', 'favicon.svg');
  assert.equal(read('public', 'icon.svg'), fav, 'the static fallback is the same drawing as the app favicon');
  assert.match(fav, /#8a2a3b/i, 'light accent token (season.ts swaps it)');
  assert.match(fav, /#d97a8b/i, 'dark accent token (season.ts swaps it)');
  assert.match(fav, /prefers-color-scheme: dark/, 'the favicon follows the system colour scheme');
});

test('every icon the manifest and the page point at exists with the pixel size it promises', () => {
  const manifest = JSON.parse(read('public', 'manifest.webmanifest'));
  assert.equal(manifest.background_color, '#151515');
  assert.equal(manifest.theme_color, '#1b1b1a');
  const purposes = manifest.icons.map((i) => i.purpose);
  assert.ok(purposes.includes('maskable'), 'a dedicated maskable icon');
  for (const icon of manifest.icons) {
    const file = path.join(ROOT, 'public', icon.src.replace(/^\//, ''));
    assert.ok(fs.existsSync(file), `${icon.src} exists`);
    if (icon.type === 'image/png') {
      const [w, h] = icon.sizes.split('x').map(Number);
      const got = png(file);
      assert.deepEqual([got.w, got.h], [w, h], `${icon.src} is ${icon.sizes}`);
    } else {
      assert.equal(icon.sizes, 'any');
      assert.match(fs.readFileSync(file, 'utf8'), /<svg /);
    }
  }
  const maskable = manifest.icons.find((i) => i.purpose === 'maskable');
  assert.equal(png(path.join(ROOT, 'public', maskable.src.replace(/^\//, ''))).colour, 2, 'the maskable icon is opaque so the launcher crop shows no transparency');
  assert.ok(!manifest.icons.some((i) => i.purpose === 'maskable' && i.src === '/icon-512.png'), 'the standard icon is not reused as maskable');
  const touch = png(path.join(ROOT, 'public', 'apple-touch-icon.png'));
  assert.deepEqual([touch.w, touch.h, touch.colour], [180, 180, 2], 'the iOS home-screen tile is 180x180 and opaque');
  const fav32 = png(path.join(ROOT, 'public', 'favicon-32.png'));
  assert.deepEqual([fav32.w, fav32.h], [32, 32]);

  const html = read('ui-v2.html');
  const links = [...html.matchAll(/<link rel="(?:icon|apple-touch-icon)" href="([^"]+)"([^>]*)>/g)];
  assert.ok(links.length >= 3, 'svg icon, png icon and apple-touch icon are linked');
  for (const [, href, rest] of links) {
    const file = href.startsWith('/src/') ? path.join(ROOT, href.slice(1)) : path.join(ROOT, 'public', href.slice(1));
    assert.ok(fs.existsSync(file), `${href} exists`);
    const sized = /sizes="(\d+)x(\d+)"/.exec(rest);
    if (sized) assert.deepEqual([png(file).w, png(file).h], [Number(sized[1]), Number(sized[2])], `${href} matches its sizes attribute`);
  }
});

test('stamp-icons cache-busts every PNG and SVG icon the page and manifest use', () => {
  const stamp = read('scripts', 'stamp-icons.cjs');
  for (const f of ['icon.svg', 'apple-touch-icon.png', 'icon-192.png', 'icon-512.png', 'icon-maskable.svg', 'icon-maskable-512.png', 'favicon-32.png']) assert.ok(stamp.includes(`'${f}'`), `${f} is stamped`);
});

test('the seasonal tab icon recolours the new favicon for every season and keeps the vault ink and the shapes', async () => {
  const { JSDOM } = require('jsdom');
  const s = await server.ssrLoadModule('/src/v2/lib/season.ts');
  const { PALETTE_COLOURS } = await server.ssrLoadModule('/src/shared/logo-calendar.ts');
  const template = read('src', 'v2', 'assets', 'favicon.svg');
  assert.equal(s.seasonalFavicon(template, 'default'), template, 'no season: unchanged');
  const seasons = Object.keys(PALETTE_COLOURS);
  assert.deepEqual(seasons.sort(), ['autumn', 'spring', 'summer', 'winter']);
  for (const season of seasons) {
    const out = s.seasonalFavicon(template, season);
    assert.ok(out.includes(PALETTE_COLOURS[season].dark), `${season}: the light-page hearthstone`);
    assert.ok(out.includes(PALETTE_COLOURS[season].mid), `${season}: the dark-page hearthstone`);
    assert.ok(!/#8a2a3b|#d97a8b/i.test(out), `${season}: both default accents are swapped`);
    assert.ok(out.includes('#1f1e1b') && out.includes('#f0efec'), `${season}: the vaults keep their light-page and dark-page ink`);
    const doc = new JSDOM(out, { contentType: 'image/svg+xml' }).window.document;
    assert.equal(doc.documentElement.localName, 'svg', `${season}: still valid SVG`);
    assert.equal(doc.querySelectorAll('path').length, 2);
    assert.equal(doc.querySelectorAll('circle').length, 1);
    const href = s.faviconHref(template, season);
    assert.ok(href.startsWith('data:image/svg+xml,'));
    assert.equal(decodeURIComponent(href.slice('data:image/svg+xml,'.length)), out, `${season}: the data URL round-trips`);
    // And the in-page mark: sparkColour picks the right shade for each page mode.
    assert.equal(s.sparkColour(season, 'dark'), PALETTE_COLOURS[season].mid);
    assert.equal(s.sparkColour(season, 'light'), PALETTE_COLOURS[season].dark);
  }
});
