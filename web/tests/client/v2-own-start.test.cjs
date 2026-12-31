'use strict';
// /next keeps its own appearance, theme mode, motion, transparency, glow and moving-background keys.
// Nothing saved in today's app leaks into /next (except a prior nextGlass / movingBackgroundNext choice),
// and nothing chosen inside /next changes today's app. No network.
const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const { startServer, withDom } = require('./v2-dom-harness.cjs');

const read = (...p) => fs.readFileSync(path.join(__dirname, '../..', ...p), 'utf8');
const OLD_THEME = 'light';
const OLD_APPEARANCE = {
  preset: 'cobalt',
  custom: { bg: '#f5f0e8', surface: '#ffffff', text: '#222222', accent: '#114488' },
  font: 'classic',
  fontUi: 'system',
  fontDisplay: 'sans',
  fontMono: 'system',
  ambient: 'vivid',
  glass: 'off',
  radius: 'sharp',
  reduceMotion: true,
  trueBlack: false,
};

function runBoot({ next = false, keys = {}, systemLight = false }) {
  const { JSDOM } = require('jsdom');
  const meta = next ? '<meta name="noevia-front" content="next">' : '';
  const htmlAttr = next ? ' data-front="next"' : '';
  const dom = new JSDOM(
    `<!doctype html><html lang="en" data-theme="dark"${htmlAttr}><head>${meta}<meta name="theme-color" content="#000000" media="(prefers-color-scheme: dark)"></head><body></body></html>`,
    { runScripts: 'outside-only', url: next ? 'http://localhost/next' : 'http://localhost/ui-v2.html' },
  );
  const w = dom.window;
  w.matchMedia = (q) => ({ matches: /light/.test(q) ? systemLight : false });
  for (const [k, v] of Object.entries(keys)) w.localStorage.setItem(`noevia.v2.${k}`, JSON.stringify(v));
  w.eval(read('public', 'v2-boot.js'));
  const root = w.document.documentElement;
  return { root, metas: [...w.document.querySelectorAll('meta[name="theme-color"]')].map((m) => m.getAttribute('content')) };
}

let server;
test.before(async () => { server = await startServer(); });
test.after(async () => { await server.close(); });

async function withTheme(next, keys, fn, opts = {}) {
  return withDom(server, {}, async (d) => {
    const mod = await d.ssr('/src/v2/shell/theme.ts');
    const mb = await d.ssr('/src/v2/lib/moving-background.ts');
    const motion = await d.ssr('/src/v2/lib/motion.ts');
    if (next) {
      const m = d.w.document.createElement('meta');
      m.setAttribute('name', 'noevia-front');
      m.setAttribute('content', 'next');
      d.w.document.head.append(m);
    }
    const realMatchMedia = d.w.matchMedia;
    if (opts.deviceReduce) {
      d.w.matchMedia = (q) => ({
        matches: /prefers-reduced-motion:\s*reduce/.test(q) ? true : realMatchMedia?.(q)?.matches ?? false,
        media: q,
        addEventListener() {},
        removeEventListener() {},
      });
    }
    for (const [k, v] of Object.entries(keys)) d.w.localStorage.setItem(`noevia.v2.${k}`, JSON.stringify(v));
    let state;
    const Host = () => { state = mod.useTheme(); return null; };
    await d.mount(d.React.createElement(Host));
    const readKey = (k) => { const r = d.w.localStorage.getItem(`noevia.v2.${k}`); return r === null ? null : JSON.parse(r); };
    await fn({
      d,
      mod,
      mb,
      motion,
      state: () => state,
      root: d.w.document.documentElement,
      readKey,
      setTheme: (t) => d.act(async () => state.setTheme(t)),
      setAppearance: (part) => d.act(async () => state.setAppearance({ ...state.appearance, ...part })),
      reset: () => d.act(async () => state.setAppearance(mod.DEFAULT_APPEARANCE)),
    });
  });
}

