'use strict';
// Focused client tests for Working-Before-Pretty:
// - UI-B16: Locked-Novie sidebar suppresses "Stop earlier tasks" (AgentStopSection) on Novie/Tasks/Diary places.
// - UI-B18: Every vertical rail button exposes title + aria-label + Radix tooltip; fold toggle flips Collapse <-> Expand cleanly.
// - UI-B11: Honest NovieContextMeter on /next Novie Main Thread (real backend data only; hidden + zero fetches when locked/sleeping/private/stopped).
// - UI-B12: Calm Her shelf inside Hers on Make (approved words, zero counts/badges/reminders/ranking, hidden when locked/sleeping/private).
if (!globalThis.DOMRect) {
  globalThis.DOMRect = class {
    constructor(x = 0, y = 0, w = 0, h = 0) {
      Object.assign(this, { x, y, width: w, height: h, top: y, left: x, right: x + w, bottom: y + h });
    }
  };
}
const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const { startServer, withDom } = require('./v2-dom-harness.cjs');

const WEB_ROOT = path.resolve(__dirname, '..', '..');
const read = (...parts) => fs.readFileSync(path.join(WEB_ROOT, ...parts), 'utf8');

let server;
test.before(async () => { server = await startServer(); });
test.after(async () => { await server.close(); });

function makeNav(inside) {
  return {
    hers: inside,
    bar: null,
    menu: {
      list: inside ? [] : null,
      first: [
        { id: 'diary', lit: false },
        { id: 'classic', lit: !inside },
        { id: 'code', lit: false },
        { id: 'settings', lit: false },
      ],
      second: [
        { id: 'agent', lit: inside },
        { id: 'tasks', lit: false },
        { id: 'made', lit: false },
        { id: 'screen', lit: false },
      ],
    },
  };
}

const PLACES_CAP = { screen: true, place: true, projects: true, spaces: true, assistants: true, agents: true, code: true };

test('UI-B16: NextSideBar strictly hides Stop earlier tasks while Novie is locked on Novie, Tasks, and Diary places, and shows it when unlocked', async () => {
  const agentsHandler = (rel) => {
    if (rel === '/api/features') return { flags: { agents: true, novieTab: true }, features: ['agents'] };
    if (rel === '/api/agents/summary') return { running: 2, needsYou: 1, unread: 0, since: 1 };
    if (rel === '/api/agents/settings') return { paused: false, fullAuto: false, dailyTokenCap: 0, usedToday: 0, runTokenCap: 0, maxRunSecs: 0 };
    if (rel === '/api/channels') return { channels: [] };
    if (rel === '/api/workspace') return { projects: [], freeChats: [] };
    return undefined;
  };

  for (const [label, page, sub] of [
    ['novie', 'agents', []],
    ['tasks', 'agents', ['our-tasks']],
    ['made', 'agents', ['more', 'made']],
    ['diary', 'diary', []],
  ]) {
    await withDom(server, { role: 'admin', hash: '#/' + [page, ...sub].filter(Boolean).join('/'), handler: agentsHandler }, async (d) => {
      d.w.matchMedia = () => ({ matches: false, addEventListener() {}, removeEventListener() {} });
      const { NextSideBar } = await d.ssr('/src/v2/next/side/NextSideBar.tsx');
      const { NovieHomeContext } = await d.ssr('/src/v2/shell/novie-home.ts');
      const { AgentsAvailabilityOverride } = await d.ssr('/src/v2/data/agents-availability.tsx');
      const { WorkspaceProvider } = await d.ssr('/src/v2/data/workspace.tsx');
      const { tellHer } = await d.ssr('/src/v2/data/novie-mood.ts');
      const E = d.React.createElement;
      tellHer({ at: 'locked', mood: null, working: false, running: false, asleepOver: false, wrote: false, asks: false, stop: null });
      try {
        await d.mount(
          E(NovieHomeContext.Provider, { value: { on: true, known: true } },
            E(AgentsAvailabilityOverride, { value: { available: true, settled: true } },
              E(WorkspaceProvider, null,
                E(NextSideBar, {
                  nav: makeNav(false),
                  hers: true,
                  locked: true,
                  page,
                  sub,
                  app: null,
                  places: PLACES_CAP,
                  apps: [],
                })))),
        );
        await d.settle(120);
        assert.equal(d.q('[data-agent-stop]'), null, `locked ${label}: must NOT render [data-agent-stop]`);
        assert.doesNotMatch(d.text(), /Stop earlier tasks/i, `locked ${label}: must NOT show "Stop earlier tasks"`);
      } finally {
        tellHer(null);
      }
    });
  }

  // Unlocked Novie place SHOULD render Stop earlier tasks when agents are running.
  await withDom(server, { role: 'admin', hash: '#/agents', handler: agentsHandler }, async (d) => {
    d.w.matchMedia = () => ({ matches: false, addEventListener() {}, removeEventListener() {} });
    const { NextSideBar } = await d.ssr('/src/v2/next/side/NextSideBar.tsx');
    const { NovieHomeContext } = await d.ssr('/src/v2/shell/novie-home.ts');
    const { AgentsAvailabilityOverride } = await d.ssr('/src/v2/data/agents-availability.tsx');
    const { WorkspaceProvider } = await d.ssr('/src/v2/data/workspace.tsx');
    const { tellHer } = await d.ssr('/src/v2/data/novie-mood.ts');
    const E = d.React.createElement;
    tellHer({ at: 'open', mood: 'awake', working: false, running: false, asleepOver: false, wrote: false, asks: false, stop: async () => true });
    try {
      await d.mount(
        E(NovieHomeContext.Provider, { value: { on: true, known: true } },
          E(AgentsAvailabilityOverride, { value: { available: true, settled: true } },
            E(WorkspaceProvider, null,
              E(NextSideBar, {
                nav: makeNav(true),
                hers: true,
                locked: false,
                page: 'agents',
                sub: [],
                app: null,
                places: PLACES_CAP,
                apps: [],
              })))),
      );
      await d.waitFor(() => d.q('[data-agent-stop] button'), { what: 'unlocked Stop earlier tasks button' });
      assert.match(d.q('[data-agent-stop] button').textContent, /Stop earlier tasks/);
    } finally {
      tellHer(null);
    }
  });
});

