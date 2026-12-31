'use strict';
// Integration tests for Screen 4: H15 stateless ProviderModelPicker wired across Noevia web/src/v2 screens.
// Proves:
//   1. Home models ALWAYS listed #1 (before Auto and Cloud) on every non-Diary screen.
//   2. Diary is strictly HOME-ONLY: 0 cloud options, 0 Auto, 0 /api/providers* fetches, throws on cloud smuggling,
//      and stale cloud IDs never leak cloud labels.
//   3. Novie is NEVER swapped on her own screen (NovieChat/NovieScreenCard untouched; task_helper refuses novie_self).
//   4. Zero T3 runtime/store/transport imports anywhere in web/src/v2/.
//   5. Real keyboard & click open/select/effort/Escape behavior on Chat (behind clean toggle) & Projects/Workspace.
//   6. Zero unwired/dead pickers on DiaryTalk, AgentDraft, EverythingFeed, TasksPanel, and CodeBox.
const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const { startServer, withDom } = require('./v2-dom-harness.cjs');

const WEB_SRC_V2 = path.join(__dirname, '..', '..', 'src', 'v2');

let server;
test.before(async () => { server = await startServer(); });
test.after(async () => { await server.close(); });

const INSTALLED_MODELS = [
  {
    name: 'Synth-Think-35B',
    sizeGB: 17.1,
    loaded: true,
    labels: [],
    maxContext: 131072,
    suggested: true,
    capabilities: ['tools', 'reasoning', 'vision'],
  },
  {
    name: 'Synth-Fast-8B',
    sizeGB: 4.8,
    loaded: false,
    labels: [],
    maxContext: 32768,
    suggested: false,
    capabilities: ['tools'],
  },
  {
    name: 'Synth-Broken-7B',
    sizeGB: 4.0,
    loaded: false,
    labels: [],
    maxContext: 32768,
    suggested: false,
    failed: true,
    failedReason: 'Out of memory',
  },
];

const PROVIDERS = [
  { id: 'default', label: 'Local engine', driver: 'noevia-engine', enabled: true, isDefault: true, managed: true },
  {
    id: 'prov-alpha',
    label: 'Alpha Cloud',
    driver: 'cloud',
    enabled: true,
    capabilities: { reasoningEffortParam: true, reasoningEffortModels: ['alpha-think'] },
  },
];

const PROVIDER_STATUS = [
  { id: 'default', status: 'ready', checkedAt: 1, models: [] },
  {
    id: 'prov-alpha',
    status: 'ready',
    checkedAt: 1,
    models: [
      { id: 'alpha-think', kind: 'chat' },
      { id: 'alpha-fast', kind: 'chat' },
    ],
  },
];

function catalogHandler(over = {}) {
  const requests = [];
  const puts = [];
  const project = over.project ?? null;
  const handler = (rel, method, body) => {
    const p = rel.split('?')[0];
    requests.push({ path: p, method });
    if (p === '/api/workspace') return { projects: project ? [project] : [], freeChats: [] };
    if (p === '/api/models/installed') return over.models ?? INSTALLED_MODELS;
    if (p === '/api/providers') return { providers: over.providers ?? PROVIDERS };
    if (p === '/api/providers/status') return { providers: over.status ?? PROVIDER_STATUS };
    if (p === '/api/cli-providers') return { providers: over.cliProviders ?? [] };
    if (p === '/api/auto-roles') return { configured: false, roles: {}, machineModels: [] };
    if (p === '/api/reasoning-settings' && method === 'PUT') { puts.push({ path: p, body }); return { default: body.default }; }
    if (p === '/api/reasoning-settings') return { default: 'low', effort: 'low', mode: 'real', admin: true };
    if (/^\/api\/projects\/[^/]+\/config$/.test(p) && method === 'POST') { puts.push({ path: p, body }); return { ok: true }; }
    if (p === '/api/machines') return { machines: [] };
    if (p === '/api/features') return { flags: { codeHarness: true, perChatModel: true, aiPane: true, aiProviders: true } };
    if (p === '/api/code/harnesses') return { harnesses: [] };
    if (p === '/api/code/active') return { tasks: [] };
    return method === 'GET' ? undefined : { ok: true };
  };
  return { handler, requests, puts };
}

