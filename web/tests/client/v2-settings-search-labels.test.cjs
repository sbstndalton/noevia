'use strict';
// The Settings search finds every control on every Settings page by its own label and by everyday words, in nine languages. The labels are read from the source of
// the pages (settings-label-scan.cjs), so a new control the search does not know turns this red.
const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const { startServer, withDom, json } = require('./v2-dom-harness.cjs');
const { scan, catalogue, render, FILE, SOURCES, ADMIN_SOURCES } = require('./settings-label-scan.cjs');

const LANGS = ['en-GB', 'de-DE', 'es-ES', 'fr-FR', 'it-IT', 'nb-NO', 'nl-NL', 'pt-BR', 'sv-SE'];
let server;
test.before(async () => { server = await startServer(); });
test.after(async () => { await server.close(); });
const load = (p) => server.ssrLoadModule(p);
const wordsKey = (page) => `settings.words.page.${page[0].toLowerCase()}${page.slice(1).replace(/ (\w)/g, (_, c) => c.toUpperCase())}`;
async function texts(lang) {
  const out = {};
  for (const area of new Set(Object.values(catalogue()).map((w) => w.area))) Object.assign(out, (await load(`/src/v2/i18n/${area}/${lang}.ts`))[`${lang.replace('-', '_').toUpperCase()}_${area.toUpperCase()}`]);
  return out;
}

test('the list the search uses is the one the pages have now (a new control: node tests/client/settings-label-scan.cjs --write)', async () => {
  const { SETTINGS_PAGE_LIST } = await load('/src/v2/lib/settings-search.ts');
  assert.deepEqual(Object.keys(SOURCES).sort(), [...SETTINGS_PAGE_LIST].sort(), 'every page says where it is written');
  for (const [page, keys] of Object.entries(scan())) assert.ok(keys.length >= 3, `${page}: only ${keys.length} labels were read, so the reading is broken`);
  assert.equal(fs.readFileSync(FILE, 'utf8') === render(), true, 'src/v2/lib/settings-labels.ts is behind the pages: run node tests/client/settings-label-scan.cjs --write');
});

test('every label and every everyday phrase, typed in full, finds its page on a computer and on a phone, in nine languages', async () => {
  const s = await load('/src/v2/lib/settings-search.ts');
  const mine = scan(), admin = scan(ADMIN_SOURCES);
  let typed = 0; const missed = [];
  for (const lang of LANGS) {
    const words = await texts(lang);
    const own = (page) => [...(mine[page] ?? []), ...(admin[page] ?? [])].map((k) => { assert.ok(words[k], `${lang}: ${k} has no text`); return words[k]; });
    const phrases = (page) => (page === 'Appearance' ? [] : (words[wordsKey(page)] ?? '').split(', ').filter(Boolean));
    const labels = Object.fromEntries(s.SETTINGS_PAGE_LIST.map((p) => [p, [...own(p), ...phrases(p)]]));
    for (const page of s.SETTINGS_PAGE_LIST) {
      if (page !== 'Appearance') assert.ok(phrases(page).length >= 2 && phrases(page).length === catalogue()[wordsKey(page)].text.split(', ').length, `${lang}: ${page} has its everyday words`);
      for (const text of labels[page]) {
        typed++;
        if (!s.searchSettingsPages(s.SETTINGS_PAGE_LIST, text, (p) => p, s.SETTINGS_KEYWORDS, labels).some((m) => m.page === page)) missed.push(`${lang} ${page}: ${text}`);
        const group = s.SETTINGS_CONSOLIDATED_GROUPS.find((g) => g.sections.some((x) => x.page === page)).id;
        if (!s.searchConsolidatedSettings(true, text, (id) => id, (p) => p, s.SETTINGS_KEYWORDS, labels).some((m) => m.groupId === group)) missed.push(`${lang} ${page} on a phone: ${text}`);
      }
    }
  }
  assert.deepEqual(missed, []);
  assert.ok(typed > 3000, `${typed} texts were typed`);
});

