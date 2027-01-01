// How tasks live in the background dots: counts, sky places, and steering for swarms, meteors, and comets.
// Everything a task uses is lent from the dust and given back when it ends.
import { clamp, ringAt, SAT } from './pictures';
import type { Words } from './words';

export type TaskState = 'working' | 'needs' | 'ready';
export interface TaskItem { id: string; state: TaskState }
export interface TaskLight {
  id: string;
  place: number;
  state: TaskState;
  crew: number[];
  merged: boolean;
  loud: boolean;
  aside: boolean;
  behind: boolean;
  /** Which place of the sky it has: 0 its own, up to SLOTS others across it, from there on the ones at the edge beside the words. */
  slot: number;
  /** Where that is now. */
  spot: [number, number];
  /** A swarm for which there is no place: its dots stay among the dust. Words say how many tasks there are. */
  hidden: boolean;
}
/** 0 ink (white), 1 accent, 2 yellow (needs you), 3 green (ready). */
export type DotColour = 0 | 1 | 2 | 3;

export const MAX_TASKS = 8;
export const SWARM = 14;
export const TAIL: Record<'needs' | 'ready', number> = { needs: 9, ready: 14 };
export const ROOM = 27;
/** So far apart stand the lights that have to wait at the edge: more than a tail is long. */
export const EDGE = 34;
export const BURST = 230;
export const ARRIVE_FLOW = { speed: 170, band: 90, life: 1.7 } as const;
export const DONE_FLOW = { speed: 150, band: 95, life: 3.6 } as const;

// Sky positions round the planet scene, clear of its body and rings.
export const PLANET_SKY: Record<'needs' | 'ready', readonly (readonly [number, number])[]> = {
  needs: [[1, -0.92], [0.4, -1.1], [1.2, 0.42], [1.42, -0.9], [0.72, 0.95], [0.72, -1.22], [1.4, 0.86], [0.12, 1.1]],
  ready: [[-0.98, -0.8], [-0.36, -1.06], [-1.18, 0.98], [-1.4, -0.42], [-0.45, 1.06], [-0.7, -1.2], [-1.4, 0.72], [-0.02, -1.2]],
};

export const colourOf = (state: TaskState): DotColour => (state === 'needs' ? 2 : state === 'ready' ? 3 : 0);

export interface SkyBox {
  stage: { x: number; y: number; w: number; h: number };
  W: number;
  H: number;
  R: number;
  cx: number;
  cy: number;
  cover: number | null;
  sky: number;
  words: Words;
  /** True when the active picture is the ringed planet. */
  planet: boolean;
}

/** Where a task sits in the sky, above the words where there is room and beside them otherwise. */
export function taskSpot(j: number, state: TaskState, one: boolean, box: SkyBox): [number, number, boolean] {
  const { stage: s, W, H, R, cx, cy, cover, sky: t, planet } = box;
  if (planet) {
    if (one && state !== 'working') {
      const q = PLANET_SKY[state][j % 8]!;
      const x = clamp(cx + q[0] * R + 7 * Math.sin(t * 0.17 + j * 1.9), state === 'ready' ? 54 : 16, W - (state === 'needs' ? 38 : 16));
      const y = Math.max(cy + q[1] * R + 5 * Math.cos(t * 0.14 + j), state === 'ready' ? 56 : 40);
      return [x, y, false];
    }
    const th = j * 2.399963 + 0.9 + t * (0.13 + 0.022 * (j % 3));
    const p = ringAt(th, 1.17 + 0.08 * (j % 3));
    return [cx + p[0] * R, cy + p[1] * R, Math.sin(th) < 0 && Math.hypot(p[0], p[1]) < SAT + 0.06];
  }
  const f1 = (j * 0.618034 + 0.17) % 1;
  const f2 = (j * 0.381966 + 0.13) % 1;
  const room = Math.max(36, Math.min(s.h * 0.62, (cover ?? Infinity) - s.y - 56));
  const rawX = s.x + s.w * (0.07 + 0.86 * f1) + 30 * Math.sin(t * 0.13 + j * 1.7) + 9 * Math.sin(t * 0.31 + j);
  const rawY = s.y + 14 + room * f2 + 12 * Math.cos(t * 0.11 + j * 2.3);
  if (one && state !== 'working') {
    return [clamp(rawX, state === 'ready' ? 54 : 16, W - (state === 'needs' ? 38 : 16)), Math.max(rawY, state === 'ready' ? 56 : 40), false];
  }
  return [clamp(rawX, 24, W - 24), clamp(rawY, 24, H - 24), false];
}