test('/next ignores every old saved preference and starts with Burgundy, dark, true black, dots on, reduce motion off, tinted, subtle glow', async () => {
  await withTheme(true, {
    theme: OLD_THEME,
    appearance: OLD_APPEARANCE,
    movingBackground: false,
  }, async (x) => {
    const a = x.state().appearance;
    assert.equal(x.state().theme, 'dark');
    assert.equal(x.root.dataset.theme, 'dark');
    assert.equal(x.root.dataset.oled, 'on');
    assert.equal(a.preset, 'burgundy');
    assert.equal(x.root.dataset.preset, undefined, 'burgundy default has no data-preset');
    assert.equal(a.custom, null);
    assert.equal(x.root.dataset.custom, undefined);
    assert.equal(a.trueBlack, true);
    assert.equal(a.reduceMotion, false);
    assert.equal(x.root.dataset.motion, undefined);
    assert.equal(a.glass, 'tinted');
    assert.equal(x.root.dataset.transparency, 'tinted');
    assert.equal(a.ambient, 'subtle');
    assert.equal(x.root.dataset.ambient, 'subtle');
    assert.equal(x.mb.useMovingBackground ? x.d.w.localStorage.getItem('noevia.v2.movingBackgroundNext') : null, null);
    // Check moving background hook value via mounted component.
    let moving;
    const Probe = () => { moving = x.mb.useMovingBackground(); return null; };
    await x.d.mount(x.d.React.createElement(Probe));
    assert.equal(moving, true, 'old movingBackground=false must not turn dots off in /next');
  });
});

test('/next preserves prior nextGlass and movingBackgroundNext while still ignoring all other old keys', async () => {
  await withTheme(true, {
    theme: OLD_THEME,
    appearance: { ...OLD_APPEARANCE, nextGlass: 'more' },
    movingBackground: true,
    movingBackgroundNext: false,
  }, async (x) => {
    const a = x.state().appearance;
    assert.equal(x.state().theme, 'dark');
    assert.equal(a.preset, 'burgundy');
    assert.equal(a.custom, null);
    assert.equal(a.trueBlack, true);
    assert.equal(a.reduceMotion, false);
    assert.equal(a.ambient, 'subtle');
    assert.equal(a.glass, 'more', 'prior nextGlass is kept');
    assert.equal(x.root.dataset.transparency, 'more');
    let moving;
    const Probe = () => { moving = x.mb.useMovingBackground(); return null; };
    await x.d.mount(x.d.React.createElement(Probe));
    assert.equal(moving, false, 'prior movingBackgroundNext=false is kept');
  });
});

test('both directions: choices in /next leave today untouched, and choices in today leave /next untouched', async () => {
  // /next -> today stays untouched.
  await withTheme(true, {
    theme: 'light',
    appearance: { ...OLD_APPEARANCE, nextGlass: 'off' },
    movingBackground: false,
  }, async (x) => {
    await x.setTheme('system');
    await x.setAppearance({ preset: 'slate', custom: null, trueBlack: false, reduceMotion: true, glass: 'more', ambient: 'vivid' });
    x.mb.setMovingBackground(true);

    // Old keys must be byte-for-byte unchanged.
    assert.equal(x.readKey('theme'), 'light');
    assert.deepEqual(x.readKey('appearance'), { ...OLD_APPEARANCE, nextGlass: 'off' });
    assert.equal(x.readKey('movingBackground'), false);

    // /next keys hold the new choices.
    assert.equal(x.readKey('themeNext'), 'system');
    const savedNext = x.readKey('appearanceNext');
    assert.equal(savedNext.preset, 'slate');
    assert.equal(savedNext.custom, null);
    assert.equal(savedNext.trueBlack, false);
    assert.equal(savedNext.reduceMotion, true);
    assert.equal(savedNext.glass, 'more');
    assert.equal(savedNext.ambient, 'vivid');
    assert.equal(savedNext.nextGlass, undefined);
    assert.equal(x.readKey('movingBackgroundNext'), true);

    // Resetting in /next resets /next to Burgundy/tinted without touching old keys or re-inheriting nextGlass.
    await x.reset();
    assert.equal(x.state().appearance.glass, 'tinted');
    assert.equal(x.state().appearance.preset, 'burgundy');
    assert.equal(x.readKey('appearanceNext').glass, 'tinted');
    assert.deepEqual(x.readKey('appearance'), { ...OLD_APPEARANCE, nextGlass: 'off' });
  });

  // today -> /next stays untouched.
  const NEXT_SAVED = {
    ...OLD_APPEARANCE,
    preset: 'pine',
    custom: null,
    trueBlack: true,
    reduceMotion: false,
    glass: 'tinted',
    ambient: 'off',
  };
  await withTheme(false, {
    themeNext: 'dark',
    appearanceNext: NEXT_SAVED,
    movingBackgroundNext: true,
    theme: 'light',
    appearance: OLD_APPEARANCE,
    movingBackground: false,
  }, async (x) => {
    await x.setTheme('dark');
    await x.setAppearance({ preset: 'rose', custom: null, trueBlack: false, reduceMotion: true, glass: 'little', ambient: 'subtle' });
    x.mb.setMovingBackground(true);

    // /next keys must be unchanged.
    assert.equal(x.readKey('themeNext'), 'dark');
    assert.deepEqual(x.readKey('appearanceNext'), NEXT_SAVED);
    assert.equal(x.readKey('movingBackgroundNext'), true);

    // Old keys hold today's choices.
    assert.equal(x.readKey('theme'), 'dark');
    assert.equal(x.readKey('appearance').preset, 'rose');
    assert.equal(x.readKey('appearance').glass, 'little');
    assert.equal(x.readKey('movingBackground'), true);
  });
});

