// Draws the dust, and stops. A frame is asked for only while something still moves or something on the page has changed; six seconds after the last change at the latest it has
// settled, and then there is no frame and no timer until the next one. Only with "Lively" does her light go on breathing while she answers. At most 30 pictures a second. What it draws is a shape (shape.ts); from one shape to the next the same grains travel.
import type { Colors } from './dust-colors';
import { STEPS, TINTS } from './dust-colors';
import { claimed, clamp, grains, GRAINS, mix, type Page } from './dust-world';
import type { Glow, Numbers, Shape } from './shape';

const EVERY_MS = 30; // so every second frame of a 60 Hz screen, every fourth of a 120 Hz one
const BREATH_MS = 60; // while nothing moves but her light, half of that is enough
const LATE_MS = 50, SOME = 30, FIRST = 6; // a device that keeps to this in half of so many pictures doesn't keep up; the first few hold the work of beginning
const THERE = 2.95; // seconds until the last grain has arrived (dust-world.ts: delay + time)
const END = 6; // seconds after a change: whatever isn't there by then is put there, a part of a point away
const BREATHS = 3.5; // seconds: so long something that would go on by itself does so, then it comes to rest within END
const LEAVING = 3.5; // times faster when there is nowhere to go

/** A value on its way: a spring that never swings past, and goes on smoothly when its goal changes meanwhile. */
interface Way { now: number; speed: number; goal: number; pull: number }
const way = (goal: number, pull: number): Way => ({ now: goal, speed: 0, goal, pull });
function walk(w: Way, dt: number) {
  const d = w.now - w.goal, c = w.speed + w.pull * d, e = Math.exp(-w.pull * dt);
  w.now = w.goal + (d + c * dt) * e;
  w.speed = (w.speed - w.pull * c * dt) * e;
}
const arrived = (w: Way) => Math.abs(w.now - w.goal) < 0.002 && Math.abs(w.speed) < 0.006; // a third of a point on the page
const arrive = (w: Way) => { w.now = w.goal; w.speed = 0; };

export interface DustInput {
  /** The background of the page he sees; `null` for a page without one. */
  shape: Shape | null;
  facts: Numbers;
  /** Words are on their way over the page: as dim everywhere as under them. */
  scrolling: boolean;
  /** Something waits for him: everything goes down to a fifth. */
  waiting: boolean;
  page: Page; colors: Colors;
  /** One still picture instead of a moving one. */
  still: boolean;
  /** What goes on by itself may go on for as long as its reason lasts. Otherwise it comes to rest. */
  lively?: boolean;
}
export interface Dust { set: (next: DustInput) => void; stop: () => void }

/** For each grain x, y, light, size, tint. */
const FIELDS = 5;

