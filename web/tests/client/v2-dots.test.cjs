'use strict';
// The moving background (src/v2/lib/dots): 2,400 dots in every picture that is drawn, at any speed and size, none off the page or fainter than 12 %, and one more while a question waits; a still picture costs nothing;
// the dust leaves every word readable in every theme; and which picture stands there comes only from what the page says. How it looks is in web/qa/v2-dots.cjs.
const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const { startServer } = require('./v2-dom-harness.cjs');
const { rootVars, resolve } = require('./css-color-eval.cjs');

const V2 = path.join(__dirname, '..', '..', 'src', 'v2');
const read = (f) => fs.readFileSync(path.join(V2, f), 'utf8');
let server, engine, parts, words, steps, room, dust, theme;
const PAINT = { ink: 'ink', accent: 'accent', dust: 'dust', yellow: 'yellow', flow: Array.from({ length: 12 }, (_, i) => `flow${i}`) };
const made = { drawn: [], stroke: [], raf: null, turned: null, hidden: false };
const canvas = () => { const c = { style: {}, paint: '' }; const p = { setTransform() {}, clearRect() {}, beginPath() {}, arc() {}, fillRect(x, y, w) { made.drawn.push({ paint: p.fillStyle, x: x + w / 2, y: y + w / 2, s: w, a: p.globalAlpha }); }, rect(x, y, w) { made.stroke.push({ paint: 'quiet', x: x + w / 2, y: y + w / 2, s: w / 0.89, a: p.globalAlpha }); }, fill() { c.paint = p.fillStyle; for (const d of made.stroke.splice(0)) made.drawn.push({ ...d, paint: p.fillStyle, a: p.globalAlpha }); }, drawImage(stamp, x, y, s) { made.drawn.push({ paint: stamp.paint, x: x + s / 2, y: y + s / 2, s, a: p.globalAlpha }); }, globalAlpha: 1, fillStyle: '' }; c.getContext = () => p; return c; };
const had = {};
test.before(async () => {
  server = await startServer();
  engine = await server.ssrLoadModule('/src/v2/lib/dots/engine.ts');
  parts = await server.ssrLoadModule('/src/v2/lib/dots/pictures.ts');
  words = await server.ssrLoadModule('/src/v2/lib/dots/words.ts');
  steps = await server.ssrLoadModule('/src/v2/lib/dots/steps.ts');
  room = await server.ssrLoadModule('/src/v2/lib/dots/room.ts');
  dust = await server.ssrLoadModule('/src/v2/lib/dots/dust.ts');
  theme = await server.ssrLoadModule('/src/v2/shell/theme.ts');
  for (const k of ['document', 'window', 'requestAnimationFrame', 'cancelAnimationFrame']) had[k] = Object.getOwnPropertyDescriptor(global, k);
  global.document = { get hidden() { return made.hidden; }, addEventListener: (_n, f) => { made.turned = f; }, removeEventListener: (_n, f) => { if (made.turned === f) made.turned = null; }, createElement: canvas, querySelector: () => null };
  global.window = { devicePixelRatio: 2 };
  global.requestAnimationFrame = (f) => { made.raf = f; return 1; };
  global.cancelAnimationFrame = () => { made.raf = null; };
});
test.after(async () => { await server.close(); for (const [k, d] of Object.entries(had)) if (d) Object.defineProperty(global, k, d); else delete global[k]; });

const STAGE = { x: 0, y: 54, w: 390, h: 194 };
/** A line that stays, above; and a talk over the lower half of the picture, which can be scrolled. */
const LINES = { at: 0, still: [[90, 20, 300, 38]], talk: Array.from({ length: 30 }, (_, i) => [16, 170 + i * 24, 16 + 120 + (i * 71) % 230, 188 + i * 24]) };
const word = (x, y, near = 0) => { const at = ([l, t, r, b], up) => x >= l - near && x <= r + near && y >= t - up - near && y <= b - up + near; return LINES.still.some((b) => at(b, 0)) || (y >= 54 && y <= 500 && LINES.talk.some((b) => at(b, LINES.at))); };
function start(more = {}, paint = PAINT) {
  made.raf = null; made.drawn = [];
  const e = new engine.NoeviaDots({ back: canvas(), ...more }); let now = 1000, h = 720, stage = STAGE;
  e.words = new words.Words(() => LINES.at); e.words.set(LINES.still, LINES.talk, { top: 54, bottom: 500 });
  e.paint(paint); e.asks(null);
  const it = {
    e, size: (W, H, s) => { h = H; stage = s ?? { x: 0, y: 54, w: W, h: H * 0.27 }; e.place(W, H, stage, H * 0.7); },
    /** Lets the screen offer frames for so long; `each` sees every picture that was drawn. Ends early when nothing is asked for. */
    run: (ms, fps = 60, each = () => {}) => { let n = 0; for (const end = now + ms; now < end;) { now += 1000 / fps; const f = made.raf; made.raf = null; if (!f) break; made.drawn = []; f(now); if (made.drawn.length) { n++; each(made.drawn, stage, h); } } return n; },
  };
  it.size(390, 720, STAGE);
  return it;
}

