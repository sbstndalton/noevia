'use strict';
// The moving background (src/v2/lib/dots): 2,400 dots in every picture that is drawn, at any speed and size, none off the page or fainter than 12 %; a still picture costs nothing;
// the dust leaves every word readable in every theme; and which picture stands there comes only from what the page says. How it looks is in web/qa/v2-dots.cjs.
const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const { startServer } = require('./v2-dom-harness.cjs');
const { rootVars, resolve } = require('./css-color-eval.cjs');

const V2 = path.join(__dirname, '..', '..', 'src', 'v2');
const read = (f) => fs.readFileSync(path.join(V2, f), 'utf8');
let server, engine, parts, steps, room, dust, theme;
const PAINT = { ink: 'ink', dust: 'dust', yellow: 'yellow', green: 'green' };
const made = { drawn: [], raf: null, turned: null, hidden: false };
const canvas = () => { const c = { style: {}, paint: '' }; const p = { setTransform() {}, clearRect() {}, beginPath() {}, arc() {}, fill() { c.paint = p.fillStyle; }, drawImage(stamp, x, y, s) { made.drawn.push({ paint: stamp.paint, x: x + s / 2, y: y + s / 2, s, a: p.globalAlpha }); }, globalAlpha: 1, fillStyle: '' }; c.getContext = () => p; return c; };
const had = {};
test.before(async () => {
  server = await startServer();
  engine = await server.ssrLoadModule('/src/v2/lib/dots/engine.ts');
  parts = await server.ssrLoadModule('/src/v2/lib/dots/pictures.ts');
  steps = await server.ssrLoadModule('/src/v2/lib/dots/steps.ts');
  room = await server.ssrLoadModule('/src/v2/lib/dots/room.ts');
  dust = await server.ssrLoadModule('/src/v2/lib/dots/dust.ts');
  theme = await server.ssrLoadModule('/src/v2/shell/theme.ts');
  for (const k of ['document', 'window', 'requestAnimationFrame', 'cancelAnimationFrame']) had[k] = Object.getOwnPropertyDescriptor(global, k);
  global.document = { get hidden() { return made.hidden; }, addEventListener: (_n, f) => { made.turned = f; }, createElement: canvas };
  global.window = { devicePixelRatio: 2 };
  global.requestAnimationFrame = (f) => { made.raf = f; return 1; };
  global.cancelAnimationFrame = () => { made.raf = null; };
});
test.after(async () => { await server.close(); for (const [k, d] of Object.entries(had)) if (d) Object.defineProperty(global, k, d); else delete global[k]; });

const STAGE = { x: 0, y: 54, w: 390, h: 194 };
function start(more = {}, paint = PAINT) {
  made.raf = null; made.drawn = [];
  const e = new engine.NoeviaDots({ back: canvas(), front: canvas(), ...more }); let now = 1000, h = 720, stage = STAGE;
  e.paint(paint); e.setTasks([]);
  const it = {
    e, size: (W, H, s) => { h = H; stage = s ?? { x: 0, y: 54, w: W, h: H * 0.27 }; e.place(W, H, stage, H * 0.7); },
    /** Lets the screen offer frames for so long; `each` sees every picture that was drawn. Ends early when nothing is asked for. */
    run: (ms, fps = 60, each = () => {}) => { let n = 0; for (const end = now + ms; now < end;) { now += 1000 / fps; const f = made.raf; made.raf = null; if (!f) break; made.drawn = []; f(now); if (made.drawn.length) { n++; each(made.drawn, stage, h); } } return n; },
  };
  it.size(390, 720, STAGE);
  return it;
}

