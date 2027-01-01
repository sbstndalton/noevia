'use strict';
// Unit & rendered DOM checks for ONE-APP Step 3: H40 same-origin /t3/settings mount inside /next SettingsPage.
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const test = require('node:test');
const { startServer, withDom } = require('./v2-dom-harness.cjs');

const root = path.resolve(__dirname, '../..');
const read = (rel) => fs.readFileSync(path.join(root, rel), 'utf8');

let server;
test.before(async () => { server = await startServer(); });
test.after(async () => { await server.close(); });

const jsonRes = (body, status = 200) => new Response(JSON.stringify(body), { status, headers: { 'content-type': 'application/json' } });

async function mountSettingsHost(d, props) {
  (await d.ssr('/src/shared/request-cache.ts')).clearRequestCache();
  const { T3SettingsHost } = await d.ssr('/src/v2/shell/T3SettingsHost.tsx');
  const E = d.React.createElement;
  await d.mount(E(T3SettingsHost, props));
}

async function mountSettingsPage(d) {
  (await d.ssr('/src/shared/request-cache.ts')).clearRequestCache();
  const { SettingsPage } = await d.ssr('/src/v2/shell/SettingsPage.tsx');
  const { useTheme } = await d.ssr('/src/v2/shell/theme.ts');
  const { useLayout } = await d.ssr('/src/v2/shell/layout.ts');
  const { UnfinishedProvider } = await d.ssr('/src/v2/lib/unfinished.tsx');
  const E = d.React.createElement;
  function Wrap() {
    const themeState = useTheme();
    const layoutState = useLayout();
    return E(SettingsPage, { themeState, layoutState, onResetUi: () => {} });
  }
  await d.mount(E(UnfinishedProvider, null, E(Wrap)));
}

function setNextFront(flag = true) {
  let meta = document.querySelector('meta[name="noevia-front"]');
  if (flag) {
    if (!meta) {
      meta = document.createElement('meta');
      meta.setAttribute('name', 'noevia-front');
      document.head.appendChild(meta);
    }
    meta.setAttribute('content', 'next');
    document.documentElement.setAttribute('data-front', 'next');
  } else {
    meta?.remove();
    document.documentElement.removeAttribute('data-front');
  }
}

test('t3-bridge: parseT3StatusForMode gates settings strictly on explicit modes.includes("settings")', async () => {
  const { parseT3StatusForMode } = await server.ssrLoadModule('/src/v2/next/menu/code/t3-bridge.ts');

  assert.deepEqual(parseT3StatusForMode({ enabled: true, ready: true }, 'settings'), { status: 'off' });
  assert.deepEqual(parseT3StatusForMode({ enabled: true, ready: true, basePath: '/t3', modes: ['code'] }, 'settings'), { status: 'off' });
  assert.deepEqual(parseT3StatusForMode({ enabled: true, ready: true, basePath: '/t3', modes: ['code', 'chat'] }, 'settings'), { status: 'off' });
  assert.deepEqual(parseT3StatusForMode({ enabled: false, ready: true, basePath: '/t3', modes: ['code', 'chat', 'settings'] }, 'settings'), { status: 'off' });
  assert.deepEqual(parseT3StatusForMode({ enabled: true, ready: true, basePath: '/t3/diary', modes: ['code', 'chat', 'settings'] }, 'settings'), { status: 'error' });
  assert.deepEqual(parseT3StatusForMode({ enabled: true, ready: true, basePath: '/t3/journal', modes: ['code', 'chat', 'settings'] }, 'settings'), { status: 'error' });
  assert.deepEqual(parseT3StatusForMode({ enabled: true, ready: true, basePath: '//evil.example/t3', modes: ['code', 'chat', 'settings'] }, 'settings'), { status: 'error' });
  assert.deepEqual(
    parseT3StatusForMode({ enabled: true, ready: false, basePath: '/t3', modes: ['code', 'chat', 'settings'] }, 'settings'),
    { status: 'not-ready', basePath: '/t3', authMode: undefined, modes: ['code', 'chat', 'settings'] },
  );
  assert.deepEqual(
    parseT3StatusForMode({ enabled: true, ready: true, basePath: '/t3', authMode: 'noevia-session', modes: ['code', 'chat', 'settings'] }, 'settings'),
    { status: 'ready', basePath: '/t3', authMode: 'noevia-session', modes: ['code', 'chat', 'settings'] },
  );
  assert.deepEqual(parseT3StatusForMode(null, 'settings'), { status: 'off' });
});

