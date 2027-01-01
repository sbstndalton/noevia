'use strict';
// Focused unit & rendered DOM checks for Round 1 L21 (160 ms drop menus) and L37 (EmptyHonest across Made, Place, Channels, Earlier).
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const test = require('node:test');
const { startServer, withDom } = require('./v2-dom-harness.cjs');

const ROOT = path.resolve(__dirname, '../..');
const V2 = path.join(ROOT, 'src', 'v2');
const read = (rel) => fs.readFileSync(path.join(V2, rel), 'utf8');
const stripComments = (css) => css.replace(/\/\*[\s\S]*?\*\//g, '');
const jsonRes = (body, status = 200) => new Response(JSON.stringify(body), { status, headers: { 'content-type': 'application/json' } });

let server;
test.before(async () => { server = await startServer(); });
test.after(async () => { await server.close(); });

test('L21 drop-menu.css: 160 ms drop-from-trigger, reduced-motion 0ms/none, excludes ModelPicker & approval guards', () => {
  const css = stripComments(read('next/alive/drop-menu.css'));

  // Exact 160 ms drop duration token and trigger-edge origins.
  assert.match(css, /--nx-dur-drop:\s*160ms;/);
  assert.match(css, /--radix-popover-content-transform-origin/);
  assert.match(css, /--radix-dropdown-menu-content-transform-origin/);
  assert.match(css, /\[data-next-plus-pop\]/);
  assert.match(css, /\.nv-dropdown\[data-slot="dropdown-menu-content"\]/);
  assert.match(css, /animation:\s*nx-drop-down\s+var\(--nx-dur-drop\)/);
  assert.match(css, /animation:\s*nx-drop-up\s+var\(--nx-dur-drop\)/);
  assert.match(css, /animation:\s*nx-drop-left\s+var\(--nx-dur-drop\)/);
  assert.match(css, /animation:\s*nx-drop-right\s+var\(--nx-dur-drop\)/);

  // Zero overshoot on every cubic-bezier.
  for (const m of css.matchAll(/cubic-bezier\(\s*([-\d.]+)\s*,\s*([-\d.]+)\s*,\s*([-\d.]+)\s*,\s*([-\d.]+)\s*\)/g)) {
    const y1 = Number(m[2]);
    const y2 = Number(m[4]);
    assert.ok(y1 >= 0 && y1 <= 1 && y2 >= 0 && y2 <= 1, `overshoot curve: ${m[0]}`);
  }

  // Strictly excludes ModelPicker, approval cards, and armed buttons.
  for (const guard of ['[data-model-picker]', '[data-approval]', '[data-novie-ask]', '[data-armed]', '[data-action-end]']) {
    assert.ok(css.includes(guard), `drop-menu.css must exclude ${guard}`);
  }
  assert.match(css, /:has\(\[data-approval\], \[data-novie-ask\], \[data-armed\], \[data-action-end\]\)/);

  // Reduced motion (both OS media query and app attribute) zeros duration and disables movement.
  const mediaMatch = css.match(/@media\s*\(prefers-reduced-motion:\s*reduce\)\s*\{([\s\S]*?)\n\}/);
  assert.ok(mediaMatch, 'prefers-reduced-motion: reduce block required');
  assert.match(mediaMatch[1], /--nx-dur-drop:\s*0ms;/);
  assert.match(mediaMatch[1], /animation:\s*none;/);
  assert.match(mediaMatch[1], /animation-duration:\s*0ms;/);
  assert.match(mediaMatch[1], /transition:\s*none;/);
  assert.match(mediaMatch[1], /transform:\s*none;/);

  const attrMatch = css.match(/html\[data-front="next"\]\[data-motion="reduce"\]\s*\{([\s\S]*?)\}/);
  assert.ok(attrMatch, 'data-motion="reduce" token override required');
  assert.match(attrMatch[1], /--nx-dur-drop:\s*0ms;/);
  assert.match(css, /html\[data-front="next"\]\[data-motion="reduce"\][\s\S]*animation:\s*none;[\s\S]*transform:\s*none;/);

  // Design hygiene: no !important, blur, z-index, transition: all, or literal colours.
  assert.doesNotMatch(css, /!important|backdrop-filter|filter:\s*blur|z-index|transition:\s*all|#[0-9a-fA-F]{3,8}\b|\brgba?\(/);
});

test('L37 empty-honest.css: plain --text, zero glow, wrapping for 320px de-DE 200%, Place swap rule', () => {
  const css = stripComments(read('next/menu/empty-honest.css'));
  assert.match(css, /\.nx-eh-line[\s\S]*color:\s*var\(--text\);/);
  assert.match(css, /\.nx-eh-line[\s\S]*text-shadow:\s*none;/);
  assert.match(css, /\.nx-eh-line[\s\S]*box-shadow:\s*none;/);
  assert.match(css, /\.nx-eh-line[\s\S]*overflow-wrap:\s*anywhere;/);
  assert.match(css, /html\[data-theme="light"\]\[data-front="next"\][\s\S]*text-shadow:\s*none;/);
  assert.match(css, /html\[data-theme="light"\]\[data-front="next"\][\s\S]*box-shadow:\s*none;/);
  assert.match(css, /\.nx-place-scroll\[data-place-empty\]/);
  assert.doesNotMatch(css, /!important|backdrop-filter|filter:\s*blur|z-index|transition:\s*all|#[0-9a-fA-F]{3,8}\b|\brgba?\(/);
});

test('L21 & L37 imports: all 4 /next menu surfaces import drop-menu.css and EmptyHonest', () => {
  for (const rel of ['next/menu/made/index.tsx', 'next/menu/place/index.tsx', 'next/menu/channels/index.tsx', 'next/menu/earlier/index.tsx']) {
    const src = read(rel);
    assert.match(src, /drop-menu\.css/, `${rel} must import drop-menu.css`);
    assert.match(src, /EmptyHonest/, `${rel} must wire EmptyHonest`);
  }
  assert.match(read('next/menu/made/AllSheMade.tsx'), /EmptyHonest/, 'AllSheMade.tsx must wire EmptyHonest');
});

test('L37 EmptyHonest component: dotted Saturn -20° / 0.27 angle, broken ring for unreachable, single plain sentence', async () => {
  await withDom(server, {}, async (d) => {
    const { EmptyHonest } = await d.ssr('/src/v2/next/menu/EmptyHonest.tsx');
    const E = d.React.createElement;

    await d.mount(E(EmptyHonest, { kind: 'empty', surface: 'channels', message: 'No channels yet.' }));
    const emptyEl = d.q('[data-empty-honest="empty"][data-empty-surface="channels"]');
    assert.ok(emptyEl);
    const svgEmpty = emptyEl.querySelector('svg');
    assert.equal(svgEmpty.getAttribute('aria-hidden'), 'true');
    assert.equal(svgEmpty.getAttribute('data-eh-glyph'), 'saturn');
    assert.equal(svgEmpty.getAttribute('data-ring-angle'), '-20');
    assert.equal(svgEmpty.getAttribute('data-ring-ratio'), '0.27');
    const pathEmpty = svgEmpty.querySelector('path').getAttribute('d');
    const arcMatch = pathEmpty.match(/A([\d.]+)\s+([\d.]+)\s+(-?\d+)\s+0\s+0/);
    assert.ok(arcMatch, `expected Saturn arc in ${pathEmpty}`);
    assert.equal(arcMatch[3], '-20');
    assert.ok(Math.abs(Number(arcMatch[2]) / Number(arcMatch[1]) - 0.27) < 0.005, 'ring ratio must be 0.27');
    const solidDots = svgEmpty.querySelectorAll('circle').length;
    assert.ok(solidDots >= 45, `expected dotted Saturn mark, got ${solidDots} dots`);
    assert.equal(emptyEl.querySelectorAll('p.nx-eh-line').length, 1);
    assert.equal(emptyEl.querySelector('p.nx-eh-line').textContent, 'No channels yet.');

    await d.mount(E(EmptyHonest, { kind: 'unreachable', surface: 'channels', role: 'alert', message: 'Can’t tell right now.' }));
    const lostEl = d.q('[data-empty-honest="unreachable"][data-empty-surface="channels"]');
    assert.ok(lostEl);
    assert.equal(lostEl.getAttribute('role'), 'alert');
    const svgLost = lostEl.querySelector('svg');
    assert.equal(svgLost.getAttribute('data-eh-glyph'), 'saturn-broken');
    assert.equal(svgLost.getAttribute('data-ring-angle'), '-20');
    assert.equal(svgLost.getAttribute('data-ring-ratio'), '0.27');
    assert.ok(svgLost.querySelectorAll('circle').length < solidDots, 'unreachable ring has a visible break');
    assert.equal(lostEl.querySelector('p.nx-eh-line').textContent, 'Can’t tell right now.');
  });
});

test('L37 Made: empty & unreachable render EmptyHonest and Show pictures stays off with 0 unasked image loads', async () => {
  const runMade = async (answers, checkFn) => {
    await withDom(server, {}, async (d) => {
      const { AllSheMade } = await d.ssr('/src/v2/next/menu/made/AllSheMade.tsx');
      const { NovieMadeStore } = await d.ssr('/src/v2/data/novie-made.ts');
      const asked = [];
      const made = new NovieMadeStore({
        small: async (bytes, type) => `data:${type};small,${bytes.length}`,
        fetch: async (url) => {
          asked.push(url);
          const next = answers.shift();
          if (!next) throw new Error('offline');
          return next;
        },
        locked: () => {},
        save: () => {},
      });
      const tasksOff = { on: false };
      await d.mount(d.React.createElement(AllSheMade, {
        userId: 'u1',
        tab: { made, tasks: { subscribe: () => () => {}, snapshot: () => tasksOff } },
      }));
      await d.settle(40);
      await checkFn(d, asked, made);
    });
  };

  await runMade([jsonRes({ list: [], older: null, complete: true })], (d) => {
    const eh = d.q('[data-empty-honest="empty"][data-empty-surface="made"]');
    assert.ok(eh, 'Made empty uses EmptyHonest');
    assert.equal(eh.querySelector('p.nx-eh-line')?.getAttribute('data-next-made-nothing'), '');
    assert.match(eh.querySelector('p.nx-eh-line')?.textContent, /hasn’t given you a file yet\./);
  });

  await runMade([jsonRes({ code: 'away' }, 503)], (d) => {
    const eh = d.q('[data-empty-honest="unreachable"][data-empty-surface="made"]');
    assert.ok(eh, 'Made unreachable uses EmptyHonest');
    assert.equal(eh.getAttribute('role'), 'alert');
    assert.match(eh.querySelector('p.nx-eh-line')?.textContent, /Can’t tell right now\./);
  });

  await runMade([jsonRes({
    list: [{ made: 'img_1', name: 'sketch.png', type: 'image/png', size: 120, at: new Date().toISOString(), gone: false, task: null }],
    older: null,
    complete: true,
  })], (d, asked, made) => {
    assert.deepEqual(asked, ['/api/novie-tab/made-all?limit=30'], 'no image bytes fetched before Show pictures press');
    assert.equal(d.q('[data-next-made-pictures]')?.getAttribute('data-next-made-pictures'), 'off');
    assert.equal(d.qa('img').length, 0, '0 images rendered while Show pictures is off');
    assert.equal(made.snapshot().peeks, null);
  });
});

test('L37 Place, Channels, and Earlier render EmptyHonest for both empty and unreachable states', async () => {
  // Place: missing (empty) and invalid (unreachable).
  for (const [metaRes, kind, expectedText] of [
    [jsonRes({ state: 'missing', caption: null, generatedAt: null, objectCount: null, cap: null, ageSeconds: null }), 'empty', /There is no page of hers here yet\./],
    [jsonRes({ error: 'down' }, 500), 'unreachable', /Her newest page can’t be shown safely\./],
  ]) {
    await withDom(server, {
      role: 'admin',
      hash: '#/workspace/novies-place',
      handler: (rel) => {
        if (rel.startsWith('/app/novies-place/meta')) return metaRes;
        if (rel === '/api/workspace') return { projects: [], freeChats: [] };
        if (rel === '/api/features') return { flags: { novieTab: true }, features: [] };
        return undefined;
      },
    }, async (d) => {
      const { NextPlace } = await d.ssr('/src/v2/next/menu/place/index.tsx');
      await d.mount(d.React.createElement(NextPlace));
      await d.waitFor(() => d.q(`[data-empty-honest="${kind}"][data-empty-surface="place"]`), { what: `Place ${kind}` });
      const eh = d.q(`[data-empty-honest="${kind}"][data-empty-surface="place"]`);
      assert.equal(eh.querySelector('svg').getAttribute('data-ring-angle'), '-20');
      assert.equal(eh.querySelector('svg').getAttribute('data-ring-ratio'), '0.27');
      assert.match(eh.querySelector('p.nx-eh-line').textContent, expectedText);
    });
  }

  // Channels: empty and unreachable.
  for (const [fail, kind, expectedText] of [
    [false, 'empty', /No channels yet\./],
    [true, 'unreachable', /Can’t tell right now\./],
  ]) {
    await withDom(server, {
      role: 'admin',
      hash: '#/agents/more/channels',
      handler: (rel) => {
        if (rel === '/api/workspace') return { projects: [], freeChats: [] };
        if (rel === '/api/features') return { flags: { agents: true }, features: ['agents'] };
        if (rel === '/api/agents/summary') return { runs: [] };
        if (rel.startsWith('/api/agents/runs')) return { runs: [] };
        if (rel.startsWith('/api/agents/feed')) return { items: [] };
        if (rel === '/api/channels') return fail ? jsonRes({ error: 'down' }, 500) : { channels: [] };
        return undefined;
      },
    }, async (d) => {
      (await d.ssr('/src/shared/request-cache.ts')).clearRequestCache();
      const { NextChannelsPage } = await d.ssr('/src/v2/next/menu/channels/index.tsx');
      const { WorkspaceProvider } = await d.ssr('/src/v2/data/workspace.tsx');
      const { AgentsAvailabilityProvider } = await d.ssr('/src/v2/data/agents-availability.tsx');
      const { UnfinishedProvider } = await d.ssr('/src/v2/lib/unfinished.tsx');
      const E = d.React.createElement;
      await d.mount(E(UnfinishedProvider, null, E(WorkspaceProvider, null, E(AgentsAvailabilityProvider, null, E(NextChannelsPage)))));
      await d.waitFor(() => d.q(`[data-empty-honest="${kind}"][data-empty-surface="channels"]`), { what: `Channels ${kind}` });
      assert.match(d.q(`[data-empty-honest="${kind}"][data-empty-surface="channels"] p.nx-eh-line`).textContent, expectedText);
    });
  }

  // Earlier: empty and unreachable.
  for (const [fail, kind, expectedText] of [
    [false, 'empty', /No chats yet\./],
    [true, 'unreachable', /Can’t tell right now\./],
  ]) {
    await withDom(server, {
      role: 'admin',
      hash: '#/agents/more/earlier',
      handler: (rel) => {
        if (rel === '/api/workspace') return fail ? jsonRes({ error: 'down' }, 500) : { projects: [], freeChats: [] };
        if (rel === '/api/features') return { flags: { chatFraming: false }, features: [] };
        return undefined;
      },
    }, async (d) => {
      (await d.ssr('/src/shared/request-cache.ts')).clearRequestCache();
      const { NextEarlierPage } = await d.ssr('/src/v2/next/menu/earlier/index.tsx');
      const { WorkspaceProvider } = await d.ssr('/src/v2/data/workspace.tsx');
      const { UnfinishedProvider } = await d.ssr('/src/v2/lib/unfinished.tsx');
      const E = d.React.createElement;
      await d.mount(E(UnfinishedProvider, null, E(WorkspaceProvider, null, E(NextEarlierPage))));
      await d.waitFor(() => d.q(`[data-empty-honest="${kind}"][data-empty-surface="earlier"]`), { what: `Earlier ${kind}` });
      assert.match(d.q(`[data-empty-honest="${kind}"][data-empty-surface="earlier"] p.nx-eh-line`).textContent, expectedText);
    });
  }
});