test('there are 2,400 dots, and in every picture of every change all of them are drawn: at three speeds, two sizes, with twelve lights, with and without motion', () => {
  const { NoeviaDots, SCENES, COUNT } = engine, all = Object.keys(SCENES), states = ['waiting', 'working', 'needs', 'ready'];
  assert.equal(COUNT, 2400); assert.ok(NoeviaDots); assert.equal(all.length, 8);
  let frames = 0, lights = 0;
  for (const reduced of [false, true]) for (const fps of [120, 60, 24]) {
    const { e, run, size } = start({ reduced }); e.working = true;
    const see = (what) => (drawn, stage, h) => {
      frames++;
      assert.equal(drawn.length, COUNT, what);
      for (const d of drawn) {
        if (!(d.x >= 0 && d.y >= 0 && d.x <= 1280 && d.y <= h && d.a >= 0.12 - 1e-6 && d.a <= 1)) assert.fail(`${what}: ${JSON.stringify(d)}`);
        // Above and below the picture's box are words: there it is dust and nothing else. A light on its way is the only one to pass.
      }
      const bright = drawn.filter((d) => (d.y < stage.y || d.y > stage.y + stage.h) && (d.paint !== 'dust' || d.a > 0.12 + 1e-6 || d.s > 1.75));
      assert.ok(bright.length <= lights, `${what}: too bright behind words: ${JSON.stringify(bright.slice(0, 3))}`);
    };
    all.forEach((name, i) => {
      lights = 1 + (i % 4); e.show(name); e.setTasks(states.slice(0, 1 + (i % 4)).map((_s, j) => ({ id: `k${j}`, state: states[(i + j) % 4] }))); run(i % 3 ? 160 : 900, fps, see(name));
      if (i === 3) size(1280, 800); if (i === 6) size(390, 720);
    });
    lights = 8; e.setTasks(Array.from({ length: 12 }, (_, i) => ({ id: `x${i}`, state: states[i % 4] }))); run(900, fps, see('twelve lights')); lights = 0; e.setTasks([]); run(900, fps, see('no lights'));
    const c = e.check(); assert.ok(c.pass, JSON.stringify(c)); assert.equal(c.made, COUNT); assert.ok([...e.x, ...e.y].every(Number.isFinite), 'every dot has a place');
  }
  assert.ok(frames > 500, String(frames));
});

test('a still picture stops the loop, whichever it is; only while she works does one move; and nothing is drawn on a hidden page or without room', () => {
  const { SCENES } = engine;
  for (const name of Object.keys(SCENES)) {
    const { e, run } = start(); e.show(name);
    assert.ok(run(5000) < 299, `${name}: it comes to rest`); assert.equal(made.raf, null, `${name}: and asks for nothing more`);
    e.working = true; e.go(); const n = run(2000); assert.equal(n > 40, SCENES[name].live, `${name}: ${n} pictures in two seconds of work`); assert.ok(n < 70, `${name}: thirty in a second at most`);
    e.working = false; run(3000); assert.equal(made.raf, null, `${name}: her work is over, and it stands still`);
  }
  assert.deepEqual(Object.keys(SCENES).filter((n) => !SCENES[n].live).sort(), ['rest', 'sleep']);
  const { e, run } = start(); e.show('read'); e.working = true; run(1000); assert.ok(made.raf);
  made.hidden = true; assert.equal(run(1000), 0); assert.equal(made.raf, null);
  made.hidden = false; made.turned(); assert.ok(run(500) > 5, 'it goes on when he is back');
  e.leaveOff(); assert.equal(made.raf, null); e.show('look'); e.setTasks([{ id: 'a', state: 'needs' }]); e.go(); assert.equal(made.raf, null, 'without room nothing is drawn');
  e.place(390, 720, STAGE, 500); assert.ok(run(500) > 5);
});

test('with reduced motion no dot travels: between two pictures none is anywhere but in the one or the other', () => {
  const { e, run } = start({ reduced: true }); let last; e.working = true; run(1000, 60, (d) => { last = d; }); const from = last.map((d) => [d.x, d.y]);
  const seen = []; e.show('look'); run(1500, 60, (d) => { seen.push(d.map((x) => [x.x, x.y])); last = d; });
  const to = last.map((d) => [d.x, d.y]);
  assert.ok(seen.length > 3); assert.notDeepEqual(from, to);
  for (const frame of seen) frame.forEach(([x, y], i) => { if (Math.hypot(x - to[i][0], y - to[i][1]) > 0.5) assert.fail(`dot ${i} is on its way`); });
});