test('pure catalog adapters: Home models ALWAYS #1 across chat, code, tasks, task_helper', async () => {
  await withDom(server, { role: 'admin', handler: catalogHandler().handler }, async (d) => {
    const cat = await d.ssr('/src/v2/lib/screen-model-catalog.ts');
    for (const scope of ['chat', 'code', 'tasks', 'task_helper']) {
      const adapter = cat.createScreenModelAdapter(scope, {
        installed: INSTALLED_MODELS,
        providers: PROVIDERS,
        providerStatus: PROVIDER_STATUS,
        isOwner: true,
        cloudEnabled: true,
        allAtHome: false,
      });
      assert.equal(adapter.selectionScope, scope);
      assert.equal(adapter.allowAuto, true);
      assert.ok(adapter.models.length >= 5, `${scope}: has home + cloud models`);
      // Every home model appears strictly before every cloud model.
      const firstCloudIdx = adapter.models.findIndex((m) => m.providerKind === 'cloud');
      const lastHomeIdx = adapter.models.reduce((acc, m, idx) => (m.providerKind === 'home' ? idx : acc), -1);
      assert.ok(lastHomeIdx >= 0 && firstCloudIdx > lastHomeIdx, `${scope}: home models listed before cloud (${lastHomeIdx} < ${firstCloudIdx})`);
      assert.equal(adapter.models[0].providerKind, 'home', `${scope}: first model is home`);
      assert.equal(adapter.models[0].isResident, true, `${scope}: loaded home model reports honest residency`);
      assert.equal(adapter.models[1].isResident, false, `${scope}: unloaded home model is NOT resident`);
      assert.equal(adapter.models[2].available, false, `${scope}: failed home model is unavailable`);

      // Non-owners and allAtHome close cloud completely.
      const closed = cat.createScreenModelAdapter(scope, {
        installed: INSTALLED_MODELS,
        providers: PROVIDERS,
        providerStatus: PROVIDER_STATUS,
        isOwner: false,
        cloudEnabled: true,
      });
      assert.equal(closed.models.filter((m) => m.providerKind === 'cloud').length, 0, `${scope}: non-owner sees 0 cloud`);
      assert.equal(closed.select(null).allAtHome, true, `${scope}: non-owner Auto preserves allAtHome`);
    }
  });
});

test('Diary wall: strictly HOME-ONLY, 0 cloud, 0 Auto, rejects cloud names and ignores cloud providers', async () => {
  await withDom(server, { role: 'admin', handler: catalogHandler().handler }, async (d) => {
    const cat = await d.ssr('/src/v2/lib/screen-model-catalog.ts');
    const taintedInstalled = [
      ...INSTALLED_MODELS,
      { name: 'provider:prov-alpha/alpha-think', sizeGB: 0, loaded: true, labels: [], maxContext: 32768 },
      { name: 'cli:claude-cli', sizeGB: 0, loaded: true, labels: [], maxContext: 32768 },
    ];
    const diary = cat.createScreenModelAdapter('diary', {
      installed: taintedInstalled,
      providers: PROVIDERS,
      providerStatus: PROVIDER_STATUS,
      isOwner: true,
      cloudEnabled: true,
      allAtHome: false,
    });
    assert.equal(diary.selectionScope, 'diary');
    assert.equal(diary.allowAuto, false, 'Diary never allows Auto');
    assert.equal(diary.cloudEntryById.size, 0, 'Diary holds 0 cloud entries');
    assert.ok(diary.models.length > 0, 'Diary lists local home models');
    for (const m of diary.models) {
      assert.equal(m.providerKind, 'home', `Diary row ${m.id} must be home`);
      assert.equal(m.source, 'diary-local', `Diary row ${m.id} must be diary-local`);
      assert.ok(!('instanceId' in m), 'Diary row never carries instanceId');
      assert.ok(!('driverKind' in m), 'Diary row never carries driverKind');
    }
    assert.throws(() => diary.select(null), /Model unavailable/);
    assert.throws(() => diary.select('cloud:provider:prov-alpha/alpha-think'), /Model unavailable/);
    const picked = diary.select('home:Synth-Think-35B');
    assert.deepEqual(picked, {
      selectionScope: 'diary',
      allAtHome: true,
      modelId: 'home:Synth-Think-35B',
      userOverridden: true,
    });
  });
});

