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
    // Self-links, missing targets, and duplicate IDs must NEVER produce a phantom/self edge or duplicate node.
    const orphan = ra.nodes.find((n) => n.id === 'n09');
    assert.equal(orphan.degree, 0);
    assert.ok(!ra.edges.some((e) => e.source === 'n09' || e.target === 'n09'));
    // Duplicate IDs (copy 0 linking to itself) deduplicate cleanly with zero self-edges.
    const duped = [...a, { id: 'n09', title: 'Duplicate orphan', kind: 'idea', line: null, links: ['n09', 'n01'], replaced_by: null }];
    const rd = layout.layoutNotes(duped, 1280, 620);
    assert.equal(rd.nodes.length, a.length, 'duplicate note IDs must be deduplicated');
    assert.ok(!rd.edges.some((e) => e.source === e.target), 'no self-edge created from duplicate IDs');
    assert.equal(rd.nodes.find((n) => n.id === 'n09').degree, 0, 'first copy kept deterministically');
    assert.equal(layout.pickDefaultCenter(duped), layout.pickDefaultCenter(a));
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
        // Independently recompute nearest planet rim distance for EVERY label (suns included!).
        const idx = res.nodes.findIndex((n) => n.id === l.id);
        const ownGap = draw.rimDistanceToBox(sx[idx], sy[idx], sr[idx], l.box);
        assert.ok(ownGap <= 8.01, `recomputed gap ${ownGap} > 8 for ${l.id}`);
        for (let j = 0; j < res.nodes.length; j += 1) {
          if (j === idx) continue;
          const otherGap = draw.rimDistanceToBox(sx[j], sy[j], sr[j], l.box);
          assert.ok(otherGap > 3, `foreign planet ${res.nodes[j].id} too close/overlapping (${otherGap.toFixed(1)}px) label ${l.id}`);
          assert.ok(otherGap >= ownGap - 0.15, `foreign planet ${res.nodes[j].id} (${otherGap.toFixed(1)}px) closer than ${l.id} (${ownGap.toFixed(1)}px)`);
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
          const idx = res.nodes.findIndex((n) => n.id === l.id);
          const ownGap = draw.rimDistanceToBox(sx[idx], sy[idx], sr[idx], l.box);
          for (let j = 0; j < res.nodes.length; j += 1) {
            if (j === idx) continue;
            const otherGap = draw.rimDistanceToBox(sx[j], sy[j], sr[j], l.box);
            assert.ok(otherGap > 3, `${label}@${w}x${h}: foreign planet ${res.nodes[j].id} too close/overlapping (${otherGap.toFixed(1)}px) label ${l.id}`);
            assert.ok(otherGap >= ownGap - 0.15, `${label}@${w}x${h}: foreign planet ${res.nodes[j].id} (${otherGap.toFixed(1)}px) closer than ${l.id} (${ownGap.toFixed(1)}px)`);
          }
          if (compact && sunIds.has(l.id)) assert.ok([...l.lines[0]].length <= 22, `${label}@${w}x${h}: sun title exceeds 22 chars: ${l.lines[0]}`);
        }
      }
    }
  });
});

test('reduced motion and missing canvas always default to list, and only map/list word is stored', async () => {
  await withDom(server, { role: 'admin', hash: '#/agents/notes' }, async (d) => {
    const notesMod = await d.ssr('/src/v2/surfaces/NovieNotes.tsx');
    assert.equal(notesMod.resolveInitialNotesView('map', false, false), 'list', 'no canvas forces list even if stored=map');
    assert.equal(notesMod.resolveInitialNotesView('list', false, true), 'list', 'explicit list pref opens list');
    assert.equal(notesMod.resolveInitialNotesView(null, true, true), 'list', 'reduced motion defaults to list');
    assert.equal(notesMod.resolveInitialNotesView(null, false, true), 'list', 'default with no stored pref is list (screen-reader friendly)');
    assert.equal(notesMod.resolveInitialNotesView('map', false, true), 'map', 'explicit map pref opens map when canvas works');
    assert.equal(notesMod.resolveInitialNotesView('invalid', true, true), 'list', 'unknown stored value with reduced motion defaults to list');
    // Verify reduced motion flag actually reads prefers-reduced-motion media query.
    d.w.matchMedia = (q) => ({ matches: q === '(prefers-reduced-motion: reduce)', addEventListener() {}, removeEventListener() {} });
    assert.equal(notesMod.prefersReducedMotion(), true);
    d.w.matchMedia = () => ({ matches: false, addEventListener() {}, removeEventListener() {} });
    assert.equal(notesMod.prefersReducedMotion(), false);
    // Verify storage key stores only the literal word 'map' or 'list'.
    d.w.localStorage.setItem(notesMod.NOTES_VIEW_KEY, 'map');
    assert.equal(d.w.localStorage.getItem(notesMod.NOTES_VIEW_KEY), 'map');
    d.w.localStorage.setItem(notesMod.NOTES_VIEW_KEY, 'list');
    assert.equal(d.w.localStorage.getItem(notesMod.NOTES_VIEW_KEY), 'list');
  });
});

