'use strict';
// The dust behind the page (src/v2/dust): it gets numbers and never a word, it stops completely once it has settled, it keeps out of the way of text, touch and
// screen readers. A counted pen and hand-cranked frames; how it looks and what it costs is in web/qa/v2-dust.cjs.
const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const { startServer, withDom } = require('./v2-dom-harness.cjs');

let server;
test.before(async () => { server = await startServer(); });
test.after(async () => { await server.close(); });
const DIR = path.join(__dirname, '..', '..', 'src', 'v2', 'dust');
const code = (f) => fs.readFileSync(path.join(DIR, f), 'utf8').replace(/^\s*(\/\/|\/\*|\*).*$/gm, '').replace(/\/\*[^]*?\*\//g, '');
const PAGE = { width: 393, height: 760, top: 56, foot: 620, floor: 740, words: [[16, 80, 377, 300]] };
const night = ['#000000', '#f0efec', '#8f8b84', '#d97a8b'], day = ['#faf9f5', '#23201a', '#6c686b', '#8a2a3b'];

/** The engine with a pen that keeps what it drew, and frames that come when the test says so. */
async function engine(d) {
  const { createDust } = await d.ssr('/src/v2/dust/dust-engine.ts');
  const { dustColors } = await d.ssr('/src/v2/dust/dust-colors.ts');
  const seen = { pictures: 0, dots: [], on: null, asked: null, clock: 1000 };
  const pen = { fillStyle: '', setTransform() {}, clearRect() { seen.pictures += 1; seen.dots = []; }, fillRect(x, y, w) { if (typeof this.fillStyle === 'string') seen.dots.push({ x, y, w, paint: this.fillStyle }); },
    save() {}, restore() {}, beginPath() {}, rect() {}, arc() {}, clip() {}, translate(x) { seen.sun = x; }, scale() {}, createRadialGradient: () => { const stops = []; seen.glow = stops; return { addColorStop: (_at, c) => { stops.push(c); } }; } };
  const canvas = { width: 0, height: 0, getContext: () => pen };
  d.w.requestAnimationFrame = (f) => { assert.equal(seen.asked, null, 'one frame at a time'); seen.asked = f; return 7; };
  d.w.cancelAnimationFrame = () => { seen.asked = null; };
  let state = 'visible';
  Object.defineProperty(d.w.document, 'visibilityState', { configurable: true, get: () => state });
  const { chatShape } = await d.ssr('/src/v2/dust/shapes/chat.ts');
  const dust = createDust(canvas, (on) => { seen.on = on; });
  const colors = dustColors(...night);
  const input = { here: true, shape: chatShape, messages: 0, waiting: 0, sits: 0, lit: 0, page: PAGE, colors, still: false };
  return {
    seen, dust, colors, dustColors,
    set: (next) => { Object.assign(input, next); const { here, shape, messages, waiting, sits, lit, facts, ...rest } = input; dust.set({ ...rest, shape: here ? shape : null, facts: { messages, sits, lit, litA: 0.5, litB: -0.4, ...facts }, waiting: waiting > 0 }); },
    /** Lets the screen offer frames for so long; returns how many pictures were drawn. */
    run: (ms, hz = 60) => { const from = seen.pictures; for (const end = seen.clock + ms; seen.clock < end;) { seen.clock += 1000 / hz; const f = seen.asked; seen.asked = null; f?.(seen.clock); } return seen.pictures - from; },
    turn: (to) => { state = to; d.w.document.dispatchEvent(new d.w.Event('visibilitychange')); },
    /** Middle of the bright dots: the planet. */
    planet: () => { const b = seen.dots.filter((x) => x.w <= 1 && x.w >= 0.5); return b.reduce((s, x) => s + x.y, 0) / b.length; },
  };
}
const level = (colors, paint) => Math.floor(colors.paint.indexOf(paint) / (colors.paint.length / 64));

test('at rest nothing runs: one picture, then no frame at all, until something changes', () => withDom(server, {}, async (d) => {
  const e = await engine(d);
  e.set({ messages: 2 });
  assert.equal(e.run(60_000), 1, 'opened on a chat: it stands there at once');
  assert.equal(e.seen.asked, null);
  const low = e.planet();
  e.set({ messages: 3 });
  const drawn = e.run(12_000);
  assert.ok(drawn > 30 && drawn < 270, `a message moves it for a few seconds: ${drawn}`);
  assert.ok(e.planet() < low - 10, 'and it has risen');
  assert.equal(e.seen.asked, null, 'then it stops');
  assert.equal(e.run(60_000), 0);
}));

test('never more than 30 pictures a second, on a fast screen either', () => withDom(server, {}, async (d) => {
  for (const hz of [60, 90, 120]) {
    const e = await engine(d);
    e.set({}); e.run(200, hz);
    e.set({ messages: 5 });
    const n = e.run(1000, hz);
    assert.ok(n > 15 && n <= 31, `${hz} Hz: ${n}`);
    e.dust.stop();
  }
}));

test('a slow device draws fewer pictures, and everything arrives at the same time', () => withDom(server, {}, async (d) => {
  const took = async (hz) => {
    const e = await engine(d);
    e.set({}); e.run(400, hz);
    e.run(20_000, hz);
    e.set({ messages: 5 });
    const from = e.seen.clock;
    while (e.seen.asked && e.seen.clock < from + 60_000) e.run(1000 / hz, hz);
    e.dust.stop();
    return e.seen.clock - from;
  };
  const [fast, slow] = [await took(60), await took(5)];
  assert.ok(fast > 2000 && fast < 9000, `${fast} ms`);
  assert.ok(Math.abs(slow - fast) < 900, `${fast} ms at 60 pictures offered, ${slow} ms at 5`);
}));

test('still: one picture for every change, and no frame between', () => withDom(server, {}, async (d) => {
  const e = await engine(d);
  e.set({ still: true });
  assert.equal(e.run(1000), 1);
  const low = e.planet();
  e.set({ messages: 4 });
  assert.equal(e.run(5000), 1);
  assert.ok(e.planet() < low - 50, 'it is where it would have gone');
  e.set({ waiting: 1 });
  assert.equal(e.run(5000), 1);
}));

test('out of sight nothing runs, and back again it is one picture', () => withDom(server, {}, async (d) => {
  const e = await engine(d);
  e.set({}); e.run(200);
  e.set({ messages: 6 }); e.run(300);
  assert.ok(e.seen.asked, 'on its way');
  e.turn('hidden');
  assert.equal(e.seen.asked, null);
  e.set({ messages: 7 });
  assert.equal(e.run(10_000), 0);
  e.turn('visible');
  assert.equal(e.run(10_000), 1);
}));

test('it goes and comes with the page: gone, the canvas is empty and hidden, and nothing runs', () => withDom(server, {}, async (d) => {
  const e = await engine(d);
  e.set({ messages: 4 }); e.run(500);
  assert.equal(e.seen.on, true);
  e.set({ here: false });
  const n = e.run(5000);
  assert.ok(n > 5 && n < 40, `quickly: ${n}`);
  assert.deepEqual([e.seen.on, e.seen.dots.length, e.seen.asked], [false, 0, null]);
  e.set({ messages: 9 });
  assert.equal(e.run(5000), 0, 'what happens elsewhere draws nothing');
  e.set({ here: true });
  const back = e.run(5000);
  assert.ok(back > 60 && back < 100, `it gathers in three seconds: ${back}`);
  assert.equal(e.seen.on, true);
}));

/** A made-up background: a small square of grains, dim at the edge of the page, that can go on by itself. */
const square = (left, top, more = {}) => ({ count: 900, pulls: [2], goals: () => [0], scene: () => (i, out) => { out[0] = left + (i % 30) * 2; out[1] = top + Math.floor(i / 30) * 2; out[2] = 0.8; out[3] = 0.9; out[4] = 0; }, ...more });
const middle = (dots) => [dots.reduce((s, x) => s + x.x, 0) / dots.length, dots.reduce((s, x) => s + x.y, 0) / dots.length];
const ROOM = { ...PAGE, words: [] };

test('from one page to the next the same grains travel, without a jump, also when he changes his mind on the way', () => withDom(server, {}, async (d) => {
  const e = await engine(d);
  const a = square(60, 150), b = square(270, 480);
  e.set({ shape: a, page: ROOM }); e.run(300);
  assert.equal(e.seen.dots.length, 900);
  const [ax, ay] = middle(e.seen.dots);
  e.set({ shape: b });
  let last = [ax, ay], far = 0, least = 900;
  const follow = (ms) => { for (let t = 0; t < ms; t += 34) { e.run(34); if (!e.seen.dots.length) assert.fail('all gone'); const now = middle(e.seen.dots); far = Math.max(far, Math.hypot(now[0] - last[0], now[1] - last[1])); least = Math.min(least, e.seen.dots.length); last = now; } };
  follow(1200);
  assert.ok(last[1] > ay + 60 && last[1] < 500, `on the way: ${last}`);
  e.set({ shape: a });
  follow(600);
  e.set({ shape: b });
  follow(4000);
  assert.ok(far < 45, `never a jump: ${far}`);
  assert.ok(least > 700, `they are the same grains, not new ones: ${least}`);
  assert.ok(Math.abs(last[0] - 299) < 1 && Math.abs(last[1] - 509) < 1, `arrived: ${last}`);
  assert.equal(e.seen.asked, null, 'and at rest');
  e.set({ still: true, shape: a });
  assert.equal(e.run(3000), 1, 'still: it is simply there');
  assert.deepEqual(middle(e.seen.dots), [ax, ay]);
}));

test('a shape with fewer grains: the others go into the dark, and come out of it again', () => withDom(server, {}, async (d) => {
  const e = await engine(d);
  const small = { ...square(100, 300), count: 100 };
  e.set({ shape: square(100, 300), page: ROOM }); e.run(300);
  e.set({ shape: small }); e.run(5000);
  assert.equal(e.seen.dots.length, 100);
  e.set({ shape: square(100, 300) }); e.run(5000);
  assert.equal(e.seen.dots.length, 900);
}));

test('what goes on by itself is drawn at half the pace of what is on its way, and stops with its reason, out of sight, and when it should be still', () => withDom(server, {}, async (d) => {
  const e = await engine(d);
  const clock = [];
  const alive = square(100, 300, { restless: (f) => f.messages > 0, scene: (p, now, f, seconds) => { clock.push(seconds); return square(100 + seconds, 300).scene(); } });
  e.set({ shape: alive, page: ROOM, messages: 1, lively: true }); e.run(300);
  const n = e.run(10_000);
  assert.ok(n > 130 && n <= 167, `${n}`);
  assert.ok(Math.abs(clock.at(-1) - 10.2) < 0.6, `its clock is a clock: ${clock.at(-1)}`);
  e.turn('hidden');
  assert.equal(e.run(5000), 0);
  e.turn('visible');
  assert.ok(e.run(1000) > 12);
  e.set({ messages: 0 });
  assert.ok(e.run(5000) <= 2);
  assert.equal(e.seen.asked, null);
  e.set({ messages: 1, still: true });
  assert.equal(e.run(5000), 1);
}));

test('it steps back to a fifth while something waits for him', () => withDom(server, {}, async (d) => {
  const e = await engine(d);
  const bright = () => Math.max(...e.seen.dots.map((x) => level(e.colors, x.paint)));
  e.set({ messages: 4, page: { ...PAGE, words: [] } }); e.run(500);
  const before = bright();
  e.set({ waiting: 1 }); e.run(3000);
  assert.ok(bright() <= before / 5 + 1 && bright() > 0, `${before} to ${bright()}`);
  e.set({ waiting: 0 }); e.run(3000);
  assert.equal(bright(), before);
}));

test('where words stand every grain stays below the step at which text can still be read, moving or not', () => withDom(server, {}, async (d) => {
  const { contrast } = await d.ssr('/src/v2/shell/theme.ts');
  for (const set of [night, day]) {
    const e = await engine(d);
    const colors = e.dustColors(...set);
    const quiet = set[2];
    assert.ok(colors.underWords >= 1, 'something may still be seen');
    const check = (what) => { for (const x of e.seen.dots) if (x.y < 700) assert.ok(contrast(quiet, x.paint) >= 4.5, `${what}: ${x.paint} at ${x.y}`); };
    e.set({ colors, messages: 40, page: { ...PAGE, words: [[0, 0, 393, 700]] } }); e.run(200);
    assert.ok(e.seen.dots.length > 500);
    check('a long chat');
    e.set({ here: false });
    for (let i = 0; i < 6; i += 1) { e.run(100); check('leaving'); }
    e.set({ here: true });
    for (let i = 0; i < 20; i += 1) { e.run(150); check('coming'); }
    // Nothing is known of the next page's words, so all of it is dim at once.
    e.set({ page: { ...PAGE, words: [] } }); e.run(200);
    e.set({ here: false }); e.run(60);
    assert.ok(e.seen.dots.length > 100);
    check('leaving a page with free room');
    e.dust.stop();
  }
  const e = await engine(d);
  // One short line across the planet: dim on it, bright beside it.
  const line = [150, 440, 210, 460];
  e.set({ messages: 40, page: { ...PAGE, words: [line] } }); e.run(200);
  const on = e.seen.dots.filter((x) => x.x > line[0] && x.x < line[2] && x.y > line[1] && x.y < line[3]), off = e.seen.dots.filter((x) => x.y > 495);
  assert.ok(on.length > 20 && on.every((x) => level(e.colors, x.paint) <= e.colors.underWords), 'on the line');
  assert.ok(off.some((x) => level(e.colors, x.paint) > e.colors.underWords * 3), 'beside it');
  assert.equal(e.dustColors('#000000', '#ffffff', '#707070', '#d97a8b').underWords, 0, 'text that has nothing to spare gets no dust behind it');
  assert.equal(e.dustColors('', '#ffffff', '#777777', '#d97a8b'), null);
}));

test('the moon stands beside the planet, never before it, however far the talk has gone', async () => {
  const { grains, sky, riseOf, chatPlace } = await server.ssrLoadModule('/src/v2/dust/dust-world.ts');
  const out = new Float32Array(3), MOON = 1;
  for (const width of [320, 393, 820, 1160]) for (let n = 0; n < 60; n += 1) for (const day of [false, true]) {
    const g = grains(day), s = sky({ ...PAGE, width }, riseOf(n));
    let near = Infinity;
    for (let i = 0; i < g.n; i += 1) if (g.kind[i] === MOON) { chatPlace(g, i, s, out); near = Math.min(near, Math.hypot(out[0] - s.x, out[1] - s.y)); }
    assert.ok(near > s.r, `${width} wide, ${n} messages: ${near} inside ${s.r}`);
  }
});

test('it is told numbers only: anything else becomes 0', async () => {
  const { tellDust, dustFacts } = await server.ssrLoadModule('/src/v2/dust/dust-facts.ts');
  tellDust('chat', { messages: 3, waiting: 1 });
  assert.deepEqual(dustFacts().chat, { messages: 3, waiting: 1, last: 0, opened: 0, writing: 0, error: 0 });
  tellDust('chat', { messages: 'Is there life on a balcony?', waiting: { text: 'x' }, title: 'Balcony' });
  assert.deepEqual(dustFacts().chat, { messages: 0, waiting: 0, last: 0, opened: 0, writing: 0, error: 0 }, 'and what the room does not tell is not kept');
  tellDust('chat', { messages: NaN, waiting: 1 });
  assert.deepEqual([dustFacts().chat.messages, dustFacts().chat.waiting], [0, 1]);
});

test('no way from the drawing to what is said: no words read, no chat, no request, no storage', () => {
  // Every file in here, new shapes too.
  const files = fs.readdirSync(DIR, { recursive: true }).filter((f) => /\.tsx?$/.test(f));
  assert.ok(files.length >= 8 && files.includes(path.join('shapes', 'chat.ts')));
  for (const f of files) {
    const src = code(f);
    for (const no of [/textContent|innerText|innerHTML|outerHTML|nodeValue|(?<!=> \[p\.type, Number\(p)\.value\b|\.title\b|getSelection|TreeWalker/, /fetch\(|WebSocket|XMLHttp|safeLocal|safeSession|localStorage|toDataURL|toBlob|getImageData/, /setInterval/]) assert.doesNotMatch(src, no, f);
    // Two timers in all: for the moment something changes by itself, and for the moment he has stopped scrolling.
    assert.equal((src.match(/setTimeout/g) ?? []).length, [path.join('shapes', 'whimsy.ts'), 'scrolling.ts'].includes(f) ? 1 : 0, f);
    for (const [, from] of src.matchAll(/from '([^']+)'/g)) assert.match(from, /^(react|\.{1,2}\/(dust-(facts|world|engine|colors)|shape|rooms)|\.\/shapes\/[a-z]+|\.\/[a-z]+|\.\.\/lib\/(motion|use-keyboard-open)|\.\.\/shell\/(theme|glass))$/, f);
  }
});

test('on the page: unseen by a screen reader, untouched by a finger, and it reads no text while the page changes', () => withDom(server, {}, async (d) => {
  const { DustLayer } = await d.ssr('/src/v2/dust/DustLayer.tsx');
  const { tellDust } = await d.ssr('/src/v2/dust/dust-facts.ts');
  let pictures = 0;
  d.w.HTMLCanvasElement.prototype.getContext = () => ({ setTransform() {}, clearRect() { pictures += 1; }, fillRect() {}, fillStyle: '' });
  for (const [k, v] of Object.entries({ '--bg': '#000', '--text': '#fff', '--text-subtle': '#999', '--accent': '#d97a8b' })) d.w.document.documentElement.style.setProperty(k, v);
  const box = { main: [0, 0, 393, 760], composer: [16, 640, 377, 740], thread: [0, 56, 393, 300], dock: [0, 620, 393, 760] };
  d.w.Element.prototype.getBoundingClientRect = function rect() { const [left, top, right, bottom] = box[this.tagName === 'MAIN' ? 'main' : this.className] ?? [0, 0, 0, 0]; return { left, top, right, bottom, width: right - left, height: bottom - top }; };
  d.w.Range.prototype.getClientRects = () => [d.q('.thread').getBoundingClientRect()];
  const h = d.React.createElement;
  const main = (here) => h('main', null, h('div', { className: 'thread' }, 'Is there life on a balcony?'), h('div', { className: 'dock' }, h('div', { className: 'composer' })), h(DustLayer, { room: here ? 'chat' : null, movement: 'calm' }));
  await d.mount(main(true));
  const read = [];
  for (const [proto, names] of [[d.w.Node.prototype, ['textContent', 'nodeValue']], [d.w.CharacterData.prototype, ['data']], [d.w.Element.prototype, ['innerHTML', 'outerHTML']]]) for (const name of names) {
    const was = Object.getOwnPropertyDescriptor(proto, name);
    Object.defineProperty(proto, name, { ...was, get() { read.push(name); return was.get.call(this); } });
  }
  const before = pictures;
  await d.act(() => tellDust('chat', { messages: 5, waiting: 0 }));
  await d.act(() => { box.thread[3] = 400; d.q('.thread').dispatchEvent(new d.w.Event('scroll')); });
  await d.settle(80);
  assert.ok(pictures > before);
  assert.deepEqual(read, []);
  const c = d.q('canvas.dust');
  assert.equal(c.getAttribute('aria-hidden'), 'true');
  assert.match(code('../dust/dust.css'), /\.dust \{[^}]*pointer-events: none/);
  assert.match(code('../dust/dust.css'), /forced-colors: active\) \{ \.dust \{ display: none/);
  const same = pictures;
  await d.act(() => tellDust('chat', { messages: 5, waiting: 0 }));
  await d.act(() => { d.q('.thread').dispatchEvent(new d.w.Event('scroll')); });
  await d.settle(80);
  assert.equal(pictures, same, 'nothing changed: nothing is drawn');
}));

/** A page of made-up boxes: `parts` are [tag, class, rectangle, text]; every text is one line as large as its part. */
async function column(d, rects) {
  const { DustLayer } = await d.ssr('/src/v2/dust/DustLayer.tsx');
  const seen = { dots: [], pictures: 0, lines: 0 };
  d.w.HTMLCanvasElement.prototype.getContext = () => ({ setTransform() {}, clearRect() { seen.dots = []; seen.pictures += 1; }, fillRect(x, y) { seen.dots.push({ x, y, paint: this.fillStyle }); }, fillStyle: '' });
  for (const [k, v] of Object.entries({ '--bg': '#000', '--text': '#fff', '--text-subtle': '#999', '--accent': '#d97a8b' })) d.w.document.documentElement.style.setProperty(k, v);
  const rect = (e) => { const [left, top, right, bottom] = rects(e) ?? [0, 0, 0, 0]; return { left, top, right, bottom, width: right - left, height: bottom - top }; };
  d.w.Element.prototype.getBoundingClientRect = function own() { return rect(this); };
  let at = null;
  d.w.Range.prototype.selectNode = function select(n) { at = n.parentElement; };
  d.w.Range.prototype.getClientRects = () => { seen.lines += 1; const r = rect(at); return r.width ? [r] : []; };
  const h = d.React.createElement;
  return { seen, h, main: (...parts) => h('main', null, ...parts, h(DustLayer, { key: 'dust', room: 'chat', movement: 'calm' })) };
}

test('any line on the page dims the dust beneath it, whatever shows it, as soon as it comes, and until it goes', () => withDom(server, {}, async (d) => {
  const { dustColors } = await d.ssr('/src/v2/dust/dust-colors.ts');
  const colors = dustColors('#000000', '#ffffff', '#999999', '#d97a8b');
  // Nothing here changes its size when the line comes: only that there is something new.
  const { seen, h, main } = await column(d, (e) => ({ MAIN: [0, 0, 393, 760], H6: [220, 560, 385, 638] })[e.tagName] ?? { composer: [16, 640, 377, 740] }[e.className]);
  const page = (line) => main(h('div', { key: 'dock', className: 'dock' }, h('div', { className: 'composer' })), h('section', { key: 'new' }, line && h('div', null, h('h6', null, line))));
  const bright = () => seen.dots.filter((p) => p.x > 220 && p.x < 385 && p.y > 560 && p.y < 638 && Math.floor(colors.paint.indexOf(p.paint) / (colors.paint.length / 64)) > colors.underWords).length;
  await d.mount(page(null));
  await d.settle(120);
  assert.ok(bright() > 30, `the planet stands there: ${bright()}`);
  await d.mount(page('Your last message was not saved.'));
  await d.settle(120);
  assert.equal(bright(), 0, 'under the new line all of it is dim');
  assert.ok(seen.dots.some((p) => p.x > 220 && p.x < 385 && p.y > 560 && p.y < 638), 'and not gone');
  await d.mount(page(null));
  await d.settle(120);
  assert.ok(bright() > 30, 'bright again without it');
}));

test('scrolling a chat of 300 messages: dim once, then nothing at all until he has stopped, and then only the messages in sight', () => withDom(server, {}, async (d) => {
  const { dustColors } = await d.ssr('/src/v2/dust/dust-colors.ts');
  const colors = dustColors('#000000', '#ffffff', '#999999', '#d97a8b');
  let top = 0, asked = 0;
  const { seen, h, main } = await column(d, (e) => {
    asked += 1;
    if (e.tagName === 'MAIN') return [0, 0, 393, 760];
    if (e.className === 'composer') return [16, 640, 377, 740];
    if (e.className === 'view') return [0, 56, 393, 620];
    if (e.className === 'thread') return [0, 56 - top, 393, 56 - top + 30_000];
    const i = Number(e.dataset?.i ?? NaN);
    return Number.isNaN(i) ? undefined : [16, 56 + i * 100 - top, 200, 90 + i * 100 - top];
  });
  await d.mount(main(h('div', { key: 'v', className: 'view' }, h('div', { className: 'thread' }, Array.from({ length: 300 }, (_, i) => h('p', { key: i, 'data-i': i }, 'Ferns.')))), h('div', { key: 'dock', className: 'dock' }, h('div', { className: 'composer' }))));
  await d.settle(120);
  const view = d.q('.view'), bright = () => seen.dots.filter((p) => Math.floor(colors.paint.indexOf(p.paint) / (colors.paint.length / 64)) > colors.underWords).length;
  for (const [k, v] of Object.entries({ clientHeight: 564, scrollHeight: 30_000 })) Object.defineProperty(view, k, { value: v });
  Object.defineProperty(view, 'scrollTop', { get: () => top });
  const scroll = (to) => d.act(() => { top = to; view.dispatchEvent(new d.w.Event('scroll')); });
  assert.ok(bright() > 50, `before: ${bright()}`);
  const measured = seen.lines;
  await scroll(12_000);
  await d.settle(60);
  assert.equal(seen.lines, measured, 'beginning to scroll measures no line');
  assert.equal(bright(), 0, 'as soon as he scrolls all of it is dim');
  assert.ok(seen.dots.length > 500, 'and still there');
  const [lines, pictures, rects] = [seen.lines, seen.pictures, asked];
  for (let i = 1; i <= 10; i += 1) { await scroll(12_000 + i * 40); await d.settle(20); }
  // Not even when the page changes meanwhile.
  await d.act(() => { view.append(d.w.document.createElement('span')); });
  await d.settle(40);
  assert.deepEqual([seen.lines - lines, seen.pictures - pictures, asked - rects], [0, 0, 0], 'no line, no picture and no rectangle while it goes on');
  await d.settle(300);
  assert.ok(bright() > 50, 'bright again once he has stopped');
  assert.ok(seen.lines - lines >= 5 && seen.lines - lines <= 9, `the messages in sight, once: ${seen.lines - lines}`);
  assert.ok(asked - rects < 60, `not the whole chat is gone through: ${asked - rects} rectangles`);
  // Kept at its end while an answer grows: that is not him, and it stays bright.
  await scroll(30_000 - 564);
  await d.settle(60);
  assert.ok(bright() > 50, 'at the end nothing goes dim');
}));

test('looked at before the writing box is there, it finds its place once it is', () => withDom(server, {}, async (d) => {
  const { DustLayer } = await d.ssr('/src/v2/dust/DustLayer.tsx');
  const { tellDust } = await d.ssr('/src/v2/dust/dust-facts.ts');
  let dots = [];
  d.w.HTMLCanvasElement.prototype.getContext = () => ({ setTransform() {}, clearRect() { dots = []; }, fillRect(x, y) { dots.push(y); }, fillStyle: '' });
  for (const [k, v] of Object.entries({ '--bg': '#000', '--text': '#fff', '--text-subtle': '#999', '--accent': '#d97a8b' })) d.w.document.documentElement.style.setProperty(k, v);
  d.w.Element.prototype.getBoundingClientRect = function rect() { const [left, top, right, bottom] = this.tagName === 'MAIN' ? [0, 0, 393, 760] : this.className === 'composer' ? [16, 640, 377, 740] : [0, 0, 0, 0]; return { left, top, right, bottom, width: right - left, height: bottom - top }; };
  d.w.Range.prototype.getClientRects = () => [];
  const h = d.React.createElement;
  const main = (box) => h('main', null, box ? h('div', { key: 'dock', className: 'dock' }, h('div', { className: 'composer' })) : null, h(DustLayer, { key: 'dust', room: 'chat', movement: 'calm' }));
  await d.act(() => tellDust('chat', { messages: 0, waiting: 0 }));
  await d.mount(main(false));
  await d.settle(80);
  await d.mount(main(true));
  await d.act(() => tellDust('chat', { messages: 0, waiting: 0 }));
  await d.settle(80);
  const above = dots.filter((y) => y > 575 && y < 640).length;
  assert.ok(above > 200, `the top of the planet looks over the box: ${above}`);
}));

const FACTS = { messages: 3, waiting: 0, last: 0, opened: 0, writing: 0, error: 0 };
/** A page with the layer in it, whose clock the test sets. */
async function layered(d, room, more = {}) {
  const { DustLayer } = await d.ssr('/src/v2/dust/DustLayer.tsx');
  const { tellDust } = await d.ssr('/src/v2/dust/dust-facts.ts');
  const seen = { pictures: 0, dots: [], ranges: 0, timers: new Map() };
  d.w.HTMLCanvasElement.prototype.getContext = () => ({ setTransform() {}, clearRect() { seen.pictures += 1; seen.dots = []; }, fillRect(x, y, z) { seen.dots.push({ x, y, z, paint: this.fillStyle }); }, fillStyle: '' });
  for (const [k, v] of Object.entries({ '--bg': '#000', '--text': '#fff', '--text-subtle': '#999', '--accent': '#d97a8b' })) d.w.document.documentElement.style.setProperty(k, v);
  const box = { MAIN: [0, 0, 393, 760], composer: [16, 640, 377, 740], 'diary-head-t': [0, 0, 393, 300], text: [16, 20, 200, 300], 'diary-sky': [313, 84, 377, 148], ...more };
  d.w.Element.prototype.getBoundingClientRect = function rect() { const [left, top, right, bottom] = box[this.tagName === 'MAIN' ? 'MAIN' : this.className] ?? [0, 0, 0, 0]; return { left, top, right, bottom, width: right - left, height: bottom - top }; };
  d.w.Range.prototype.getClientRects = () => { seen.ranges += 1; return []; };
  let id = 1000;
  d.w.setTimeout = (f, ms) => { seen.timers.set(id += 1, { f, ms }); return id; };
  d.w.clearTimeout = (n) => { seen.timers.delete(n); };
  const h = d.React.createElement;
  await d.act(() => tellDust('chat', { ...FACTS, opened: Date.now(), last: Date.now() }));
  const main = (late) => h('main', null, h('div', { key: 'dock', className: 'dock' }, h('div', { className: 'composer' })), late ? null : h('div', { key: 'head', className: 'diary-head-t' }, more.none ? null : h('span', { className: 'diary-sky' }), h('p', { className: 'text' }, 'A secret of the day')), h(DustLayer, { key: 'dust', room, movement: 'calm' }));
  await d.mount(main(!!more.late));
  await d.settle(80);
  seen.arrive = async () => { await d.mount(main(false)); await d.settle(80); };
  return Object.assign(seen, { tell: (f) => d.act(() => tellDust('chat', f)), later: async (ms) => { const now = Date.now; const at = now() + ms; Date.now = () => at; try { const [[n, t]] = seen.timers; seen.timers.delete(n); await d.act(() => t.f()); await d.settle(80); } finally { Date.now = now; } } });
}

test('one timer, for ten quiet minutes: then the moon sits on the box; with the next message it gets up', () => withDom(server, {}, async (d) => {
  const p = await layered(d, 'chat');
  const seat = (dots) => dots.filter((x) => x.x > 55 && x.x < 100 && x.y > 620 && x.y < 641).length;
  assert.equal(p.timers.size, 1);
  // A grain of the loose dust may lie there.
  assert.ok(seat(p.dots) < 5, `not yet: ${seat(p.dots)}`);
  await p.later(601_000);
  assert.ok(seat(p.dots) > 100, `it sits: ${seat(p.dots)}`);
  await p.tell({ ...FACTS, messages: 4, opened: 1, last: Date.now() });
  await d.settle(80);
  assert.ok(seat(p.dots) < 5, `up again: ${seat(p.dots)}`);
  assert.ok(p.timers.size <= 1);
  await p.tell({ ...FACTS, messages: 4, opened: 1, last: 1, waiting: 1 });
  await d.settle(80);
  assert.ok(seat(p.dots) < 5, 'never while something waits');
  assert.equal(p.timers.size, 0, 'and no timer for it');
}));

test('the Diary: the moon stands there, no timer, and not one line of it is looked at', () => withDom(server, {}, async (d) => {
  const inside = new Set(), { observe, disconnect } = d.w.MutationObserver.prototype;
  d.w.MutationObserver.prototype.observe = function on(e, how) { if (how.subtree) inside.add(this); return observe.call(this, e, how); };
  d.w.MutationObserver.prototype.disconnect = function off() { inside.delete(this); return disconnect.call(this); };
  const p = await layered(d, 'diary');
  assert.equal(inside.size, 0, 'nor is it noticed when something in it changes');
  assert.ok(p.dots.length > 300 && p.dots.every((x) => x.x >= 313 && x.x <= 377 && x.y >= 84 && x.y <= 148), `all of it in its own place: ${p.dots.length}`);
  assert.deepEqual([p.ranges, p.timers.size], [0, 0]);
  const n = p.pictures;
  await p.tell({ ...FACTS, messages: 50 });
  await d.settle(80);
  assert.equal(p.pictures, n, 'what happens in a chat is nothing to it');
}));

test('the Diary without an empty place: no moon at all; and a page that arrives later than its address is seen once it is there', async () => {
  await withDom(server, {}, async (d) => { const p = await layered(d, 'diary', { none: true }); assert.equal(p.dots.length, 0); });
  await withDom(server, {}, async (d) => {
    const p = await layered(d, 'diary', { late: true });
    assert.equal(p.dots.length, 0);
    await p.arrive();
    assert.ok(p.dots.length > 300, `${p.dots.length}`);
    assert.equal(p.ranges, 0);
  });
});

test('the window is one grain more, bright, and dark again when it is over', () => withDom(server, {}, async (d) => {
  const e = await engine(d);
  const { WINDOW } = await d.ssr('/src/v2/dust/shapes/window.ts');
  e.set({ messages: 9, page: { ...PAGE, words: [] } }); e.run(300);
  const without = e.seen.dots.length;
  e.set({ lit: 1 }); assert.equal(e.run(3000), 1);
  assert.equal(e.seen.dots.length, without + 1);
  assert.equal(e.seen.dots.filter((x) => Math.abs(x.w - WINDOW.size) < 0.01).length, 1);
  e.set({ lit: 0 }); e.run(300);
  assert.equal(e.seen.dots.length, without);
}));

test("Novie's page: a light only when her door has said how she is, where she is in her day, and it moves only while she answers", () => withDom(server, {}, async (d) => {
  const e = await engine(d);
  const { novieShape, MOODS } = await d.ssr('/src/v2/dust/shapes/novie.ts');
  const be = (mood, hour = 12) => e.set({ shape: novieShape, page: { ...PAGE, words: [] }, facts: { mood: MOODS.indexOf(mood), hour } });
  const strong = () => (e.seen.glow ? parseInt(e.seen.glow[0].slice(7), 16) : 0);
  const look = (ms) => { e.seen.glow = null; return e.run(ms); };
  be('unknown'); look(300);
  assert.equal(strong(), 0, 'nobody knows: no light');
  assert.ok(e.seen.dots.length > 300 && e.seen.dots.every((x) => { const [r, g] = [1, 3].map((i) => parseInt(x.paint.slice(i, i + 2), 16)); return r - g < 12; }), 'only the grey edge');
  be('awake', 6);
  // It rises where she is: as soon as anything of it can be seen it stands there.
  let at = null;
  for (let i = 0; i < 60 && at === null; i += 1) { look(100); if (strong() > 0) at = e.seen.sun; }
  look(12_000);
  const early = e.seen.sun;
  assert.ok(Math.abs(at - early) < 1, `it rose at ${at} and stands at ${early}`);
  assert.ok(strong() > 50 && early < 120, `in the morning at the left: ${strong()} at ${early}`);
  assert.equal(look(30_000), 0, 'and still');
  be('awake', 26); look(12_000);
  assert.ok(e.seen.sun > 280, `late at the right: ${e.seen.sun}`);
  e.set({ lively: true }); be('answering', 26); look(1000);
  const n = look(10_000);
  assert.ok(n > 130 && n <= 167, `breathing, and slower than what is on its way: ${n}`);
  e.set({ lively: false });
  be('awake', 26); look(12_000);
  assert.equal(look(30_000), 0, 'still again when she has answered');
  const bright = strong() || 1;
  be('asleep', 26); look(12_000); be('asleep', 26); look(100);
  assert.ok(look(20_000) === 0);
  be('unknown'); look(12_000); assert.equal(look(5000), 0);
  assert.ok(bright);
}));

test('her light leaves the quietest text at 4.5:1 too, and by day there is none', async () => {
  const { dustColors } = await server.ssrLoadModule('/src/v2/dust/dust-colors.ts');
  const { contrast, parseHex, toHex } = await server.ssrLoadModule('/src/v2/shell/theme.ts');
  for (const [bg, text, quiet, accent] of [night, ['#101014', '#f0efec', '#9a958c', '#7aa2ff'], ['#000000', '#ffffff', '#8a8a8a', '#e6e6e6'], ['#000000', '#fff', '#777777', '#f0a3bc'].map((c) => (c.length === 4 ? '#ffffff' : c))]) {
    const { glow } = dustColors(bg, text, quiet, accent);
    const [b, c] = [parseHex(bg), parseHex(glow.color)];
    assert.ok(contrast(quiet, toHex(b.map((v, i) => v + (c[i] - v) * glow.most))) >= 4.5 || glow.most === 0, `${accent}: ${glow.most}`);
  }
  assert.ok(dustColors(...night).glow.most > 0.2, 'and it can be seen');
  assert.equal(dustColors(...day).glow, null);
});

test('nothing in the app draws it, or tells it anything, until the look is decided', () => {
  // His word on the look is still open. The page that gives it a place takes this test out, together with the others that then hold what each page may tell.
  const root = path.join(DIR, '..', '..'), all = fs.readdirSync(root, { recursive: true }).filter((f) => /\.(tsx?|css)$/.test(f) && !f.startsWith(path.join('v2', 'dust')));
  assert.ok(all.length > 300);
  assert.deepEqual(all.filter((f) => /\/dust(\/|['"])|tellDust|DustLayer/.test(fs.readFileSync(path.join(root, f), 'utf8'))), []);
});

test('a device that can not keep up is told of once, a quick one never', () => withDom(server, {}, async (d) => {
  const { createDust } = await d.ssr('/src/v2/dust/dust-engine.ts'), { dustColors } = await d.ssr('/src/v2/dust/dust-colors.ts'), { chatShape } = await d.ssr('/src/v2/dust/shapes/chat.ts');
  const colors = dustColors(...night);
  const late = (hz) => {
    let asked = null, clock = 1000, n = 0;
    d.w.requestAnimationFrame = (f) => { asked = f; return 7; }; d.w.cancelAnimationFrame = () => { asked = null; };
    const pen = { setTransform() {}, clearRect() {}, fillRect() {} };
    const dust = createDust({ width: 0, height: 0, getContext: () => pen }, () => {}, { late: () => { n += 1; } });
    const run = (ms) => { for (const end = clock + ms; clock < end;) { clock += 1000 / hz; const f = asked; asked = null; f?.(clock); } };
    for (const messages of [0, 3, 9, 1, 12, 2]) { dust.set({ shape: chatShape, facts: { messages, sits: 0, lit: 0, litA: 0, litB: 0 }, page: PAGE, colors, waiting: false, scrolling: false, still: false }); run(9000); }
    dust.stop();
    return n;
  };
  assert.deepEqual([144, 120, 75, 60, 50, 24].map(late), [0, 0, 0, 0, 0, 0]);
  assert.deepEqual([15, 8].map(late), [1, 1]);
}));

test('the keyboard: one dim picture, then nothing, whatever is typed or comes; bright and moving again when it is gone', () => withDom(server, {}, async (d) => {
  const { DustLayer } = await d.ssr('/src/v2/dust/DustLayer.tsx'), { tellDust } = await d.ssr('/src/v2/dust/dust-facts.ts'), { dustColors } = await d.ssr('/src/v2/dust/dust-colors.ts');
  const colors = dustColors('#000000', '#ffffff', '#999999', '#d97a8b');
  const view = d.w.visualViewport = Object.assign(new d.w.EventTarget(), { width: 393, height: 760, scale: 1 });
  for (const [k, v] of [['clientHeight', 760], ['clientWidth', 393]]) Object.defineProperty(d.w.document.documentElement, k, { configurable: true, value: v });
  const { seen, h } = await column(d, (e) => ({ MAIN: [0, 0, 393, 760] })[e.tagName] ?? { composer: [16, 640, 377, 740] }[e.className]);
  await d.act(() => tellDust('chat', { messages: 4, waiting: 0 }));
  const page = (n, off = false) => h('main', null, h('div', { key: 'dock', className: 'dock' }, h('div', { className: 'composer' })), Array.from({ length: n }, (_, i) => h('i', { key: `l${i}` })), h(DustLayer, { key: 'dust', room: 'chat', movement: 'calm', off }));
  await d.mount(page(0)); await d.settle(120);
  const bright = () => seen.dots.filter((p) => Math.floor(colors.paint.indexOf(p.paint) / (colors.paint.length / 64)) > colors.underWords).length;
  assert.ok(bright() > 50, `before: ${bright()}`);
  const keyboard = async (height) => { await d.act(async () => { view.height = height; view.dispatchEvent(new d.w.Event('resize')); }); await d.settle(120); };
  await keyboard(400);
  assert.ok(bright() === 0 && seen.dots.length > 500, 'dim everywhere, not gone');
  const n = seen.pictures;
  await d.mount(page(3)); await d.settle(80);
  await d.act(() => tellDust('chat', { messages: 5, waiting: 0 })); await d.settle(80);
  assert.ok(seen.pictures - n <= 1, `typing and a new message draw nothing more than the message: ${seen.pictures - n}`);
  await keyboard(760);
  assert.ok(bright() > 50, 'as before when it is gone');
  await d.mount(page(3, true)); await d.settle(80);
  assert.equal(d.q('canvas'), null, 'off: there is no canvas at all');
}));

test('the menu of a phone is out: it holds still and measures nothing, and looks again when the page is back', () => withDom(server, {}, async (d) => {
  const { seen, h, main } = await column(d, (e) => ({ MAIN: [0, 0, 393, 760], P: [16, 80, 200, 110] })[e.tagName] ?? { composer: [16, 640, 377, 740] }[e.className]);
  await d.mount(main(h('p', { key: 'p' }, 'Ferns.'), h('div', { key: 'dock', className: 'dock' }, h('div', { className: 'composer' })))); await d.settle(120);
  const el = d.q('main'), [lines, pictures] = [seen.lines, seen.pictures];
  await d.act(() => { el.setAttribute('inert', ''); }); await d.settle(80);
  await d.act(() => { el.append(d.w.document.createElement('span')); }); await d.settle(80);
  assert.deepEqual([seen.lines - lines, seen.pictures - pictures], [0, 0]);
  await d.act(() => { el.removeAttribute('inert'); }); await d.settle(80);
  assert.ok(seen.lines > lines, 'measured again');
}));

test("the large moon at the lower edge: dim, still, and not a grain where anything of the Diary stands", () => withDom(server, {}, async (d) => {
  const e = await engine(d), { lowShape, lowMoon } = await d.ssr('/src/v2/dust/shapes/low.ts'), full = Date.UTC(2026, 11, 24, 1);
  const see = (page) => { e.set({ shape: lowShape, page, facts: { time: full, south: 0 } }); e.run(4000); return e.seen.dots; };
  const free = { ...PAGE, foot: 760, floor: 760, words: [[16, 80, 377, 300]] }, m = lowMoon(free), all = see(free);
  assert.ok(all.length > 800, `seen: ${all.length}`);
  assert.ok(all.every((p) => Math.hypot(p.x - m.x, p.y - m.y) <= m.r + 1 && p.y > 300), 'all of it in its own circle');
  assert.ok(Math.max(...all.map((p) => level(e.colors, p.paint))) <= 24, 'very dim');
  const days = [[16, 80, 377, 300], [16, 420, 377, 700]], half = see({ ...free, words: days });
  assert.ok(half.length > 0 && half.length < all.length / 2, `less of it: ${half.length}`);
  assert.ok(half.every((p) => days.every(([l, t, r, b]) => p.x < l - 5 || p.x > r + 5 || p.y < t - 5 || p.y > b + 5)), 'behind no day, and not close to one');
  assert.equal(see({ ...free, words: [[0, 0, 393, 760]] }).length, 0, 'a full page has none');
  assert.equal(e.run(30_000), 0, 'and it stands still');
}));

test('settled is settled: six seconds after any change not one picture more, in a minute, whatever the page is and whatever she does', () => withDom(server, {}, async (d) => {
  const { chatShape } = await d.ssr('/src/v2/dust/shapes/chat.ts'), { diaryShape } = await d.ssr('/src/v2/dust/shapes/diary.ts'), { lowShape } = await d.ssr('/src/v2/dust/shapes/low.ts'), { novieShape, MOODS } = await d.ssr('/src/v2/dust/shapes/novie.ts');
  const time = Date.UTC(2026, 11, 24, 1), place = [313, 84, 377, 148], she = (mood) => ({ shape: novieShape, facts: { mood: MOODS.indexOf(mood), hour: 15 } });
  const states = { 'a chat': { shape: chatShape, messages: 7 }, 'the moon on the box': { shape: chatShape, sits: 1, page: { ...PAGE, box: { left: 16, right: 377, top: 620 } } }, 'the Diary': { shape: diaryShape, page: { ...PAGE, place }, facts: { time, south: 0 } }, 'the Diary, below': { shape: lowShape, facts: { time, south: 0 } },
    'nobody knows how she is': she('unknown'), awake: she('awake'), 'she answers': she('answering'), asleep: she('asleep'), 'a question waits': { waiting: 1 }, 'he scrolls': { waiting: 0, scrolling: true }, 'no background': { scrolling: false, here: false } };
  for (const movement of ['soft', 'calm']) {
    const e = await engine(d);
    e.set({ still: movement === 'calm' }); e.run(8000);
    for (const [name, state] of Object.entries(states)) {
      e.set({ here: true, page: PAGE, facts: undefined, ...state });
      const first = e.run(6300), after = e.run(60_000);
      assert.equal(after, 0, `${movement}, ${name}: ${after} pictures in the minute after`);
      assert.equal(e.seen.asked, null, `${movement}, ${name}: and no frame is asked for`);
      if (movement === 'calm') assert.ok(first <= 1, `calm, ${name}: ${first}`);
    }
    e.dust.stop();
  }
  // Lively: her light goes on for as long as she answers, at half the pace, and nothing else does.
  const e = await engine(d); e.set({ lively: true }); e.run(8000);
  for (const [name, state] of Object.entries(states)) {
    e.set({ here: true, page: PAGE, facts: undefined, ...state }); e.run(6300);
    const n = e.run(60_000);
    if (name === 'she answers') assert.ok(n > 700 && n <= 1000, `${n}`); else assert.equal(n, 0, `lively, ${name}: ${n}`);
  }
  // She answers once more: a new reason, so it breathes again for a moment.
  e.set({ lively: false, here: true, page: PAGE, ...she('awake') }); e.run(7000); e.set(she('answering')); assert.ok(e.run(3000) > 25); e.run(4000); assert.equal(e.run(60_000), 0);
}));

test('it says when it moves, so that nothing over it is blurred then', () => withDom(server, {}, async (d) => {
  const { createDust } = await d.ssr('/src/v2/dust/dust-engine.ts'), { dustColors } = await d.ssr('/src/v2/dust/dust-colors.ts'), { chatShape } = await d.ssr('/src/v2/dust/shapes/chat.ts'), heard = [];
  let asked = null, clock = 1000; d.w.requestAnimationFrame = (f) => { asked = f; return 7; }; d.w.cancelAnimationFrame = () => { asked = null; };
  const dust = createDust({ width: 0, height: 0, getContext: () => ({ setTransform() {}, clearRect() {}, fillRect() {} }) }, () => {}, { moves: (on) => heard.push(on) });
  const run = (ms) => { for (const end = clock + ms; clock < end;) { clock += 1000 / 60; const f = asked; asked = null; f?.(clock); } };
  const set = (messages, still = false) => dust.set({ shape: chatShape, facts: { messages, sits: 0, lit: 0, litA: 0, litB: 0 }, page: PAGE, colors: dustColors(...night), waiting: false, scrolling: false, still });
  set(1); run(2000); assert.deepEqual(heard, [], 'it stood there from the start');
  set(4); run(500); assert.deepEqual(heard, [true]); run(8000); assert.deepEqual(heard, [true, false]);
  set(9, true); run(8000); assert.deepEqual(heard, [true, false], 'a still picture is no movement');
  assert.match(fs.readFileSync(path.join(DIR, 'dust.css'), 'utf8'), /:root\[data-dust-moves\] :is\([^{]*\.nv-glass[^{]*\.run-foot[^{]*\{[^}]*backdrop-filter: none !important/);
  dust.stop();
}));

test('while an answer is written: dim once, and not a picture for its lines; on her page only lines that cross her light count', () => withDom(server, {}, async (d) => {
  const { tellDust } = await d.ssr('/src/v2/dust/dust-facts.ts'), { DustLayer } = await d.ssr('/src/v2/dust/DustLayer.tsx'), { MOODS } = await d.ssr('/src/v2/dust/shapes/novie.ts');
  let lines = 1; const at = (e) => ({ MAIN: [0, 0, 393, 760] })[e.tagName] ?? (e.dataset?.y ? [16, Number(e.dataset.y), 300, Number(e.dataset.y) + 20] : { composer: [16, 640, 377, 740], thread: [0, 56, 393, 620] }[e.className]);
  const { seen, h } = await column(d, at);
  const page = (room, ys) => h('main', null, h('div', { key: 'top', className: 'top' }), h('div', { key: 't', className: 'thread' }, ys.map((y, i) => h('p', { key: i, 'data-y': y }, 'Ferns.'))), h('div', { key: 'dock', className: room === 'chat' ? 'dock' : 'nt-box' }, h('div', { className: 'composer' })), h(DustLayer, { key: 'dust', room, movement: 'calm' }));
  const FACTS2 = { messages: 6, waiting: 0, last: 0, opened: 0, error: 0 };
  await d.act(() => tellDust('chat', { ...FACTS2, writing: 0 })); await d.mount(page('chat', [500])); await d.settle(120);
  await d.act(() => tellDust('chat', { ...FACTS2, writing: 1 })); await d.settle(80);
  const n = seen.pictures;
  for (lines = 1; lines < 8; lines += 1) { await d.mount(page('chat', Array.from({ length: lines }, (_, i) => 500 - i * 24))); await d.settle(40); }
  assert.equal(seen.pictures - n, 0, 'no picture for a line');
  await d.act(() => tellDust('chat', { ...FACTS2, writing: 0 })); await d.settle(80);
  assert.equal(seen.pictures - n, 1, 'one when it is over');
  await d.act(() => tellDust('novie', { mood: MOODS.indexOf('answering'), waiting: 0 })); await d.mount(page('novie', [500])); await d.settle(120);
  const m = seen.pictures;
  for (let i = 1; i < 8; i += 1) { await d.mount(page('novie', Array.from({ length: i }, (_, k) => 500 - k * 24))); await d.settle(40); }
  assert.equal(seen.pictures - m, 0, 'far below her light');
  await d.mount(page('novie', [40])); await d.settle(80);
  assert.equal(seen.pictures - m, 1, 'on it: it is dimmed there');
}));
