'use strict';
// Behind her talk in the next face (src/v2/lib/dots/steps.ts, surfaces/NovieDots.tsx, lib/dots/engine.ts): never the sun while she answers. Between two steps and while she writes the
// scales hardly move, and a step without a word, which is what one in his Diary is, looks exactly the same.
const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const { startServer } = require('./v2-dom-harness.cjs');

let server, steps, engine, parts, words, face = 'next', raf = null; const had = {};
const pen = { setTransform() {}, clearRect() {}, beginPath() {}, arc() {}, fill() {}, rect() {}, fillRect() {}, drawImage() {} };
const canvas = () => ({ style: {}, getContext: () => pen });
test.before(async () => {
  server = await startServer(); const load = (f) => server.ssrLoadModule(`/src/v2/${f}`);
  steps = await load('lib/dots/steps.ts'); engine = await load('lib/dots/engine.ts'); parts = await load('lib/dots/pictures.ts'); words = await load('lib/dots/words.ts');
  for (const k of ['document', 'window', 'requestAnimationFrame', 'cancelAnimationFrame']) had[k] = Object.getOwnPropertyDescriptor(global, k);
  global.document = { hidden: false, addEventListener() {}, removeEventListener() {}, createElement: canvas, querySelector: (s) => (s === 'meta[name="noevia-front"]' && face === 'next' ? { getAttribute: () => 'next' } : null) };
  global.window = { devicePixelRatio: 2 }; global.requestAnimationFrame = (f) => { raf = f; return 1; }; global.cancelAnimationFrame = () => { raf = null; };
});
test.after(async () => { await server.close(); for (const [k, d] of Object.entries(had)) if (d) Object.defineProperty(global, k, d); else delete global[k]; });

const LIVE = { run: 'r1', text: '', aside: '', steps: [], left: 1, since: 1, woke: null, quiet: 1, asleepUntil: null, began: true, stopping: false, attached: true, lost: false };
const is = (s, now) => steps.pictureOf({ at: 'open', mood: 'awake', live: null, card: null, doing: null, ...s }, { doing: null, away: null, sure: true, ...now });
const at = (kind) => ({ ...LIVE, steps: [{ id: 's', kind, since: 1 }] });
const ANSWERS = { picture: 'weigh', works: true, between: true }, REST = { picture: 'rest', works: false }, QUIET = { picture: 'planet', works: true }, STILL_PLANET = { picture: 'planet', works: false };

