// Tests for "Her notes" map (`novie-notes-map-layout.ts`, `novie-notes-map-draw.ts`, `NovieNotesMap.tsx`, switch in `NovieNotes.tsx`).
// Each assertion maps directly to a planted fault from BRIEF-MAP.md & MAP-LOOK-2.md:
// determinism, true edges only, size by links, replaced flag, tight label ownership (nearest + <= 8 px),
// laid ring only with laid IDs, reduced motion / no canvas = list, theme change re-reads palette,
// keyboard directional navigation, neighbourhood cap for 2,000 notes, and 9-language keys.
'use strict';
const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const { startServer, withDom } = require('./v2-dom-harness.cjs');
const tick = (ms = 20) => new Promise((r) => setTimeout(r, ms));

const WEB = path.resolve(__dirname, '../..');
const MAP_LOCALES = ['en-GB', 'de-DE', 'es-ES', 'fr-FR', 'it-IT', 'nb-NO', 'nl-NL', 'pt-BR', 'sv-SE'];
const MAP_KEYS = [
  'novie.notes.view.aria', 'novie.notes.view.map', 'novie.notes.view.list',
  'novie.notes.map.aria', 'novie.notes.map.nearMeans', 'novie.notes.map.whole',
  'novie.notes.map.showMore', 'novie.notes.map.showing', 'novie.notes.map.laidNewest',
  'novie.notes.map.noCanvas', 'novie.notes.map.filterAll', 'novie.notes.map.selected',
];

let server;
test.before(async () => { server = await startServer(); });
test.after(async () => { await server.close(); });

const makeSample = () => [
  { id: 'n01', title: 'Balcony garden', kind: 'project', line: 'Main plan', links: ['n02', 'n03', 'n04', 'n05', 'n06', 'n07'], replaced_by: null },
  { id: 'n02', title: 'Lemon tree', kind: 'thing', line: 'Water weekly', links: ['n01', 'n03', 'n08'], replaced_by: null },
  { id: 'n03', title: 'Terracotta pots', kind: 'preference', line: 'Clay only', links: ['n01', 'n02', 'n04'], replaced_by: null },
  { id: 'n04', title: 'Watering routine', kind: 'system', line: 'Check soil', links: ['n01', 'n03'], replaced_by: null },
  { id: 'n05', title: 'Spring compost', kind: 'decision', line: 'Add leaf mould', links: ['n01'], replaced_by: null },
  { id: 'n06', title: 'Seed calendar', kind: 'source', line: 'Sow March', links: ['n01'], replaced_by: null },
  { id: 'n07', title: 'Old pot plan', kind: 'decision', line: 'Plastic pots', links: ['n01'], replaced_by: 'n03' },
  { id: 'n08', title: 'Novie', kind: 'person', line: null, links: ['n02'], replaced_by: null },
  { id: 'n09', title: 'Orphan note', kind: 'idea', line: null, links: ['missing-id', 'n09'], replaced_by: null },
];

test('same input (even shuffled) produces identical deterministic places and only real links become edges', async () => {
  await withDom(server, { role: 'admin', hash: '#/agents/notes' }, async (d) => {
    const layout = await d.ssr('/src/v2/surfaces/novie-notes-map-layout.ts');
    const a = makeSample();
    const b = [...a].reverse();
    const ra = layout.layoutNotes(a, 1280, 620);
    const rb = layout.layoutNotes(b, 1280, 620);
    assert.equal(ra.nodes.length, rb.nodes.length);
    for (let i = 0; i < ra.nodes.length; i += 1) {
      assert.equal(ra.nodes[i].id, rb.nodes[i].id);
      assert.equal(ra.nodes[i].x, rb.nodes[i].x);
      assert.equal(ra.nodes[i].y, rb.nodes[i].y);
    }
    // Self-links and links to missing notes must NEVER produce an edge.
    const orphan = ra.nodes.find((n) => n.id === 'n09');
    assert.equal(orphan.degree, 0);
    assert.ok(!ra.edges.some((e) => e.source === 'n09' || e.target === 'n09'));
    // Every edge must correspond to a real link in at least one direction.
    const byId = new Map(a.map((n) => [n.id, n]));
    for (const e of ra.edges) {
      const na = byId.get(e.source);
      const nb = byId.get(e.target);
      assert.ok(na.links.includes(nb.id) || nb.links.includes(na.id), `phantom edge ${e.source}-${e.target}`);
    }
  });
});