/** `shown` hears whether there is anything on the canvas. `late` hears, once, that this device can't keep up, `moves` whether pictures follow each other now. */
export function createDust(canvas: HTMLCanvasElement, shown: (on: boolean) => void, { late, moves }: { late?: () => void; moves?: (on: boolean) => void } = {}): Dust | null {
  const pen = canvas.getContext('2d');
  if (!pen) return null;
  let input: DustInput | null = null;
  let frame = 0;
  let last = 0;
  let rested = true;
  let on = false;
  let travel = THERE; // seconds since the shape changed
  let seconds = 0;
  let since = 0; // seconds since something was changed
  let over = false; // it has gone on by itself long enough
  let told = false;
  const tell = (on: boolean) => { if (on !== told) { told = on; moves?.(on); } };
  let ways: Way[] = [];
  const calm = way(1, 7);
  const veil = way(0, 7);
  const haze = way(0, 2.5); // how much of a shape's light there is: it comes and goes with the shape
  let light: Glow | null = null;
  let words: { page: Page; at: (x: number, y: number) => number } | null = null;
  const spot = new Float32Array(FIELDS);
  let here = new Float32Array(0); // where every grain is now, before anything is dimmed
  let from = here; // where it was when the shape changed
  const xs = new Float32Array(GRAINS), ys = new Float32Array(GRAINS), sizes = new Float32Array(GRAINS), order = new Uint16Array(GRAINS), bucket = new Uint16Array(GRAINS);
  const starts = new Uint16Array(STEPS * TINTS + 1);

  const settle = () => { ways.forEach(arrive); arrive(calm); arrive(veil); arrive(haze); travel = THERE; };
  const wants = () => !!input?.shape?.restless?.(input.facts);
  const restless = () => wants() && (!!input!.lively || !over);
  const goalsNow = (next: DustInput) => next.shape?.goals(next.facts, over && !next.lively) ?? [];
  const onItsWay = () => travel < THERE || ![...ways, calm, veil, haze].every(arrived);
  const moving = () => !!input && (onItsWay() || restless());
  let gaps: number[] = [], slow = false;
  /** How long each picture took to come, while one follows the other as fast as it may. */
  const count = (gap: number) => {
    if (gaps.push(gap) < SOME) return;
    const half = gaps.slice(FIRST).sort((a, b) => a - b)[(SOME - FIRST) / 2]!;
    gaps = [];
    if (half > LATE_MS && !slow) { slow = true; late?.(); }
  };
  const step = (dt: number) => {
    for (const w of [...ways, calm, veil, haze]) { walk(w, dt); if (arrived(w)) arrive(w); }
    travel = Math.min(THERE, travel + (input!.shape ? dt : dt * LEAVING));
    since += dt;
    if (restless()) seconds += dt;
    if (wants() && !input!.lively && !over && seconds >= BREATHS) { over = true; goalsNow(input!).forEach((goal, i) => { ways[i]!.goal = goal; }); }
    if (since >= END && !restless()) settle();
  };

  /** Where grain `i` is between its two places: written to `spot`. A grain that has only one of them comes out of, or goes into, the dark around it. */
  const between = (i: number, wide: number) => {
    const g = grains(input!.colors.day), o = i * FIELDS, there = from[o + 2]!, light = spot[2]!;
    if (there <= 0 && light <= 0) return;
    const own = i % g.n, dx = g.dx[own]!, dy = g.dy[own]!, ox = dx * wide, oy = dy * wide;
    const x0 = there > 0 ? from[o]! : spot[0]! + ox, y0 = there > 0 ? from[o + 1]! : spot[1]! + oy, x1 = light > 0 ? spot[0]! : x0 + ox, y1 = light > 0 ? spot[1]! : y0 + oy;
    const k = clamp((travel - g.delay[own]!) / g.time[own]!), e = k < 0.5 ? 4 * k ** 3 : 1 - (2 - 2 * k) ** 3 / 2;
    // Not in a straight line, and not all to the same side.
    const bow = Math.sin(Math.PI * e) * (0.18 + 0.16 * dx) * (dy < 0.3 ? 1 : -1);
    spot[0] = mix(x0, x1, e) - (y1 - y0) * bow;
    spot[1] = mix(y0, y1, e) + (x1 - x0) * bow;
    spot[2] = mix(Math.max(0, there), Math.max(0, light), e);
    if (light <= 0) { spot[3] = from[o + 3]!; spot[4] = from[o + 4]!; } else if (there > 0) { spot[3] = mix(from[o + 3]!, spot[3]!, e); spot[4] = mix(from[o + 4]!, spot[4]!, e); }
  };

  /** One gradient above the edge of the ball it stands behind, and nowhere over the page's bar. */
  const shine = (g: Glow, color: string, much: number, page: Page) => {
    pen.save();
    pen.beginPath();
    pen.rect(0, page.top, page.width, page.height);
    pen.arc(g.behind.x, g.behind.y, g.behind.r, 0, Math.PI * 2);
    pen.clip('evenodd');
    pen.translate(g.x, g.y);
    pen.scale(g.wide / g.high, 1);
    const soft = pen.createRadialGradient(0, 0, 0, 0, 0, g.high);
    // Falls off quickly near its middle and slowly at the end, so no edge can be seen.
    for (const [at, share] of [[0, 1], [0.18, 0.72], [0.4, 0.36], [0.7, 0.09], [1, 0]] as const) soft.addColorStop(at, `${color}${Math.round(255 * much * share).toString(16).padStart(2, '0')}`);
    pen.fillStyle = soft;
    pen.fillRect(-g.high, -g.high, g.high * 2, g.high * 2);
    pen.restore();
  };

  const draw = () => {
    const { page, colors, shape, facts } = input!, ratio = Math.min(2, window.devicePixelRatio || 1);
    const [w, h] = [Math.round(page.width * ratio), Math.round(page.height * ratio)];
    if (canvas.width !== w || canvas.height !== h) { canvas.width = w; canvas.height = h; }
    pen.setTransform(ratio, 0, 0, ratio, 0, 0);
    pen.clearRect(0, 0, page.width, page.height);
    const any = !!shape || travel < THERE || haze.now > 0;
    if (any !== on) { on = any; shown(on); }
    if (!on) { here.fill(0); return; }
    light = shape?.glow?.(page, ways.map((x) => x.now)) ?? light;
    if (light && colors.glow && haze.now * light.strength > 0.01) shine(light, colors.glow.color, colors.glow.most * haze.now * light.strength * calm.now, page);
    if (!here.length) { here = new Float32Array(GRAINS * FIELDS); from = new Float32Array(GRAINS * FIELDS); }
    if (words?.page !== page) words = { page, at: claimed(page) };
    const place = shape?.scene(page, ways.map((x) => x.now), facts, seconds, colors.day), count = shape?.count ?? 0;
    const under = (colors.underWords + 0.5) / STEPS, wide = Math.min(600, page.width) * 0.75;
    starts.fill(0);
    for (let i = 0; i < GRAINS; i += 1) {
      bucket[i] = 0;
      spot[2] = 0;
      if (place && i < count) place(i, spot);
      if (travel < THERE) between(i, wide);
      here.set(spot, i * FIELDS);
      const x = spot[0]!, y = spot[1]!;
      let light = spot[2]!;
      if (!(light > 0) || x < 1 || x > page.width - 1 || y < page.top || y > page.floor) continue;
      light = Math.min(1, light) * calm.now * clamp((Math.min(x, page.width - x) - 2) / 26) * clamp((y - page.top) / 20) * clamp((page.floor - y) / 24);
      // Where words stand it is dimmed, so text is read, not deciphered. While it leaves, another page's words may stand anywhere.
      if (!shape) light = Math.min(light, under);
      else { const much = Math.max(veil.now, words.at(x, y)); if (much > 0) light = Math.min(light, mix(1, under, much)); }
      const level = Math.min(STEPS - 1, Math.floor(light * STEPS));
      if (level < 1) continue;
      const b = level * TINTS + Math.round(clamp(spot[4]!) * (TINTS - 1));
      xs[i] = x; ys[i] = y; sizes[i] = spot[3]!; bucket[i] = b; starts[b + 1]! += 1;
    }
    // Colour by colour: changing the pen is what costs.
    for (let b = 1; b < starts.length; b += 1) starts[b]! += starts[b - 1]!;
    const next = starts.slice();
    for (let i = 0; i < GRAINS; i += 1) if (bucket[i]) order[next[bucket[i]!]!++] = i;
    const least = ratio < 1.5 ? 0.8 : 0;
    for (let b = TINTS; b < starts.length - 1; b += 1) {
      if (starts[b] === starts[b + 1]) continue;
      pen.fillStyle = colors.paint[b]!;
      for (let k = starts[b]!; k < starts[b + 1]!; k += 1) { const i = order[k]!, z = Math.max(least, sizes[i]!); pen.fillRect(xs[i]!, ys[i]!, z, z); }
    }
  };

  const tick = (at: number) => {
    frame = 0;
    const going = onItsWay();
    if (at - last < (going || rested ? EVERY_MS : BREATH_MS)) { ask(); return; }
    if (going && !rested && !input!.still) count(at - last); else gaps = [];
    // A slow device draws fewer pictures, but everything arrives at the same time. After a rest the clock starts anew.
    const dt = rested ? EVERY_MS / 1000 : Math.min(0.5, (at - last) / 1000);
    last = at;
    if (input!.still) settle(); else if (moving()) step(dt);
    draw();
    rested = input!.still || !moving();
    tell(!rested);
    if (!rested) ask();
  };
  const ask = () => { if (!frame && input) frame = window.requestAnimationFrame(tick); };
  // Out of sight it is where it was going, and nothing runs. Back again: one picture, and on from there.
  const turn = () => {
    if (document.visibilityState !== 'hidden') { ask(); return; }
    if (frame) { window.cancelAnimationFrame(frame); frame = 0; }
    rested = true;
    tell(false);
    settle();
  };
  document.addEventListener('visibilitychange', turn);

  return {
    set: (next) => {
      const begin = !input, other = begin || next.shape !== input!.shape;
      // It begins anew each time there is a new reason.
      if (other || !wants()) { over = false; seconds = 0; }
      const was = JSON.stringify([...ways, calm, veil, haze].map((w) => w.goal)), goals = goalsNow(next);
      if (other) {
        // The shape stands where it belongs from the start; it is the grains that travel there. On a page opened first of all they lie there already.
        ways = goals.map((goal, i) => way(goal, next.shape!.pulls[i]!));
        travel = begin ? THERE : 0;
        from.set(here);
      }
      input = next;
      ways.forEach((x, i) => { x.goal = goals[i]!; });
      for (const i of next.shape?.atOnce?.(ways.map((x) => x.now)) ?? []) arrive(ways[i]!);
      calm.goal = next.waiting ? 0.2 : 1;
      // Down almost at once, so no word passes over anything bright; up again slowly.
      veil.goal = next.scrolling ? 1 : 0;
      veil.pull = next.scrolling ? 120 : 5;
      haze.goal = next.shape?.glow ? 1 : 0;
      if (other || (wants() && !over) || was !== JSON.stringify([...ways, calm, veil, haze].map((w) => w.goal))) since = 0;
      if (begin) settle();
      if (!next.shape && !on) { settle(); return; }
      if (document.visibilityState === 'hidden') { settle(); return; }
      ask();
    },
    stop: () => { document.removeEventListener('visibilitychange', turn); if (frame) window.cancelAnimationFrame(frame); frame = 0; tell(false); input = null; },
  };
}