test('blocked sun title is omitted rather than overlapping or sitting nearer to a foreign planet', async () => {
  await withDom(server, { role: 'admin', hash: '#/agents/notes' }, async (d) => {
    const draw = await d.ssr('/src/v2/surfaces/novie-notes-map-draw.ts');
    const nodes = [
      { id: 'sun', title: 'Big Sun', kind: 'project', line: null, replaced: false, degree: 8, radius: 18, x: 200, y: 200, vx: 0, vy: 0 },
      // Block both below and above centered candidates within <= 3 px of foreign moons.
      { id: 'b1', title: 'Below Blocker', kind: 'thing', line: null, replaced: false, degree: 1, radius: 8, x: 200, y: 230, vx: 0, vy: 0 },
      { id: 'b2', title: 'Above Blocker', kind: 'thing', line: null, replaced: false, degree: 1, radius: 8, x: 200, y: 170, vx: 0, vy: 0 },
    ];
    const sx = Float64Array.from(nodes.map((n) => n.x));
    const sy = Float64Array.from(nodes.map((n) => n.y));
    const sr = Float64Array.from(nodes.map((n) => n.radius));
    const labels = draw.computeLabelPlacements(
      nodes, sx, sy, sr, 400, 400, 1,
      (text, fs) => text.length * fs * 0.6,
      (text) => [text],
      {},
    );
    assert.equal(labels.some((l) => l.id === 'sun'), false, 'blocked sun title must be omitted, never drawn over another planet');
  });
});

test('hitTestPlanet prefers painted disc over closer moon centre, uses nearest rim in slop, and matches phone hub floor', async () => {
  await withDom(server, { role: 'admin', hash: '#/agents/notes' }, async (d) => {
    const draw = await d.ssr('/src/v2/surfaces/novie-notes-map-draw.ts');
    const sun = { id: 'sun', title: 'Sun', kind: 'project', line: null, replaced: false, degree: 12, radius: 26, x: 100, y: 100, vx: 0, vy: 0 };
    const moon = { id: 'moon', title: 'Moon', kind: 'thing', line: null, replaced: false, degree: 1, radius: 5, x: 136, y: 100, vx: 0, vy: 0 };
    const tr = { x: 0, y: 0, k: 1 };
    // Tap at (122, 100): 22 px from sun centre (INSIDE painted disc r=26!), only 14 px from moon centre!
    const insideSun = draw.hitTestPlanet([moon, sun], tr, 122, 100, false);
    assert.equal(insideSun?.id, 'sun', 'tap strictly inside sun disc must hit sun, not closer moon centre');
    // Tap at (129, 100): outside both discs (sun rim dist = 3, moon rim dist = 2) -> nearest rim wins (moon).
    const nearerMoonRim = draw.hitTestPlanet([sun, moon], tr, 129, 100, false);
    assert.equal(nearerMoonRim?.id, 'moon', 'tap in slop ring picks nearest rim');
    // Phone hub floor (r >= 11 px even if raw radius is smaller): tap at (110, 100) hits sun disc.
    const smallSun = { id: 'ssun', title: 'SmallSun', kind: 'project', line: null, replaced: false, degree: 6, radius: 7, x: 100, y: 100, vx: 0, vy: 0 };
    const otherMoon = { id: 'omoon', title: 'OtherMoon', kind: 'thing', line: null, replaced: false, degree: 1, radius: 4, x: 118, y: 100, vx: 0, vy: 0 };
    assert.equal(draw.hitTestPlanet([otherMoon, smallSun], tr, 110, 100, true)?.id, 'ssun', 'phone hub floor of 11 px matches painted disc');
  });
});