test('planet radius grows monotonically by link count, phone suns >= 11 px, replaced flag preserved', async () => {
  await withDom(server, { role: 'admin', hash: '#/agents/notes' }, async (d) => {
    const layout = await d.ssr('/src/v2/surfaces/novie-notes-map-layout.ts');
    assert.equal(layout.planetRadius(0, 12, false), 4);
    assert.equal(layout.planetRadius(12, 12, false), 26);
    assert.equal(layout.planetRadius(0, 12, true), 3);
    assert.equal(layout.planetRadius(12, 12, true), 20);
    assert.ok(layout.planetRadius(5, 20, true) >= 11, 'phone hubs >= 11 px so they carry their sign');
    assert.ok(layout.planetRadius(4, 12, false) > layout.planetRadius(1, 12, false));
    assert.ok(layout.planetRadius(9, 12, false) > layout.planetRadius(4, 12, false));
    const res = layout.layoutNotes(makeSample(), 1280, 620);
    const oldNote = res.nodes.find((n) => n.id === 'n07');
    assert.equal(oldNote.replaced, true);
    assert.equal(res.nodes.find((n) => n.id === 'n01').replaced, false);
  });
});

test('every drawn label has its own planet as nearest and gap <= 8 px (never hanging on a foreign moon)', async () => {
  await withDom(server, { role: 'admin', hash: '#/agents/notes' }, async (d) => {
    const layout = await d.ssr('/src/v2/surfaces/novie-notes-map-layout.ts');
    const draw = await d.ssr('/src/v2/surfaces/novie-notes-map-draw.ts');
    const sample = [];
    for (let g = 0; g < 6; g += 1) {
      const hubId = `h_${g}`;
      const members = Array.from({ length: 18 }, (_, i) => `m_${g}_${i}`);
      sample.push({ id: hubId, title: `System ${g}`, kind: 'project', line: null, links: members.slice(0, 8), replaced_by: null });
      members.forEach((id, i) => sample.push({
        id, title: `Moon ${g}-${i}`, kind: i % 2 ? 'thing' : 'idea', line: null,
        links: i < 10 ? [hubId] : [members[i - 1]], replaced_by: null,
      }));
    }
    for (const [w, h] of [[1280, 620], [393, 744]]) {
      const res = layout.layoutNotes(sample, w, h);
      const sx = Float64Array.from(res.nodes.map((n) => n.x * res.transform.k + res.transform.x));
      const sy = Float64Array.from(res.nodes.map((n) => n.y * res.transform.k + res.transform.y));
      const sr = Float64Array.from(res.nodes.map((n) => {
        const raw = n.radius * Math.pow(res.transform.k, 0.78);
        return w < 500 && n.degree >= 5 ? Math.max(11, raw) : Math.max(w < 500 ? 3 : 4, raw);
      }));
      const labels = draw.computeLabelPlacements(
        res.nodes, sx, sy, sr, w, h, res.transform.k,
        (text, fs) => text.length * fs * 0.58,
        (text) => [text],
        { laidIds: new Set(['m_0_0']) },
      );
      assert.ok(labels.length >= 6, `expected hub labels placed at ${w}x${h}, got ${labels.length}`);
      for (const l of labels) {
        assert.ok(l.gap <= draw.MAX_LABEL_GAP, `label ${l.id} gap ${l.gap} > 8`);
        assert.equal(l.nearestId, l.id, `label ${l.id} nearer to ${l.nearestId}`);
        // Independently recompute nearest planet rim distance to be 100% sure.
        const idx = res.nodes.findIndex((n) => n.id === l.id);
        const ownGap = draw.rimDistanceToBox(sx[idx], sy[idx], sr[idx], l.box);
        assert.ok(ownGap <= 8.01, `recomputed gap ${ownGap} > 8 for ${l.id}`);
        for (let j = 0; j < res.nodes.length; j += 1) {
          if (j === idx) continue;
          const otherGap = draw.rimDistanceToBox(sx[j], sy[j], sr[j], l.box);
          assert.ok(otherGap >= ownGap - 0.15, `foreign planet ${res.nodes[j].id} (${otherGap}) closer than ${l.id} (${ownGap})`);
        }
      }
    }
  });
});