test('t3-bridge: t3SettingsSectionForPage allows ONLY closed harness list and rejects all Noevia-exclusive & Diary panes', async () => {
  const { T3_SETTINGS_SECTIONS, t3SettingsSectionForPage } = await server.ssrLoadModule('/src/v2/next/menu/code/t3-bridge.ts');

  assert.deepEqual([...T3_SETTINGS_SECTIONS], [
    'providers', 'models', 'ai', 'schedules', 'notices', 'usage', 'environments', 'agent', 'integrations', 'engine',
  ]);

  // Harness-backed pages & routes.
  assert.equal(t3SettingsSectionForPage('Providers'), 'providers');
  assert.equal(t3SettingsSectionForPage('Providers', 'providers'), 'providers');
  assert.equal(t3SettingsSectionForPage('Providers', 'api-providers'), 'providers');
  assert.equal(t3SettingsSectionForPage('Providers', 'agent-providers'), 'providers');
  assert.equal(t3SettingsSectionForPage('Providers', 'providers#api-providers'), 'providers');
  assert.equal(t3SettingsSectionForPage('Engine'), 'engine');
  assert.equal(t3SettingsSectionForPage('Engine', 'models'), 'models');
  assert.equal(t3SettingsSectionForPage('Engine', 'engine#models'), 'models');
  assert.equal(t3SettingsSectionForPage('Engine', 'ai'), 'ai');
  assert.equal(t3SettingsSectionForPage('Engine', 'engine#ai'), 'ai');
  assert.equal(t3SettingsSectionForPage('Engine', 'engine#usage'), 'usage');
  assert.equal(t3SettingsSectionForPage('Engine', 'usage'), 'usage');
  assert.equal(t3SettingsSectionForPage('Agent'), 'agent');
  assert.equal(t3SettingsSectionForPage('Agent', 'schedules'), 'schedules');
  assert.equal(t3SettingsSectionForPage('Environments', 'schedules'), 'schedules');
  assert.equal(t3SettingsSectionForPage('About', 'notices'), 'notices');
  assert.equal(t3SettingsSectionForPage('Integrations'), 'integrations');
  assert.equal(t3SettingsSectionForPage('Environments'), 'environments');
  assert.equal(t3SettingsSectionForPage('Environments', 'workspaces'), 'environments');
  // Mobile mixed groups with explicit harness fragments.
  assert.equal(t3SettingsSectionForPage('', 'accounts-ai#providers'), 'providers');
  assert.equal(t3SettingsSectionForPage('', 'accounts-ai#engine'), 'engine');
  assert.equal(t3SettingsSectionForPage('', 'accounts-ai#usage'), 'usage');
  assert.equal(t3SettingsSectionForPage('', 'agents-automation#agent'), 'agent');
  assert.equal(t3SettingsSectionForPage('', 'system#notices'), 'notices');

  // ALL Noevia-exclusive panes, mixed bare groups, unknown strings, and Diary/encoded variants MUST return null.
  for (const excluded of [
    'Appearance', 'Layout', 'Mods', 'Account', 'Privacy', 'Constitution',
    'Your data', 'Backups', 'Archive', 'Members', 'Devices', 'Service tokens',
    'Web address', 'Mail', 'General', 'Keybindings', 'About', 'Assistant', 'Memory',
    'Diary', 'diary', 'journal', 'Notes to check', 'unknown', '../providers', 'providers?x=1',
  ]) {
    assert.equal(t3SettingsSectionForPage(excluded), null, `expected null for page=${JSON.stringify(excluded)}`);
  }

  for (const [pg, sub] of [
    ['About', 'about'],
    ['Privacy', 'privacy'],
    ['Account', 'account'],
    ['Providers', 'account'],
    ['Providers', 'providers#account'],
    ['Providers', 'providers#diary'],
    ['Providers', 'providers#%64iary'],
    ['Providers', 'providers#%2564iary'],
    ['Engine', 'engine#diary'],
    ['Engine', 'engine#journal'],
    ['Engine', 'engine#notes-to-check'],
    ['', 'accounts-ai'],
    ['', 'accounts-ai#account'],
    ['', 'accounts-ai#mail'],
    ['', 'appearance'],
    ['', 'privacy-data'],
    ['', 'system'],
    ['', 'system#about'],
    ['', 'chat-assistant'],
  ]) {
    assert.equal(t3SettingsSectionForPage(pg, sub), null, `expected null for (${JSON.stringify(pg)}, ${JSON.stringify(sub)})`);
  }
});