test('there are 2,400 dots, and in every drawing of every change of the picture all of them are there: at three speeds, two sizes, with and without motion, and while a question stands: its light is lent from the dust', () => {
  const { COUNT } = engine, all = Object.values(parts.PICTURES);
  assert.equal(COUNT, 2400); assert.equal(all.length, 10);
  let frames = 0, asked = 0;
  for (const reduced of [false, true]) for (const fps of [120, 60, 24]) {
    const { e, run, size } = start({ reduced }); e.working = true;
    const see = (what) => (drawn, _stage, h) => {
      frames++;
      assert.equal(drawn.length, COUNT, what); asked += e.waits ? 1 : 0; const faint = drawn.filter((d) => d.a < 0.12 - 1e-6).length; assert.ok(faint <= engine.LIGHT * e.going.length, `${what}: ${faint} too faint`);
      assert.ok([...e.lent].every((v, i) => !v || i >= parts.PICTURE + parts.HORIZON), 'only dust is lent');
      for (const d of drawn) {
        if (!(d.x >= 0 && d.y >= 0 && d.x <= 1280 && d.y <= h && d.a <= 1)) assert.fail(`${what}: ${JSON.stringify(d)}`);
        // Right behind a word it is dust and nothing else, whatever brought it there.
        if (word(d.x, d.y) && (d.paint !== 'dust' || d.a > 0.12 + 1e-6 || d.s > 1.76)) assert.fail(`${what}: too bright behind words: ${JSON.stringify(d)}`);
      }
    };
    all.forEach((p, i) => { e.show(p); e.asks(i % 3 ? null : `q${i}`); LINES.at = (i * 37) % 160; e.over(); run(i % 3 ? 160 : 900, fps, see(String(i))); if (i === 3) size(1280, 800); if (i === 6) size(390, 720); });
    LINES.at = 0; e.over(); e.asks(null); run(3000, fps, see('answered')); assert.ok(![...e.lent].some(Boolean), 'all of it is dust again');
    const c = e.check(); assert.ok(c.pass, JSON.stringify(c)); assert.ok([...e.x, ...e.y].every(Number.isFinite), 'every dot has a place');
  }
  assert.ok(frames > 500 && asked > 100, `${frames} ${asked}`);
});

test('a picture is a list of 1,600 dots; the engine takes any such list, and shows the sun for one that isn\'t whole', () => {
  const { PICTURES, PICTURE } = parts, dots = Array.from({ length: PICTURE }, (_, i) => ({ u: (i % 40) / 40 - 0.5, v: Math.floor(i / 40) / 40 - 0.5, s: 2, a: 0.7 })), line = [10, 0.5, 0.7], where = (e) => [...e.tx.slice(0, PICTURE)].sort((a, b) => a - b).join();
  for (const p of Object.values(PICTURES)) { assert.equal(p.dots.length, PICTURE); assert.ok(parts.sound(p)); }
  const sun = where(start().e), square = start().e; square.show({ dots, line }); assert.notEqual(where(square), sun, 'a square nobody has written down here');
  const { e, run } = start(); e.show({ dots, line }); let last; run(4000, 60, (d) => { last = d; }); assert.equal(last.length, 2400); assert.equal(made.raf, null, 'a still one stands still'); e.working = true; e.go(); run(500); assert.equal(made.raf, null);
  const but = (change) => dots.map((d, i) => (i === 700 ? change : d));
  for (const [what, bad] of [['nothing', undefined], ['null', null], ['no list', { line }], ['one too few', { dots: dots.slice(1), line }], ['one too many', { dots: [...dots, dots[0]], line }], ['no number', { dots: but({ u: NaN, v: 0, s: 2, a: 1 }), line }], ['no end', { dots: but({ u: 0, v: Infinity, s: 2, a: 1 }), line }], ['a word', { dots: but({ u: 0, v: '1', s: 2, a: 1 }), line }], ['a size is missing', { dots: but({ u: 0, v: 0, a: 1 }), line }], ['a hole', { dots: but(undefined), line }], ['no horizon', { dots }]]) {
    const { e: x } = start(); x.show(PICTURES.read); x.show(bad); assert.equal(x.picture, PICTURES.rest, what);
  }
  const far = start(); far.e.show({ dots: dots.map((d) => ({ ...d, u: d.u * 50, v: d.v * 50, s: 90 })), line }); far.run(4000, 60, (drawn) => { for (const d of drawn) assert.ok(d.y >= 0 && d.y <= 720 && d.x <= 390 && d.s <= 6, JSON.stringify(d)); }); assert.ok(far.e.check().pass);
});