test('several words count each by itself, in any order; hyphens, accents and capitals do not matter; a word that is nowhere finds nothing', async () => {
  const { searchSettingsPages, SETTINGS_PAGE_LIST, SETTINGS_KEYWORDS } = await load('/src/v2/lib/settings-search.ts');
  const labels = { Account: ['Two-factor sign-in'], General: ['Reduce motion'], Providers: ['Clé API'] };
  const pages = (q) => searchSettingsPages(SETTINGS_PAGE_LIST, q, (p) => p, SETTINGS_KEYWORDS, labels).map((m) => m.page);
  for (const q of ['two-factor', 'two factor', 'TWO  FACTOR', 'factor two', 'authenticator']) assert.ok(pages(q).includes('Account'), q);
  for (const q of ['reduce motion', 'motion reduce', 'Reduce-Motion']) assert.ok(pages(q).includes('General'), q);
  assert.ok(pages('cle api').includes('Providers'));
  assert.deepEqual(pages('reduce zzzz'), []);
  assert.deepEqual(pages('---'), []);
});

const handler = () => json({}, 404);
async function mount(d) {
  const { SettingsPage } = await d.ssr('/src/v2/shell/SettingsPage.tsx');
  const { useTheme } = await d.ssr('/src/v2/shell/theme.ts');
  const { useLayout } = await d.ssr('/src/v2/shell/layout.ts');
  const Host = () => d.React.createElement(SettingsPage, { themeState: useTheme(), layoutState: useLayout(), onResetUi() {} });
  await d.mount(d.React.createElement(Host));
  await d.settle(80);
}

test('on the page: "two-factor" leads to Account, "reduce motion" to General, and the list says why; on a phone too', async () => {
  for (const [q, page, why] of [['two-factor', 'account', /two-factor/i], ['reduce motion', 'general', /Reduce motion/], ['how often', 'backups', /How often/]]) {
    await withDom(server, { role: 'admin', hash: '#/settings/privacy', handler }, async (d) => {
      await mount(d);
      await d.setValue(d.q('[data-settings-search]'), q);
      await d.waitFor(() => d.w.location.hash === `#/settings/${page}`, { what: `${q} to open ${page}` });
      assert.equal(d.q('[data-testid="settings-no-match"]'), null, q);
      assert.match(d.q(`[data-settings-page-btn="${page}"]`).textContent, why);
    });
  }
  await withDom(server, { role: 'member', hash: '#/settings', handler }, async (d) => {
    d.w.matchMedia = (query) => ({ matches: /max-width:\s*767px/.test(query), media: query, addEventListener() {}, removeEventListener() {} });
    await mount(d);
    await d.setValue(d.q('[data-settings-search]'), 'reduce motion');
    await d.waitFor(() => d.q('[data-settings-group-btn="chat-assistant"]') && d.qa('[data-settings-group-btn]').length === 1, { what: 'the one group with it' });
    assert.match(d.text(), /General · Reduce motion/);
    await d.setValue(d.q('[data-settings-search]'), 'how often');
    await d.settle(150);
    assert.equal(d.q('[data-settings-group-btn="privacy-data"]'), null, 'Backups is an administrator page');
  });
});

test('what is really drawn: every section, switch, choice and field on every page is found by the name it shows', async () => {
  const s = await load('/src/v2/lib/settings-search.ts');
  const words = await texts('en-GB');
  const mine = scan(), admin = scan(ADMIN_SOURCES);
  const labels = Object.fromEntries(s.SETTINGS_PAGE_LIST.map((p) => [p, [...(mine[p] ?? []), ...(admin[p] ?? [])].map((k) => words[k])]));
  const missed = []; let seen = 0;
  for (const page of s.SETTINGS_PAGE_LIST) {
    await withDom(server, { role: 'admin', hash: `#/settings/${page.toLowerCase().replace(/ /g, '-')}`, handler }, async (d) => {
      await mount(d);
      await d.settle(250);
      const drawn = d.qa('.sbody h3, .sbody [role="switch"], .sbody [role="radiogroup"], .sbody input, .sbody select, .sbody textarea').map((e) => (e.getAttribute('aria-label') ?? (/^H3$/.test(e.tagName) ? e.textContent : '')).trim()).filter((t) => t && !/[.?!…]$/.test(t));
      seen += drawn.length;
      for (const text of new Set(drawn)) if (!s.searchSettingsPages(s.SETTINGS_PAGE_LIST, text, (p) => p, s.SETTINGS_KEYWORDS, labels).some((m) => m.page === page)) missed.push(`${page}: ${text}`);
    });
  }
  assert.deepEqual(missed, []);
  assert.ok(seen > 40, `${seen} controls were drawn`);
});