test('t3-bridge: t3SettingsFrameUrl enforces safeT3BasePath, closed section allowlist, and zero Diary/traversal', async () => {
  const { t3SettingsFrameUrl } = await server.ssrLoadModule('/src/v2/next/menu/code/t3-bridge.ts');
  assert.equal(t3SettingsFrameUrl('/t3'), '/t3/settings?embed=noevia');
  assert.equal(t3SettingsFrameUrl('/t3/'), '/t3/settings?embed=noevia');
  assert.equal(t3SettingsFrameUrl('/t3', 'providers'), '/t3/settings?embed=noevia&section=providers');
  assert.equal(t3SettingsFrameUrl('/t3', 'schedules'), '/t3/settings?embed=noevia&section=schedules');
  assert.equal(t3SettingsFrameUrl('/t3', 'models'), '/t3/settings?embed=noevia&section=models');
  assert.equal(t3SettingsFrameUrl('/t3', 'notices'), '/t3/settings?embed=noevia&section=notices');
  assert.equal(t3SettingsFrameUrl('/t3', 'usage'), '/t3/settings?embed=noevia&section=usage');

  for (const badBase of [
    '', '/', '//evil.example/t3', 'https://evil.example/t3', 'javascript:alert(1)',
    '/t3/diary', '/t3/journal', '/t3/Notes-to-check', '/t3/100%', '/t3/%2f/evil',
    '/t3/%252f/evil', '/t3//sub', '/t3/../diary', '/t3\\evil', '/t3?a=1', '/t3#h',
  ]) {
    assert.equal(t3SettingsFrameUrl(badBase, 'providers'), null, `expected reject for base=${JSON.stringify(badBase)}`);
  }

  for (const badSection of [
    'privacy', 'diary', 'account', 'appearance', '../diary', '%64iary',
    'providers&evil=1', 'providers#x', 'unknown', '',
  ]) {
    assert.equal(t3SettingsFrameUrl('/t3', badSection), null, `expected reject for section=${JSON.stringify(badSection)}`);
  }
});

test('T3SettingsHost: OFF, code+chat only, and 404 render fallback with 0 iframe', async () => {
  for (const scenario of ['disabled', 'code-chat-only', '404']) {
    const handler = (rel) => {
      if (rel === '/api/t3/status') {
        if (scenario === 'disabled') return { enabled: false, ready: false, basePath: '/t3', modes: [] };
        if (scenario === 'code-chat-only') return { enabled: true, ready: true, basePath: '/t3', modes: ['code', 'chat'] };
        return jsonRes({ error: 'not found' }, 404);
      }
      return undefined;
    };
    await withDom(server, { role: 'admin', hash: '#/settings/providers', handler }, async (d) => {
      await mountSettingsHost(d, {
        section: 'providers',
        pageTitle: 'Providers',
        fallback: d.React.createElement('div', { 'data-native-stub': '' }, 'Native Providers'),
        active: true,
      });
      await d.waitFor(() => d.q('[data-native-stub]'), { what: `${scenario} native fallback` });
      await new Promise((r) => setTimeout(r, 30));
      assert.equal(d.q('[data-t3-settings-frame]'), null, `${scenario}: no iframe`);
      assert.equal(d.q('[data-t3-settings-state]'), null, `${scenario}: no error card`);
    });
  }
});

test('T3SettingsHost: ready mounts iframe, fallback toggles cleanly, and Use unified settings restores iframe', async () => {
  const handler = (rel) => {
    if (rel === '/api/t3/status') {
      return { enabled: true, ready: true, basePath: '/t3', authMode: 'noevia-session', modes: ['code', 'chat', 'settings'] };
    }
    return undefined;
  };
  await withDom(server, { role: 'admin', hash: '#/settings/providers', handler }, async (d) => {
    await mountSettingsHost(d, {
      section: 'providers',
      pageTitle: 'Providers',
      fallback: d.React.createElement('div', { 'data-native-stub': '' }, 'Native Providers'),
      active: true,
    });
    await d.waitFor(() => d.q('[data-t3-settings-frame]'), { what: 'settings iframe' });
    assert.equal(d.q('[data-t3-settings-frame]').getAttribute('src'), '/t3/settings?embed=noevia&section=providers');
    assert.equal(d.q('[data-native-stub]'), null);

    await d.click(d.q('[data-t3-settings-fallback-btn]'));
    await d.waitFor(() => d.q('[data-native-stub]'), { what: 'fallback rendered' });
    assert.equal(d.q('[data-t3-settings-frame]'), null);
    assert.ok(d.q('[data-t3-settings-use-unified]'));

    await d.click(d.q('[data-t3-settings-use-unified]'));
    await d.waitFor(() => d.q('[data-t3-settings-frame]'), { what: 'restored iframe' });
    assert.equal(d.q('[data-t3-settings-frame]').getAttribute('src'), '/t3/settings?embed=noevia&section=providers');
  });
});

