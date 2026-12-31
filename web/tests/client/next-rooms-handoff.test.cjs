'use strict';
// Contract checks for /next rooms handoff (SIDE-ROOMS-CONTRACT.md):
// ModelChatList, NextSettingsSection (headless Settings section), and static CSS guardrails.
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

async function mountModelChatList(d, props = {}) {
  (await d.ssr('/src/shared/request-cache.ts')).clearRequestCache();
  const { ModelChatList } = await d.ssr('/src/v2/next/rooms/ModelChatList.tsx');
  const { WorkspaceProvider } = await d.ssr('/src/v2/data/workspace.tsx');
  const { AgentsAvailabilityProvider } = await d.ssr('/src/v2/data/agents-availability.tsx');
  const { AiAvailabilityProvider } = await d.ssr('/src/v2/data/ai-availability.tsx');
  const { AreasProvider } = await d.ssr('/src/v2/data/areas.tsx');
  const { UnfinishedProvider } = await d.ssr('/src/v2/lib/unfinished.tsx');
  const E = d.React.createElement;
  await d.mount(
    E(UnfinishedProvider, null,
      E(WorkspaceProvider, null,
        E(AgentsAvailabilityProvider, null,
          E(AiAvailabilityProvider, null,
            E(AreasProvider, null,
              E(ModelChatList, props)))))),
  );
}

test('ModelChatList keeps SIDE-LINES data-next-line IDs, groups chats by day, filters by query, and never calls Diary', async () => {
  const now = Date.now();
  const day = 86_400_000;
  const seenUrls = [];
  const handler = (rel) => {
    seenUrls.push(rel);
    if (rel === '/api/workspace') {
      return {
        projects: [{ id: 'p1', name: 'Garden', chats: [] }],
        freeChats: [
          { id: 'c-pin', title: 'Pinned seeds', pinned: true, updatedAt: now - 5 * day, createdAt: 1 },
          { id: 'c-today', title: 'Soil notes', updatedAt: now - 1000, createdAt: 1 },
          { id: 'c-yest', title: 'Fence plan', updatedAt: now - day - 1000, createdAt: 1 },
          { id: 'c-old', title: 'Winter compost', updatedAt: now - 4 * day, createdAt: 1 },
          { id: 'c-arch', title: 'Hidden archive', archived: true, updatedAt: now, createdAt: 1 },
        ],
      };
    }
    if (rel === '/api/features') return { flags: { spaces: true, assistants: true, diary: true }, features: [] };
    if (rel === '/api/spaces') return { revision: 1, spaces: [] };
    if (rel === '/api/specialists') return { revision: 1, specialists: [] };
    return undefined;
  };
  let navigated = 0;
  const apps = [{ id: 'notes-app', name: 'Notes app', href: '#/apps/notes' }];
  await withDom(server, { role: 'admin', hash: '#/chat/c-today', handler }, async (d) => {
    await mountModelChatList(d, { activeChatId: 'c-today', apps, onNavigate: () => { navigated += 1; } });
    await d.waitFor(() => d.q('[data-next-chat-item="c-today"]'), { what: 'today chat row' });
    assert.ok(d.q('[data-next-line="model"]'), 'new chat line keeps data-next-line="model"');
    assert.ok(d.q('[data-next-line="models"]'), 'models line keeps data-next-line="models"');
    assert.equal(d.q('[data-next-line="models"]').getAttribute('href'), '#/engine');
    assert.ok(d.q('[data-next-line="app:notes-app"]'), 'configured app row is included');
    assert.equal(d.q('[data-next-chat-item="c-today"]').getAttribute('aria-current'), 'page');
    assert.equal(d.q('[data-next-chat-item="c-arch"]'), null, 'archived chat stays out');
    assert.ok(d.q('[data-next-chat-item="c-pin"]'));
    assert.ok(d.q('[data-next-chat-item="c-yest"]'));
    assert.ok(d.q('[data-next-chat-item="c-old"]'));
    assert.equal(seenUrls.some((u) => u.startsWith('/api/diary')), false, 'never touches Diary');

    await d.click(d.q('[data-next-chat-item="c-pin"]'));
    assert.equal(navigated, 1, 'onNavigate fires on row press');
  });

  await withDom(server, { role: 'admin', hash: '#/chat', handler }, async (d) => {
    await mountModelChatList(d, { query: 'soil' });
    await d.waitFor(() => d.q('[data-next-chat-item="c-today"]'), { what: 'filtered chat' });
    assert.equal(d.q('[data-next-chat-item="c-pin"]'), null);
    assert.equal(d.q('[data-next-chat-item="c-old"]'), null);
  });
});