export interface DotTargets {
  tx: Float32Array;
  ty: Float32Array;
  ta: Float32Array;
  ts: Float32Array;
  dotColour: Uint8Array;
}

const ACROSS = 9, ROWS = 7, SLOTS = ACROSS * ROWS;
/** How far a light reaches from its middle. */
const reach = (state: TaskState): number => (state === 'working' ? 24 : 14);
const FIRST: Record<TaskState, number> = { needs: 0, ready: 1, working: 2 };

/** Gives every light a place of its own: clear of the words and of each other, or nobody could tell how many there are and which colour. What needs him chooses first, then what is ready.
 *  Each keeps its place as long as that is good. For yellow and green there is always one, at the edge if need be; a swarm without one goes among the dust. `taken`: where her question's light is. */
export function arrange(list: readonly TaskLight[], box: SkyBox, taken: readonly (readonly [number, number])[] = []): void {
  const { stage: s, W, H, sky: t, words, planet } = box, right = s.x + s.w, there: [number, number, number][] = taken.map(([x, y]) => [x, y, reach('needs')]);
  for (const k of [...list].sort((a, b) => FIRST[a.state] - FIRST[b.state] || a.place - b.place)) {
    if (!k.crew.length) continue;
    const one = k.state !== 'working', own = taskSpot(k.place, k.state, one, box), far = reach(k.state);
    k.behind = !one && own[2]; k.hidden = k.aside = false;
    const apart = ([x, y]: [number, number], more: number): boolean => there.every(([a, b, r]) => Math.hypot(x - a, y - b) >= far + r + more);
    if (planet) { // round the planet each has its own already; when words push waiting/ready lights to the edge, keep them EDGE apart and out of words so none stacks, merges, or turns into dust
      let x = one ? words.beside(own[0], own[1], s.x, right) : own[0];
      let y = own[1];
      let aside = x !== own[0];
      const isBehind = (px: number, py: number) => typeof words.behind === 'function' && words.behind(px, py);
      // Vertical aside meteors have a 26 px upward tail; keep >= 44 px between heads so two lights never merge into one cluster.
      const clearEdge = (px: number, py: number) => there.every(([a, b]) => Math.hypot(px - a, py - b) >= Math.max(EDGE, 44));
      if (one && (!clearEdge(x, y) || isBehind(x, y))) {
        let fallback: [number, number, boolean] | null = null;
        for (let step = 0; step < MAX_TASKS * 2; step++) {
          const cy = Math.min(H - 24, s.y + 26 + 44 * step);
          const cx = words.beside(Math.max(own[0], s.x + 16), cy, s.x, right);
          if (!clearEdge(cx, cy)) continue;
          const isAside = cx !== own[0] || aside;
          if (!isBehind(cx, cy)) { x = cx; y = cy; aside = isAside; fallback = null; break; }
          if (!fallback) fallback = [cx, cy, isAside];
        }
        if (fallback) [x, y, aside] = fallback;
      }
      k.slot = 0; k.aside = aside; k.spot = [x, y];
      if (one) there.push([x, y, far]);
      continue;
    }
    const lo = s.x + (k.state === 'ready' ? 50 : 24), wide = Math.min(W, right) - 38 - lo, home = s.x + s.w * (0.07 + 0.86 * ((k.place * 0.618034 + 0.17) % 1));
    // Only at its own place does it wander far; elsewhere it stays nearly still, or they would push each other about.
    const where = (slot: number): [number, number] => {
      if (slot >= SLOTS) { const y = Math.min(H - 24, s.y + 26 + EDGE * (slot - SLOTS) + 3 * Math.cos(t * 0.11 + slot)); return [words.beside(Math.max(own[0], s.x + 16), y, s.x, right), y]; } // they hardly drift there
      const n = slot % ACROSS, m = Math.floor(slot / ACROSS);
      return [slot && wide > 0 ? lo + (((home - lo + n * 0.381966 * wide) % wide) + wide) % wide + 5 * Math.sin(t * 0.13 + slot) : own[0], m ? s.y + 26 + ((m - 1) * s.h * 0.8) / (ROWS - 1) + 3 * Math.cos(t * 0.11 + slot) : own[1]];
    };
    const free = ([x, y]: [number, number]): boolean => (one ? [x] : [x - 20, x, x + 20]).every((v) => words.beside(v, y, s.x, right) === v);
    const good = (slot: number, more: number): boolean => { const p = where(slot); return apart(p, more) && (slot >= SLOTS || free(p)); };
    // The one it has may come a little nearer (still 27 px between two lights); a new one has to have room to drift.
    let slot = k.slot >= 0 && good(k.slot, -1) ? k.slot : -1;
    for (let n = 0; slot < 0 && n < SLOTS; n++) if (good(n, 10)) slot = n;
    for (let n = SLOTS; slot < 0 && one && n < SLOTS + MAX_TASKS * 2; n++) if (good(n, 0)) slot = n;
    if (slot < 0 && one) slot = SLOTS + k.place;
    k.slot = slot; k.hidden = slot < 0; if (k.hidden) continue;
    k.spot = where(slot); k.aside = slot >= SLOTS; there.push([k.spot[0], k.spot[1], far]);
  }
}

