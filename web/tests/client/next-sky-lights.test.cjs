'use strict';
// The lights of his tasks in the sky of the next front end (src/v2/lib/dots/lights.ts, engine.ts): each has a place of its own, and what only waits stands still after a minute.
// Long stretches of the sky's time go by in steps of a tenth of a second, the longest one the engine takes: the same way for a third of the drawings. A file of tests has 120 s in all.
const test = require('node:test');
const assert = require('node:assert/strict');
const { open, close, made, PAINT, STAGE, LINES } = require('./sky-world.cjs');

let engine, parts, words;
test.before(async () => { ({ engine, parts, words } = await open()); });
test.after(close);
const skyMoon = () => parts.moonPicture(new Date('2026-12-30T12:00:00Z'));

// Reuses dot records (or counts only) instead of allocating 2,400 fresh objects per frame on the main canvas.
function fastCanvas(mode = 'count') {
  const c = { style: {}, paint: '', count: 0, drew: false, drawn: [] };
  const stroke = [];
  const push = (paint, x, y, s, a) => {
    c.drew = true;
    const i = c.count++;
    if (mode !== 'record') return;
    if (i < c.drawn.length) {
      const d = c.drawn[i];
      d.paint = paint; d.x = x; d.y = y; d.s = s; d.a = a;
    } else {
      c.drawn.push({ paint, x, y, s, a });
    }
  };
  const p = {
    setTransform() {},
    clearRect() { c.count = 0; c.drew = true; stroke.length = 0; },
    beginPath() {},
    arc() {},
    fillRect(x, y, w) { push(p.fillStyle, x + w / 2, y + w / 2, w, p.globalAlpha); },
    rect(x, y, w) { stroke.push(x + w / 2, y + w / 2, w / 0.89); },
    fill() {
      c.paint = p.fillStyle;
      for (let i = 0; i < stroke.length; i += 3) push(p.fillStyle, stroke[i], stroke[i + 1], stroke[i + 2], p.globalAlpha);
      stroke.length = 0;
    },
    drawImage(stamp, x, y, s) { push(stamp.paint, x + s / 2, y + s / 2, s, p.globalAlpha); },
    globalAlpha: 1,
    fillStyle: '',
  };
  c.getContext = () => p;
  c.dots = () => c.drawn.slice(0, c.count).map((d) => ({ ...d }));
  return c;
}

test('where words begin at the top of a page his lights find free places across the sky: apart, never in a corner, clear of the menu and the words', () => {
  for (const [W, stage, still] of [[390, { x: 0, y: 54, w: 390, h: 329 }, []], [1440, { x: 236, y: 54, w: 884, h: 432 }, [[20, 60, 220, 90], [20, 95, 220, 125], [1140, 60, 1400, 160]]]]) {
    const e = new engine.NoeviaDots({ back: fastCanvas('count') }), talk = [[stage.x + 16, 62, stage.x + 180, 96], [stage.x + 16, 104, stage.x + 150, 122], [stage.x + 16, 150, stage.x + stage.w - 16, 200]]; let now = 1000; made.raf = null;
    e.concept = true; e.words = new words.Words(() => 0); e.words.set(still, talk, { top: 54, bottom: 800 }); e.paint(PAINT); e.asks(null); e.show(parts.PICTURES.rest); e.place(W, 844, stage, 844);
    e.tasks([{ id: 'a', state: 'needs' }, { id: 'b', state: 'needs' }]);
    for (let i = 0; i < 510; i++) { const f = made.raf; made.raf = null; if (!f) break; f(now += 100); if (i < 68) continue;
      const at = e.taskList.map((k) => [e.x[k.crew[0]], e.y[k.crew[0]]]);
      for (const [x, y] of at) { assert.ok(x > stage.x + 10 && x < stage.x + stage.w - 10, `${W}: at ${x}`); for (const [l, t, r, b] of [...still, ...talk]) assert.ok(!(x > l && x < r && y > t && y < b), `${W}: ${x}, ${y} is behind a word`); }
      assert.ok(Math.hypot(at[0][0] - at[1][0], at[0][1] - at[1][1]) > 24, `${W}: they stand apart: ${JSON.stringify(at)}`);
    }
  }
});