test('her question is one small yellow star, from the dust, and answered it is white and then dust again', () => {
  const { e, run } = start(); let last; const see = (d) => { last = d; }, yellow = () => last.filter((d) => d.paint === 'yellow');
  run(3000, 60, see); assert.equal(yellow().length, 0); assert.equal(made.raf, null);
  e.setTasks([{ id: 'q', state: 'needs' }]); run(6000, 60, see); assert.equal(yellow().length, 1, 'and its neighbours take no colour'); assert.ok(Math.abs(yellow()[0].s - 2.9) < 0.1, `a small one: ${yellow()[0].s}`);
  e.setTasks([{ id: 'q', state: 'working' }]); run(4000, 60, see); assert.equal(yellow().length, 0);
  e.setTasks([]); run(4000, 60, see); assert.equal(yellow().length, 0); assert.equal(last.length, 2400); assert.equal(made.raf, null, 'and all is still again');
});
test('counting is not enough: over twelve seconds in which nothing happens every light travels, in small steps, and with reduced motion none does', () => {
  for (const [reduced, scene, state] of [[false, 'rest', 'needs'], [false, 'look', 'working'], [false, 'code', 'ready'], [true, 'rest', 'needs'], [true, 'look', 'working']]) {
    const { e, run } = start({ reduced }), what = `${scene}, ${state}${reduced ? ', reduced' : ''}`, at = () => e.tasks.map((k) => [e.x[k.light], e.y[k.light]]);
    e.show(scene); e.setTasks([0, 1, 2, 3].map((j) => ({ id: `k${j}`, state: j ? 'waiting' : state }))); run(3000);
    const way = [0, 0, 0, 0]; let was = at(), step = 0;
    for (let i = 0; i < 120; i++) { run(100); const now = at(); now.forEach(([x, y], j) => { const d = Math.hypot(x - was[j][0], y - was[j][1]); way[j] += d; step = Math.max(step, d); }); was = now; }
    assert.ok(way.every((w) => (reduced ? w < 1 : w > 8)), `${what}: ${way.map(Math.round)} px`); assert.ok(step < 6, `${what}: ${step} px in a tenth of a second`);
  }
});
test('while a light waits the sky turns: over five seconds the light and the dust have other places to go to, the picture has not; without one, or with reduced motion, nothing has, and the loop stops', () => {
  const { CARRIERS, FIELD, HORIZON, PICTURE } = parts, dustFrom = PICTURE + HORIZON;
  const moved = (e, from) => { const far = (i) => Math.hypot(e.tx[i] - from.x[i], e.ty[i] - from.y[i]) > 0.2; return { picture: Array.from({ length: PICTURE }, (_, i) => i).filter(far).length, dust: Array.from({ length: FIELD }, (_, i) => dustFrom + i).filter(far).length, light: e.tasks.length ? far(e.tasks[0].light) : null }; };
  for (const scene of ['rest', 'code', 'sleep']) for (const [reduced, asks] of [[false, true], [false, false], [true, true], [true, false]]) {
    const { e, run } = start({ reduced }), what = `${scene}${reduced ? ', reduced' : ''}${asks ? ', a light' : ''}`; e.show(scene); if (asks) e.setTasks([{ id: 'q', state: 'needs' }]);
    run(4000); const from = { x: e.tx.slice(), y: e.ty.slice() }, drawn = run(5000), now = moved(e, from);
    if (asks && !reduced) { assert.ok(now.light && now.dust > FIELD / 2, `${what}: ${JSON.stringify(now)}`); assert.equal(now.picture, 0, `${what}: she isn't working, so the picture stands still`); assert.ok(made.raf); assert.ok(drawn > 50 && drawn <= 5 * 16, `${what}: fifteen pictures in a second at most, ${drawn} in five`); }
    else { assert.deepEqual([now.picture, now.dust, now.light || false], [0, 0, false], what); assert.equal(drawn, 0, what); assert.equal(made.raf, null, `${what}: the loop has stopped`); }
  }
  assert.equal(CARRIERS, 16);
});