test('a still picture stops the loop, whichever it is; only while she works does one move; and nothing is drawn on a hidden page or without room', () => {
  const { PICTURES } = parts;
  for (const [name, p] of Object.entries(PICTURES)) {
    const { e, run } = start(); e.show(p);
    assert.ok(run(5000) < 299, `${name}: it comes to rest`); assert.equal(made.raf, null, `${name}: and asks for nothing more`);
    e.working = true; e.go(); const n = run(2000); assert.equal(n > (p.planet ? 24 : 40), !!p.move, `${name}: ${n} pictures in two seconds of work`); assert.ok(n < 70, `${name}: thirty in a second at most`);
    e.working = false; run(3000); assert.equal(made.raf, null, `${name}: her work is over, and it stands still`);
  }
  assert.deepEqual(Object.keys(PICTURES).filter((n) => !PICTURES[n].move).sort(), ['boat', 'rest', 'sleep']);
  const { e, run } = start(); e.show(PICTURES.read); e.working = true; run(1000); assert.ok(made.raf);
  made.hidden = true; assert.equal(run(1000), 0); assert.equal(made.raf, null);
  made.hidden = false; made.turned(); assert.ok(run(500) > 5, 'it goes on when he is back');
  e.leaveOff(); assert.equal(made.raf, null); e.show(PICTURES.look); e.asks('a'); e.go(); assert.equal(made.raf, null, 'without room nothing is drawn');
  e.place(390, 720, STAGE, 500); assert.ok(run(500) > 5);
});

test('a device that can\'t hold 24 pictures a second gets two points instead of three, once, and nothing jumps by it; a quick one keeps three', () => {
  global.window.devicePixelRatio = 3;
  try {
    const at = (fps, ms) => { const it = start(); it.e.show(parts.PICTURES.read); it.e.working = true; it.e.go(); it.run(ms, fps); return it; }, wide = (e) => e.back.width / 390;
    assert.equal(wide(at(60, 20000).e), 3); assert.equal(wide(at(18, 2500).e), 3, 'a short while says nothing');
    const slow = at(18, 9000); assert.equal(wide(slow.e), 2); const was = [...slow.e.x]; slow.run(20000, 60); assert.equal(wide(slow.e), 2, 'and it stays so'); assert.equal(was.length, 2400); assert.ok(slow.e.check().pass);
  } finally { global.window.devicePixelRatio = 2; }
});

test('with reduced motion no dot travels: between two pictures none is anywhere but in the one or the other', () => {
  const { e, run } = start({ reduced: true }); let last; e.working = true; run(1000, 60, (d) => { last = d; }); const from = last.map((d) => [d.x, d.y]);
  const seen = []; e.show(parts.PICTURES.look); run(1500, 60, (d) => { seen.push(d.map((x) => [x.x, x.y])); last = d; });
  const to = last.map((d) => [d.x, d.y]);
  assert.ok(seen.length > 3); assert.notDeepEqual(from, to);
  for (const frame of seen) frame.forEach(([x, y], i) => { if (Math.hypot(x - to[i][0], y - to[i][1]) > 0.5) assert.fail(`dot ${i} is on its way`); });
});