test('NextSettingsSection renders headless active section with no internal sidebar, search bar, or phone group list', async () => {
  const handler = (rel) => {
    if (rel === '/api/features') return { flags: {}, features: [] };
    if (rel === '/api/account/preferences') return { sendKey: 'enter', locale: 'en-GB', notifications: {}, setupDone: [], tools: { personal: [], off: [] } };
    return undefined;
  };
  await withDom(server, { role: 'admin', hash: '#/settings/about', handler }, async (d) => {
    const { NextSettingsSection } = await d.ssr('/src/v2/next/rooms/SettingsSection.tsx');
    const { useTheme } = await d.ssr('/src/v2/shell/theme.ts');
    const { useLayout } = await d.ssr('/src/v2/shell/layout.ts');
    const Host = () => d.React.createElement(NextSettingsSection, { themeState: useTheme(), layoutState: useLayout(), onResetUi() {} });
    await d.mount(d.React.createElement(Host));
    await d.waitFor(() => d.q('[data-settings-page].settings-headless'), { what: 'headless settings container' });
    assert.equal(d.q('[data-settings-search]'), null, 'internal search bar is omitted in headless mode');
    assert.equal(d.q('.snav'), null, 'internal sidebar is omitted in headless mode');
    assert.equal(d.q('.snav-list'), null, 'phone 6-group list is omitted in headless mode');
    assert.ok(d.q('[data-settings-section="about"]'), 'active section still renders at its route');
  });
});

test('rooms CSS keeps Account/passkey/two-step strictly colours-only and excludes ModelsHome and Allow cards', () => {
  const settingsCss = read('src/v2/next/rooms/settings.css');
  const workspaceCss = read('src/v2/next/rooms/workspace.css');
  assert.equal(workspaceCss.includes('data-models-home'), false, 'ModelsHome is not restyled in workspace.css');
  assert.match(workspaceCss, /\.text-fg-muted:not\(\[data-approval\] \*\)/);
  assert.match(workspaceCss, /:is\(\.border-border, \.border-t\):not\(\[data-approval\] \*\)/);
  assert.match(workspaceCss, /button\.bg-brand:disabled:not\(\[data-approval\] \*, \[data-testid="specialist-run-interrupt"\] \*\)/);
  assert.match(workspaceCss, /opacity:\s*1;[\s\S]*?color:\s*var\(--text-muted\)/);
  assert.match(workspaceCss, /@media not \(forced-colors: active\)[\s\S]*?::selection/);
  assert.match(settingsCss, /\.snav-list \.snav-group > button[\s\S]*?background:\s*transparent/);
  assert.match(settingsCss, /\.snav-list \.snav-group > button \+ button::before[\s\S]*?content:\s*none/);
  assert.match(settingsCss, /\.sbody-head h1[\s\S]*?clip-path:\s*inset\(50%\)/);
  assert.match(settingsCss, /button\.bg-brand:disabled[\s\S]*?opacity:\s*1/);

  // Every rule targeting account or privacy-data directly (without :not(...)) may only set colour properties.
  const blocks = [...settingsCss.matchAll(/([^{}]+)\{([^{}]+)\}/g)];
  let seenAccountRule = 0;
  for (const [, rawSel, rawBody] of blocks) {
    const sel = rawSel.trim();
    const targetsAccount = sel.includes('[data-settings-section="account"]') || sel.includes('[data-settings-section="privacy-data"]');
    const isExcluded = sel.includes(':not([data-settings-section="account"]') || sel.includes(':not(:has([data-settings-section="account"]');
    if (!targetsAccount || isExcluded) continue;
    seenAccountRule += 1;
    assert.doesNotMatch(
      rawBody,
      /\b(border|border-radius|padding|margin|min-height|height|width|display|grid|flex|font-size|font-family|box-shadow|gap)\s*:/,
      `Account/privacy-data rule must stay colours-only: ${sel}`,
    );
  }
  assert.ok(seenAccountRule >= 2, 'expected colours-only rules for account/privacy-data');
});