test('T3SettingsHost: stopped (ready:false), 401, and 503 show honest card with Retry + fallback (never blank)', async () => {
  let mode = 'not-ready';
  const handler = (rel) => {
    if (rel === '/api/t3/status') {
      if (mode === 'not-ready') return { enabled: true, ready: false, basePath: '/t3', modes: ['code', 'chat', 'settings'] };
      if (mode === '401') return jsonRes({ error: 'unauthorized' }, 401);
      if (mode === '503') return jsonRes({ error: 'unavailable' }, 503);
      return { enabled: true, ready: true, basePath: '/t3', authMode: 'noevia-session', modes: ['code', 'chat', 'settings'] };
    }
    return undefined;
  };
  await withDom(server, { role: 'admin', hash: '#/settings/schedules', handler }, async (d) => {
    await mountSettingsHost(d, {
      section: 'schedules',
      pageTitle: 'Agent',
      fallback: d.React.createElement('div', { 'data-native-stub': '' }, 'Native Agent'),
      active: true,
    });
    await d.waitFor(() => d.q('[data-t3-settings-state="not-ready"]'), { what: 'not-ready card' });
    assert.ok(d.q('[data-t3-settings-retry]'));
    assert.ok(d.q('[data-t3-settings-fallback-btn]'));

    mode = '401';
    await d.click(d.q('[data-t3-settings-retry]'));
    await d.waitFor(() => d.q('[data-t3-settings-state="auth-required"]'), { what: 'auth-required card' });

    mode = '503';
    await d.click(d.q('[data-t3-settings-retry]'));
    await d.waitFor(() => d.q('[data-t3-settings-state="error"]'), { what: '503 error card' });

    mode = 'ready';
    await d.click(d.q('[data-t3-settings-retry]'));
    await d.waitFor(() => d.q('[data-t3-settings-frame]'), { what: 'recovered iframe' });
    assert.equal(d.q('[data-t3-settings-frame]').getAttribute('src'), '/t3/settings?embed=noevia&section=schedules');
  });
});

test('SettingsPage: mounts iframe for providers/schedules/models/notices when modes includes settings', async () => {
  for (const [hash, expectedSection] of [
    ['#/settings/providers', 'providers'],
    ['#/settings/schedules', 'schedules'],
    ['#/settings/models', 'models'],
    ['#/settings/notices', 'notices'],
  ]) {
    const handler = (rel) => {
      if (rel === '/api/features') return { flags: { nextPage: true, tryNew: true } };
      if (rel === '/api/t3/status') {
        return { enabled: true, ready: true, basePath: '/t3', authMode: 'noevia-session', modes: ['code', 'chat', 'settings'] };
      }
      return undefined;
    };
    await withDom(server, { role: 'admin', hash, handler }, async (d) => {
      setNextFront(true);
      try {
        await mountSettingsPage(d);
        await d.waitFor(() => d.q('[data-t3-settings-frame]'), { what: `${hash} iframe` });
        assert.equal(
          d.q('[data-t3-settings-frame]').getAttribute('src'),
          `/t3/settings?embed=noevia&section=${expectedSection}`,
          `${hash} src`,
        );
      } finally {
        setNextFront(false);
      }
    });
  }
});