test('her question is one yellow light with a short tail, lent from the dust, and it goes out within a second when it is answered; a new one brings the next', () => {
  for (const reduced of [false, true]) {
    const { e, run } = start({ reduced }); let last; const see = (d) => { last = d; assert.equal(d.length, 2400); }, yellow = () => last.filter((d) => d.paint === 'yellow').sort((a, b) => b.s - a.s), lent = () => [...e.lent].filter(Boolean).length;
    run(3000, 60, see); assert.equal(yellow().length, 0); assert.equal(made.raf, null);
    e.asks('q'); run(6000, 60, see); assert.equal(lent(), 9); const [head] = yellow(); assert.ok(yellow().length > 6 && yellow().length <= 9, String(yellow().length)); assert.ok(Math.abs(head.s - 4.8) < 0.1, `one light: ${head.s}`); assert.ok(yellow().slice(1).every((d) => d.s < 4 && d.x > head.x && d.y < head.y), 'its tail runs to the upper right');
    LINES.at = 110; e.over(); run(4000, 60, see); const now = yellow(); assert.ok(word(80, now[0].y, 4), 'the talk has come over its place'); assert.ok(!word(now[0].x, now[0].y), 'and it can be seen beside the words'); assert.equal(now.length, 9); assert.ok(now.every((d) => Math.abs(d.x - now[0].x) < 3), 'with its tail straight up beside them'); LINES.at = 0;
    e.asks('q'); assert.equal(lent(), 9, 'asked again it is the same one'); e.asks(null); if (!reduced) { run(100, 60, see); assert.equal(yellow().length > 0, true, 'it goes out, it is not cut off'); } run(900, 60, see); assert.equal(yellow().length, 0, 'gone'); assert.equal(lent(), 0); run(6000, 60, see); assert.equal(made.raf, null, 'and all is still again');
    e.asks('r'); run(200, 60, see); e.asks('s'); run(100, 60, see); e.asks(null); e.asks('t'); run(4000, 60, see); assert.equal(lent(), 9, 'one after the other, and only the last is there'); e.asks(null); run(4000, 60, see); assert.equal(lent(), 0); assert.ok(e.check().pass);
  }
});
test('the colour that runs out from it: each dot takes it as the front comes and lets go of it as soon as that is past; with reduced motion the near ones take it once', () => {
  LINES.at = -1000; const { e, run } = start(); run(3000); e.asks('q'); const w = e.waves[0]; assert.ok(w.flow); let seen = 0;
  run(1650, 60, (drawn) => { const front = w.t * 170; for (const d of drawn) if (/^flow/.test(d.paint)) { seen++; const far = Math.hypot(d.x - w.x, d.y - w.y); assert.ok(far <= front + 6 && far >= front - 96, `a dot ${Math.round(far)} px away has colour while the front is at ${Math.round(front)}`); } });
  assert.ok(seen > 200, String(seen)); run(1000); assert.equal(e.waves.length, 0);
  const calm = start({ reduced: true }); calm.run(1000); calm.e.asks('q'); const from = [...calm.e.x]; let near = 0; calm.run(3000, 60, (drawn) => { near += drawn.filter((d) => /^flow/.test(d.paint)).length; }); assert.ok(near > 20); assert.ok([...calm.e.x].every((x, i) => calm.e.lent[i] || Math.abs(x - from[i]) < 0.01)); assert.equal(made.raf, null); LINES.at = 0;
});
test('his finger: the dots around it make way and come back by themselves, and then the loop stops; a tap sends a ring without colour; with reduced motion nothing of it', () => {
  LINES.at = -1000; const { e, run } = start(); run(3000); assert.equal(made.raf, null); const home = [[...e.x], [...e.y]], at = [195, 160], near = () => [...e.x].filter((x, i) => i < 1600 && Math.hypot(x - at[0], e.y[i] - at[1]) < 20).length, before = near();
  assert.ok(before > 20, String(before)); for (let i = 0; i < 12; i++) { e.touch(at[0] + (i % 2), at[1]); run(50, 60, (d) => assert.equal(d.length, 2400)); }
  assert.ok(near() < before / 3, `${near()} of ${before}`); assert.ok([...e.x].some((x, i) => Math.hypot(x - home[0][i], e.y[i] - home[1][i]) > 15)); assert.ok([...e.x].every((x, i) => Math.hypot(home[0][i] - at[0], home[1][i] - at[1]) < 130 || Math.hypot(x - home[0][i], e.y[i] - home[1][i]) < 1), 'far away nothing stirs');
  e.lift(); assert.ok(run(6000) > 5); assert.equal(made.raf, null, 'no loop is left'); assert.ok([...e.x].every((x, i) => Math.hypot(x - home[0][i], e.y[i] - home[1][i]) < 1.6), 'all of them are back');
  e.touch(at[0], at[1]); run(100); e.finger.at -= 2000; run(6000); assert.equal(made.raf, null, 'a finger that only rests there ends by itself');
  let paints = new Set(); e.touch(100, 150, true); run(6000, 60, (d) => { for (const x of d) paints.add(x.paint); }); assert.deepEqual([...paints].sort(), ['dust', 'ink'], 'no colour, and behind words the grey as ever'); assert.equal(made.raf, null); assert.ok(e.check().pass);
  const calm = start({ reduced: true }); calm.run(1000); calm.e.touch(...at); calm.e.touch(...at, true); assert.equal(made.raf, null); assert.equal(calm.e.waves.length, 0); LINES.at = 0;
});
test('counting is not enough: over twelve seconds in which nothing happens the light travels, in small steps, and with reduced motion it doesn\'t', () => {
  for (const [reduced, scene] of [[false, 'rest'], [false, 'look'], [false, 'code'], [true, 'rest'], [true, 'look']]) {
    const { e, run } = start({ reduced }), what = `${scene}${reduced ? ', reduced' : ''}`, at = () => [e.x[e.waits.crew[0]], e.y[e.waits.crew[0]]];
    LINES.at = -1000; e.show(parts.PICTURES[scene]); e.asks('q'); run(3000); let way = 0, was = at(), step = 0;
    for (let i = 0; i < 120; i++) { run(100); const now = at(), d = Math.hypot(now[0] - was[0], now[1] - was[1]); way += d; step = Math.max(step, d); was = now; }
    assert.ok(reduced ? way < 1 : way > 8, `${what}: ${Math.round(way)} px`); assert.ok(step < 6, `${what}: ${step} px in a tenth of a second`); LINES.at = 0;
  }
});
test('while a question waits the sky turns: over five seconds its dot and the dust have other places to go to, the picture has not; without one, or with reduced motion, nothing has, and the loop stops', () => {
  const { FIELD, HORIZON, PICTURE } = parts, far = (e, from, i) => Math.hypot(e.tx[i] - from.x[i], e.ty[i] - from.y[i]) > 0.2, many = (e, from, first, n) => Array.from({ length: n }, (_, i) => first + i).filter((i) => far(e, from, i)).length;
  for (const scene of ['rest', 'code', 'sleep']) for (const [reduced, asks] of [[false, true], [false, false], [true, true], [true, false]]) {
    const { e, run } = start({ reduced }), what = `${scene}${reduced ? ', reduced' : ''}${asks ? ', a question' : ''}`; e.show(parts.PICTURES[scene]); if (asks) e.asks('q');
    run(4000); const from = { x: e.tx.slice(), y: e.ty.slice() }, drawn = run(5000), picture = many(e, from, 0, PICTURE), dust = many(e, from, PICTURE + HORIZON, FIELD), star = asks ? far(e, from, e.waits.crew[0]) : false;
    assert.equal(picture, 0, `${what}: she isn't working, so the picture stands still`);
    if (asks && !reduced) { assert.ok(star && dust > FIELD / 2, `${what}: ${star} ${dust}`); assert.ok(made.raf); assert.ok(drawn > 50 && drawn <= 5 * 16, `${what}: fifteen pictures in a second at most, ${drawn} in five`); }
    else { assert.deepEqual([dust, star, drawn], [0, false, 0], what); assert.equal(made.raf, null, `${what}: the loop has stopped`); }
  }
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
  const { e, run } = start({}, { ...PAINT, dust: null }); let n = 0;
  run(500, 60, (drawn) => { n++; assert.ok(drawn.length < 2400); assert.ok(drawn.every((d) => !word(d.x, d.y)), 'no dot is behind a letter'); }); assert.ok(n); assert.ok(!e.check().pass && e.stats.max < 2400, 'and the count says what is true');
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
test('what the page has no word for is the sun, and still: his Diary, a word nobody knows, the night', () => {
  const REST = { picture: 'rest', works: false }, is = (want, s, now) => assert.deepEqual(steps.pictureOf(state(s), { ...NOW, ...now }), want, JSON.stringify([s, now]));
  is(REST, {}); is(REST, { live: LIVE });
  for (const kind of ['diary', 'juggling', 'constructor', '__proto__', 'private']) { is(REST, { live: at('reading', kind) }); is(REST, {}, { doing: { kind: 'own', step: kind } }); }
  is(REST, {}, { doing: { kind: 'night', step: 'reading' } }); is(REST, {}, { doing: { kind: 'own', step: null } });
  is(REST, { live: { ...at('reading'), stopping: true } }); is(REST, { live: { ...at('reading'), run: null } }); is(REST, { live: { ...at('reading'), began: false } });
  is(REST, { at: 'locked', live: at('reading') });
});
test('the boat is there only where the page says asleep, or away with the time she is back; and it lies still', () => {
  const SLEEPS = { picture: 'sleep', works: true, between: true };
  assert.deepEqual(steps.pictureOf(state({ mood: 'asleep' }), NOW), SLEEPS);
  assert.deepEqual(steps.pictureOf(state({ mood: 'away' }), { ...NOW, away: '2027-01-01T07:00:00Z' }), SLEEPS);
  assert.deepEqual(steps.pictureOf(state({ mood: 'asleep', live: { ...LIVE, asleepUntil: '2027-01-01T07:00:00Z' } }), NOW), SLEEPS);
});
test('away without a time, or her line gone: nobody can tell, so it is no picture of its own, and the last one stays, still', () => {
  const unknown = (s, now) => assert.equal(steps.pictureOf(state(s), { ...NOW, ...now }), null, JSON.stringify([s, now]));
  unknown({ mood: 'away' }); unknown({ mood: 'away', live: at('reading') }); unknown({ live: { ...LIVE, lost: true } });
  unknown({}, { sure: false }); unknown({}, { sure: false, doing: { kind: 'own', step: 'reading' } }); unknown({ mood: 'asleep' }, { sure: false });
  assert.deepEqual(steps.pictureOf(state({ card: { request: 'a' } }), { ...NOW, sure: false }), { picture: 'rest', works: false }, 'her question stands as before');
  const page = require('node:fs').readFileSync(require('node:path').join(__dirname, '../../src/v2/surfaces/NovieDots.tsx'), 'utf8');
  assert.match(page, /told = useRef<Behind\['picture'\]>\(nextFace \? 'planet' : 'rest'\);\n(?: {2}if \(suppressAction\) told\.current = 'planet';\n {2}else if| {2}if) \(now\) told\.current = now\.picture;\n {2}const shown = useShown\(now \?\? \{ picture: told\.current, works: false \}(?:, suppressAction)?\);/, 'the last one, the planet on /next or the sun elsewhere if there was none');
});
test('while she waits for him, or her line is gone, the picture stays what it was and stands still', () => {
  assert.deepEqual(steps.pictureOf(state({ live: at('terminal'), card: { request: 'a' } }), NOW), { picture: 'code', works: false });
  assert.deepEqual(steps.pictureOf(state({ live: { ...at('reading'), lost: true } }), NOW), { picture: 'read', works: false });
});

test('the picture lies behind the talk; the talk leaves its own top free for it only where that takes nothing from him', () => {
  const { pictureHeight, freeTop } = room, top = (o) => freeTop({ width: 393, height: 852, free: 680, letter: 16, asks: false, low: false, ...o });
  assert.equal(pictureHeight(393, 852, 680), 243); assert.equal(pictureHeight(1440, 900, 700), 315); assert.equal(pictureHeight(320, 568, 400), 170); assert.equal(pictureHeight(393, 852, 210), 210, 'never below the message box'); assert.equal(pictureHeight(393, 300, -5), 0);
  assert.equal(top({}), 243); assert.equal(top({ width: 1440, height: 900 }), 315);
  for (const [what, o] of [['her question stands', { asks: true }], ['the keyboard is open', { low: true }], ['a low screen', { height: 568, free: 400 }], ['large letters', { letter: 32 }], ['a tall message box', { free: 420 }]]) assert.equal(top(o), 0, what);
});
test('under the words more than half of the picture steps back, and only dust is ever lent, whichever picture stands there', () => {
  for (const [name, p] of Object.entries(parts.PICTURES)) {
    LINES.at = -1000; const { e, run } = start(); e.show(p); run(4000); e.asks('q'); assert.ok([...e.lent].every((v, i) => !v || i >= 1900), `${name}: only dust is lent`);
  }
  const share = (at) => { LINES.at = at; const { e, run } = start(); e.show(parts.PICTURES.weigh); let last; run(4000, 60, (d) => { last = d; }); LINES.at = 80; const all = last.filter((d) => d.paint === 'ink' && d.y > 140 && d.y < 196 && !word(d.x, d.y, 3)); LINES.at = 0; return all.filter((d) => d.a < 0.125).length / all.length; };
  const free = share(-1000), under = share(80); assert.ok(free < 0.25, String(free)); assert.ok(under > 0.42, `${under} of them step back`);
});
test('where words lie over it there are fewer bright dots, by number; above them all of them; it follows without a jump, and only while something changes', () => {
  LINES.at = -1000; const { e, run } = start(); let last; const see = (d) => { last = d; }, bright = () => { const at = LINES.at; LINES.at = 60; const n = last.filter((d) => d.paint === 'ink' && d.a > 0.3 && d.y > 112 && d.y < 196 && !word(d.x, d.y, 3)).length; LINES.at = at; return n; }; // the same places both times
  run(4000, 60, see); const alone = bright(); assert.ok(alone > 40, String(alone)); assert.equal(made.raf, null);
  LINES.at = 60; e.over(); const n = run(4000, 60, see), under = bright(); assert.ok(n > 1 && n < 60, `${n} drawings for one step of the talk`); assert.equal(made.raf, null); assert.ok(under < alone * 0.85, `${under} of ${alone}`); assert.equal(last.length, 2400);
  let was = e.cover; LINES.at = 0; e.over(); run(1000, 60, () => { assert.ok(Math.abs(e.cover - was) < 40, 'step by step'); was = e.cover; }); LINES.at = 0;
});
test('every picture ends above the first words when the talk is at its top, at every moment of its movement, and is as large as that allows', () => {
  for (const [W, H, h] of [[390, 844, 241], [320, 640, 182], [1440, 900, 315]]) for (const [name, p] of Object.entries(parts.PICTURES)) {
    LINES.at = -1000; const { e, run } = start(); e.place(W, H, { x: 0, y: 40, w: W, h }, H - 100); e.show(p); e.working = true; e.go(); let low = 0, wide = [W, 0];
    run(12000, 24, () => { for (let i = 0; i < 1600; i++) { low = Math.max(low, e.ty[i]); wide = [Math.min(wide[0], e.tx[i]), Math.max(wide[1], e.tx[i])]; } });
    assert.ok(low <= 40 + h - 20, `${name} at ${W}: down to ${Math.round(low)}, the words begin at ${40 + h}`); assert.ok(wide[0] >= 3 && wide[1] <= W - 3, `${name} at ${W}: ${wide.map(Math.round)}`); assert.ok(e.R > h * 0.36, `${name} at ${W}: ${Math.round(e.R)}`);
  }
  LINES.at = 0;
});
test('the letters of the code picture never stand in one line with a word of the page: there they are dust', () => {
  LINES.at = 80; const { e, run } = start(); e.show(parts.PICTURES.code); let last; run(4000, 60, (d) => { last = d; }); const rows = [0, 1, 2, 3].map((n) => 170 + n * 24 - 80), beside = last.filter((d) => rows.some((y) => d.y > y && d.y < y + 18) && !word(d.x, d.y, 5) && d.a > 0.5);
  assert.ok(beside.length < 25, `${beside.length} bright dots beside the words`); assert.equal(last.length, 2400); LINES.at = 0;
});
test('under words the horizon falls apart into dust, softly, and never behind the message box', () => {
  LINES.at = 0; const { e, run } = start(); let last; e.place(390, 720, STAGE, 256); run(4000, 60, (d) => { last = d; }); const line = last.slice(0, 2400).filter((d) => d.y > 200 && d.y < 300);
  assert.ok(line.length > 200); assert.ok(last.every((d) => d.y <= 257), `${Math.max(...last.map((d) => d.y))}`); const there = last.filter((d) => d.y > 206 && d.y < 226).length; assert.ok(there < 150, `no line runs through the words: ${there} dots where it was`); LINES.at = -1000; const free = start(); free.run(4000, 60, (d) => { last = d; }); assert.ok(last.filter((d) => d.y > 206 && d.y < 226).length > 290, 'and without words it is there'); LINES.at = 0;
});
test('dust that is given back always has a place it can reach: whatever the moment, the loop stops after her question', () => {
  for (let n = 0; n < 60; n++) { const { e, run } = start(); run(300); e.sky = n * 1.7; e.asks(`q${n}`); run(900); e.asks(null); run(6000); assert.equal(made.raf, null, `question ${n}`); for (let i = 0; i < 2400; i++) assert.ok(e.tx[i] >= 3 && e.tx[i] <= 387 && e.ty[i] >= 3 && e.ty[i] <= 717, `${n}: dot ${i} at ${e.tx[i]}, ${e.ty[i]}`); }
});
test('the words themselves: measured once, read again for every drawing, and unchanged ones say so', () => {
  let at = 0; const w = new words.Words(() => at); assert.ok(w.set([], [[20, 100, 200, 118]], { top: 50, bottom: 400 })); assert.ok(!w.set([], [[20, 100, 200, 118]], { top: 50, bottom: 400 }));
  assert.ok(w.behind(30, 110)); assert.ok(!w.behind(210, 110)); assert.ok(!w.behind(30, 130)); at = 40; assert.ok(w.behind(30, 110), 'the place is read once for each drawing'); w.look(); assert.ok(!w.behind(30, 110)); assert.ok(w.behind(30, 70)); at = 80; w.look(); assert.ok(!w.behind(30, 30), 'scrolled out of view');
  assert.equal(w.begin(50), null); at = 0; w.look(); assert.equal(w.begin(50), 100); assert.equal(w.begin(105), 105); assert.equal(w.begin(140), null);
  assert.equal(w.beside(100, 110), 12); assert.equal(w.beside(100, 300), 100);
});

test('a picture that can\'t be drawn ends the dots, once, and nothing else', () => {
  const { e, run } = start(); const told = []; e.broken = (x) => told.push(String(x)); e.working = true; e.show(parts.PICTURES.read); run(200);
  e.pen.drawImage = () => { throw new Error('no memory'); }; run(1000);
  assert.deepEqual(told, ['Error: no memory']); assert.equal(made.raf, null); assert.equal(made.turned, null, 'and it listens for nothing any more'); e.go(); assert.equal(made.raf, null);
});

test('switched off, nothing of it is loaded: her page and Settings know only the switch and the count', () => {
  const chat = read('surfaces/NovieChat.tsx');
  assert.match(chat, /const NovieDots = lazy\(\(\) => import\('\.\/NovieDots'\)/); assert.match(chat, /\{moving && at === 'open' && <OnlyForTheEye><Suspense fallback=\{null\}><NovieDots /);
  const files = (dir) => fs.readdirSync(path.join(V2, dir), { withFileTypes: true }).flatMap((e) => (e.isDirectory() ? files(path.join(dir, e.name)) : /\.tsx?$/.test(e.name) ? [path.join(dir, e.name)] : []));
  const users = files('.').filter((f) => !f.includes(path.join('lib', 'dots')) && /from '[^']*(dots\/(engine|pictures|steps|room|dust|words)|moving-background'|\/NovieDots')/.test(read(f))).sort();
  assert.deepEqual(users, [path.join('components', 'ui', 'moving-background.tsx'), path.join('next', 'Sky.tsx'), path.join('next', 'SkyBehind.tsx'), path.join('next', 'alive', 'keep-page.ts'), path.join('shell', 'MovingBackgroundRow.tsx'), path.join('surfaces', 'NovieChat.tsx'), path.join('surfaces', 'NovieDots.tsx')]);
  assert.doesNotMatch(read('shell/MovingBackgroundRow.tsx') + chat + read('next/alive/keep-page.ts'), /dots\/(engine|pictures|steps|room|dust|words)|ui\/moving-background/);
  assert.match(read('lib/moving-background.ts'), /isNext\(\) \? readPref<unknown>\(NEXT_KEY, true\) : readPref<unknown>\(KEY, false\)\) === true/);
});

test('planet uses accent dots never behind words, turns only while working, and moons orbit behind it at 12 %', () => {
  assert.equal(parts.PICTURES.planet.planet, true);
  assert.deepEqual(parts.PICTURES.planet.line, [4, 0.5, 0.9]);
  assert.deepEqual(parts.MOON_LINE, [20, 0.74, 0.6]);
  assert.equal(parts.moonPicture(new Date('2025-03-14T06:55:00Z')).move, undefined);
  assert.deepEqual(parts.moonPicture(new Date('2025-03-14T06:55:00Z')).line, [20, 0.74, 0.6]);
  assert.equal('moon' in parts.PICTURES, false, 'moon is always built from the date, never cached at module load');
  assert.equal(parts.moonPicture(new Date(NaN)), parts.PICTURES.rest);
  assert.equal(parts.moonPicture(new Date('bad')).dots.length, parts.PICTURE);
  LINES.at = 80;
  const { e, run } = start();
  e.show(parts.PICTURES.planet);
  let last;
  run(4000, 60, (d) => { last = d; });
  assert.equal(last.length, 2400);
  assert.ok(last.some((d) => d.paint === 'accent'), 'planet draws accent dots');
  assert.ok(last.every((d) => !word(d.x, d.y) || d.paint === 'dust'), 'accent never behind words');
  assert.equal(made.raf, null, 'planet stands still when nobody works');
  LINES.at = -1000;
  e.over();
  e.tasks([{ id: 'w1', state: 'working' }]);
  run(2000, 60);
  const k = e.taskList[0];
  let sawBehind = false, minX = Infinity, maxX = -Infinity;
  for (let i = 0; i < 900; i++) {
    run(100, 60, (drawn) => {
      assert.equal(drawn.length, 2400);
      assert.ok(drawn.every((d) => d.a >= 0.12 - 1e-6));
    });
    if (k.behind) sawBehind = true;
    minX = Math.min(minX, e.tx[k.crew[0]]);
    maxX = Math.max(maxX, e.tx[k.crew[0]]);
  }
  assert.ok(maxX - minX > 80, `moon orbits around planet: span ${maxX - minX}`);
  assert.ok(sawBehind, 'moon passes behind planet');
  LINES.at = 0;
});

test('page change under 1.5 s sweeps from where dots were; after 1.5 s it jumps', () => {
  const { e, run } = start();
  e.show(parts.PICTURES.planet);
  run(4000, 60);
  const before = e.x.slice();
  const realNow = performance.now;
  let clock = realNow.call(performance);
  performance.now = () => clock;
  try {
    e.leaveOff();
    clock += 400;
    e.show(parts.PICTURES.code);
    e.place(390, 720, STAGE, 720 * 0.7);
    let maxStep = 0, prev = e.x.slice();
    const moved = e.x.some((x, i) => Math.abs(x - e.tx[i]) > 10);
    assert.ok(moved, 'returning quickly does not jump to targets');
    assert.ok(e.x.every((x, i) => Math.abs(x - before[i]) < 0.01), 'dots start from where they were');
    run(200, 60, () => {
      for (let i = 0; i < parts.PICTURE; i++) maxStep = Math.max(maxStep, Math.abs(e.x[i] - prev[i]));
      prev = e.x.slice();
    });
    assert.ok(maxStep > 0 && maxStep < 120, `smooth step: ${maxStep}`);
    e.leaveOff();
    clock += 2000;
    e.show(parts.PICTURES.rest);
    e.place(390, 720, STAGE, 720 * 0.7);
    assert.ok(e.x.every((x, i) => Math.abs(x - e.tx[i]) < 0.01), 'returning after 1.5 s jumps');
  } finally {
    performance.now = realNow;
  }
});

test('today\'s page: her question goes with the talk when the keyboard takes the room above it or gives it back, and "Deny" is never pushed under the edge', () => {
  const page = read('surfaces/NovieDots.tsx');
  assert.match(page, /ask = talk\.current\?\.querySelector\('\[data-novie-ask\]'\)/); assert.match(page, /holds\(\); follows\(\); both\(\); holds\(\);/); assert.match(page, /scroll\.scrollTop \+= was\.room - now\.room;/); assert.match(page, /if \(now\.room > was\.room && cut > 0\) scroll\.scrollTop \+= Math\.min\(cut, now\.room - was\.room\);/);
});

test('when the free top returns with scrollTop already at 0, NovieDots dispatches scroll so useHeldPlace refreshes its mark instead of jumping later', () => {
  const page = read('surfaces/NovieDots.tsx');
  const line = page.split('\n').find((l) => l.includes('if (!first && is > was)'));
  assert.ok(line, 'restore line exists in NovieDots.tsx');
  const run = new Function('first', 'is', 'was', 'scroll', 'to', 'Event', line);
  const runCase = (first, startTop, targetTop, was, is) => {
    let top = startTop, paddingTop = was, mark = was, scrolled = 0;
    const scroll = {
      get scrollTop() { return top; },
      set scrollTop(v) { const next = Math.max(0, v); if (next !== top) { top = next; this.dispatchEvent(new Event('scroll')); } },
      dispatchEvent(e) { if (e.type === 'scroll') { scrolled++; mark = paddingTop + top; } },
    };
    paddingTop = is;
    run(first, is, was, scroll, targetTop, Event);
    return { top, mark, scrolled };
  };
  // Stale mark case (returns/0): paddingTop grows 12 -> 283 while scrollTop stays 0 -> 0.
  assert.deepEqual(runCase(false, 0, 0, 12, 283), { top: 0, mark: 283, scrolled: 1 });
  // Non-zero case (returns/100): native setter fires scroll once, no duplicate synthetic dispatch.
  assert.deepEqual(runCase(false, 0, 100, 12, 283), { top: 100, mark: 383, scrolled: 1 });
  // Opening keyboard (is <= was) or first layout: no scroll dispatched.
  assert.deepEqual(runCase(false, 0, 0, 283, 12), { top: 0, mark: 283, scrolled: 0 });
  assert.deepEqual(runCase(true, 0, 0, 12, 283), { top: 0, mark: 12, scrolled: 0 });
});