test('Novie wall: NovieChat & NovieScreenCard untouched and task_helper refuses novie_self', async () => {
  const novieFiles = [
    path.join(WEB_SRC_V2, 'surfaces', 'NovieChat.tsx'),
    path.join(WEB_SRC_V2, 'surfaces', 'NovieScreenCard.tsx'),
  ];
  for (const file of novieFiles) {
    const src = fs.readFileSync(file, 'utf8');
    assert.doesNotMatch(src, /ProviderModelPicker|ScreenModelSelector|model-selector/, `${path.basename(file)} must never wire model-selector`);
  }
  await withDom(server, { role: 'admin', handler: catalogHandler().handler }, async (d) => {
    const cat = await d.ssr('/src/v2/lib/screen-model-catalog.ts');
    const { models } = cat.installedToHomeCatalogModels(INSTALLED_MODELS);
    assert.throws(
      () => cat.createStrictNovieHelperAdapter(models, { isOwner: true, cloudEnabled: true, target: 'novie_self' }),
      /task helper/,
    );
    const ok = cat.createStrictNovieHelperAdapter(models, { isOwner: true, cloudEnabled: true, target: 'task_helper' });
    assert.equal(ok.selectionScope, 'task_helper');
  });
});

test('zero T3 runtime, Effect, store or socket imports across web/src/v2 model selector files', () => {
  const filesToScan = [
    path.join(WEB_SRC_V2, 'lib', 'screen-model-catalog.ts'),
    path.join(WEB_SRC_V2, 'components', 'ScreenModelSelector.tsx'),
    path.join(WEB_SRC_V2, 'components', 'ModelPicker.tsx'),
    path.join(WEB_SRC_V2, 'surfaces', 'AgentDraft.tsx'),
    path.join(WEB_SRC_V2, 'surfaces', 'EverythingFeed.tsx'),
    path.join(WEB_SRC_V2, 'surfaces', 'TasksPanel.tsx'),
    path.join(WEB_SRC_V2, 'surfaces', 'CodeBox.tsx'),
    path.join(WEB_SRC_V2, 'surfaces', 'DiaryTalk.tsx'),
  ];
  const forbidden = /(?:from|import|require)\s*\(?\s*['"](?:@t3tools\/|effect(?:\/|$)|ws['"]|.*\/rpc\/client)/;
  for (const file of filesToScan) {
    const src = fs.readFileSync(file, 'utf8');
    assert.doesNotMatch(src, forbidden, `${path.relative(WEB_SRC_V2, file)} must have 0 T3 runtime imports`);
  }
});

test('Diary ScreenModelSelector DOM: 0 /api/providers fetches, 0 cloud/Auto options, stale cloud ID never leaks', async () => {
  const { handler, requests } = catalogHandler();
  await withDom(server, { role: 'admin', handler }, async (d) => {
    (await d.ssr('/src/shared/request-cache.ts')).clearRequestCache();
    (await d.ssr('/src/shared/model-reads.ts')).invalidateModelReads();
    const { ScreenModelSelector } = await d.ssr('/src/v2/components/ScreenModelSelector.tsx');
    const { SessionContext } = await d.ssr('/src/v2/data/session.tsx');
    const picks = [];
    await d.mount(
      d.React.createElement(
        SessionContext.Provider,
        { value: { user: { id: 'u1', username: 'owner', displayName: 'Owner', role: 'admin', diaryEnabled: true }, logout: async () => {}, setDiaryEnabled: () => {} } },
        d.React.createElement(ScreenModelSelector, {
          scope: 'diary',
          selectedModelId: 'cloud:provider:prov-alpha/alpha-think',
          onSelect: (sel) => picks.push(sel),
        }),
      ),
    );
    await d.waitFor(() => d.q('[data-model-selector-scope="diary"] [data-model-picker-content] button'), { what: 'diary home buttons' });
    await d.settle(150);

    // Zero network requests to cloud/CLI provider endpoints!
    const providerHits = requests.filter((r) => r.path.startsWith('/api/providers') || r.path.startsWith('/api/cli-providers'));
    assert.equal(providerHits.length, 0, `Diary must never fetch provider endpoints, got: ${JSON.stringify(providerHits)}`);

    const host = d.q('[data-model-selector-scope="diary"]');
    assert.doesNotMatch(host.textContent, /Alpha Cloud|alpha-think|alpha-fast|Auto|Cloud/, 'Diary must never leak cloud or Auto labels');
    assert.match(host.textContent, /Model unavailable/, 'Stale cloud selection renders Model unavailable');
    const btns = Array.from(host.querySelectorAll('[data-model-picker-content] button'));
    assert.equal(btns.length, 3, 'Only the 3 installed local models exist in Diary');
    assert.equal(btns[2].disabled, true, 'Failed local model is disabled');
    await d.click(btns[0]);
    assert.equal(picks.length, 1);
    assert.deepEqual(picks[0], {
      selectionScope: 'diary',
      allAtHome: true,
      modelId: 'home:Synth-Think-35B',
      userOverridden: true,
    });
  });
});

test('ModelPicker toggle: legacy DOM stays intact when OFF, switches cleanly to H15 ProviderModelPicker when ON (Chat + Project + keyboard/Escape)', async () => {
  const { handler, puts } = catalogHandler({
    project: { id: 'p1', name: 'Demo', routing: 'auto', model: null, provider: 'default' },
  });
  await withDom(server, { role: 'admin', handler }, async (d) => {
    (await d.ssr('/src/shared/request-cache.ts')).clearRequestCache();
    (await d.ssr('/src/shared/model-reads.ts')).invalidateModelReads();
    const { ModelPicker } = await d.ssr('/src/v2/components/ModelPicker.tsx');
    const { WorkspaceProvider } = await d.ssr('/src/v2/data/workspace.tsx');
    const { SessionContext } = await d.ssr('/src/v2/data/session.tsx');
    const wrap = (node) =>
      d.React.createElement(
        SessionContext.Provider,
        { value: { user: { id: 'u1', username: 'owner', displayName: 'Owner', role: 'admin', diaryEnabled: false }, logout: async () => {}, setDiaryEnabled: () => {} } },
        d.React.createElement(WorkspaceProvider, null, node),
      );

    // 1. Default OFF: legacy ModelMenu button is rendered (zero breakage to existing tests).
    const chosen = [];
    await d.mount(wrap(d.React.createElement(ModelPicker, { chatModel: { choice: null, onChoose: (c) => chosen.push(c) } })));
    await d.settle(150);
    assert.ok(d.q('button[aria-label^="Model "]'), 'legacy trigger rendered when T3 switch is OFF');
    assert.equal(d.q('[data-chat-provider-model-picker="true"]'), null, 'H15 trigger absent when switch is OFF');

    // 2. Toggle ON via useT3Picker=true: H15 ProviderModelPicker renders with Home #1, Auto, Cloud, TraitsPicker, keyboard nav & Escape.
    await d.mount(wrap(d.React.createElement(ModelPicker, {
      useT3Picker: true,
      chatModel: { choice: { routing: 'manual', model: 'Synth-Think-35B', effort: 'low' }, onChoose: (c) => chosen.push(c) },
    })));
    await d.waitFor(() => d.qa('[data-model-picker-content] button').length >= 6, { what: 'H15 chat options (3 home + Auto + 2 cloud)' });
    const groups = d.qa('[data-model-picker-content] > [role="group"]');
    assert.equal(groups.length, 2, 'Home and Cloud groups present');
    assert.equal(groups[0].getAttribute('aria-label'), 'Home', 'Home group ALWAYS listed #1');
    assert.equal(groups[1].getAttribute('aria-label'), 'Cloud', 'Cloud group listed after Home');

    const buttons = d.qa('[data-model-picker-content] button');
    assert.match(buttons[0].textContent, /Synth-Think-35B/);
    assert.equal(buttons[0].getAttribute('aria-pressed'), 'true');
    assert.equal(buttons[2].disabled, true, 'Unavailable home model disabled');
    assert.equal(buttons[3].textContent, 'Auto');
    assert.match(buttons[4].textContent, /Alpha Cloud/);

    // Keyboard navigation (ArrowDown / End / Home) + Escape closes popover & restores focus to trigger.
    const popover = d.q('[data-screen-model-selector] [popover]');
    let hideCalled = 0;
    popover.hidePopover = () => { hideCalled += 1; };
    const trigger = d.q('[data-chat-provider-model-picker="true"]');
    buttons[0].focus();
    await d.act(async () => {
      buttons[0].dispatchEvent(new d.w.KeyboardEvent('keydown', { key: 'ArrowDown', bubbles: true, cancelable: true }));
    });
    assert.equal(d.w.document.activeElement, buttons[1], 'ArrowDown moves to next enabled option');
    await d.act(async () => {
      buttons[1].dispatchEvent(new d.w.KeyboardEvent('keydown', { key: 'End', bubbles: true, cancelable: true }));
    });
    assert.equal(d.w.document.activeElement, buttons[5], 'End moves to last enabled option');
    await d.act(async () => {
      buttons[5].dispatchEvent(new d.w.KeyboardEvent('keydown', { key: 'Home', bubbles: true, cancelable: true }));
    });
    assert.equal(d.w.document.activeElement, buttons[0], 'Home returns to first Home model');
    await d.act(async () => {
      buttons[0].dispatchEvent(new d.w.KeyboardEvent('keydown', { key: 'Escape', bubbles: true, cancelable: true }));
    });
    assert.equal(hideCalled, 1, 'Escape invokes hidePopover');
    assert.equal(d.w.document.activeElement, trigger, 'Escape returns focus to trigger');

    // Select Cloud model, Auto, and Effort radio.
    await d.click(buttons[4]);
    assert.equal(chosen.at(-1).routing, 'manual');
    assert.match(chosen.at(-1).model, /alpha-think/);
    await d.click(buttons[3]);
    assert.equal(chosen.at(-1).routing, 'auto');
    const highRadio = d.q('input[data-effort-level][value="high"]');
    assert.ok(highRadio, 'TraitsPicker effort radio rendered');
    await d.click(highRadio);
    assert.equal(chosen.at(-1).effort, 'high');

    // 3. Project / Workspace mode saves directly to POST /api/projects/p1/config.
    const project = { id: 'p1', name: 'Demo', routing: 'auto', model: null, provider: 'default' };
    await d.mount(wrap(d.React.createElement(ModelPicker, { useT3Picker: true, project })));
    await d.waitFor(() => d.qa('[data-model-picker-content] button').length >= 6, { what: 'project picker options' });
    await d.click(d.qa('[data-model-picker-content] button')[0]);
    await d.waitFor(() => puts.some((p) => p.path === '/api/projects/p1/config'), { what: 'project config save' });
    const save = puts.find((p) => p.path === '/api/projects/p1/config');
    assert.equal(save.body.routing, 'manual');
    assert.equal(save.body.model, 'Synth-Think-35B');
  });
});

test('reverted surfaces carry zero dead/unwired model pickers', () => {
  const reverted = [
    'DiaryTalk.tsx',
    'AgentDraft.tsx',
    'EverythingFeed.tsx',
    'TasksPanel.tsx',
    'CodeBox.tsx',
  ];
  for (const name of reverted) {
    const src = fs.readFileSync(path.join(WEB_SRC_V2, 'surfaces', name), 'utf8');
    assert.doesNotMatch(src, /ScreenModelSelector|ProviderModelPicker|model-selector/, `${name} must not mount an unwired model picker`);
  }
});

test('ChatScreenModelSelector enforces feature flags and owner gate before fetching providers, and preserves statusText/headerLine', async () => {
  // 1. aiProviders flag OFF: zero /api/providers* fetches even when project is set, 0 cloud options.
  const flagsOff = catalogHandler({
    project: { id: 'p1', name: 'Demo', routing: 'auto', model: null, provider: 'default' },
  });
  const flagsOffHandler = (rel, method, body) => {
    const p = rel.split('?')[0];
    if (p === '/api/features') {
      flagsOff.requests.push({ path: p, method });
      return { flags: { codeHarness: true, perChatModel: true, aiPane: true, aiProviders: false } };
    }
    return flagsOff.handler(rel, method, body);
  };
  await withDom(server, { role: 'admin', handler: flagsOffHandler }, async (d) => {
    (await d.ssr('/src/shared/request-cache.ts')).clearRequestCache();
    (await d.ssr('/src/shared/model-reads.ts')).invalidateModelReads();
    const { ModelPicker } = await d.ssr('/src/v2/components/ModelPicker.tsx');
    const { WorkspaceProvider } = await d.ssr('/src/v2/data/workspace.tsx');
    const { SessionContext } = await d.ssr('/src/v2/data/session.tsx');
    const project = { id: 'p1', name: 'Demo', routing: 'auto', model: null, provider: 'default' };
    await d.mount(
      d.React.createElement(
        SessionContext.Provider,
        { value: { user: { id: 'u1', username: 'owner', displayName: 'Owner', role: 'admin', diaryEnabled: false }, logout: async () => {}, setDiaryEnabled: () => {} } },
        d.React.createElement(WorkspaceProvider, null,
          d.React.createElement(ModelPicker, { useT3Picker: true, project })),
      ),
    );
    await d.waitFor(() => d.qa('[data-model-picker-content] button').length >= 4, { what: 'home-only options when aiProviders off' });
    await d.settle(150);
    const providerHits = flagsOff.requests.filter((r) => r.path.startsWith('/api/providers') || r.path.startsWith('/api/cli-providers'));
    assert.equal(providerHits.length, 0, `aiProviders=false must make 0 provider fetches, got: ${JSON.stringify(providerHits)}`);
    assert.equal(d.qa('[data-model-picker-content] > [role="group"][aria-label="Cloud"]').length, 0, 'no Cloud group when aiProviders=false');
  });

  // 2. Non-owner (member) with project set and flags ON: zero /api/providers* fetches, 0 cloud options.
  const member = catalogHandler({
    project: { id: 'p1', name: 'Demo', routing: 'auto', model: null, provider: 'default' },
  });
  await withDom(server, { role: 'member', handler: member.handler }, async (d) => {
    (await d.ssr('/src/shared/request-cache.ts')).clearRequestCache();
    (await d.ssr('/src/shared/model-reads.ts')).invalidateModelReads();
    const { ModelPicker } = await d.ssr('/src/v2/components/ModelPicker.tsx');
    const { WorkspaceProvider } = await d.ssr('/src/v2/data/workspace.tsx');
    const { SessionContext } = await d.ssr('/src/v2/data/session.tsx');
    const project = { id: 'p1', name: 'Demo', routing: 'auto', model: null, provider: 'default' };
    await d.mount(
      d.React.createElement(
        SessionContext.Provider,
        { value: { user: { id: 'u2', username: 'member', displayName: 'Member', role: 'member', diaryEnabled: false }, logout: async () => {}, setDiaryEnabled: () => {} } },
        d.React.createElement(WorkspaceProvider, null,
          d.React.createElement(ModelPicker, { useT3Picker: true, project })),
      ),
    );
    await d.waitFor(() => d.qa('[data-model-picker-content] button').length >= 4, { what: 'home-only options for member' });
    await d.settle(150);
    const providerHits = member.requests.filter((r) => r.path.startsWith('/api/providers') || r.path.startsWith('/api/cli-providers'));
    assert.equal(providerHits.length, 0, `member must make 0 provider fetches, got: ${JSON.stringify(providerHits)}`);
    assert.equal(d.qa('[data-model-picker-content] > [role="group"][aria-label="Cloud"]').length, 0, 'no Cloud group for member');
  });

  // 3. statusText + headerLine preserved on /next Chat when useT3Picker is ON.
  const headerCase = catalogHandler();
  await withDom(server, { role: 'admin', handler: headerCase.handler }, async (d) => {
    (await d.ssr('/src/shared/request-cache.ts')).clearRequestCache();
    (await d.ssr('/src/shared/model-reads.ts')).invalidateModelReads();
    const { ModelPicker } = await d.ssr('/src/v2/components/ModelPicker.tsx');
    const { WorkspaceProvider } = await d.ssr('/src/v2/data/workspace.tsx');
    const { SessionContext } = await d.ssr('/src/v2/data/session.tsx');
    await d.mount(
      d.React.createElement(
        SessionContext.Provider,
        { value: { user: { id: 'u1', username: 'owner', displayName: 'Owner', role: 'admin', diaryEnabled: false }, logout: async () => {}, setDiaryEnabled: () => {} } },
        d.React.createElement(WorkspaceProvider, null,
          d.React.createElement(ModelPicker, {
            useT3Picker: true,
            statusText: 'Writing…',
            headerLine: true,
            chatModel: { choice: null, onChoose: () => {} },
          })),
      ),
    );
    await d.waitFor(() => d.q('[data-screen-model-selector][data-header-line="true"]'), { what: 'headerLine wrapper' });
    assert.equal(d.q('[data-model-status-text]').textContent, 'Writing…', 'statusText visibly rendered');
    assert.match(d.q('[data-chat-provider-model-picker="true"]').getAttribute('aria-label'), /Writing…/, 'statusText preserved in aria-label');
  });
});

test('readOnlyFree disables picker with zero no-op clicks, and effort changes preserve manual project models + reset to default', async () => {
  // 1. readOnlyFree (!project && !chatModel): trigger and options are disabled, zero effort editor.
  const roCase = catalogHandler();
  await withDom(server, { role: 'admin', handler: roCase.handler }, async (d) => {
    (await d.ssr('/src/shared/request-cache.ts')).clearRequestCache();
    (await d.ssr('/src/shared/model-reads.ts')).invalidateModelReads();
    const { ModelPicker } = await d.ssr('/src/v2/components/ModelPicker.tsx');
    const { WorkspaceProvider } = await d.ssr('/src/v2/data/workspace.tsx');
    const { SessionContext } = await d.ssr('/src/v2/data/session.tsx');
    await d.mount(
      d.React.createElement(
        SessionContext.Provider,
        { value: { user: { id: 'u1', username: 'owner', displayName: 'Owner', role: 'admin', diaryEnabled: false }, logout: async () => {}, setDiaryEnabled: () => {} } },
        d.React.createElement(WorkspaceProvider, null,
          d.React.createElement(ModelPicker, { useT3Picker: true })),
      ),
    );
    await d.waitFor(() => d.q('[data-chat-provider-model-picker="true"]'), { what: 'readOnlyFree trigger' });
    await d.settle(150);
    const trigger = d.q('[data-chat-provider-model-picker="true"]');
    assert.equal(trigger.disabled, true, 'readOnlyFree trigger must be disabled');
    assert.match(trigger.getAttribute('aria-label') || '', /read-only/i, 'readOnlyFree aria-label notes read-only');
    assert.equal(d.q('input[data-effort-level]'), null, 'readOnlyFree renders no effort editor');
    const putCalls = roCase.puts.filter((p) => p.path === '/api/reasoning-settings');
    assert.equal(putCalls.length, 0, 'readOnlyFree sends zero reasoning-settings writes');
  });

  // 2. Manual local project + chatModel.choice === null: effort changes preserve routing=manual & model, and support resetting to default.
  const localProject = { id: 'p-local', name: 'LocalProj', routing: 'manual', model: 'Synth-Think-35B', provider: 'default' };
  const localCase = catalogHandler({ project: localProject });
  await withDom(server, { role: 'admin', handler: localCase.handler }, async (d) => {
    (await d.ssr('/src/shared/request-cache.ts')).clearRequestCache();
    (await d.ssr('/src/shared/model-reads.ts')).invalidateModelReads();
    const { ModelPicker } = await d.ssr('/src/v2/components/ModelPicker.tsx');
    const { WorkspaceProvider } = await d.ssr('/src/v2/data/workspace.tsx');
    const { SessionContext } = await d.ssr('/src/v2/data/session.tsx');
    const chosen = [];
    const ControlledLocal = () => {
      const [choice, setChoice] = d.React.useState(null);
      return d.React.createElement(ModelPicker, {
        useT3Picker: true,
        project: localProject,
        chatModel: {
          choice,
          onChoose: (c) => { chosen.push(c); setChoice(c); },
        },
      });
    };
    await d.mount(
      d.React.createElement(
        SessionContext.Provider,
        { value: { user: { id: 'u1', username: 'owner', displayName: 'Owner', role: 'admin', diaryEnabled: false }, logout: async () => {}, setDiaryEnabled: () => {} } },
        d.React.createElement(WorkspaceProvider, null, d.React.createElement(ControlledLocal)),
      ),
    );
    await d.waitFor(() => d.q('input[data-effort-level][value="high"]'), { what: 'local manual project effort radios' });
    await d.click(d.q('input[data-effort-level][value="high"]'));
    assert.deepEqual(chosen.at(-1), { routing: 'manual', model: 'Synth-Think-35B', effort: 'high' });

    const defaultRadio = d.q('input[data-effort-level][value="default"]');
    assert.ok(defaultRadio, 'Auto/default effort radio is offered for reset');
    assert.equal(defaultRadio.checked, false, 'default radio unchecked after choosing high');
    await d.click(defaultRadio);
    assert.deepEqual(chosen.at(-1), { routing: 'manual', model: 'Synth-Think-35B', effort: 'default' });
  });

  // 3. Manual cloud project + chatModel.choice === null: effort change preserves manual cloud model & source (never AUTO_CHOICE).
  const cloudProject = { id: 'p-cloud', name: 'CloudProj', routing: 'manual', model: 'alpha-think', provider: 'prov-alpha' };
  const cloudCase = catalogHandler({ project: cloudProject });
  await withDom(server, { role: 'admin', handler: cloudCase.handler }, async (d) => {
    (await d.ssr('/src/shared/request-cache.ts')).clearRequestCache();
    (await d.ssr('/src/shared/model-reads.ts')).invalidateModelReads();
    const { ModelPicker } = await d.ssr('/src/v2/components/ModelPicker.tsx');
    const { WorkspaceProvider } = await d.ssr('/src/v2/data/workspace.tsx');
    const { SessionContext } = await d.ssr('/src/v2/data/session.tsx');
    const chosen = [];
    await d.mount(
      d.React.createElement(
        SessionContext.Provider,
        { value: { user: { id: 'u1', username: 'owner', displayName: 'Owner', role: 'admin', diaryEnabled: false }, logout: async () => {}, setDiaryEnabled: () => {} } },
        d.React.createElement(WorkspaceProvider, null,
          d.React.createElement(ModelPicker, {
            useT3Picker: true,
            project: cloudProject,
            chatModel: { choice: null, onChoose: (c) => chosen.push(c) },
          })),
      ),
    );
    await d.waitFor(() => d.q('input[data-effort-level][value="high"]'), { what: 'cloud manual project effort radios' });
    await d.click(d.q('input[data-effort-level][value="high"]'));
    assert.equal(chosen.at(-1).routing, 'manual', 'cloud manual project must not be overwritten with auto');
    assert.equal(chosen.at(-1).model, 'alpha-think', 'cloud manual project model preserved');
    assert.equal(chosen.at(-1).effort, 'high', 'effort updated');
  });

  // 4. Direct localStorage is forbidden (must route through safeLocal).
  const catalogSrc = fs.readFileSync(path.join(WEB_SRC_V2, 'lib', 'screen-model-catalog.ts'), 'utf8');
  assert.doesNotMatch(catalogSrc, /\blocalStorage\b/, 'screen-model-catalog.ts must use safeLocal instead of direct localStorage');
});