test('SettingsPage: Noevia-exclusive panes make ZERO /api/t3/status fetch and mount ZERO iframe', async () => {
  for (const hash of [
    '#/settings/appearance',
    '#/settings/privacy',
    '#/settings/your-data',
    '#/settings/account',
    '#/settings/about',
  ]) {
    let statusCalls = 0;
    const handler = (rel) => {
      if (rel === '/api/features') return { flags: { nextPage: true, tryNew: true } };
      if (rel === '/api/t3/status') {
        statusCalls += 1;
        return { enabled: true, ready: true, basePath: '/t3', authMode: 'noevia-session', modes: ['code', 'chat', 'settings'] };
      }
      return undefined;
    };
    await withDom(server, { role: 'admin', hash, handler }, async (d) => {
      setNextFront(true);
      try {
        await mountSettingsPage(d);
        await d.waitFor(() => d.q('[data-settings-page]'), { what: `${hash} settings page` });
        await new Promise((r) => setTimeout(r, 40));
        assert.equal(statusCalls, 0, `${hash}: expected 0 /api/t3/status calls`);
        assert.equal(d.q('[data-t3-settings-frame]'), null, `${hash}: expected 0 iframe`);
      } finally {
        setNextFront(false);
      }
    });
  }
});

test('NextChatGround: occluded behind Settings overlay makes ZERO /api/t3/status fetch until unoccluded', async () => {
  let statusCalls = 0;
  const handler = (rel) => {
    if (rel === '/api/workspace') return { projects: [], freeChats: [] };
    if (rel === '/api/t3/status') {
      statusCalls += 1;
      return { enabled: true, ready: true, basePath: '/t3', authMode: 'noevia-session', modes: ['code', 'chat', 'settings'] };
    }
    return undefined;
  };
  await withDom(server, { role: 'admin', hash: '#/chat', handler }, async (d) => {
    (await d.ssr('/src/shared/request-cache.ts')).clearRequestCache();
    const { NextChatGround } = await d.ssr('/src/v2/next/rooms/ChatSky.tsx');
    const { SurfaceOccludedContext } = await d.ssr('/src/v2/shell/surface-occluded.ts');
    const { WorkspaceProvider } = await d.ssr('/src/v2/data/workspace.tsx');
    const { UnfinishedProvider } = await d.ssr('/src/v2/lib/unfinished.tsx');
    const E = d.React.createElement;
    await d.mount(
      E(
        SurfaceOccludedContext.Provider,
        { value: true },
        E(
          UnfinishedProvider,
          null,
          E(WorkspaceProvider, null, E(NextChatGround, null, E('div', { 'data-bg-stub': '' }, 'Chat'))),
        ),
      ),
    );
    await new Promise((r) => setTimeout(r, 40));
    assert.equal(statusCalls, 0, 'occluded NextChatGround must not fetch /api/t3/status');
    assert.equal(d.q('[data-t3-chat-frame]'), null, 'occluded NextChatGround must not mount chat iframe');
  });
});

test('all 10 settings locales cover settings.unified.* keys and CSS has zero literal colors or IACVT box-shadow', () => {
  const enGb = read('src/v2/i18n/settings/en-GB.ts');
  const enUs = read('src/v2/i18n/settings/en-US.ts');
  assert.match(enUs, /from '\.\/en-GB'/);
  const keys = [...enGb.matchAll(/"(settings\.unified\.[^"]+)":/g)].map((m) => m[1]);
  for (const req of [
    'settings.unified.frameTitle',
    'settings.unified.fallbackBtn',
    'settings.unified.useUnifiedBtn',
    'settings.unified.fallbackBanner',
    'settings.unified.loading',
    'settings.unified.starting',
    'settings.unified.unavailable',
    'settings.unified.authRequired',
    'settings.unified.retry',
  ]) {
    assert.ok(keys.includes(req), `en-GB missing ${req}`);
  }
  for (const loc of ['de-DE', 'es-ES', 'fr-FR', 'it-IT', 'nb-NO', 'nl-NL', 'pt-BR', 'sv-SE']) {
    const body = read(`src/v2/i18n/settings/${loc}.ts`);
    for (const k of keys) assert.ok(body.includes(`"${k}":`), `${loc} missing ${k}`);
  }

  const css = read('src/v2/shell/t3-settings-host.css');
  assert.doesNotMatch(css, /#[0-9a-fA-F]{3,8}\b|\brgba?\(|\bhsla?\(|\boklch\(/, 'no literal colors');
  assert.doesNotMatch(css, /box-shadow\s*:/, 'no IACVT composed box-shadow');
  assert.match(css, /min-height:\s*max\(44px,\s*var\(--tap/);
  assert.match(css, /forced-colors:\s*active/);
  assert.match(css, /outline:\s*2px solid CanvasText/);
  assert.match(css, /outline-offset:\s*-2px/);
});