const ground = (v) => { const hex = (n) => theme.toHex(resolve(`var(--${n})`, v).rgb.map(Math.round)); return { bg: hex('bg'), text: hex('text'), muted: hex('text-muted'), subtle: hex('text-subtle'), accent: hex('accent'), danger: hex('danger') }; };
test('dust behind words: in all ten themes, light, dark and true black, a dot right behind a letter leaves 7:1 for the text and 4.5:1 for the rest', () => {
  const none = [], brighter = [];
  for (const [mode, oled] of [['dark', false], ['dark', true], ['light', false]]) for (const preset of theme.PRESETS.map((p) => p.id)) {
    const g = ground(rootVars({ mode, oled, preset })), c = dust.dustColour(g), name = `${mode}${oled ? ' black' : ''} ${preset}`;
    if (c !== g.muted) none.push(`${name}: ${JSON.stringify(dust.tooLow(g, g.muted))}`);
    if (dust.tooLow(g, g.text).length) brighter.push(name);
  }
  assert.equal(theme.PRESETS.length, 10); assert.deepEqual(none, [], 'the middle grey does it everywhere');
  assert.ok(brighter.includes('dark burgundy'), 'and the text colour would not: that is why it is another one');
});
test('somebody\'s own colours: the dust takes a grey that leaves the words readable, or none lies behind them', () => {
  const own = (o) => { const g = { bg: '#101010', text: '#f5f5f5', accent: '#8ab4ff', danger: '#ff9a8f', ...o }; return { ...g, muted: theme.mix(g.text, g.bg, 0.78), subtle: theme.mix(g.text, g.bg, 0.64), ...o }; };
  const good = own({}); assert.equal(dust.dustColour(good), good.muted);
  assert.equal(dust.dustColour(own({ accent: '#555555' })), null, 'a link that is hard to read already gets nothing behind it');
  let checked = 0;
  for (const bg of ['#000000', '#1a1030', '#777777', '#fdf6e3', '#ffffff']) for (const text of ['#ffffff', '#c8c8c8', '#303030', '#000000']) for (const accent of ['#df7b90', '#2050c8', '#808080']) { const g = own({ bg, text, accent }), c = dust.dustColour(g); checked++; if (c) assert.deepEqual(dust.tooLow(g, c), [], JSON.stringify(g)); }
  assert.equal(checked, 60);
  const { run } = start({}, { ...PAINT, dust: null }); let n = 0;
  run(500, 60, (drawn, s) => { n++; assert.equal(drawn.length, 2400); assert.ok(drawn.every((d) => d.y >= s.y - 1 && d.y <= s.y + s.h + 1), 'every dot is in the picture\'s box'); }); assert.ok(n);
});

const NOW = { doing: null, away: null, sure: true };
const LIVE = { run: 'r1', text: '', aside: '', steps: [], left: 1, since: 1, woke: null, quiet: 1, asleepUntil: null, began: true, stopping: false, attached: true, lost: false };
const state = (o = {}) => ({ at: 'open', mood: 'awake', live: null, card: null, doing: null, ...o });
const at = (...kinds) => ({ ...LIVE, steps: kinds.map((kind, i) => ({ id: `s${i}`, kind, since: 1 })) });
test('every step has its picture, the newest one counts, and she moves it', () => {
  const PICTURES = { read: ['reading', 'memory'], look: ['looking', 'searching', 'browsing', 'screen'], write: ['writing', 'drawing'], weigh: ['planning', 'thinking', 'asking'], code: ['terminal', 'tool', 'helping'], voice: ['listening'] };
  const known = [...read('data/novie-tab.ts').match(/step: ('planning'[^;]*) \| null;/)[1].matchAll(/'(\w+)'/g)].map((m) => m[1]);
  assert.deepEqual(Object.values(PICTURES).flat().sort(), known.sort());
  for (const [picture, all] of Object.entries(PICTURES)) for (const step of all) {
    assert.deepEqual(steps.pictureOf(state({ mood: 'answering', live: at('reading', step) }), NOW), { picture, works: true }, step);
    for (const kind of ['elsewhere', 'own']) assert.deepEqual(steps.pictureOf(state(), { ...NOW, doing: { kind, step } }), { picture, works: true }, `${kind} ${step}`);
  }
});
test('what the page has no word for is the sun, and still: his Diary, a word nobody knows, the night, what isn\'t sure', () => {
  const REST = { picture: 'rest', works: false }, is = (want, s, now) => assert.deepEqual(steps.pictureOf(state(s), { ...NOW, ...now }), want, JSON.stringify([s, now]));
  is(REST, {}); is(REST, { live: LIVE });
  for (const kind of ['diary', 'juggling', 'constructor', '__proto__', 'private']) { is(REST, { live: at('reading', kind) }); is(REST, {}, { doing: { kind: 'own', step: kind } }); }
  is(REST, {}, { doing: { kind: 'night', step: 'reading' } }); is(REST, {}, { doing: { kind: 'own', step: null } });
  is(REST, {}, { sure: false, doing: { kind: 'own', step: 'reading' } }); is(REST, { mood: 'asleep' }, { sure: false });
  is(REST, { live: { ...at('reading'), stopping: true } }); is(REST, { live: { ...at('reading'), run: null } }); is(REST, { live: { ...at('reading'), began: false } }); is(REST, { mood: 'away', live: at('reading') });
  is(REST, { at: 'locked', live: at('reading') });
});
test('the boat is there only where the page says asleep, or away with the time she is back; and it lies still', () => {
  const SLEEPS = { picture: 'sleep', works: false };
  assert.deepEqual(steps.pictureOf(state({ mood: 'asleep' }), NOW), SLEEPS);
  assert.deepEqual(steps.pictureOf(state({ mood: 'away' }), { ...NOW, away: '2027-01-01T07:00:00Z' }), SLEEPS);
  assert.deepEqual(steps.pictureOf(state({ mood: 'away' }), NOW), { picture: 'rest', works: false }, 'away, and nobody knows until when');
  assert.deepEqual(steps.pictureOf(state({ mood: 'asleep', live: { ...LIVE, asleepUntil: '2027-01-01T07:00:00Z' } }), NOW), SLEEPS);
});
test('while she waits for him, or her line is gone, the picture stays what it was and stands still', () => {
  assert.deepEqual(steps.pictureOf(state({ live: at('terminal'), card: { request: 'a' } }), NOW), { picture: 'code', works: false });
  assert.deepEqual(steps.pictureOf(state({ live: { ...at('reading'), lost: true } }), NOW), { picture: 'read', works: false });
});