test('she answers and no step is open: the scales; a step in his Diary, or one without a word, is the same to the last detail', () => {
  face = 'next';
  const between = [{ live: LIVE }, { live: { ...LIVE, text: 'She writes' } }], secret = [{ live: at('diary') }, { live: at('juggling') }, { live: at('__proto__') }];
  for (const s of [...between, ...secret]) assert.deepEqual(is({ mood: 'answering', ...s }), ANSWERS, JSON.stringify(s));
  // Found again by another device: what her door leaves out for the Diary is `step: null`.
  assert.deepEqual(is({ live: { ...LIVE, attached: false } }, { doing: { kind: 'here', step: null } }), ANSWERS);
  assert.deepEqual(is({ live: at('reading') }), { picture: 'read', works: true }, 'a step with a word keeps its picture');
});
test('her quiet, her private time and her night are as before, and so is what comes before and after an answer', () => {
  face = 'next';
  assert.deepEqual(is({}), QUIET); assert.deepEqual(is({}, { doing: { kind: 'own', step: null } }), QUIET, 'her private time shows the living Saturn on /next');
  assert.deepEqual(is({ mood: 'asleep' }), { picture: 'sleep', works: true, between: true });
  assert.deepEqual(is({ live: { ...LIVE, stopping: true } }), STILL_PLANET, 'stopping: standing Saturn');
  for (const live of [{ ...LIVE, run: null }, { ...LIVE, began: false }]) assert.deepEqual(is({ live }), QUIET, 'sending / handed over: Saturn stays alive');
  assert.deepEqual(is({ live: LIVE, card: { request: 'a' } }), STILL_PLANET, 'her question: standing Saturn'); assert.equal(is({ live: { ...LIVE, lost: true } }), null, 'nobody can tell');
});
test('today\'s face knows nothing of it', () => { face = 'today'; for (const live of [LIVE, at('diary')]) assert.deepEqual(is({ live }), REST); face = 'next'; });
test('the last picture goes on for 0.6 s, and only the scales that stand for an answer are calm', () => {
  const page = ['lib/dots/shown.ts', 'surfaces/NovieDots.tsx'].map((f) => fs.readFileSync(path.join(__dirname, '../../src/v2', f), 'utf8')).join('');
  assert.match(page, /BETWEEN_MS = 600;/); assert.match(page, /Math\.max\(now\.between \? BETWEEN_MS : 0, SHOWN_MS - /);
  assert.match(page, /now\.between && now\.picture === picture \? \{ between: true as const \} : \{\}/); assert.match(page, /calm=\{drawn \? false : !!shown\.between\}/);
});
test('calm scales: a third of the pace, drawn as seldom as the sky, and still for good on a device too slow for that', () => {
  const begin = () => {
    raf = null; const e = new engine.NoeviaDots({ back: canvas() }); let now = 1000;
    e.words = new words.Words(() => 0); e.paint({ ink: 'i', dust: 'd', yellow: 'y', flow: Array(12).fill('f') }); e.asks(null); e.show(parts.PICTURES.weigh); e.working = true; e.place(390, 720, { x: 0, y: 54, w: 390, h: 194 }, 500);
    return { e, run: (ms, fps) => { let n = 0; const was = e.stats.frames; for (const end = now + ms; now < end;) { now += 1000 / fps; const f = raf; raf = null; if (!f) break; f(now); n++; } return [e.stats.frames - was, n]; } };
  };
  const quick = begin(); quick.run(3000, 60); let from = quick.e.clock; const [full] = quick.run(4000, 60); const pace = quick.e.clock - from;
  quick.e.gentle = true; quick.e.go(); quick.run(1000, 60); from = quick.e.clock; const [calm] = quick.run(4000, 60); const slowly = quick.e.clock - from;
  assert.ok(Math.abs(slowly / pace - 0.3) < 0.05, `${slowly} of ${pace}`); assert.ok(calm <= 64 && calm > 30 && full > calm * 1.5, `${calm} and ${full} drawings`);
  quick.run(8000, 60); assert.ok(raf, 'a quick device goes on');
  const slow = begin(); slow.e.gentle = true; slow.e.go(); slow.run(12_000, 7); slow.run(4000, 7); assert.equal(raf, null, 'a slow one stands still'); from = slow.e.clock; slow.e.go(); slow.run(3000, 7); assert.equal(slow.e.clock, from);
  slow.e.gentle = false; slow.e.go(); slow.run(1000, 30); assert.ok(slow.e.clock > from, 'and a real step moves there all the same');
});

test('she works at a task of his while he is in the talk: the planet, turning; never the sun, which would say that there is nothing for him', () => {
  face = 'next'; const lights = (known, ...states) => ({ known, tasks: states.map((state, i) => ({ id: `t${i}`, state })) }), PLANET = { picture: 'planet', works: true };
  const elsewhere = { kind: 'elsewhere', step: null, where: null, words: null };
  assert.deepEqual(is({}, { doing: elsewhere, tasks: lights(true, 'needs', 'working') }), PLANET); assert.deepEqual(is({}, { tasks: lights(true, 'working') }), PLANET);
  assert.deepEqual(is({}, { doing: { kind: 'elsewhere', step: 'reading' }, tasks: lights(true, 'working') }), { picture: 'read', works: true }, 'a step that is known comes first');
  // Nothing of his is being worked at: her private time, and all that only waits, is the sun as before.
  for (const tasks of [undefined, lights(true), lights(true, 'needs', 'ready'), lights(false)]) { assert.deepEqual(is({}, { tasks }), QUIET); assert.deepEqual(is({}, { doing: { kind: 'own', step: null }, tasks }), QUIET); }
  assert.equal(is({}, { tasks: lights(false, 'working') }), null, 'nobody can tell now: the last picture, still');
  assert.deepEqual(is({ live: LIVE }, { tasks: lights(true, 'working') }), ANSWERS, 'what she does here comes first'); assert.deepEqual(is({ card: { request: 'a' } }, { tasks: lights(true, 'working') }), STILL_PLANET, 'her question: standing Saturn');
  assert.deepEqual(is({ mood: 'asleep' }, { tasks: lights(true, 'working') }), { picture: 'sleep', works: true, between: true }); assert.equal(is({ mood: 'away' }, { tasks: lights(true, 'working') }), null);
  face = 'today'; assert.deepEqual(is({}, { tasks: lights(true, 'working') }), REST, 'today\'s face stays as it is'); face = 'next';
  assert.match(fs.readFileSync(path.join(__dirname, '../../src/v2/surfaces/NovieDots.tsx'), 'utf8'), /sure: tab\.sure\(\), tasks: lights \}\)/);
});

test('a finger that rests on the talk after a stroke is still a finger: the free top doesn\'t come back under it', () => {
  const page = fs.readFileSync(path.join(__dirname, '../../src/v2/surfaces/NovieDots.tsx'), 'utf8');
  assert.match(page, /const touched = \(e: TouchEvent\) => \{\n {6}touches\.current = e\.touches\.length > 0;/); assert.match(page, /if \(!touches\.current && performance\.now\(\) - went\.current > GOES_ON_MS\) put\(want\)/);
});

test('on /next cold open NovieDots never defaults told to rest and pictureOf returns QUIET (0 ms half-sun hold)', () => {
  face = 'next';
  const page = fs.readFileSync(path.join(__dirname, '../../src/v2/surfaces/NovieDots.tsx'), 'utf8');
  assert.match(page, /const nextFace = isNext\(\)/);
  assert.doesNotMatch(page, /told = useRef<Behind\['picture'\]>\('rest'\)/, 'told must not unconditionally default to rest');
  const match = page.match(/told = useRef<Behind\['picture'\]>\(([^)]+)\);/);
  assert.ok(match, 'NovieDots declares told ref');
  const expr = match[1].trim();
  const evalDefault = (nextFace) => new Function('nextFace', `return (${expr});`)(nextFace);
  assert.equal(evalDefault(true), 'planet', 'on /next cold open told defaults to planet');
  assert.equal(evalDefault(false), 'rest', 'today\'s face keeps rest default');
  assert.deepEqual(is({}), QUIET, 'pictureOf returns QUIET when awake on /next');
  assert.equal(is({}, { sure: false }), null, 'cold open before sure falls back to told');
  assert.equal(is({}, { tasks: { known: false, tasks: [{ id: 't1', state: 'working' }] } }), null, 'cold open with unknown working tasks falls back to told');
});