test('device prefers-reduced-motion is still respected in /next when reduceMotion pref is off', async () => {
  await withTheme(true, {
    appearance: { reduceMotion: true },
  }, async (x) => {
    assert.equal(x.state().appearance.reduceMotion, false);
    assert.equal(x.root.dataset.motion, undefined);
    assert.equal(x.motion.prefersReducedMotion(), true, 'OS reduced-motion still wins');
  }, { deviceReduce: true });
});

test('resolveNextAppearance defaults missing or bogus glass to tinted and ignores old non-nextGlass fields', async () => {
  await withDom(server, {}, async (d) => {
    const { resolveNextAppearance } = await d.ssr('/src/v2/shell/theme.ts');
    const fromLegacy = resolveNextAppearance(null, { ...OLD_APPEARANCE, nextGlass: 'little' });
    assert.equal(fromLegacy.preset, 'burgundy');
    assert.equal(fromLegacy.custom, null);
    assert.equal(fromLegacy.trueBlack, true);
    assert.equal(fromLegacy.reduceMotion, false);
    assert.equal(fromLegacy.ambient, 'subtle');
    assert.equal(fromLegacy.glass, 'little');

    const badLegacy = resolveNextAppearance(undefined, { nextGlass: 'bogus' });
    assert.equal(badLegacy.glass, 'tinted');

    const missingGlass = resolveNextAppearance({ preset: 'slate' }, { nextGlass: 'off' });
    assert.equal(missingGlass.preset, 'slate');
    assert.equal(missingGlass.glass, 'tinted', 'existing appearanceNext never falls back to legacy nextGlass');
  });
});

test('before paint (v2-boot.js): /next reads themeNext and appearanceNext only, never old theme or appearance', () => {
  const nextClean = runBoot({
    next: true,
    systemLight: true,
    keys: { theme: 'light', appearance: OLD_APPEARANCE },
  });
  assert.equal(nextClean.root.dataset.theme, 'dark');
  assert.equal(nextClean.root.dataset.oled, 'on');
  assert.equal(nextClean.root.dataset.preset, undefined);
  assert.equal(nextClean.root.dataset.custom, undefined);
  assert.equal(nextClean.root.dataset.motion, undefined);
  assert.equal(nextClean.root.dataset.ambient, undefined);
  assert.deepEqual(nextClean.metas, ['#000000']);

  const nextOwn = runBoot({
    next: true,
    keys: {
      theme: 'dark',
      appearance: { preset: 'burgundy', trueBlack: true, reduceMotion: false },
      themeNext: 'light',
      appearanceNext: { preset: 'slate', reduceMotion: true, ambient: 'off' },
    },
  });
  assert.equal(nextOwn.root.dataset.theme, 'light');
  assert.equal(nextOwn.root.dataset.preset, 'slate');
  assert.equal(nextOwn.root.dataset.motion, 'reduce');
  assert.equal(nextOwn.root.dataset.ambient, 'off');

  const today = runBoot({
    next: false,
    keys: {
      theme: 'light',
      appearance: { preset: 'cobalt', reduceMotion: true },
      themeNext: 'dark',
      appearanceNext: { preset: 'pine', reduceMotion: false },
    },
  });
  assert.equal(today.root.dataset.theme, 'light');
  assert.equal(today.root.dataset.preset, 'cobalt');
  assert.equal(today.root.dataset.motion, 'reduce');
});