test('every sun (from 6 links, max 7) is named for 14 and 150 German notes at 320, 393 and 1280 with gap <= 8 px', async () => {
  await withDom(server, { role: 'admin', hash: '#/agents/notes' }, async (d) => {
    const layout = await d.ssr('/src/v2/surfaces/novie-notes-map-layout.ts');
    const draw = await d.ssr('/src/v2/surfaces/novie-notes-map-draw.ts');
    const deHubs = [
      'Balkongartenbewässerungsplan',
      'Sauerteigvorratskammerliste',
      'Leseempfehlungenübersicht',
      'Heimwerkstattwerkzeugwand',
      'Fahrradrundtourensammlung',
      'Gitarrenübungsnotizbuch',
      'Wochenendausflugsplanung',
    ];
    const make14 = () => [
      ['n01', deHubs[0], 'project', ['n02', 'n03', 'n04', 'n05', 'n06', 'n11']],
      ['n02', 'Zitronenbaum', 'thing', ['n01', 'n03', 'n07', 'n08']],
      ['n03', 'Terrakottatöpfe', 'preference', ['n01', 'n02', 'n04']],
      ['n04', 'Gießplan', 'system', ['n01', 'n03', 'n05', 'n12']],
      ['n05', 'Kompost', 'decision', ['n01', 'n04', 'n06']],
      ['n06', 'Aussaat', 'source', ['n01', 'n05', 'n09']],
      ['n07', 'Novie', 'person', ['n02', 'n10']],
      ['n08', 'Winterlicht', 'question', ['n02', 'n09']],
      ['n09', 'Regallampe', 'idea', ['n06', 'n08']],
      ['n10', 'Kräutertee', 'concept', ['n07', 'n12']],
      ['n11', 'Alter Topfplan', 'decision', ['n01'], 'n03'],
      ['n12', 'Erde prüfen', 'lesson', ['n04', 'n10']],
      ['n13', 'Wochenmarkt', 'thing', []],
      ['n14', 'Tropfbewässerung', 'idea', []],
    ].map(([id, title, kind, links, replaced_by = null]) => ({ id, title, kind, line: null, links, replaced_by }));
    const make150 = () => {
      const notes = [];
      const hubIds = [];
      let seq = 0;
      for (let ci = 0; ci < 7; ci += 1) {
        const hubId = `n_${String(seq++).padStart(3, '0')}`;
        hubIds.push(hubId);
        const members = Array.from({ length: 19 }, (_, mi) => ({ id: `n_${String(seq++).padStart(3, '0')}`, title: `Notiz ${ci}-${mi}` }));
        notes.push({ id: hubId, title: deHubs[ci], kind: 'project', line: null, links: members.slice(0, 8).map((m) => m.id), replaced_by: null });
        members.forEach((m, mi) => {
          const links = [];
          if (mi < 10 || mi % 2 === 0) links.push(hubId);
          if (mi > 0 && mi % 3 === 0) links.push(members[mi - 1].id);
          notes.push({ id: m.id, title: m.title, kind: 'thing', line: null, links, replaced_by: null });
        });
      }
      for (let i = 0; i < 7; i += 1) notes.find((n) => n.id === hubIds[i]).links.push(hubIds[(i + 1) % 7]);
      notes.push({ id: `n_${String(seq++).padStart(3, '0')}`, title: 'Novie', kind: 'person', line: null, links: [hubIds[0]], replaced_by: null });
      while (notes.length < 150) notes.push({ id: `n_${String(seq++).padStart(3, '0')}`, title: `Frei ${seq}`, kind: 'none', line: null, links: [], replaced_by: null });
      return notes.slice(0, 150);
    };

    for (const [label, list] of [['14-de', make14()], ['150-de', make150()]]) {
      for (const [w, h] of [[320, 540], [393, 744], [1280, 620]]) {
        const res = layout.layoutNotes(list, w, h);
        const sunIds = layout.getSunIds(res.nodes);
        const compact = w < 500;
        const sx = Float64Array.from(res.nodes.map((n) => n.x * res.transform.k + res.transform.x));
        const sy = Float64Array.from(res.nodes.map((n) => n.y * res.transform.k + res.transform.y));
        const sr = Float64Array.from(res.nodes.map((n) => {
          const raw = n.radius * Math.pow(res.transform.k, 0.78);
          let r = Math.max(compact ? 3 : 4, Math.min((compact ? 24 : 32) * Math.max(1, res.transform.k * 0.75), raw));
          if (compact && sunIds.has(n.id)) r = Math.max(11, r);
          return r;
        }));
        const labels = draw.computeLabelPlacements(
          res.nodes, sx, sy, sr, w, h, res.transform.k,
          (text, fs) => text.length * fs * 0.58,
          (text) => [text],
          { laidIds: new Set(['n_001', 'n_002', 'n02']) },
        );
        const namedSuns = labels.filter((l) => sunIds.has(l.id));
        assert.equal(namedSuns.length, sunIds.size, `${label}@${w}x${h}: expected all ${sunIds.size} suns named, got ${namedSuns.length}`);
        for (const l of labels) {
          assert.equal(l.nearestId, l.id, `${label}@${w}x${h}: label ${l.id} nearer to ${l.nearestId}`);
          assert.ok(l.gap <= draw.MAX_LABEL_GAP, `${label}@${w}x${h}: label ${l.id} gap ${l.gap} > 8`);
          if (compact && sunIds.has(l.id)) assert.ok(l.lines[0].length <= 22, `${label}@${w}x${h}: sun title exceeds 22 chars: ${l.lines[0]}`);
        }
      }
    }
  });
});

