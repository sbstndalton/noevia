'use strict';
// SUNSET Round 1 Piece D (items 12 & 13):
// - Layout hides dead rail and agentRecent switches on /next (kept on today's app).
// - Light / Dark / System follows the account via /api/profile/appearance on /next using its own local key
//   and imported flag, without reading noevia.v2.theme or overwriting classic palettes / next appearance.
// - Mods row is hidden in /next (SettingsPage + settings.css fallback) and #/settings/mods redirects to Appearance.
// - Glass styling present for LayoutPresetTiles, Restore defaults, and Pro status bar.
const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const { startServer, withDom, json } = require('./v2-dom-harness.cjs');

const read = (...p) => fs.readFileSync(path.join(__dirname, '../..', ...p), 'utf8');

let server;
test.before(async () => { server = await startServer(); });
test.after(async () => { await server.close(); });

test('importAccountAppearance(next=true) reads server mode into themeNext, ignores old localStorage theme, and keeps its own imported flag', async () => {
  const handler = (rel) => {
    if (rel !== '/api/profile/appearance') return undefined;
    return { theme: 'light', light: 'sage', dark: 'iris' };
  };
  await withDom(server, { handler }, async (d) => {
    const { importAccountAppearance, saveAccountTheme } = await d.ssr('/src/v2/lib/appearance-import.ts');
    // Old app already marked imported AND wrote local light; /next has neither.
    d.w.localStorage.setItem('noevia.v2.theme', '"dark"');
    d.w.localStorage.setItem('noevia.v2.appearance-imported:u-r1', '1');

    const applied = [];
    const outcome = await importAccountAppearance('u-r1', (c) => {
      applied.push(c);
      d.w.localStorage.setItem('noevia.v2.themeNext', JSON.stringify(c));
    }, true);

    assert.equal(outcome, 'imported');
    assert.deepEqual(applied, ['light']);
    assert.equal(d.w.localStorage.getItem('noevia.v2.themeNext'), '"light"');
    assert.equal(d.w.localStorage.getItem('noevia.v2.theme'), '"dark"', 'old localStorage theme untouched');
    assert.equal(d.w.localStorage.getItem('noevia.v2.appearance-imported-next:u-r1'), '1');
    assert.equal(d.w.localStorage.getItem('noevia.v2.appearanceNext'), null, 'colours/appearanceNext untouched');

    // Second run does not re-fetch.
    const asksBefore = d.requests.length;
    const second = await importAccountAppearance('u-r1', () => {}, true);
    assert.equal(second, 'already');
    assert.equal(d.requests.length, asksBefore);

    assert.equal(typeof saveAccountTheme, 'function');
  });
});

test('importAccountAppearance(next=true) keeps an existing themeNext choice and never reads old noevia.v2.theme', async () => {
  const handler = (rel) => {
    if (rel !== '/api/profile/appearance') return undefined;
    return { theme: 'dark', light: 'warm', dark: 'cool' };
  };
  await withDom(server, { handler }, async (d) => {
    const { importAccountAppearance } = await d.ssr('/src/v2/lib/appearance-import.ts');
    d.w.localStorage.setItem('noevia.v2.themeNext', '"light"');
    const applied = [];
    const outcome = await importAccountAppearance('u-r2', (c) => applied.push(c), true);
    assert.equal(outcome, 'kept-local');
    assert.deepEqual(applied, []);
    assert.equal(d.requests.length, 0);
  });
});

test('saveAccountTheme from /next preserves classic light/dark palettes on server', async () => {
  const puts = [];
  const handler = (rel, method, body) => {
    if (rel !== '/api/profile/appearance') return undefined;
    if (method === 'GET') return { theme: 'dark', light: 'sage', dark: 'iris' };
    if (method === 'PUT') { puts.push(body); return body; }
    return json({ error: 'method' }, 405);
  };
  await withDom(server, { handler }, async (d) => {
    const { saveAccountTheme } = await d.ssr('/src/v2/lib/appearance-import.ts');
    assert.equal(await saveAccountTheme('u-r3', 'light'), true);
    assert.deepEqual(puts, [{ theme: 'light', light: 'sage', dark: 'iris' }]);
  });
});

test('SettingsPage hides dead rail and agentRecent switches on /next and hides/redirects retired Mods page', () => {
  const sp = read('src', 'v2', 'shell', 'SettingsPage.tsx');
  assert.match(sp, /\{!isNext\(\) && \(\s*<Section title=\{t\('settings\.rail\.title'\)\}/, 'rail section gated by !isNext()');
  assert.match(sp, /\{!isNext\(\) && surfaceVisible\('agents', facts\) && \(/, 'agentRecent section gated by !isNext()');
  assert.match(sp, /const phonePages = nextFace \? PHONE_PAGES\.filter\(\(p\) => p !== 'Mods'\) : PHONE_PAGES;/, 'Mods omitted from phonePages on /next');
  assert.match(sp, /const canSeePage = \(c: string\) => \(nextFace && c === 'Mods'\) \? false :/, 'Mods hidden from canSeePage on /next');
  assert.match(sp, /const noMods = nextFace && \(isMobile \? resolved\.sectionId === 'mods' : view\.page === 'Mods'\);/, 'direct #/settings/mods detected on /next');
  assert.match(sp, /if \(noMods\) window\.location\.replace\('#\/settings\/appearance'\);/, 'direct #/settings/mods redirects to Appearance on /next');
  assert.doesNotMatch(sp, /PHONE_PAGES\.(find|some)\(/, 'all phone list checks use filtered phonePages');
});

test('next/rooms/settings.css hides settings:mods row and styles LayoutPresetTiles, Restore defaults and Pro status bar in glass', () => {
  const css = read('src', 'v2', 'next', 'rooms', 'settings.css');
  assert.match(css, /html\[data-front="next"\] \[data-next-line="settings:mods"\]\s*\{\s*display:\s*none;\s*\}/);
  assert.match(css, /\[data-layout-presets\] > \[data-layout-preset\]/);
  assert.match(css, /\[data-restore-defaults\]/);
  assert.match(css, /\[data-pro-status-bar\]/);
  assert.match(css, /background:\s*var\(--nx-pane\);/);
});

test('AppearancePage syncs mode choice to account on /next as well as today', () => {
  const ap = read('src', 'v2', 'shell', 'AppearancePage.tsx');
  assert.match(ap, /void saveAccountTheme\(session\.user\.id, choice\)/);
  assert.doesNotMatch(ap, /if \(!isNext\(\)\) void saveAccountTheme/);
});