test('AppShell imports account mode for both faces (separate keys) and AppearancePage saves mode without overwriting classic palettes', () => {
  const shell = read('src', 'v2', 'shell', 'AppShell.tsx');
  assert.match(shell, /if \(sessionUser\) void importAccountAppearance\(sessionUser\.id, setThemeChoice, next\)/);
  assert.match(shell, /useTheme\(next \? null : modsState\.activeThemeOverrides\)/);
  const ap = read('src', 'v2', 'shell', 'AppearancePage.tsx');
  assert.match(ap, /void saveAccountTheme\(session\.user\.id, choice\)/);
  assert.doesNotMatch(read('public', 'v2-boot.js'), /mods/i);
});

test('/next ignores active theme mods from today and Settings does not claim they are active', async () => {
  const MOD_OVERRIDE = { bg: '#f5f0e8', surface: '#ffffff', text: '#111111', accent: '#00aaff', radius: 'soft', fontUi: 'technical' };
  const MOD_LIST = [{ id: 'm-sea', name: 'Sea', version: '1.0.0', enabled: true, theme: MOD_OVERRIDE }];

  // /next ignores the mod even if activeThemeOverrides is passed straight to useTheme.
  await withDom(server, {}, async (d) => {
    const mod = await d.ssr('/src/v2/shell/theme.ts');
    const modsMod = await d.ssr('/src/v2/shell/mods.ts');
    const { ModsPane } = await d.ssr('/src/v2/shell/ModsPane.tsx');
    const m = d.w.document.createElement('meta');
    m.setAttribute('name', 'noevia-front');
    m.setAttribute('content', 'next');
    d.w.document.head.append(m);
    d.w.localStorage.setItem('noevia.v2.mods', JSON.stringify(MOD_LIST));
    let modsState;
    const Host = () => {
      modsState = modsMod.useMods();
      mod.useTheme(modsState.activeThemeOverrides);
      return d.React.createElement(ModsPane, { modsState });
    };
    await d.mount(d.React.createElement(Host));
    const root = d.w.document.documentElement;
    assert.equal(root.dataset.theme, 'dark');
    assert.equal(root.dataset.oled, 'on');
    assert.equal(root.dataset.custom, undefined, 'old mod must not turn /next into custom palette');
    assert.equal(root.dataset.preset, undefined, 'burgundy default stays');
    assert.equal(root.dataset.radius, 'default', 'old mod radius must not apply on /next');
    assert.equal(root.dataset.fontUi, 'onest', 'old mod font must not apply on /next');
    for (const k of ['--bg', '--surface', '--text', '--accent', '--accent-fg', '--send-glow']) {
      assert.equal(root.style.getPropertyValue(k), '', `old mod must not set ${k} on /next`);
    }
    const notice = d.q('[data-mods-today-only]');
    assert.ok(notice, 'ModsPane says mods are only in today');
    assert.match(notice.textContent, /today/i);
  });

  // Today's app still applies the active mod as before.
  await withDom(server, {}, async (d) => {
    const mod = await d.ssr('/src/v2/shell/theme.ts');
    const Host = () => { mod.useTheme(MOD_OVERRIDE); return null; };
    await d.mount(d.React.createElement(Host));
    const root = d.w.document.documentElement;
    assert.equal(root.style.getPropertyValue('--accent'), '#00aaff');
    assert.equal(root.style.getPropertyValue('--send-glow'), 'transparent');
    assert.equal(root.dataset.radius, 'soft');
  });
});