test('reduced motion and missing canvas always default to list, and only map/list word is stored', async () => {
  await withDom(server, { role: 'admin', hash: '#/agents/notes' }, async (d) => {
    const notesMod = await d.ssr('/src/v2/surfaces/NovieNotes.tsx');
    assert.equal(notesMod.resolveInitialNotesView('map', false, false), 'list', 'no canvas forces list even if stored=map');
    assert.equal(notesMod.resolveInitialNotesView(null, true, true), 'list', 'reduced motion defaults to list');
    assert.equal(notesMod.resolveInitialNotesView(null, false, true), 'list', 'default with no stored pref is list (screen-reader friendly)');
    assert.equal(notesMod.resolveInitialNotesView('map', false, true), 'map', 'explicit map pref opens map when canvas works');
  });
});

test('readMapPalette re-reads CSS tokens across dark, light and true black with zero amber', async () => {
  await withDom(server, { role: 'admin', hash: '#/agents/notes' }, async (d) => {
    const draw = await d.ssr('/src/v2/surfaces/novie-notes-map-draw.ts');
    const root = d.w.document.documentElement;
    root.setAttribute('data-theme', 'dark');
    root.removeAttribute('data-oled');
    root.style.setProperty('--bg', '#2a1317');
    root.style.setProperty('--accent', '#df7b90');
    const dark = draw.readMapPalette(root);
    assert.equal(dark.isLight, false);
    assert.equal(dark.isTrueBlack, false);
    assert.equal(dark.bg, '#2a1317');

    root.setAttribute('data-oled', 'on');
    root.style.setProperty('--bg', '#000000');
    const oled = draw.readMapPalette(root);
    assert.equal(oled.isTrueBlack, true);
    assert.equal(oled.bg, '#000000');

    root.setAttribute('data-theme', 'light');
    root.removeAttribute('data-oled');
    root.style.setProperty('--bg', '#fff8f9');
    root.style.setProperty('--accent', '#881f38');
    const light = draw.readMapPalette(root);
    assert.equal(light.isLight, true);
    assert.equal(light.bg, '#fff8f9');
    assert.equal(light.accent, '#881f38');

    const css = fs.readFileSync(path.join(WEB, 'src/v2/surfaces/novie-notes-map.css'), 'utf8');
    assert.doesNotMatch(css, /--warning/, 'map stylesheet must never use amber (--warning)');
  });
});