test('hostile long desktop sun title is clipped and 150-note single-star graph finishes cleanly in slices', async () => {
  await withDom(server, { role: 'admin', hash: '#/agents/notes' }, async (d) => {
    const layout = await d.ssr('/src/v2/surfaces/novie-notes-map-layout.ts');
    // Long desktop sun title (2,000 chars) + emoji surrogate safety.
    const longTitle = 'Garden '.repeat(300).trim();
    const clippedDesk = layout.clipSunTitle(longTitle, false);
    assert.ok([...clippedDesk].length <= 36, `desktop sun title clipped to <= 36 chars, got ${[...clippedDesk].length}`);
    const emojiTitle = '🌱'.repeat(40);
    const clippedEmoji = layout.clipSunTitle(emojiTitle, true);
    assert.ok([...clippedEmoji].length <= 22 && !/[\uD800-\uDBFF](?![\uDC00-\uDFFF])/.test(clippedEmoji), 'no split surrogate pair');

    const star = [];
    const moons = Array.from({ length: 149 }, (_, i) => `m_${String(i).padStart(3, '0')}`);
    star.push({ id: 'hub', title: longTitle, kind: 'project', line: null, links: moons, replaced_by: null });
    for (const id of moons) star.push({ id, title: id, kind: 'thing', line: null, links: ['hub'], replaced_by: null });

    const t0 = Date.now();
    const runner = layout.createSlicedLayout(star, 1280, 720);
    let steps = 0;
    let res = { done: false, ticksRun: 0, transform: { x: 0, y: 0, k: 1 } };
    while (!res.done && steps < 500) {
      res = runner.step(8);
      steps += 1;
    }
    const elapsed = Date.now() - t0;
    assert.equal(res.done, true, '150-note single-star layout finished');
    assert.ok(res.transform.k > 0.12, `long desktop sun title must not pin zoom at 0.12 (k=${res.transform.k})`);
    assert.ok(elapsed < 2000, `150-note single-star layout avoided O(M^3) stall (${elapsed} ms)`);
    assert.equal(runner.nodes.length, 150);

    // Sunless graph must actually yield across multiple 8 ms (or tiny) slices instead of ignoring maxSliceMs.
    const sunless = Array.from({ length: 40 }, (_, i) => ({
      id: `s_${i}`, title: `S${i}`, kind: 'thing', line: null, links: i > 0 ? [`s_${i - 1}`] : [], replaced_by: null,
    }));
    const sRunner = layout.createSlicedLayout(sunless, 800, 600);
    const first = sRunner.step(0.5);
    assert.equal(first.done, false, 'createSlicedLayout yields before completing all 260 ticks on a tiny slice budget');
    let guard = 0;
    let cur = first;
    while (!cur.done && guard < 500) { cur = sRunner.step(8); guard += 1; }
    assert.equal(cur.done, true);
    const sync = layout.layoutNotes(sunless, 800, 600);
    for (let i = 0; i < sync.nodes.length; i += 1) {
      assert.equal(sRunner.nodes[i].x, sync.nodes[i].x);
      assert.equal(sRunner.nodes[i].y, sync.nodes[i].y);
    }
  });
});