test('no free place in the whole sky (a small phone, the talk at its end, her question in the box): the lights stand at the edge one below the other, never on one spot', () => {
  const e = new engine.NoeviaDots({ back: fastCanvas('count') }), stage = { x: 0, y: 54, w: 320, h: 250 }, talk = Array.from({ length: 24 }, (_, i) => [16, 58 + i * 22, 304, 77 + i * 22]); let now = 1000; made.raf = null;
  e.concept = true; e.words = new words.Words(() => 0); e.words.set([], talk, { top: 54, bottom: 560 }); e.paint(PAINT); e.asks(null); e.show(parts.PICTURES.rest); e.place(320, 640, stage, 640);
  e.tasks([{ id: 'a', state: 'needs' }, { id: 'b', state: 'needs' }, { id: 'c', state: 'ready' }]);
  for (let i = 0; i < 900; i++) { const f = made.raf; made.raf = null; if (!f) break; f(now += 34); if (i < 250) continue;
    const at = e.taskList.map((k) => [e.x[k.crew[0]], e.y[k.crew[0]]]); assert.ok(at.every(([x, y]) => x < 16 && x > 2 && y > 54 && y < 616), JSON.stringify(at));
    for (let a = 0; a < at.length; a++) for (let b = 0; b < a; b++) assert.ok(Math.abs(at[a][1] - at[b][1]) > 24, JSON.stringify(at));
  }
});

test('every light has a place of its own, whatever the words leave: yellow first, then green, and a swarm without a place is none', () => {
  const lines = (W, from, step, to) => Array.from({ length: Math.floor((to - from) / step) }, (_, i) => [W * 0.04, from + i * step, W * 0.96, from + i * step + 18]);
  const VIEWS = {
    'a phone, a little sky': [390, 844, { x: 0, y: 54, w: 390, h: 329 }, [[80, 118, 374, 183], ...lines(390, 200, 23, 430)]], 'a phone, hardly any': [390, 844, { x: 0, y: 54, w: 390, h: 329 }, lines(390, 58, 23, 800)],
    'a small phone': [320, 640, { x: 0, y: 54, w: 320, h: 250 }, lines(320, 58, 22, 560)], 'a computer': [1440, 900, { x: 236, y: 54, w: 884, h: 432 }, [[600, 360, 1100, 400], [260, 430, 900, 450]]], 'no words': [390, 844, { x: 0, y: 54, w: 390, h: 329 }, []],
  };
  for (const [name, [W, H, stage, talk]] of Object.entries(VIEWS)) for (const picture of ['rest', 'look']) for (const asks of [null, 'q']) {
    const back = fastCanvas('count'), e = new engine.NoeviaDots({ back }); let now = 1000; made.raf = null; e.concept = true; e.words = new words.Words(() => 0); e.words.set([], talk, { top: 54, bottom: H - 80 }); e.paint(PAINT); e.asks(null); e.show(parts.PICTURES[picture]); e.place(W, H, stage, H);
    e.tasks([['w1', 'working'], ['w2', 'working'], ['r1', 'ready'], ['w3', 'working'], ['n1', 'needs'], ['w4', 'working']].map(([id, state]) => ({ id, state }))); if (asks) e.asks(asks);
    let seen = 0;
    for (let i = 0; i < 476; i++) { const f = made.raf; made.raf = null; if (!f) break; back.count = 0; back.drew = false; f(now += 100); assert.equal(back.count, engine.COUNT); if (i < 20 || i % 2) continue; seen++;
      const there = e.taskList.filter((k) => !k.hidden).map((k) => [...k.spot, k.state]); if (e.waits) there.push([e.tx[e.waits.crew[0]], e.ty[e.waits.crew[0]], 'needs']);
      assert.ok(e.taskList.every((k) => k.state === 'working' || !k.hidden), `${name}: what needs him or is ready is always there`);
      for (let a = 0; a < there.length; a++) for (let b = 0; b < a; b++) { const far = Math.hypot(there[a][0] - there[b][0], there[a][1] - there[b][1]); assert.ok(far >= (there[a][2] === 'working' || there[b][2] === 'working' ? 36 : 26.9), `${name}, ${picture}, ${asks}: ${JSON.stringify([there[a], there[b]])} are ${Math.round(far)} px apart`); }
      for (const [x, y] of there) assert.ok(x > 2 && x < W - 2 && y > 40 && y < H - 20, `${name}: ${x}, ${y}`);
    }
    assert.ok(seen > 100, `${name}: ${seen}`); if (name === 'no words') assert.ok(e.taskList.every((k) => !k.hidden), 'with a whole sky each has its place');
  }
});