test('Reset on /next removes only /next keys and leaves today and shared layout untouched; Reset in today leaves /next untouched', async () => {
  const makeStore = (entries) => {
    const map = new Map(Object.entries(entries));
    return { map, removeItem: (k) => map.delete(k) };
  };
  const SEED = {
    'noevia.v2.theme': '"light"',
    'noevia.v2.appearance': '{"preset":"cobalt","reduceMotion":true}',
    'noevia.v2.mods': '[{"id":"m1","name":"Sea","enabled":true,"theme":{"accent":"#00aaff"}}]',
    'noevia.v2.savedLayouts': '[{"id":"l1","name":"Mine"}]',
    'noevia.v2.movingBackground': 'false',
    'noevia.v2.layout': '{"preset":"pro"}',
    'noevia.v2.railCollapsed': 'true',
    'noevia.v2.inspectorOpen': 'false',
    'noevia.v2.themeNext': '"light"',
    'noevia.v2.appearanceNext': '{"preset":"slate","glass":"off"}',
    'noevia.v2.movingBackgroundNext': 'false',
  };
  await withDom(server, {}, async (d) => {
    const { clearUiPrefs, RESET_NEXT_PREF_KEYS, RESET_PREF_KEYS } = await d.ssr('/src/v2/shell/layout-model.ts');
    assert.deepEqual([...RESET_NEXT_PREF_KEYS], ['themeNext', 'movingBackgroundNext']);

    // /next Reset clears themeNext and movingBackgroundNext (appearanceNext is overwritten with DEFAULT_NEXT_APPEARANCE so legacy nextGlass never comes back on reload).
    const nextStore = makeStore(SEED);
    clearUiPrefs(nextStore, 'noevia.v2.', RESET_NEXT_PREF_KEYS);
    for (const k of ['themeNext', 'movingBackgroundNext']) {
      assert.equal(nextStore.map.has(`noevia.v2.${k}`), false, `/next Reset removes ${k}`);
    }
    assert.equal(nextStore.map.get('noevia.v2.appearanceNext'), SEED['noevia.v2.appearanceNext'], 'appearanceNext kept for DEFAULT_NEXT_APPEARANCE overwrite');
    for (const k of ['theme', 'appearance', 'mods', 'savedLayouts', 'movingBackground', 'layout', 'railCollapsed', 'inspectorOpen']) {
      assert.equal(nextStore.map.get(`noevia.v2.${k}`), SEED[`noevia.v2.${k}`], `/next Reset keeps ${k} byte-for-byte`);
    }

    // Today Reset clears today's keys (as before) and leaves /next's 3 keys byte-for-byte identical.
    const todayStore = makeStore(SEED);
    clearUiPrefs(todayStore, 'noevia.v2.');
    for (const k of RESET_PREF_KEYS) {
      assert.equal(todayStore.map.has(`noevia.v2.${k}`), false, `today Reset removes ${k}`);
    }
    for (const k of ['themeNext', 'appearanceNext', 'movingBackgroundNext']) {
      assert.equal(todayStore.map.get(`noevia.v2.${k}`), SEED[`noevia.v2.${k}`], `today Reset keeps ${k} byte-for-byte`);
    }
  });

  // AppShell resetUi branches on `next` and never calls clearMods or unguarded clearUiPrefs on /next.
  const shell = read('src', 'v2', 'shell', 'AppShell.tsx');
  const resetMatch = shell.match(/const resetUi = \(\) => \{([\s\S]*?)\n  \};/);
  assert.ok(resetMatch, 'resetUi found in AppShell.tsx');
  const nextBranch = resetMatch[1].match(/if \(next\) \{([\s\S]*?return;)\s*\}/);
  assert.ok(nextBranch, 'resetUi has an explicit if (next) branch with early return');
  assert.doesNotMatch(nextBranch[1], /clearMods|setLayout|setMenus|setRailCollapsed|setInspectorOpen/);
  assert.match(nextBranch[1], /clearUiPrefs\(safeLocal, 'noevia\.v2\.', RESET_NEXT_PREF_KEYS\)/);

  // Settings Reset confirmation dialog asks the right question on /next.
  const settingsPage = read('src', 'v2', 'shell', 'SettingsPage.tsx');
  assert.match(settingsPage, /t\(isNext\(\) \? 'settings\.reset\.bodyNext' : 'settings\.reset\.body'\)/);
  for (const lang of ['en-GB', 'de-DE', 'es-ES', 'fr-FR', 'it-IT', 'nb-NO', 'nl-NL', 'pt-BR', 'sv-SE']) {
    const src = read('src', 'v2', 'i18n', 'settings', `${lang}.ts`);
    assert.ok(src.includes('"settings.reset.bodyNext"'), `${lang} has settings.reset.bodyNext`);
  }
  assert.ok(read('src', 'v2', 'i18n', 'settings', 'en-US.ts').includes('"settings.reset.bodyNext"'));
});
