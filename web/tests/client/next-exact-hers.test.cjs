'use strict';
// Exact-concept look and layout checks for Novie's pages in the next front end (piece F, next/exact-hers).
// Covers The talk, What she made, Her screen, Her place, Channels, Earlier, and What opens her (looks only).
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const test = require('node:test');
const postcss = require('postcss');
const { startServer, withDom } = require('./v2-dom-harness.cjs');

const root = path.resolve(__dirname, '../..');
const read = (rel) => fs.readFileSync(path.join(root, rel), 'utf8');
const parse = (rel) => postcss.parse(read(rel));

function declsFor(sheet, selector) {
  const out = {};
  const want = selector.replace(/\s+/g, ' ').trim();
  sheet.walkRules((rule) => {
    if (rule.parent && rule.parent.type !== 'root') return;
    const matches = rule.selectors.some((s) => s.replace(/\s+/g, ' ').trim() === want);
    if (!matches) return;
    rule.each((node) => {
      if (node.type === 'decl') out[node.prop] = node.value.replace(/\s+/g, ' ').trim();
    });
  });
  return out;
}

function mediaDeclsFor(sheet, mediaRegex, selector) {
  const out = {};
  const want = selector.replace(/\s+/g, ' ').trim();
  sheet.walkAtRules('media', (at) => {
    if (!mediaRegex.test(at.params)) return;
    at.walkRules((rule) => {
      const matches = rule.selectors.some((s) => s.replace(/\s+/g, ' ').trim() === want);
      if (!matches) return;
      rule.each((node) => {
        if (node.type === 'decl') out[node.prop] = node.value.replace(/\s+/g, ' ').trim();
      });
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
  const frame = declsFor(css, 'html[data-front="next"] .her-screen[data-framed]:not([data-full], [data-has-it="mine"]) .her-screen-frame');
  assert.equal(frame['border-radius'], 'var(--nx-radius-shot)');
  assert.equal(frame.padding, '8px');
  assert.equal(frame.background, 'var(--bg)');
  assert.equal(frame['box-shadow'], 'var(--nx-drop)');
  const edge = declsFor(css, 'html[data-front="next"] .her-screen[data-framed]:not([data-full], [data-has-it="mine"]) .her-screen-frame::after');
  assert.equal(edge['box-shadow'], 'var(--nx-edge)');
  assert.equal(edge['pointer-events'], 'none');
  let phoneLineHeight = null;
  css.walkAtRules('media', (at) => {
    if (!/max-width:\s*767px/.test(at.params)) return;
    at.walkRules((r) => {
      if (r.selector === 'html[data-front="next"] .her-screen[data-framed]:not([data-full], [data-has-it="mine"]) .her-screen-line') {
        r.walkDecls('min-height', (d) => { phoneLineHeight = d.value.trim(); });
      }
    });
  });
  assert.equal(phoneLineHeight, '0');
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

test('channels: shows only the first non-empty line of specialty, single-line truncated, and nothing when blank', async () => {
  const server = await startServer();
  try {
    const handler = (rel) => {
      if (rel === '/api/workspace') return { projects: [], freeChats: [] };
      if (rel === '/api/features') return { flags: { agents: true }, features: ['agents'] };
      if (rel === '/api/agents/summary') return { runs: [] };
      if (rel.startsWith('/api/agents/runs')) return { runs: [] };
      if (rel.startsWith('/api/agents/feed')) return { items: [] };
      if (rel === '/api/channels') {
        return {
          channels: [
            { id: 'c1', name: 'ops', personaPrompt: '\n  First line only  \nSecond line stays hidden\nThird line', createdAt: 1 },
            { id: 'c2', name: 'quiet', personaPrompt: '   \n\t  ', createdAt: 2 },
            { id: 'c3', name: 'none', personaPrompt: '', createdAt: 3 },
          ],
        };
      }
      return undefined;
    };
    await withDom(server, { role: 'admin', hash: '#/agents/more/channels', handler }, async (d) => {
      (await d.ssr('/src/shared/request-cache.ts')).clearRequestCache();
      const { NextChannelsPage, firstSpecialtyLine } = await d.ssr('/src/v2/next/menu/channels/index.tsx');
      const { WorkspaceProvider } = await d.ssr('/src/v2/data/workspace.tsx');
      const { AgentsAvailabilityProvider } = await d.ssr('/src/v2/data/agents-availability.tsx');
      const { UnfinishedProvider } = await d.ssr('/src/v2/lib/unfinished.tsx');
      const E = d.React.createElement;
      assert.equal(firstSpecialtyLine('\n  First\r\nSecond'), 'First');
      assert.equal(firstSpecialtyLine('  \n '), '');
      assert.equal(firstSpecialtyLine(undefined), '');
      await d.mount(E(UnfinishedProvider, null, E(WorkspaceProvider, null, E(AgentsAvailabilityProvider, null, E(NextChannelsPage, null)))));
      await d.waitFor(() => d.q('[data-next-channel-row="ops"]'), { what: 'ops row' });
      const opsNote = d.q('[data-next-channel-row="ops"] small.nxm-channel-note');
      assert.equal(opsNote?.textContent, 'First line only');
      assert.equal(d.q('[data-next-channel-row="quiet"] small'), null);
      assert.equal(d.q('[data-next-channel-row="none"] small'), null);
    });
  } finally {
    await server.close();
  }
  const css = parse('src/v2/next/menu/menu.css');
  const noteCss = declsFor(css, 'html[data-front="next"] .nxm-channel-note');
  assert.equal(noteCss['white-space'], 'nowrap');
  assert.equal(noteCss['text-overflow'], 'ellipsis');
  assert.equal(noteCss.overflow, 'hidden');
});

test('her screen: ScreenUnder shows working task and last talk lines only when unlocked, nothing when empty, with zero new requests', async () => {
  const server = await startServer();
  try {
    await withDom(server, { hash: '#/workspace/novie-computer' }, async (d) => {
      const { ScreenUnder } = await d.ssr('/src/v2/next/menu/screen/index.tsx');
      const E = d.React.createElement;
      const makeTab = (at, lines, tasksState) => {
        const snap = { at, lines };
        const tSnap = { on: true, lost: false, list: null, ...tasksState };
        return {
          subscribe: () => () => {},
          snapshot: () => snap,
          open: () => { throw new Error('must not call open()'); },
          tasks: {
            subscribe: () => () => {},
            snapshot: () => tSnap,
            watch: () => { throw new Error('must not call watch()'); },
          },
        };
      };

      // Locked: nothing rendered even if memory holds a task and lines.
      const lockedTab = makeTab(
        'locked',
        [{ kind: 'said', id: 'm1', who: 'him', at: '2026-12-30T10:00:00Z', text: 'Hidden message', cut: false, pictures: 0 }],
        { list: { rows: [{ task: 't1', title: 'Hidden task', state: 'working' }], needs: 0, number: 1, at: 1 } },
      );
      await d.mount(E(ScreenUnder, { tab: lockedTab }));
      assert.equal(d.q('[data-next-screen-under]'), null);

      // Unlocked, empty: nothing rendered.
      await d.mount(E(ScreenUnder, { tab: makeTab('open', [], { list: { rows: [], needs: 0, number: 1, at: 1 } }) }));
      assert.equal(d.q('[data-next-screen-under]'), null);

      // Unlocked with working task + recent talk lines (capped at last 4 non-empty said lines).
      const lines = [
        { kind: 'said', id: 'm0', who: 'him', at: '2026-12-30T10:00:00Z', text: 'Too old', cut: false, pictures: 0 },
        { kind: 'said', id: 'm1', who: 'him', at: '2026-12-30T10:01:00Z', text: 'Line one', cut: false, pictures: 0 },
        { kind: 'said', id: 'm2', who: 'novie', at: '2026-12-30T10:02:00Z', text: 'Line two', cut: false, pictures: 0 },
        { kind: 'said', id: 'm3', who: 'him', at: '2026-12-30T10:03:00Z', text: 'Line three', cut: false, pictures: 0 },
        { kind: 'said', id: 'm4', who: 'novie', at: '2026-12-30T10:04:00Z', text: 'Line four', cut: false, pictures: 0 },
        { kind: 'said', id: 'm5', who: 'novie', at: '2026-12-30T10:05:00Z', text: 'Cut reply', cut: true, pictures: 0 },
        { kind: 'said', id: 'm6', who: 'novie', at: '2026-12-30T10:06:00Z', text: 'Failed reply', cut: false, pictures: 0, result: 'failed' },
      ];
      const openTab = makeTab('open', lines, {
        list: {
          rows: [
            { task: 't0', title: 'Waiting task', state: 'waiting' },
            { task: 't1', title: 'Compare backup plans', state: 'working' },
          ],
          needs: 0,
          number: 1,
          at: 1,
        },
      });
      await d.mount(E(ScreenUnder, { tab: openTab }));
      const working = d.q('[data-next-screen-working="t1"]');
      assert.ok(working);
      assert.equal(working.querySelector('h2').textContent, 'She is on');
      assert.equal(working.querySelector('a').getAttribute('href'), '#/agents/our-tasks/t1');
      assert.equal(working.querySelector('.nx-mark').getAttribute('data-state'), 'working');
      assert.equal(working.querySelector('b').textContent, 'Compare backup plans');
      const talk = d.qa('[data-next-screen-talk] p').map((p) => p.textContent);
      assert.deepEqual(talk, ['Line one', 'Line two', 'Line three', 'Line four']);
    });
  } finally {
    await server.close();
  }
  const en = read('src/v2/i18n/nextMenu/en-GB.ts');
  assert.ok(en.includes('"nextMenu.screen.sheIsOn": "She is on"'));
  for (const loc of ['de-DE', 'es-ES', 'fr-FR', 'it-IT', 'nb-NO', 'nl-NL', 'pt-BR', 'sv-SE']) {
    assert.ok(read(`src/v2/i18n/nextMenu/${loc}.ts`).includes('"nextMenu.screen.sheIsOn"'), `${loc} missing sheIsOn`);
  }
});

test('large letters (320/de/200%): header title, status and chip cap cleanly on narrow screens while leaving 100% sizes untouched', () => {
  const css = parse('src/v2/next/frame.css');
  const word = mediaDeclsFor(css, /max-width:\s*480px/, '.nx-word');
  assert.equal(word['font-size'], 'min(1.1875rem, 21px)');
  assert.equal(word['overflow-wrap'], 'break-word');
  assert.equal(word.hyphens, 'none');
  const status = mediaDeclsFor(css, /max-width:\s*480px/, '.nx-name p');
  assert.equal(status['font-size'], 'min(0.875rem, 16px)');
  // Must include html[data-front="next"] so padding-inline and font-size beat look.css :is(.nx-btn, .nx-chip).
  const chip = mediaDeclsFor(css, /max-width:\s*480px/, 'html[data-front="next"] .nx-waits > .nx-chip');
  assert.equal(chip['font-size'], 'min(0.9375rem, 17px)');
  assert.ok(chip['padding-inline'].includes('clamp(8px'));
});

test('large letters (320/de/200%): no-picture Her screen frame grows with its words instead of clipping or overlapping', () => {
  const raw = read('src/v2/next/menu/hers.css');
  const css = parse('src/v2/next/menu/hers.css');
  const base = 'html[data-front="next"] .her-screen[data-framed]:not([data-full], [data-has-it="mine"], [data-novie-computer="live"]) .her-screen-room:not(:has([data-seen]))';
  // Must sit after the [data-touch] media rule so aspect-ratio: auto wins at equal specificity.
  const touchAt = raw.indexOf('.her-screen[data-framed][data-touch]:not([data-full], [data-has-it="mine"]) .her-screen-room');
  const noPicAt = raw.indexOf(base);
  assert.ok(touchAt > -1 && noPicAt > touchAt, 'no-picture rule must follow the [data-touch] .her-screen-room rule');
  const room = declsFor(css, base);
  assert.equal(room.height, 'auto');
  assert.equal(room['min-height'], 'min-content');
  assert.equal(room['aspect-ratio'], 'auto');
  assert.equal(room['container-type'], 'normal');
  const frame = declsFor(css, `${base} .her-screen-frame`);
  assert.equal(frame.position, 'relative');
  assert.equal(frame.display, 'grid');
  assert.equal(frame['grid-template-columns'], 'minmax(0, 1fr)');
  assert.equal(frame.height, 'auto');
  assert.equal(frame['min-height'], '0');
  assert.equal(frame['aspect-ratio'], 'auto');
  assert.equal(frame.overflow, 'hidden');
  const shape = declsFor(css, `${base} .her-screen-frame::before`);
  assert.equal(shape['grid-area'], '1 / 1');
  assert.equal(shape['aspect-ratio'], 'var(--screen-w) / var(--screen-h)');
  assert.equal(declsFor(css, `${base} .her-screen-scroll`).display, 'none');
  const off = declsFor(css, `${base} .her-screen-off:not([data-over])`);
  assert.equal(off.position, 'relative');
  assert.equal(off.inset, 'auto');
  assert.equal(off['grid-area'], '1 / 1');
  assert.equal(off['overflow-wrap'], 'break-word');
  const over = declsFor(css, 'html[data-front="next"] .her-screen[data-framed]:not([data-full], [data-has-it="mine"]) .her-screen-off[data-over]');
  assert.equal(over['overflow-y'], 'auto');
  // Framed offline box with no picture must not receive inline left/top/width/height from useHerFingers unless Full is active.
  assert.match(read('src/v2/surfaces/NovieComputer.tsx'), /style=\{live \|\| mine \|\| full \|\| !framed \? frame : undefined\}/);
});

test('large letters (320/de/200%): message box textarea truncates placeholder with an ellipsis instead of chopping off its last letter', () => {
  const css = parse('src/v2/next/chat/chat.css');
  const shown = declsFor(css, 'html[data-front="next"] .nx-box .composer > textarea:placeholder-shown');
  assert.equal(shown.overflow, 'hidden');
  assert.equal(shown['text-overflow'], 'ellipsis');
  assert.equal(shown['white-space'], 'nowrap');
});

test('large letters (320/de/200%): menu pages cap long titles and wrap long buttons inside 320px', () => {
  const menu = parse('src/v2/next/menu/menu.css');
  const title = mediaDeclsFor(menu, /max-width:\s*480px/, 'html[data-front="next"] :is([data-next-page="made"], [data-next-page="channels"], [data-next-page="earlier"], .nx-place-head) > .nx-title');
  assert.equal(title['font-size'], 'min(2rem, 36px)');
  assert.equal(title['overflow-wrap'], 'break-word');
  const btn = mediaDeclsFor(menu, /max-width:\s*480px/, 'html[data-front="next"] :is([data-next-page="made"], [data-next-page="channels"], [data-next-page="earlier"]) :is(.nx-btn, .nx-chip)');
  assert.equal(btn['white-space'], 'normal');
  assert.equal(btn['max-width'], '100%');
  assert.equal(btn.height, 'auto');
  const opens = parse('src/v2/next/menu/opens/opens.css');
  assert.equal(mediaDeclsFor(opens, /max-width:\s*480px/, 'html[data-front="next"] .nx-opens > .nx-title')['font-size'], 'min(2rem, 36px)');
  assert.equal(mediaDeclsFor(opens, /max-width:\s*480px/, 'html[data-front="next"] .nx-opens :is(.nx-btn, .nx-chip)')['white-space'], 'normal');
  assert.equal(declsFor(menu, 'html[data-front="next"] .nxm-find-input:placeholder-shown')['text-overflow'], 'ellipsis');
});

test('large letters (320/de/200%): model chat approval and steer/queue buttons wrap cleanly while keeping 44 px min-height', () => {
  const css = parse('src/v2/next/rooms/model-chat.css');
  const approve = declsFor(css, 'html[data-front="next"]:root [data-next-chat] .nv-approval [data-slot="button"]');
  assert.equal(approve['min-height'], 'var(--tap)');
  assert.equal(approve['max-width'], '100%');
  assert.equal(approve.height, 'auto');
  assert.equal(approve['white-space'], 'normal');
  assert.equal(approve['text-align'], 'start');
  const endBtn = declsFor(css, 'html[data-front="next"] [data-next-chat] .nxr-composer .nxr-end [data-slot="button"]');
  assert.equal(endBtn['min-height'], 'var(--tap)');
  assert.equal(endBtn['max-width'], '100%');
  assert.equal(endBtn.height, 'auto');
  assert.equal(endBtn['white-space'], 'normal');
  const endSpan = declsFor(css, 'html[data-front="next"] [data-next-chat] .nxr-composer .nxr-end [data-slot="button"] > span');
  assert.equal(endSpan['white-space'], 'normal');
  assert.equal(endSpan.overflow, 'visible');
  assert.equal(declsFor(css, 'html[data-front="next"] [data-next-chat] .nxr-main-row > textarea:placeholder-shown')['text-overflow'], 'ellipsis');
  assert.equal(declsFor(css, 'html[data-front="next"] [data-next-chat] .nxr-main-row > textarea::placeholder')['text-overflow'], 'ellipsis');
  assert.equal(declsFor(css, 'html[data-front="next"] [data-next-chat] .nxr-main-row > textarea')['max-height'], 'min(12rem, calc(var(--visible-viewport-height, 100dvh) * 0.35))');
  const chips = declsFor(css, 'html[data-front="next"] [data-next-chat] .nxr-composer > .composer > ul');
  assert.equal(chips['max-height'], 'calc(var(--visible-viewport-height, 100dvh) * 0.12)');
  assert.equal(chips['overflow-y'], 'auto');
  const note = declsFor(css, 'html[data-front="next"] [data-next-chat] .nxr-composer > .composer > p');
  assert.equal(note['max-height'], 'calc(var(--visible-viewport-height, 100dvh) * 0.08)');
  assert.equal(note['overflow-y'], 'auto');
  assert.equal(declsFor(css, 'html[data-front="next"] [data-next-chat] .nxr-composer > .composer')['flex-wrap'], 'nowrap');
  assert.equal(declsFor(css, 'html[data-front="next"] [data-next-chat] .nxr-composer > .composer')['max-height'], 'max(calc(var(--tap) + 14px), calc(var(--visible-viewport-height, 100dvh) - 156px))');
  assert.equal(declsFor(css, 'html[data-front="next"] [data-next-chat] .nxr-composer > .composer:has(> ul, > p) .nxr-main-row > textarea')['max-height'], 'min(12rem, calc(var(--visible-viewport-height, 100dvh) * 0.18))');
  const stickyRow = declsFor(css, 'html[data-front="next"] [data-next-chat] .nxr-composer > .composer:has(.send.stop) .nxr-main-row');
  assert.equal(stickyRow.position, 'sticky');
  assert.equal(stickyRow.bottom, '0');
  assert.equal(stickyRow.background, undefined);
  assert.equal(stickyRow['border-radius'], undefined);
  const stickyEnd = declsFor(css, 'html[data-front="next"] [data-next-chat] .nxr-composer > .composer:has(.send.stop) .nxr-end');
  assert.equal(stickyEnd.position, 'sticky');
  assert.equal(stickyEnd.bottom, '0');
  assert.equal(stickyEnd['z-index'], undefined);
  assert.equal(stickyEnd.background, undefined);
  assert.equal(stickyEnd['border-radius'], undefined);
  const shortStickyRow = declsFor(css, 'html[data-front="next"][data-short-viewport] [data-next-chat] .nxr-composer > .composer:has(.send.stop) .nxr-main-row');
  assert.equal(shortStickyRow['border-radius'], 'var(--nx-radius-box-chip)');
  assert.equal(shortStickyRow.background, undefined);
  assert.equal(shortStickyRow['background-color'], 'var(--elevated)');
  assert.ok(shortStickyRow['background-image'].includes('var(--nx-pane)') && shortStickyRow['background-image'].includes('linear-gradient(var(--bg), var(--bg))'));
  const shortStickyEnd = declsFor(css, 'html[data-front="next"][data-short-viewport] [data-next-chat] .nxr-composer > .composer:has(.send.stop) .nxr-end');
  assert.equal(shortStickyEnd['border-radius'], 'var(--nx-radius-box-chip)');
  assert.equal(shortStickyEnd.background, undefined);
  assert.equal(shortStickyEnd['background-color'], 'var(--elevated)');
  assert.ok(shortStickyEnd['background-image'].includes('var(--nx-pane)') && shortStickyEnd['background-image'].includes('linear-gradient(var(--bg), var(--bg))'));
  const forcedSticky = mediaDeclsFor(css, /forced-colors:\s*active/, 'html[data-front="next"][data-short-viewport] [data-next-chat] .nxr-composer > .composer:has(.send.stop) :is(.nxr-main-row, .nxr-end)');
  assert.equal(forcedSticky['background-color'], 'Canvas');
  assert.equal(forcedSticky['background-image'], 'none');
});
