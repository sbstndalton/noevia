// Draws the dust, and stops. A frame is asked for only while something still moves or something on the page has changed; once it has settled there is no frame and no
// timer until the next change. At most 30 pictures a second.
import type { Colors } from './dust-colors';
import { STEPS, TINTS } from './dust-colors';
import { chatPlace, claimed, clamp, grains, mix, riseOf, sky, type Claimed, type Page } from './dust-world';
import { createVeil, paint, spots } from './veil';

const EVERY_MS = 30; // so every second frame of a 60 Hz screen, every fourth of a 120 Hz one
const GATHERED = 2.95; // seconds until the last grain has arrived (dust-world.ts: delay + time)
const LEAVING = 3.5; // times faster than it came

/** A value on its way: a spring that never swings past, and goes on smoothly when its goal changes meanwhile. */
interface Way { now: number; speed: number; goal: number; pull: number }
function walk(w: Way, dt: number) {
  const d = w.now - w.goal, c = w.speed + w.pull * d, e = Math.exp(-w.pull * dt);
  w.now = w.goal + (d + c * dt) * e;
  w.speed = (w.speed - w.pull * c * dt) * e;
}
const arrived = (w: Way, near: number) => Math.abs(w.now - w.goal) < near && Math.abs(w.speed) < near * 3;
const arrive = (w: Way) => { w.now = w.goal; w.speed = 0; };

export interface DustInput {
  /** Whether the page he sees is one with a background. */
  here: boolean;
  messages: number; waiting: number;
  page: Page; colors: Colors;
  /** One still picture instead of a moving one. */
  still: boolean;
}
export interface Dust { set: (next: DustInput) => void; stop: () => void }

/** `shown` hears whether there is anything on the canvas. */
export function createDust(canvas: HTMLCanvasElement, shown: (on: boolean) => void): Dust | null {
  const pen = canvas.getContext('2d');
  if (!pen) return null;
  let input: DustInput | null = null;
  let frame = 0;
  let last = 0;
  let gathered = 0;
  let on = false;
  let words: { page: Page; claims: Claimed } | null = null;
  let base = ''; // everything but the words, as it is on the canvas; empty while anything moves
  const veil = createVeil();
  const rise: Way = { now: 0, speed: 0, goal: 0, pull: 4 / 3 };
  const calm: Way = { now: 1, speed: 0, goal: 1, pull: 7 };
  const spot = new Float32Array(3);
  let seen = spots(0);

  const settle = () => { arrive(rise); arrive(calm); gathered = input?.here ? GATHERED : 0; };
  const moving = () => !!input && (!arrived(rise, 0.001) || !arrived(calm, 0.004) || gathered !== (input.here ? GATHERED : 0));
  const gone = () => !!input && !input.here && gathered === 0;
  const step = (dt: number) => {
    walk(rise, dt);
    walk(calm, dt);
    gathered = clamp(gathered + (input!.here ? dt : -dt * LEAVING), 0, GATHERED);
    if (arrived(rise, 0.001)) arrive(rise);
    if (arrived(calm, 0.004)) arrive(calm);
    if (gone()) settle();
  };

  const without = () => { const { page, colors, ...rest } = input!; return JSON.stringify([rest, { ...page, words: 0 }, colors.key]); };
  const draw = () => {
    const { page, colors, here } = input!, ratio = Math.min(2, window.devicePixelRatio || 1);
    const [w, h] = [Math.round(page.width * ratio), Math.round(page.height * ratio)];
    if (canvas.width !== w || canvas.height !== h) { canvas.width = w; canvas.height = h; }
    if (words?.page !== page) words = { page, claims: claimed(page) };
    const under = (colors.underWords + 0.5) / STEPS, claims = words.claims, rests = !moving() && here ? `${ratio}${without()}` : '';
    if (rests && rests === base && veil.lay(pen, seen, colors, ratio, page, claims, under)) return;
    base = rests;
    veil.drop();
    pen.setTransform(ratio, 0, 0, ratio, 0, 0);
    pen.clearRect(0, 0, page.width, page.height);
    if ((gathered > 0) !== on) { on = gathered > 0; shown(on); }
    if (!on) return;
    const g = grains(colors.day), s = sky(page, rise.now);
    if (seen.n !== g.n) seen = spots(g.n);
    for (let i = 0; i < g.n; i += 1) {
      seen.light[i] = 0;
      chatPlace(g, i, s, spot);
      let x = spot[0]!, y = spot[1]!, light = spot[2]!;
      if (light <= 0) continue;
      if (gathered < GATHERED) {
        const k = clamp((gathered - g.delay[i]!) / g.time[i]!), e = k < 0.5 ? 4 * k ** 3 : 1 - (2 - 2 * k) ** 3 / 2, off = (1 - e) * s.r * 4;
        x += g.dx[i]! * off - g.dy[i]! * off * 0.5 * Math.sin(Math.PI * e);
        y += g.dy[i]! * off + g.dx[i]! * off * 0.5 * Math.sin(Math.PI * e);
        light *= e;
      }
      if (x < 1 || x > page.width - 1 || y < page.top || y > page.floor) continue;
      light *= calm.now * clamp((Math.min(x, page.width - x) - 2) / 26) * clamp((y - page.top) / 20) * clamp((page.floor - y) / 24);
      seen.x[i] = x; seen.y[i] = y; seen.light[i] = light; seen.size[i] = g.size[i]!; seen.tint[i] = Math.min(TINTS - 1, Math.floor((g.warm[i]! / 0.35) * TINTS));
    }
    // Where words stand it is dimmed, so text is read, not deciphered. While it leaves, another page's words may stand anywhere.
    paint(pen, seen, colors, ratio, (i) => {
      const light = seen.light[i]!, much = here ? claims.at(seen.x[i]!, seen.y[i]!) : 1;
      return much > 0 ? Math.min(light, mix(1, under, much)) : light;
    });
  };

  const tick = (at: number) => {
    frame = 0;
    if (at - last < EVERY_MS) { ask(); return; }
    const dt = Math.min(0.05, (at - last) / 1000);
    last = at;
    if (input!.still) settle(); else if (moving()) step(dt);
    draw();
    if (moving()) ask();
  };
  const ask = () => { if (!frame && input) frame = window.requestAnimationFrame(tick); };
  // Out of sight it is where it was going, and nothing runs. Back again: one picture.
  const turn = () => {
    if (document.visibilityState !== 'hidden') { ask(); return; }
    if (frame) { window.cancelAnimationFrame(frame); frame = 0; }
    settle();
    base = '';
    veil.drop();
  };
  document.addEventListener('visibilitychange', turn);

  return {
    set: (next) => {
      const begin = !input;
      input = next;
      rise.goal = riseOf(next.messages);
      calm.goal = next.waiting ? 0.2 : 1;
      if (begin) settle();
      if (document.visibilityState === 'hidden') { settle(); return; }
      if (gone() && !on) { settle(); return; }
      ask();
    },
    stop: () => { document.removeEventListener('visibilitychange', turn); if (frame) window.cancelAnimationFrame(frame); frame = 0; input = null; veil.drop(); },
  };
}