test('UI-B18: every vertical rail button exposes title and aria-label, fold toggle flips Collapse <-> Expand, tooltip uses semantic tokens', async () => {
  const handler = (rel) => {
    if (rel === '/api/workspace') return { projects: [], freeChats: [] };
    if (rel === '/api/channels') return { channels: [] };
    if (rel === '/api/features') return { flags: { agents: true, novieTab: true }, features: ['agents'] };
    return undefined;
  };

  for (const [label, inside, expected] of [
    ['everyday', false, ['diary', 'classic', 'novie', 'code', 'settings']],
    ['inside-novie', true, ['back', 'agent', 'tasks', 'made', 'screen']],
  ]) {
    await withDom(server, { role: 'admin', hash: inside ? '#/agents' : '#/chat', handler }, async (d) => {
      d.w.matchMedia = () => ({ matches: false, addEventListener() {}, removeEventListener() {} });
      const { NextSideBar } = await d.ssr('/src/v2/next/side/NextSideBar.tsx');
      const { NovieHomeContext } = await d.ssr('/src/v2/shell/novie-home.ts');
      const { AgentsAvailabilityOverride } = await d.ssr('/src/v2/data/agents-availability.tsx');
      const { WorkspaceProvider } = await d.ssr('/src/v2/data/workspace.tsx');
      const E = d.React.createElement;
      await d.mount(
        E(NovieHomeContext.Provider, { value: { on: true, known: true } },
          E(AgentsAvailabilityOverride, { value: { available: true, settled: true } },
            E(WorkspaceProvider, null,
              E(NextSideBar, {
                nav: makeNav(inside),
                hers: true,
                locked: !inside,
                page: inside ? 'agents' : 'chat',
                sub: [],
                app: null,
                places: PLACES_CAP,
                apps: [],
              })))),
      );
      await d.settle(80);
      const btns = d.qa('.vrail-btn');
      assert.deepEqual(btns.map((b) => b.dataset.nextPlace), expected, `${label} rail buttons`);
      for (const b of btns) {
        const title = (b.getAttribute('title') || '').trim();
        const aria = (b.getAttribute('aria-label') || '').trim();
        assert.ok(title.length > 0, `${label}/${b.dataset.nextPlace} has non-empty title`);
        assert.equal(aria, title, `${label}/${b.dataset.nextPlace} aria-label matches title`);
      }

      const fold = () => d.q('[data-side-fold]');
      assert.equal(fold().getAttribute('aria-expanded'), 'true');
      assert.equal(fold().getAttribute('aria-label'), 'Collapse');
      assert.equal(fold().getAttribute('title'), 'Collapse');

      await d.click(fold());
      await d.settle(40);
      assert.equal(fold().getAttribute('aria-expanded'), 'false');
      assert.equal(fold().getAttribute('aria-label'), 'Expand');
      assert.equal(fold().getAttribute('title'), 'Expand');

      await d.click(fold());
      await d.settle(40);
      assert.equal(fold().getAttribute('aria-expanded'), 'true');
      assert.equal(fold().getAttribute('aria-label'), 'Collapse');
      assert.equal(fold().getAttribute('title'), 'Collapse');
    });
  }

  const sideCss = read('src', 'v2', 'next', 'side', 'side.css');
  const tipBlock = sideCss.match(/\.nx-vrail-tooltip\s*\{([^}]+)\}/)?.[1] || '';
  assert.ok(tipBlock.length > 0, 'side.css defines .nx-vrail-tooltip');
  assert.doesNotMatch(tipBlock, /#[0-9a-f]{3,8}|\brgb|\bhsl|\boklch/i, 'tooltip uses semantic tokens only');
  assert.match(tipBlock, /var\(--nx-/, 'tooltip references --nx-* tokens');
});

test('UI-B11: NovieContextMeter renders real split/single readings only and makes ZERO fetches when locked/sleeping/non-admin/engine-off', async () => {
  let engineHits = 0;
  let brainPayload = { state: 'ready', running: 'split', model: { id: 'm1' } };
  let devicesPayload = () => ({
    measuredAt: new Date().toISOString(),
    machines: [],
    activity: [{ model: 'm1', machineId: 'local', state: 'busy', tokensPerSecond: 12, slots: [{ id: 0, contextUsed: 30, contextSize: 100 }, { id: 1, contextUsed: 75, contextSize: 100 }] }],
  });

  const handler = (rel) => {
    if (rel === '/api/features') return { flags: { engineView: true }, features: ['engineView'] };
    if (rel === '/api/engine/brain-mode') { engineHits += 1; return brainPayload; }
    if (rel === '/api/engine/devices') { engineHits += 1; return devicesPayload(); }
    return undefined;
  };

  async function mountMeter({ role = 'admin', herState, engineOn = true, novieOn = true }, fn) {
    engineHits = 0;
    await withDom(server, { role, hash: '#/agents', handler: (rel) => (rel === '/api/features' ? { flags: { engineView: engineOn }, features: engineOn ? ['engineView'] : [] } : handler(rel)) }, async (d) => {
      (await d.ssr('/src/shared/request-cache.ts')).clearRequestCache();
      d.w.localStorage.removeItem('noevia:feature-flags');
      const { NovieContextMeter } = await d.ssr('/src/v2/next/chat/NovieContextMeter.tsx');
      const { NovieHomeContext } = await d.ssr('/src/v2/shell/novie-home.ts');
      const { tellHer } = await d.ssr('/src/v2/data/novie-mood.ts');
      tellHer(herState);
      try {
        await d.mount(
          d.React.createElement(NovieHomeContext.Provider, { value: { on: novieOn, known: true } },
            d.React.createElement(NovieContextMeter, null)),
        );
        await fn(d);
      } finally {
        tellHer(null);
      }
    });
  }

  const baseHer = { at: 'open', mood: 'awake', working: false, running: false, asleepOver: false, wrote: false, asks: false, stop: null };

  // Locked, checking, unreachable, sleeping, asleepOver, non-admin, engine off -> NOTHING + 0 fetches.
  for (const [label, opts] of [
    ['locked', { herState: { ...baseHer, at: 'locked', mood: null } }],
    ['checking', { herState: { ...baseHer, at: 'checking', mood: null } }],
    ['unreachable', { herState: { ...baseHer, at: 'unreachable', mood: null } }],
    ['asleep', { herState: { ...baseHer, mood: 'asleep' } }],
    ['asleepOver', { herState: { ...baseHer, asleepOver: true } }],
    ['non-admin', { role: 'member', herState: baseHer }],
    ['engineOff', { engineOn: false, herState: baseHer }],
    ['novieOff', { novieOn: false, herState: baseHer }],
  ]) {
    await mountMeter(opts, async (d) => {
      await d.settle(80);
      assert.equal(d.q('[data-novie-context-meter]'), null, `${label}: meter must stay hidden`);
      assert.equal(engineHits, 0, `${label}: must make ZERO /api/engine/* fetches`);
    });
  }

  // Unlocked, awake, admin, engineView on -> shows split-brain pill with real slot percentages.
  await mountMeter({ herState: baseHer }, async (d) => {
    await d.waitFor(() => d.q('[data-novie-context-meter]'), { what: 'split-brain context meter' });
    const meter = d.q('[data-novie-context-meter]');
    assert.equal(meter.getAttribute('data-context-mode'), 'split');
    const meters = d.qa('[data-novie-context-meter] [role="meter"]');
    assert.equal(meters.length, 2);
    assert.deepEqual(meters.map((m) => m.getAttribute('aria-valuenow')), ['30', '75']);
    assert.match(meter.textContent, /Split brain/);
    assert.match(meter.textContent, /30%/);
    assert.match(meter.textContent, /75%/);
  });

  // Stale reading -> renders nothing (never fabricates percentages).
  devicesPayload = () => ({
    measuredAt: new Date(Date.now() - 120_000).toISOString(),
    machines: [],
    activity: [{ model: 'm1', machineId: 'local', state: 'busy', tokensPerSecond: 12, slots: [{ id: 0, contextUsed: 50, contextSize: 100 }] }],
  });
  await mountMeter({ herState: baseHer }, async (d) => {
    await d.settle(120);
    assert.equal(d.q('[data-novie-context-meter]'), null, 'stale reading must hide meter');
  });

  // Single-brain mode -> renders single reading.
  brainPayload = { state: 'ready', running: 'single', model: { id: 'm1' } };
  devicesPayload = () => ({
    measuredAt: new Date().toISOString(),
    machines: [],
    activity: [{ model: 'm1', machineId: 'local', state: 'idle', tokensPerSecond: null, slots: [{ id: 0, contextUsed: 42, contextSize: 100 }] }],
  });
  await mountMeter({ herState: baseHer }, async (d) => {
    await d.waitFor(() => d.q('[data-novie-context-meter]'), { what: 'single-brain context meter' });
    assert.equal(d.q('[data-novie-context-meter]').getAttribute('data-context-mode'), 'single');
    assert.equal(d.q('[data-novie-context-meter] [role="meter"]').getAttribute('aria-valuenow'), '42');
    assert.match(d.q('[data-novie-context-meter]').textContent, /One brain/);
  });

  // Source contract check: Frame.tsx mounts NovieContextMeter only on /next Novie Main Thread.
  const frameSrc = read('src', 'v2', 'next', 'Frame.tsx');
  assert.match(frameSrc, /const isNovieThread = !app && surface === 'agents' && parts\.length === 0;/);
  assert.match(frameSrc, /\{isNovieThread && <NovieContextMeter \/>\}/);
});

test('UI-B12: calm Her shelf inside Hers on Make has zero counts/badges/reminders/ranking, approved words, hides when locked/sleeping, and all 10 locales stay synced', async () => {
  const handler = (rel) => {
    if (rel === '/api/workspace') return { projects: [], freeChats: [] };
    if (rel === '/api/features') return { flags: { agents: true, novieTab: true }, features: ['agents'] };
    if (rel === '/api/agents/summary') return { runs: [] };
    if (rel === '/api/agents/outputs?limit=24') return { outputs: [] };
    return undefined;
  };

  async function mountMade(herState, fn) {
    const madeHandler = (rel) => {
      if (rel === '/api/novie-tab/status') {
        if (herState.at !== 'open') return { unlocked: false };
        return {
          unlocked: true,
          until: new Date(Date.now() + 300_000).toISOString(),
          novie: herState.mood === 'asleep' || herState.asleepOver ? 'asleep' : 'awake',
          wakes: null,
          runs: [],
          waiting: [],
          approval: null,
        };
      }
      if (rel.startsWith('/api/novie-tab/history')) return { messages: [], older: null };
      if (rel.startsWith('/api/novie-tab/made-all')) return { list: [], older: null, complete: true };
      return handler(rel);
    };
    await withDom(server, { role: 'admin', hash: '#/agents/more/made', handler: madeHandler }, async (d) => {
      (await d.ssr('/src/shared/request-cache.ts')).clearRequestCache();
      d.w.localStorage.removeItem('noevia:feature-flags');
      const { NextMadePage } = await d.ssr('/src/v2/next/menu/made/index.tsx');
      const { NovieHomeContext } = await d.ssr('/src/v2/shell/novie-home.ts');
      const { WorkspaceProvider } = await d.ssr('/src/v2/data/workspace.tsx');
      const { AgentsAvailabilityProvider } = await d.ssr('/src/v2/data/agents-availability.tsx');
      const { UnfinishedProvider } = await d.ssr('/src/v2/lib/unfinished.tsx');
      const { AreasProvider } = await d.ssr('/src/v2/data/areas.tsx');
      const { tellHer } = await d.ssr('/src/v2/data/novie-mood.ts');
      const E = d.React.createElement;
      tellHer(herState);
      try {
        await d.mount(
          E(NovieHomeContext.Provider, { value: { on: true, known: true } },
            E(UnfinishedProvider, null,
              E(WorkspaceProvider, null,
                E(AgentsAvailabilityProvider, null,
                  E(AreasProvider, null, E(NextMadePage, null)))))),
        );
        await d.settle(120);
        await fn(d);
      } finally {
        (await d.ssr('/src/v2/data/novie-tab.ts')).novieTabOf('u1').close();
        tellHer(null);
      }
    });
  }

  const baseHer = { at: 'open', mood: 'awake', working: false, running: false, asleepOver: false, wrote: false, asks: false, stop: null };

  // Awake & unlocked: Her shelf visible inside Hers with honest empty copy & zero counts/badges/items.
  await mountMade(baseHer, async (d) => {
    const shelf = d.q('[data-make-owner="hers"] [data-make-shelf][data-her-shelf]');
    assert.ok(shelf, 'Her shelf renders inside Hers when unlocked & awake');
    assert.match(shelf.textContent, /Her shelf/);
    assert.match(shelf.textContent, /Nothing on her shelf yet\./);
    assert.match(shelf.textContent, /Yours to browse or ignore/);
    assert.equal(shelf.querySelectorAll('li, article, em, .badge, [data-badge]').length, 0, 'zero items/badges/unread counts');
    assert.equal(d.q('[data-make-owner="his"] [data-her-shelf]'), null, 'Her shelf never appears in His section');
  });

  // Locked, sleeping, asleepOver -> Her shelf hidden (renders NOTHING).
  for (const [label, hs] of [
    ['locked', { ...baseHer, at: 'locked', mood: null }],
    ['asleep', { ...baseHer, mood: 'asleep' }],
    ['asleepOver', { ...baseHer, asleepOver: true }],
  ]) {
    await mountMade(hs, async (d) => {
      assert.equal(d.q('[data-her-shelf]'), null, `${label}: Her shelf must be hidden`);
      assert.equal(d.q('[data-make-shelf]'), null, `${label}: data-make-shelf must be hidden`);
    });
  }

  // All 9 own next locale tables define next.make.shelf, next.make.shelfEmpty, next.make.shelfNote (en-US inherits en-GB).
  for (const loc of ['en-GB', 'de-DE', 'es-ES', 'fr-FR', 'it-IT', 'nb-NO', 'nl-NL', 'pt-BR', 'sv-SE']) {
    const src = read('src', 'v2', 'i18n', 'next', `${loc}.ts`);
    for (const k of ['next.make.shelf', 'next.make.shelfEmpty', 'next.make.shelfNote']) {
      assert.ok(src.includes(`"${k}":`), `${loc} missing ${k}`);
    }
  }
});