test('the picture gives its room away before the words need it: first a strip, then nothing', () => {
  const { fullHeight, pictureHeight } = room;
  assert.equal(fullHeight(393, 852), 230); assert.equal(fullHeight(320, 568), 112); assert.equal(fullHeight(1440, 900), 306); assert.equal(fullHeight(2560, 1300), 330);
  const h = (o) => pictureHeight({ free: 680, ask: 0, letter: 16, full: 230, low: false, ...o });
  assert.equal(h({}), 230); assert.equal(h({ ask: 300 }), 230); assert.equal(h({ ask: 460 }), 112); assert.equal(h({ ask: 560 }), 0, 'her question needs it');
  assert.equal(h({ letter: 32, free: 450 }), 0, 'large letters'); assert.equal(h({ letter: 32 }), 230);
  assert.equal(h({ free: 344, low: true }), 112, 'the keyboard is open'); assert.equal(h({ free: 344, low: true, ask: 230 }), 0); assert.equal(h({ free: 250 }), 0, 'a phone on its side');
  for (let free = 0; free < 900; free += 7) for (let ask = 0; ask < 700; ask += 50) { const got = h({ free, ask }); assert.ok(!got || (free - got >= 192 && (!ask || free - got >= ask + 48))); }
});

test('a picture that can\'t be drawn ends the dots, once, and nothing else', () => {
  const { e, run } = start(); const told = []; e.broken = (x) => told.push(String(x)); e.working = true; e.show('read'); run(200);
  e.pen.drawImage = () => { throw new Error('no memory'); }; run(1000);
  assert.deepEqual(told, ['Error: no memory']); assert.equal(made.raf, null); e.go(); assert.equal(made.raf, null);
});

test('switched off, nothing of it is loaded: her page and Settings know only the switch and the count', () => {
  const chat = read('surfaces/NovieChat.tsx');
  assert.match(chat, /const NovieDots = lazy\(\(\) => import\('\.\/NovieDots'\)/); assert.match(chat, /\{moving && at === 'open' && <OnlyForTheEye><Suspense fallback=\{null\}><NovieDots /);
  const files = (dir) => fs.readdirSync(path.join(V2, dir), { withFileTypes: true }).flatMap((e) => (e.isDirectory() ? files(path.join(dir, e.name)) : /\.tsx?$/.test(e.name) ? [path.join(dir, e.name)] : []));
  const users = files('.').filter((f) => !f.includes(path.join('lib', 'dots')) && /from '[^']*(dots\/(engine|pictures|steps|room|dust)|moving-background'|\/NovieDots')/.test(read(f))).sort();
  assert.deepEqual(users, [path.join('components', 'ui', 'moving-background.tsx'), path.join('shell', 'MovingBackgroundRow.tsx'), path.join('surfaces', 'NovieChat.tsx'), path.join('surfaces', 'NovieDots.tsx')]);
  assert.doesNotMatch(read('shell/MovingBackgroundRow.tsx') + chat, /dots\/(engine|pictures|steps|room|dust)|ui\/moving-background/);
  assert.match(read('lib/moving-background.ts'), /readPref<unknown>\(KEY, false\) === true/);
});