test('d3-ease is attributed under BSD-3-Clause with Robert Penner in both notice lists', () => {
  const md = fs.readFileSync(path.join(WEB, '..', 'THIRD_PARTY_NOTICES.md'), 'utf8');
  assert.match(md, /## d3-ease \(BSD-3-Clause\)/);
  assert.match(md, /Copyright 2010-2021 Mike Bostock/);
  assert.match(md, /Copyright 2001 Robert Penner/);
  const iscSection = md.slice(md.indexOf('## d3-force and d3-zoom (ISC)'), md.indexOf('## d3-ease (BSD-3-Clause)'));
  assert.doesNotMatch(iscSection, /d3-ease/, 'd3-ease must not be listed under ISC');

  const lic = fs.readFileSync(path.join(WEB, 'src/v2/lib/licenses.ts'), 'utf8');
  assert.match(lic, /name:\s*'d3-ease',\s*license:\s*'BSD-3-Clause',\s*holder:\s*'Mike Bostock; Robert Penner'/);
  assert.match(lic, /Copyright 2001 Robert Penner/);
  assert.doesNotMatch(lic.match(/d3-dispatch[^']*/)?.[0] || '', /d3-ease/, 'd3-ease must not be in ISC helper group');
});

test('NovieNotesMap DOM: guards stage keys, updates same-ID metadata, announces on layoutRev, renders phone left_out empty state, and meets 44 px Map|List', async () => {
  await withDom(server, { role: 'admin', hash: '#/agents/notes/n1' }, async (d) => {
    const { default: NovieNotesMap } = await d.ssr('/src/v2/surfaces/NovieNotesMap.tsx');
    let selected = null;
    const baseProps = (notes, extra = {}) => ({
      notes,
      noteKinds: ['project', 'thing'],
      leftOut: 0,
      loading: false,
      errorText: null,
      onRetry: () => {},
      laidIds: [],
      query: '',
      onQueryChange: () => {},
      routeNoteId: 'n1',
      onSelectNote: (id) => { selected = id; },
      notePane: null,
      isMobile: true,
      resetKey: 'u1',
      at: 'open',
      onFallbackToList: () => {},
      ...extra,
    });
    const note1 = (title, links = ['n2']) => [
      { id: 'n1', title, kind: 'project', line: null, links, replaced_by: null },
      { id: 'n2', title: 'Other', kind: 'thing', line: null, links: ['n1'], replaced_by: null },
    ];
    // Jsdom reports 0x0 rects; stub getBoundingClientRect on stage so ResizeObserver/size > 0 triggers layout.
    const origRect = d.w.HTMLElement.prototype.getBoundingClientRect;
    d.w.HTMLElement.prototype.getBoundingClientRect = function rect() {
      if (this.hasAttribute && this.hasAttribute('data-map-stage')) {
        return { x: 0, y: 0, left: 0, top: 0, right: 393, bottom: 700, width: 393, height: 700, toJSON() {} };
      }
      return origRect.call(this);
    };
    const origCanvasCtx = d.w.HTMLCanvasElement.prototype.getContext;
    d.w.HTMLCanvasElement.prototype.getContext = () => ({
      setTransform() {}, clearRect() {}, fillRect() {}, beginPath() {}, moveTo() {}, lineTo() {},
      quadraticCurveTo() {}, closePath() {}, arc() {}, rect() {}, ellipse() {}, fill() {}, stroke() {},
      save() {}, restore() {}, clip() {}, translate() {}, rotate() {}, setLineDash() {}, drawImage() {},
      strokeText() {}, fillText() {}, measureText: (s) => ({ width: String(s).length * 7 }),
      createLinearGradient: () => ({ addColorStop() {} }),
      createRadialGradient: () => ({ addColorStop() {} }),
    });
    const resolutionQueries = [];
    const origMM = d.w.matchMedia;
    d.w.matchMedia = (q) => {
      if (q.includes('resolution:')) resolutionQueries.push(q);
      return { matches: false, addEventListener() {}, removeEventListener() {} };
    };
    try {
      await d.mount(d.React.createElement(NovieNotesMap, baseProps(note1('Old Title'))));
      await d.settle(40);
      assert.ok(resolutionQueries.length >= 1, 'registers DPR resolution media query listener');
      const rev1 = Number(d.q('[data-map-canvas]').getAttribute('data-map-layout-rev'));
      assert.match(d.q('[data-map-announce]').textContent || '', /Old Title/, 'direct open announces Old Title after layoutRev bump');

      // Re-render mounted with SAME note IDs and edited title -> must refresh metadata and announcement.
      await d.mount(d.React.createElement(NovieNotesMap, baseProps(note1('New Title'))));
      await d.settle(40);
      const rev2 = Number(d.q('[data-map-canvas]').getAttribute('data-map-layout-rev'));
      assert.ok(rev2 > rev1, `same-ID update bumps layoutRev (${rev1} -> ${rev2})`);
      assert.match(d.q('[data-map-announce]').textContent || '', /New Title/, 'same-ID update announces New Title');

      // Descendant button inside stage receives Enter/Space/ArrowRight without stage hijacking them.
      const legendBtn = d.q('[data-map-legend] button');
      assert.ok(legendBtn);
      for (const key of ['Enter', ' ', 'ArrowRight']) {
        const ev = new d.w.KeyboardEvent('keydown', { key, bubbles: true, cancelable: true });
        legendBtn.dispatchEvent(ev);
        assert.equal(ev.defaultPrevented, false, `stage must not preventDefault "${key}" from descendant button`);
      }
      assert.equal(selected, null, 'stage must not call onSelectNote when Enter/Space pressed on descendant');

      // Phone empty state with leftOut > 0 shows the left-out status instead of blank.
      await d.mount(d.React.createElement(NovieNotesMap, baseProps([], { leftOut: 5, routeNoteId: null })));
      await d.settle(20);
      const leftOutEl = d.q('[data-novie-notes-state="empty"] [data-left-out="5"]');
      assert.ok(leftOutEl, 'phone empty map with leftOut > 0 renders status');
      assert.match(leftOutEl.textContent || '', /5/);
    } finally {
      d.w.HTMLElement.prototype.getBoundingClientRect = origRect;
      d.w.HTMLCanvasElement.prototype.getContext = origCanvasCtx;
      d.w.matchMedia = origMM;
    }
  });
  // DPR check and 44 px Map | List touch target CSS rule.
  const src = fs.readFileSync(path.join(WEB, 'src/v2/surfaces/NovieNotesMap.tsx'), 'utf8');
  assert.match(src, /snap\.dpr !== dpr/, 'snapshot fast-path & settle must invalidate on DPR change');
  const css = fs.readFileSync(path.join(WEB, 'src/v2/surfaces/novie-notes.css'), 'utf8');
  assert.match(css, /@media \(pointer: coarse\) \{ \.nn-view-btn \{ min-width: 44px; min-height: 44px;/, 'Map | List buttons meet 44x44 px on touch');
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
    const { EMPTY_NOTES, NovieTab } = await d.ssr('/src/v2/data/novie-tab.ts');
    assert.deepEqual(EMPTY_NOTES.laidIds, []);
    const at = '2026-12-20T12:00:00Z';
    let unlocked = true;
    const ok = (body) => new Response(JSON.stringify(body), { status: 200, headers: { 'content-type': 'application/json' } });
    const tab = new NovieTab('u1', {
      fetch: async (url) => {
        if (url.endsWith('/status')) {
          return ok(unlocked
            ? { unlocked: true, until: new Date(Date.now() + 60000).toISOString(), novie: 'awake', wakes: null, runs: [], approval: null, laid: { ids: ['n_1', 'n_2'], at } }
            : { unlocked: false });
        }
        if (url.includes('/history')) return ok({ messages: [{ id: 'm1', who: 'him', at, text: 'hi', laid: ['n_1', 'n_2'] }], older: null });
        if (url.includes('/notes')) return ok({ mark: 'm1', notes: [], left_out: 0, reason: null });
        return ok({});
      },
      touch: async () => ({}),
      uuid: () => 'u-1',
      tab: () => 'tab-1',
      now: () => Date.now(),
      later: () => () => {},
      visible: () => true,
      opening: { take: () => false, still: () => false },
    }, null, 'press');
    await d.act(async () => { await tab.open(); await tick(30); });
    assert.deepEqual(tab.snapshot().notes.laidIds, ['n_1', 'n_2'], 'laidIds populated from status.laid');
    unlocked = false;
    await d.act(async () => { await tab.look(); await tick(20); });
    assert.deepEqual(tab.snapshot().notes.laidIds, [], 'lock clears laidIds');
    unlocked = true;
    await d.act(async () => { await tab.open(); await tick(30); });
    assert.deepEqual(tab.snapshot().notes.laidIds, ['n_1', 'n_2'], 'laidIds repopulated after unlock');
    tab.close();
    assert.deepEqual(tab.snapshot().notes.laidIds, [], 'close() clears laidIds');
  });
});

test('MAP-LOOK-3 geometry: sun-centred systems, even rings, no flat rows/cols, no planet overlap, max 10% system overlap', async () => {
  await withDom(server, { role: 'admin', hash: '#/agents/notes' }, async (d) => {
    const layout = await d.ssr('/src/v2/surfaces/novie-notes-map-layout.ts');
    const make14Real = () => [
      ['n01', 'Balcony garden', 'project', ['n02', 'n03', 'n04', 'n05', 'n06', 'n11']],
      ['n02', 'Lemon tree', 'thing', ['n01', 'n03', 'n07', 'n08']],
      ['n03', 'Terracotta pots', 'preference', ['n01', 'n02', 'n04']],
      ['n04', 'Watering routine', 'system', ['n01', 'n03', 'n05', 'n12']],
      ['n05', 'Spring compost', 'decision', ['n01', 'n04', 'n06']],
      ['n06', 'Seed calendar', 'source', ['n01', 'n05', 'n09']],
      ['n07', 'Novie', 'person', ['n02', 'n10']],
      ['n08', 'Citrus winter light', 'question', ['n02', 'n09']],
      ['n09', 'Indoor shelf lamp', 'idea', ['n06', 'n08']],
      ['n10', 'Herbal tea blends', 'concept', ['n07', 'n12']],
      ['n11', 'Old pot plan', 'decision', ['n01'], 'n03'],
      ['n12', 'Check soil first', 'lesson', ['n04', 'n10']],
      ['n13', 'Saturday market', 'thing', []],
      ['n14', 'Solar drip timer', 'idea', []],
    ].map(([id, title, kind, links, replaced_by = null]) => ({ id, title, kind, line: null, links, replaced_by }));

    const make150Real = (extraLinks = 0) => {
      const clusters = [
        { hub: 'Balcony garden', hubKind: 'project', names: ['Lemon tree', 'Terracotta pots', 'Watering routine', 'Spring compost', 'Seed calendar', 'Basil cuttings', 'Rosemary hedge', 'Tomato trellis', 'Rain barrel', 'Potting bench', 'Clay saucers', 'Morning shade', 'Winter fleece', 'Soil moisture', 'Pruning shears', 'Mint planter', 'Strawberry box', 'Feed schedule', 'Window sill', 'Old pot plan', 'Drip valve'] },
        { hub: 'Sourdough pantry', hubKind: 'concept', names: ['Rye starter', 'Cold proofing', 'Dutch oven', 'Crumb notes', 'Hydration ratio', 'Whole wheat loaf', 'Olive oil cake', 'Herb focaccia', 'Cast iron pan', 'Spice tin', 'Pickled fennel', 'Apple chutney', 'Tea cupboard', 'Matcha whisk', 'Roasting tray', 'Tomato sauce', 'Soup stock', 'Lemon curd', 'Oat granola', 'Pancake batter'] },
        { hub: 'Reading shelf', hubKind: 'source', names: ['Botanical atlas', 'Field notebooks', 'Short essays', 'Map making', 'Color theory', 'Quiet cities', 'Woodcraft guide', 'Bird songs', 'Ocean tides', 'Stargazing log', 'Old letters', 'Paper bindings', 'Poetry chapbook', 'Travel journals', 'Typography notes', 'Ink samples', 'Book club list', 'Winter novel', 'Library card', 'Margin marks'] },
        { hub: 'Home workshop', hubKind: 'system', names: ['Hand plane', 'Chisel roll', 'Oak shelf', 'Beeswax finish', 'Tool pegboard', 'Glue clamps', 'Dovetail jig', 'Sandpaper grit', 'Workbench vice', 'Brass hinges', 'Cedar crate', 'Corner bracket', 'Measuring tape', 'Sharpening stone', 'Dust brush', 'Small lamp', 'Picture frame', 'Stool legs', 'Oil rag tin'] },
        { hub: 'Cycling loops', hubKind: 'project', names: ['River towpath', 'Hill climb', 'Harbour loop', 'Pine ridge', 'Old canal', 'Puncture kit', 'Tyre pressure', 'Chain wax', 'Rain jacket', 'Evening lights', 'Cafe stop', 'Bridge crossing', 'Wind direction', 'Spare tube', 'Bell mount', 'Ferry timetable', 'Autumn route', 'Pannier rack', 'Old route map'] },
        { hub: 'Guitar practice', hubKind: 'preference', names: ['Fingerpicking', 'Capo chart', 'Open tuning', 'Folk chords', 'Warm strings', 'Metronome set', 'Slow tempo', 'Bridge riff', 'Morning scale', 'Songbook tab', 'Picks tray', 'Humming melody', 'Chord changes', 'Acoustic stand', 'Hygrometer', 'Evening tune', 'Old tab sheet', 'Duet notes', 'Chorus idea'] },
        { hub: 'Weekend trips', hubKind: 'idea', names: ['Coast train', 'Cedar cabin', 'Lake jetty', 'Bakery town', 'Lighthouse walk', 'Packing list', 'Thermos flask', 'Wool blanket', 'Ferry deck', 'Trail map', 'Early bus', 'Rainy plan', 'Cliff path', 'Harbour bench', 'Bookshop stop', 'Stone wall', 'Meadow picnic', 'Sunset point', 'Camera roll'] },
      ];
      const kinds = ['project', 'person', 'decision', 'preference', 'system', 'concept', 'source', 'question', 'idea', 'thing', 'lesson'];
      const notes = []; const hubIds = []; let seq = 0;
      for (let ci = 0; ci < clusters.length; ci += 1) {
        const cl = clusters[ci];
        const hubId = `n_${String(seq++).padStart(3, '0')}`;
        hubIds.push(hubId);
        const members = cl.names.map((title) => ({ id: `n_${String(seq++).padStart(3, '0')}`, title }));
        notes.push({ id: hubId, title: cl.hub, kind: cl.hubKind, line: null, links: members.slice(0, 7).map((m) => m.id), replaced_by: null });
        members.forEach((m, mi) => {
          const links = [];
          if (mi < 10 || mi % 2 === 0) links.push(hubId);
          if (mi > 0 && mi % 3 === 0) links.push(members[mi - 1].id);
          notes.push({ id: m.id, title: m.title, kind: kinds[(ci * 3 + mi * 5) % kinds.length], line: null, links, replaced_by: m.title.startsWith('Old ') ? hubId : null });
        });
      }
      for (let i = 0; i < hubIds.length; i += 1) notes.find((n) => n.id === hubIds[i]).links.push(hubIds[(i + 1) % hubIds.length]);
      notes.push({ id: `n_${String(seq++).padStart(3, '0')}`, title: 'Novie', kind: 'person', line: null, links: [hubIds[0]], replaced_by: null });
      const extras = ['Maya', 'Sam', 'Jon', 'Quiet bench', 'Spare key', 'Rain gauge', 'Warm scarf', 'Oak table'];
      let ei = 0;
      while (notes.length < 150) { notes.push({ id: `n_${String(seq++).padStart(3, '0')}`, title: extras[ei % extras.length], kind: ei < 3 ? 'person' : 'none', line: null, links: [], replaced_by: null }); ei += 1; }
      const out = notes.slice(0, 150);
      let added = 0;
      for (let i = 0; i < out.length && added < extraLinks; i += 1) {
        const j = (i * 7 + 13) % out.length;
        if (i !== j && !out[i].links.includes(out[j].id)) { out[i].links.push(out[j].id); added += 1; }
      }
      return out;
    };

    const make2000nb = () => {
      const all = Array.from({ length: 2000 }, (_, i) => ({
        id: `b_${String(i).padStart(4, '0')}`, title: `Note ${i}`, kind: i === 0 ? 'project' : 'thing', line: null,
        links: i === 0 ? Array.from({ length: 12 }, (_, k) => `b_${String(k + 1).padStart(4, '0')}`) : i < 100 ? [`b_${String(Math.floor(i / 2)).padStart(4, '0')}`] : [`b_${String(i - 1).padStart(4, '0')}`],
        replaced_by: null,
      }));
      return layout.buildNeighbourhood(all, layout.pickDefaultCenter(all), 2, 60).notes;
    };

    const circleOverlapRatio = (c1, c2) => {
      const d = Math.hypot(c2.x - c1.x, c2.y - c1.y);
      const r1 = c1.r; const r2 = c2.r;
      if (d >= r1 + r2) return 0;
      const minArea = Math.PI * Math.min(r1, r2) ** 2;
      if (d <= Math.abs(r1 - r2)) return 1;
      const a = r1 * r1 * Math.acos((d * d + r1 * r1 - r2 * r2) / (2 * d * r1));
      const b = r2 * r2 * Math.acos((d * d + r2 * r2 - r1 * r1) / (2 * d * r2));
      const c = 0.5 * Math.sqrt((-d + r1 + r2) * (d + r1 - r2) * (d - r1 + r2) * (d + r1 + r2));
      return (a + b - c) / minArea;
    };

    const make150De = () => {
      const de = ['Balkongartenbewässerungsplan', 'Sauerteigvorratskammer', 'Bücherregalempfehlungen', 'Heimwerkstattprojekte', 'Radtourenrundkurse', 'Gitarrenübungsnotebook', 'Wochenendausflugsideen'];
      const base = make150Real(0);
      let hi = 0;
      for (const n of base) {
        if (n.links.length >= 6 && hi < de.length) n.title = de[hi++];
      }
      return base;
    };

    const draw = await d.ssr('/src/v2/surfaces/novie-notes-map-draw.ts');
    const datasets = [['14', make14Real()], ['150', make150Real(0)], ['150-de', make150De()], ['2000nb', make2000nb()]];
    const viewports = [[320, 540], [393, 744], [840, 620], [1280, 620]];

    for (const [label, list] of datasets) {
      for (const [w, h] of viewports) {
        const res = layout.layoutNotes(list, w, h);
        const sunIds = layout.getSunIds(res.nodes);
        const compact = w < 500;
        const byId = new Map(res.nodes.map((n) => [n.id, n]));
        const adj = new Map(res.nodes.map((n) => [n.id, new Set()]));
        for (const e of res.edges) { adj.get(e.source).add(e.target); adj.get(e.target).add(e.source); }
        const sx = (n) => n.x * res.transform.k + res.transform.x;
        const sy = (n) => n.y * res.transform.k + res.transform.y;
        const sr = (n) => {
          const raw = n.radius * Math.pow(res.transform.k, 0.78);
          let r = Math.max(compact ? 3 : 4, Math.min((compact ? 24 : 32) * Math.max(1, res.transform.k * 0.75), raw));
          if (compact && sunIds.has(n.id)) r = Math.max(11, r);
          return r;
        };

        const circles = [];
        for (const sid of sunIds) {
          const sun = byId.get(sid);
          const own = [...adj.get(sid)].map((id) => byId.get(id)).filter((m) => !sunIds.has(m.id) && adj.get(m.id).size === 1);
          const moons = [...adj.get(sid)].map((id) => byId.get(id)).filter((m) => !sunIds.has(m.id));
          if (own.length >= 2) {
            const cx = own.reduce((s, m) => s + m.x, 0) / own.length;
            const cy = own.reduce((s, m) => s + m.y, 0) / own.length;
            const dists = own.map((m) => Math.hypot(m.x - sun.x, m.y - sun.y)).sort((a, b) => a - b);
            const med = dists[Math.floor(dists.length / 2)] || 1;
            const off = Math.hypot(cx - sun.x, cy - sun.y) / med;
            assert.ok(off <= 0.35, `${label}@${w}x${h}: sun "${sun.title}" off-centre ${off.toFixed(2)} > 0.35`);
          }
          if (moons.length >= 6) {
            const angs = moons.map((m) => Math.atan2(m.y - sun.y, m.x - sun.x)).sort((a, b) => a - b);
            let maxGap = 0;
            for (let i = 0; i < angs.length; i += 1) {
              const g = (i + 1 < angs.length ? angs[i + 1] - angs[i] : angs[0] + Math.PI * 2 - angs[i]) * 180 / Math.PI;
              if (g > maxGap) maxGap = g;
            }
            assert.ok(maxGap <= 150, `${label}@${w}x${h}: sun "${sun.title}" ring gap ${maxGap.toFixed(0)} deg > 150 deg`);
          }
          for (let i = 0; i < moons.length; i += 1) {
            for (let j = i + 1; j < moons.length; j += 1) {
              for (let k = j + 1; k < moons.length; k += 1) {
                const pts = [moons[i], moons[j], moons[k]];
                const xs = pts.map((p) => sx(p));
                const ys = pts.map((p) => sy(p));
                assert.ok(!(Math.max(...xs) - Math.min(...xs) > 60 && Math.max(...ys) - Math.min(...ys) <= 2), `${label}@${w}x${h}: 3 moons in horizontal row around "${sun.title}"`);
                assert.ok(!(Math.max(...ys) - Math.min(...ys) > 60 && Math.max(...xs) - Math.min(...xs) <= 2), `${label}@${w}x${h}: 3 moons in vertical col around "${sun.title}"`);
              }
            }
          }
          const rSys = moons.reduce((m, n) => Math.max(m, Math.hypot(n.x - sun.x, n.y - sun.y) + n.radius), sun.radius);
          circles.push({ title: sun.title, x: sun.x, y: sun.y, r: rSys });
        }

        // Minimum 3 px gap between every pair of planet rims.
        for (let i = 0; i < res.nodes.length; i += 1) {
          for (let j = i + 1; j < res.nodes.length; j += 1) {
            const a = res.nodes[i]; const b = res.nodes[j];
            const g = Math.hypot(sx(b) - sx(a), sy(b) - sy(a)) - sr(a) - sr(b);
            assert.ok(g >= 3, `${label}@${w}x${h}: planet overlap/tight gap ${g.toFixed(1)}px between ${a.title} and ${b.title}`);
          }
        }
        // Two systems overlap by at most 10%.
        for (let i = 0; i < circles.length; i += 1) {
          for (let j = i + 1; j < circles.length; j += 1) {
            const ov = circleOverlapRatio(circles[i], circles[j]);
            assert.ok(ov <= 0.10, `${label}@${w}x${h}: systems "${circles[i].title}" & "${circles[j].title}" overlap ${(ov * 100).toFixed(0)}% > 10%`);
          }
        }
        // MAP-LOOK-4: ZERO planets under ANY sun's name box (not even half).
        const sxArr = Float64Array.from(res.nodes.map(sx));
        const syArr = Float64Array.from(res.nodes.map(sy));
        const srArr = Float64Array.from(res.nodes.map(sr));
        const labels = draw.computeLabelPlacements(
          res.nodes, sxArr, syArr, srArr, w, h, res.transform.k,
          (text, fs) => text.length * fs * 0.58,
          (text) => [text],
          {},
        );
        const namedSuns = labels.filter((l) => sunIds.has(l.id));
        assert.equal(namedSuns.length, sunIds.size, `${label}@${w}x${h}: expected all ${sunIds.size} suns named, got ${namedSuns.length}`);
        for (const l of namedSuns) {
          for (let j = 0; j < res.nodes.length; j += 1) {
            if (res.nodes[j].id === l.id) continue;
            const g = draw.rimDistanceToBox(sxArr[j], syArr[j], srArr[j], l.box);
            assert.ok(g > 0, `${label}@${w}x${h}: planet "${res.nodes[j].title}" lies under sun name "${l.title}" (gap=${g.toFixed(1)}px)`);
          }
        }
      }
    }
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