/** Sets targets and colours for one task's lent dots: white swarm, yellow meteor, or green comet. `arrange` has given it its place. */
export function steerTask(k: TaskLight, box: SkyBox, out: DotTargets): void {
  const { sky: t, planet } = box;
  const one = k.state !== 'working';
  const [hx, hy] = k.spot;

  for (let n = 0; n < k.crew.length; n++) {
    const i = k.crew[n]!;
    if (one && k.state !== 'working') {
      out.dotColour[i] = k.merged ? colourOf(k.state) : 0;
      if (!n || !k.merged) {
        out.tx[i] = hx;
        out.ty[i] = hy;
        out.ts[i] = n ? 2 : k.merged ? 4.8 : 2.4;
        out.ta[i] = 0.95;
        continue;
      }
      const f = n / Math.max(1, TAIL[k.state] - 1);
      if (k.state === 'needs') {
        const d = 4 + 22 * f;
        out.tx[i] = hx + (k.aside ? 0 : 0.7 * d);
        out.ty[i] = hy - (k.aside ? d : 0.714 * d);
        out.ts[i] = 3.8 - 2.2 * f;
        out.ta[i] = Math.max(0.2, 0.95 - 0.72 * f + 0.1 * Math.sin(t * 5 + n * 2.1));
      } else {
        const d = 5 + 38 * Math.pow(f, 1.1);
        const w = (((n * 0.618034) % 1) - 0.5) * (4 + 11 * f) + 6 * f * f + 1.2 * f * Math.sin(t * 0.8 + n);
        out.tx[i] = hx + (k.aside ? w * 0.4 : -0.82 * d + 0.57 * w);
        out.ty[i] = hy - (k.aside ? d : 0.57 * d + 0.82 * w);
        out.ts[i] = 3.8 - 1.7 * f;
        out.ta[i] = 0.95 - 0.62 * f;
      }
    } else if (planet) {
      // Small round moon lit from the upper left: seven beads of two dots each.
      const m = n >> 1;
      const th = (m - 1) * 1.0472 + t * 0.12;
      const mx = m ? 5.2 * Math.cos(th) : 0;
      const my = m ? 5.2 * Math.sin(th) : 0;
      const lit = clamp(0.66 - 0.085 * mx - 0.075 * my, 0.2, 1);
      out.tx[i] = hx + mx;
      out.ty[i] = hy + my;
      out.ts[i] = 4.3 + 1.3 * lit;
      out.ta[i] = k.behind ? 0.12 : Math.max(0.12, 1 - Math.sqrt(1 - Math.min(0.98, 0.25 + 0.75 * lit)));
      out.dotColour[i] = 0;
    } else {
      const th = n * 2.399963 + t * (0.22 + 0.03 * (n % 4));
      const q = 5 + 17 * Math.sqrt((n + 0.5) / SWARM) + 2 * Math.sin(t * 0.7 + n);
      out.tx[i] = hx + q * Math.cos(th);
      out.ty[i] = hy + q * 0.72 * Math.sin(th);
      out.ts[i] = 2.3;
      out.ta[i] = 0.84 + 0.16 * Math.sin(t * 1.1 + n * 1.9);
      out.dotColour[i] = 0;
    }
  }
}