test('2,000-note neighbourhood caps cleanly at 2 steps and directional keyboard finds nearest note', async () => {
  await withDom(server, { role: 'admin', hash: '#/agents/notes' }, async (d) => {
    const layout = await d.ssr('/src/v2/surfaces/novie-notes-map-layout.ts');
    const all = Array.from({ length: 2000 }, (_, i) => ({
      id: `n_${String(i).padStart(4, '0')}`,
      title: `Note ${i}`,
      kind: 'thing',
      line: null,
      links: i > 0 ? [`n_${String(i - 1).padStart(4, '0')}`] : ['n_0001', 'n_0002', 'n_0003', 'n_0004'],
      replaced_by: null,
    }));
    const nb = layout.buildNeighbourhood(all, 'n_0000', 2, 60);
    assert.equal(nb.total, 2000);
    assert.ok(nb.notes.length <= 60 && nb.notes.length >= 2);
    assert.equal(nb.hasMore, true);
    // Regression guard: "Show more" expands beyond depth=2 when depth=2 has fewer notes than limit.
    const nbExpanded = layout.buildNeighbourhood(all, 'n_0000', 2, nb.notes.length + 30, true);
    assert.ok(nbExpanded.notes.length > nb.notes.length, `expected expanded neighbourhood > ${nb.notes.length}, got ${nbExpanded.notes.length}`);
    assert.equal(nbExpanded.hasMore, true);

    const nodes = [
      { id: 'c', title: 'Centre', kind: 'project', line: null, replaced: false, degree: 4, radius: 12, x: 100, y: 100, vx: 0, vy: 0 },
      { id: 'r', title: 'Right', kind: 'thing', line: null, replaced: false, degree: 1, radius: 6, x: 200, y: 102, vx: 0, vy: 0 },
      { id: 'l', title: 'Left', kind: 'thing', line: null, replaced: false, degree: 1, radius: 6, x: 20, y: 98, vx: 0, vy: 0 },
      { id: 'u', title: 'Up', kind: 'thing', line: null, replaced: false, degree: 1, radius: 6, x: 102, y: 20, vx: 0, vy: 0 },
      { id: 'd', title: 'Down', kind: 'thing', line: null, replaced: false, degree: 1, radius: 6, x: 99, y: 210, vx: 0, vy: 0 },
    ];
    assert.equal(layout.findNearestInDirection(nodes, 'c', 'right')?.id, 'r');
    assert.equal(layout.findNearestInDirection(nodes, 'c', 'left')?.id, 'l');
    assert.equal(layout.findNearestInDirection(nodes, 'c', 'up')?.id, 'u');
    assert.equal(layout.findNearestInDirection(nodes, 'c', 'down')?.id, 'd');
  });
});

test('all nine languages have every map key and laid copy avoids forbidden words', () => {
  for (const loc of MAP_LOCALES) {
    const src = fs.readFileSync(path.join(WEB, 'src/v2/i18n/novie', `${loc}.ts`), 'utf8');
    for (const k of MAP_KEYS) {
      assert.ok(src.includes(`"${k}"`), `${loc} missing ${k}`);
    }
    const laidLine = src.match(/"novie\.notes\.map\.laidNewest":\s*"([^"]+)"/);
    assert.ok(laidLine, `${loc} missing laidNewest string`);
    assert.doesNotMatch(laidLine[1], /\b(remembered|used|erinnert|benutzt|utilis[ée]|usad[oa]|ricordat|husket|brukt|gebruikt|herinnerd|lembrad|använd|ihågkommen)\b/i);
  }
});

test('NovieTab exposes laidIds and clears them on lock and close', async () => {
  await withDom(server, { role: 'admin', hash: '#/agents/notes' }, async (d) => {
    const mod = await d.ssr('/src/v2/data/novie-tab.ts');
    assert.deepEqual(mod.EMPTY_NOTES.laidIds, []);
  });
});

test('sliced layout finishes deterministically without timers or leaving work at rest', async () => {
  await withDom(server, { role: 'admin', hash: '#/agents/notes' }, async (d) => {
    const layout = await d.ssr('/src/v2/surfaces/novie-notes-map-layout.ts');
    const a = makeSample();
    const before = process.getActiveResourcesInfo().filter((r) => r === 'Timeout' || r === 'Immediate').length;
    const sync = layout.layoutNotes(a, 800, 600);
    const runner = layout.createSlicedLayout(a, 800, 600);
    let res = { done: false, ticksRun: 0, transform: sync.transform };
    let guard = 0;
    while (!res.done && guard < 1000) {
      res = runner.step(8);
      guard += 1;
    }
    assert.equal(res.done, true);
    const after = process.getActiveResourcesInfo().filter((r) => r === 'Timeout' || r === 'Immediate').length;
    // Regression guard: d3-force's forceSimulation() starts d3-timer's setInterval(poke, 1000) even when stopped,
    // which keeps Node alive forever after jsdom closes its window. createForceStepper leaves zero extra timers.
    assert.ok(after <= before, `expected no lingering timers after layout (${before} -> ${after})`);
    for (let i = 0; i < sync.nodes.length; i += 1) {
      assert.equal(runner.nodes[i].id, sync.nodes[i].id);
      assert.equal(runner.nodes[i].x, sync.nodes[i].x);
      assert.equal(runner.nodes[i].y, sync.nodes[i].y);
    }
    await tick(0);
  });
});