// What only waits drifts at full pace for a minute (MOTION.drifts), slows to ~8-10 fps for 5 more minutes (MOTION.idleRest), then rests still (0 frames).
const HIS = [{ id: 'n', state: 'needs' }, { id: 'r', state: 'ready' }];
function sky(tasks, more = {}, mode = 'count') {
  made.raf = null; made.drawn = [];
  const back = fastCanvas(mode), e = new engine.NoeviaDots({ back, ...more });
  let now = 1000, h = 720, stage = STAGE;
  e.words = new words.Words(() => LINES.at);
  e.words.set(LINES.still, LINES.talk, { top: 54, bottom: 500 });
  e.paint(PAINT); e.asks(null); e.tasks([]); e.place(390, h, stage, h * 0.7);
  e.concept = true; e.glow = 1; e.show(parts.PICTURES.rest); e.place(390, 720, STAGE, 504); e.tasks(tasks);
  return {
    e,
    back,
    run: (ms, fps = 60, each = null) => {
      let n = 0;
      for (const end = now + ms; now < end;) {
        now += 1000 / fps;
        const f = made.raf;
        made.raf = null;
        if (!f) break;
        back.drew = false;
        f(now);
        if (back.drew && back.count) { n++; if (each) each(back, stage, h); }
      }
      return n;
    },
    asleep: () => made.raf === null,
    lights: () => e.taskList.map((k) => k.crew.map((i) => [e.x[i], e.y[i], e.a[i], e.s[i], e.dotColour[i]])),
  };
}
test('lights that only wait drift for a minute, slow down for five more, then rest still: hidden/reduced/still draw 0 frames', () => {
  for (const [name, tasks, asks] of [['needs him', [HIS[0]], null], ['she answered', [HIS[1]], null], ['both', HIS, null], ['her question', [], 'q']]) {
    const it = sky(tasks, {}, 'record'); if (asks) it.e.asks(asks);
    it.run(50_000, 30); assert.ok(!it.asleep(), `${name}: it drifts for most of a minute`);
    const before = it.e.sky; it.run(3000, 30); assert.ok(it.e.sky > before, `${name}: and really moves`);
    it.run(10_000, 30); // pass the 60 s mark and enter slow drift
    const idleFramesBefore = it.e.stats.frames, idleSkyBefore = it.e.sky;
    it.run(10_000, 60);
    const idleFrames = it.e.stats.frames - idleFramesBefore;
    assert.ok(!it.asleep(), `${name}: slow drift stays alive after 1 min`);
    assert.ok(it.e.sky > idleSkyBefore, `${name}: sky still moves gently during slow drift`);
    assert.ok(idleFrames >= 60 && idleFrames <= 115, `${name}: slow drift pace is ~8-10 fps (${idleFrames} frames in 10 s)`);
    let was = null, step = 0, lastCount = 0;
    it.run(270_000, 1); // drain idleLeft using the engine's 1 s cap per tick before checking the final settle at 60 fps
    it.run(30_000, 60, (b) => { const at = it.lights().map((c) => c[0]); if (was) for (let i = 0; i < at.length; i++) step = Math.hypot(at[i][0] - was[i][0], at[i][1] - was[i][1]); was = at; lastCount = b.count; });
    const last = it.back.dots();
    assert.ok(it.asleep(), `${name}: after 5 more minutes without use it rests still`);
    assert.ok(lastCount > 0, `${name}: rendered before stopping`);
    const restFrames = it.e.stats.frames;
    it.run(60_000, 60);
    assert.equal(it.e.stats.frames, restFrames, `${name}: 0 frames while resting`);
    assert.ok(step < 0.05, `${name}: settles gently before stopping (${step} px)`);
    assert.equal(last.length - last.filter((d) => d.s > 60).length, engine.COUNT, `${name}: all dots are in the last drawing`);
    for (const k of it.e.taskList) { assert.equal(k.crew.length, k.state === 'needs' ? 9 : 14, `${name}: with its tail`); assert.ok(it.e.s[k.crew[0]] > 3.85, `${name}: as large as a light with a glow`); assert.ok(!k.hidden); }
    for (const [state, paint] of [['needs', 'yellow'], ['ready', 'green']]) if (tasks.some((k) => k.state === state)) assert.ok(last.filter((d) => d.paint === paint).length >= 9, `${name}: ${paint}, tail and all`);
    if (asks) assert.ok(last.filter((d) => d.paint === 'yellow').length >= 9, `${name}: yellow`);
  }
});
test('a finger, another page, another picture or another state wakes them for a minute; the same list again, a word that moves and a scroll don\'t', () => {
  const it = sky(HIS), { e } = it, sleeps = () => { it.run(62_000, 10); it.run(308_000, 1); assert.ok(it.asleep(), 'they sleep'); };
  const wakes = (name, does) => { sleeps(); const from = e.sky; does(); assert.ok(!it.asleep(), name); it.run(40_000, 10); assert.ok(!it.asleep() && e.sky > from + 5, `${name}: they drift again`); };
  wakes('a finger', () => { e.touch(200, 400); e.lift(); });
  wakes('a tap', () => e.touch(200, 400, true));
  wakes('another page', () => { e.leaveOff(); e.place(390, 720, { ...STAGE, h: 190 }, 504); e.tasks(HIS); });
  wakes('another picture', () => e.show(parts.PICTURES.look));
  wakes('one is ready now', () => e.tasks([{ id: 'n', state: 'ready' }, HIS[1]]));
  wakes('one more', () => e.tasks([...HIS, { id: 'm', state: 'needs' }]));
  wakes('one less', () => e.tasks([HIS[1]], ['n']));
  wakes('her question', () => e.asks('q'));
  wakes('it is answered', () => e.asks(null));
  for (const [name, does] of [['the same list', () => e.tasks([{ id: 'r', state: 'ready' }])], ['no question, as before', () => e.asks(null)], ['a scroll', () => e.over()], ['the page is drawn anew', () => { e.show(e.picture); e.go(); }]]) {
    sleeps(); const from = e.sky, n = e.stats.frames; does(); it.run(5000); assert.ok(it.asleep(), `${name}: they sleep on`); assert.equal(e.sky, from, name); assert.ok(e.stats.frames - n < 60, `${name}: ${e.stats.frames - n} drawings`);
  }
});
test('what is worked at goes on, and when that ends the others have their minute', () => {
  const it = sky([...HIS, { id: 'w', state: 'working' }]), { e } = it; it.run(130_000, 10); assert.ok(!it.asleep(), 'a task that works never sleeps');
  e.tasks(HIS); it.run(40_000, 10); assert.ok(!it.asleep()); it.run(22_000, 10); it.run(308_000, 1); assert.ok(it.asleep());
  e.show(parts.PICTURES.planet); e.working = true; e.go(); it.run(60_000, 10); assert.equal(made.raf, null, 'E3: quiet Saturn with only waiting/ready lights rests after 45 s');
  e.show(parts.PICTURES.look); e.working = true; e.go(); it.run(130_000, 10); assert.ok(!it.asleep(), 'nor a working step while she works');
  e.working = false; e.go(); it.run(40_000, 10); assert.ok(!it.asleep()); it.run(22_000, 10); it.run(308_000, 1); assert.ok(it.asleep());
  // The minute is a whole one, also when most of it had gone by before she began, and nothing but her work has changed.
  e.touch(200, 400); e.lift(); it.run(50_000, 10); e.working = true; e.go(); it.run(5000, 10); e.working = false; e.go(); it.run(40_000, 10); assert.ok(!it.asleep(), 'a whole minute after her work'); it.run(22_000, 10); it.run(308_000, 1); assert.ok(it.asleep());
});
test('asleep they still get out of the way of words, on their way and not at once; a hidden page doesn\'t use up their minute', () => {
  const it = sky([HIS[0]]), { e } = it; it.run(62_000, 10); it.run(308_000, 1); assert.ok(it.asleep()); const b = e.taskList[0].crew[0], x = e.x[b], y = e.y[b];
  e.words.set([[x - 40, y - 30, x + 40, y + 20]], [], { top: 54, bottom: 500 }); e.over(); let far = 0, was = [x, y];
  it.run(6000, 60, () => { far = Math.max(far, Math.hypot(e.x[b] - was[0], e.y[b] - was[1])); was = [e.x[b], e.y[b]]; });
  assert.ok(it.asleep()); assert.ok(!e.words.behind(e.x[b], e.y[b]), 'no word stands over it'); assert.ok(Math.hypot(was[0] - x, was[1] - y) > 10 && far < 25, `at most ${far} px at a time`);
  const two = sky([HIS[1]]); two.run(20_000, 10); const left = two.e.drift; made.hidden = true; two.run(1000); assert.ok(two.asleep()); made.hidden = false; made.turned(); two.run(100); assert.ok(left - two.e.drift < 0.5); assert.ok(!two.asleep());
});
test('today\'s page keeps its lights as they were', () => { const it = sky(HIS); it.e.concept = false; it.run(130_000, 10); assert.ok(!it.asleep()); });
test('into the Diary nothing of a light goes along, however quickly he gets there: none that is going out, and no colour that still runs', () => {
  const coloured = (b) => { let c = 0; for (let i = 0; i < b.count; i++) if (/yellow|green|flow/.test(b.drawn[i].paint)) c++; return c; };
  const plainCount = (b) => { let c = 0; for (let i = 0; i < b.count; i++) if (b.drawn[i].s < 60) c++; return c; };
  for (const [name, does] of [['a task is done', (e) => e.tasks([HIS[0]], ['r'])], ['one needs him now', (e) => e.tasks([{ id: 'n', state: 'needs' }, { id: 'r', state: 'needs' }])], ['her question stands and her page closes', (e) => e.asks(null)]]) {
    const it = sky(HIS, {}, 'record'), { e } = it; e.asks('q'); it.run(5000, 30); does(e); let seen = 0; it.run(200, 60, (b) => { seen += coloured(b); }); assert.ok(seen > 0, `${name}: there is something to take along`);
    // As the pages do it (moving-background.tsx): the old one leaves, the Diary comes at once with its moon and no task.
    e.asks(null); e.leaveOff(); e.place(390, 720, STAGE, 504); e.show(skyMoon()); e.asks(null); e.tasks([], [], true);
    let n = 0, most = 0; it.run(5000, 60, (b) => { n += 1; most = Math.max(most, coloured(b)); assert.equal(plainCount(b), engine.COUNT); }); assert.ok(n > 5, name); assert.equal(most, 0, `${name}: up to ${most} coloured dots under the moon`);
  }
});
test('back after a while: what changed meanwhile makes no fuss, and no colour goes on from before; back at once, it does', () => {
  for (const [away, waves] of [[2000, 0], [300, 1]]) {
    const it = sky([HIS[0]]), { e } = it, real = performance.now.bind(performance); it.run(3000); let late = 0; Object.defineProperty(performance, 'now', { value: () => real() + late, configurable: true });
    try { e.leaveOff(); late = away; e.place(390, 720, STAGE, 504); e.tasks([HIS[0], { id: 'm', state: 'needs' }]); assert.equal(e.waves.length, waves, `${away} ms away`); } finally { delete performance.now; }
  }
});
