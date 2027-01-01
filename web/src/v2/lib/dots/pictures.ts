// The pictures behind Novie's talk, made of dots. Each says one thing she is doing, and every picture gives exactly PICTURE places, so that one can become another.
import { PICS } from './pics';
import { litMoon, moonPhase } from './moon';

/** How many dots there are, once and for all, and what they are for. The only place with these numbers. */
export const PICTURE = 1600, HORIZON = 300, FIELD = 500;
export const COUNT = PICTURE + HORIZON + FIELD; // 2400

/** rest: a sun, nothing is running. look: a lens. read: a book. write: a pencil. weigh: scales. code: lines of code. sleep: a boat on the water. boat: the same one on its own, for what she made. voice: a wave. planet: ringed planet for tasks. */
export type SceneName = 'rest' | 'look' | 'read' | 'write' | 'weigh' | 'code' | 'boat' | 'sleep' | 'voice' | 'planet';
type Point = [number, number];
/** A dot of a picture before it moves. `tag`: the part it belongs to. The page that turns: `s0` across it, `y` down it. The handwriting: `at` along it. */
interface Place { u: number; v: number; a: number; s: number; tag: number; s0?: number; y?: number; at?: number }
/** One dot of a picture: where it is (1 = half the height of the box, from its middle, v downwards), how large in px, how bright (0 to 1), and optional accent flag. */
export interface Dot { u: number; v: number; s: number; a: number; c?: 1 }
/** A picture is data: a list of exactly PICTURE dots. The engine takes any such list (`sound`), wherever it comes from. */
export interface Picture {
  dots: readonly Dot[];
  /** The horizon under it: [height of the hill, where its top is (0 to 1), half width]. */
  line: readonly [number, number, number];
  /** It holds letters. They never stand in one line with the page's words. */
  letters?: boolean;
  /** It is the ringed planet: working tasks orbit it as moons. */
  planet?: boolean;
  /** How it moves while she works: writes where dot k is at time t into `o`. Without it, it is a still one. */
  move?: (k: number, t: number, o: Dot) => void;
}
/** Whether a list can be drawn: every dot is there, and every number is one. */
export const sound = (p: Picture | undefined): p is Picture => !!p && Array.isArray(p.dots) && p.dots.length === PICTURE && p.dots.every((d) => !!d && [d.u, d.v, d.s, d.a].every(Number.isFinite)) && Array.isArray(p.line) && p.line.length === 3 && p.line.every(Number.isFinite) && p.line[2] > 0;

/** How the pictures below are written down; `picture` makes the list of it. */
interface Scene { live: boolean; at: (k: number, t: number, o: Dot) => void }
// Same numbers every time, so a picture is always the same picture.
export function rng(seed: number): () => number {
  let s = seed >>> 0;
  return () => { s = (s + 0x6D2B79F5) >>> 0; let t = s; t = Math.imul(t ^ (t >>> 15), t | 1); t ^= t + Math.imul(t ^ (t >>> 7), t | 61); return ((t ^ (t >>> 14)) >>> 0) / 4294967296; };
}
export const clamp = (v: number, a: number, b: number): number => (v < a ? a : v > b ? b : v);
const smooth = (t: number): number => { t = clamp(t, 0, 1); return t * t * (3 - 2 * t); };
/** The brand's one curve: a raised cosine, 1 in the middle, easing to 0 at both ends. */
export const hill = (x: number): number => (Math.abs(x) >= 1 ? 0 : 0.5 + 0.5 * Math.cos(Math.PI * x));

// ---- Pictures -------------------------------------------------------------------------------
// The things come as data (pics.ts). What moves in them is worked out here: the page that turns, the glass that makes bigger, the pencil that writes.
// Units: about half of the picture's height. v grows downwards. What lies behind something has no light: the engine draws it as faint as a dot may be, and never leaves it out.

const TAU = Math.PI * 2;
/** The dots of a picture from its data; `fill` adds the ones that are worked out. What is still missing stands on dots that are there. */
function baked(name: keyof typeof PICS, fill?: (out: Place[], missing: number) => void): Place[] {
  const s = atob(PICS[name]), out: Place[] = [];
  for (let i = 0; i < s.length; i += 4) {
    const q = ((s.charCodeAt(i) << 24) | (s.charCodeAt(i + 1) << 16) | (s.charCodeAt(i + 2) << 8) | s.charCodeAt(i + 3)) >>> 0;
    out.push({ u: (q >>> 20) / 4095 * 4 - 2, v: ((q >>> 9) & 2047) / 2047 * 3.4 - 1.8, a: ((q >>> 5) & 15) / 15, s: 1.25 + 0.2 * ((q >>> 3) & 3), tag: q & 7 });
  }
  fill?.(out, PICTURE - out.length);
  const have = Math.min(900, out.length); for (let i = 0; out.length < PICTURE; i++) out.push({ ...out[(i * 7) % have]! });
  out.length = PICTURE;
  return out;
}
/** Words of a page: short rows of dots with gaps between the words. */
function wordsOf(r: () => number, from: number, to: number, gap = 0.028): number[] {
  const xs: number[] = []; let x = from;
  while (x < to - 0.1) { const w = Math.min(to - x, 0.12 + r() * 0.24); for (let q = 0; q <= w; q += gap) xs.push(x + q); x += w + 0.075; }
  return xs;
}
const inside = (poly: readonly Point[], u: number, v: number): boolean => {
  let c = false;
  for (let i = 0, j = poly.length - 1; i < poly.length; j = i++) if (poly[i][1] > v !== poly[j][1] > v && u < ((poly[j][0] - poly[i][0]) * (v - poly[i][1])) / (poly[j][1] - poly[i][1]) + poly[i][0]) c = !c;
  return c;
};

const SCENES = {} as Record<SceneName, Scene>;

// Nothing is running: the sun half up, clear at the top, still in the mist lower down.
SCENES.rest = ((): Scene => { const pl = baked('rest'); return { live: false, at(k, _t, o) { const p = pl[k]; o.u = p.u; o.v = p.v; o.a = p.a; o.s = p.s; } }; })();

// Looking: a magnifying glass over a page. What lies under the glass really is bigger, and bright.
SCENES.look = ((): Scene => {
  const r = rng(21), pl = baked('look', (out, n) => {
    const all: Point[] = []; for (let i = 0; i < 8; i++) for (const x of wordsOf(r, -1.45, [1.45, 1.3, 1.45, 0.9, 1.45, 1.35, 1.45, 0.4][i], 0.0242)) all.push([x, -0.72 + i * 0.235]);
    for (let i = 0; i < n; i++) { const q = all[Math.floor((i * all.length) / n)]; out.push({ u: q[0], v: q[1], a: 0.36, s: 1.5, tag: 1 }); }
  }), G = 0.465;
  return { live: true, at(k, t, o) {
    const q = pl[k], cu = 0.1 + 0.42 * Math.sin(t * 0.7), cv = -0.06 + 0.17 * Math.sin(t * 1.07); o.s = q.s; o.a = q.a;
    if (q.tag === 2) { o.u = q.u + cu; o.v = q.v + cv; return; }
    o.u = q.u; o.v = q.v; const x = q.u - cu, y = q.v - cv, d = Math.hypot(x, y) / G;
    if (d < 1) { const m = 1.5 - 0.5 * d * d; o.u = cu + x * m; o.v = cv + y * m; o.a = 1; o.s = 2.1 - 0.5 * d; }
    else if (d < 1.24 || (Math.abs(x - y) < 0.13 && x + y > 0 && x + y < 2.05)) o.a = 0; // behind the rim or the handle
  } };
})();

// Reading: an open book seen from above, and a page that bends as it turns.
SCENES.read = ((): Scene => {
  const W = 1.22, D = 0.8, co = Math.cos((50 * Math.PI) / 180), si = Math.sin((50 * Math.PI) / 180), N = 16, r = rng(22);
  const see = (x: number, y: number, h: number): Point => { const k = 1 / (1 - 0.16 * y); return [x * k, (y * si - h * co) * k + 0.06]; };
  const rise = (x: number): number => { const q = Math.min(1, x / W); return 0.045 + 0.15 * Math.sin(Math.PI * Math.sqrt(q)) * (1 - 0.25 * q) + 0.085 * Math.sqrt(q); };
  const pl = baked('read', (out, n) => {
    const add = (s0: number, y: number, a: number, s = 1.6) => out.push({ u: 0, v: 0, s0, y, a, s, tag: 5 }), rows: Point[] = [];
    for (let i = 0; i < 6; i++) for (const x of wordsOf(r, 0.12, i === 5 ? 0.6 : 0.88, 0.027)) rows.push([x, -0.62 + i * 0.24]);
    const e = Math.floor((n - rows.length) / 3); for (let i = 0; i < e; i++) { add((i + 0.5) / e, -1, 0.95); add((i + 0.5) / e, 1, 0.95); }
    const m = n - rows.length - 2 * e; for (let i = 0; i < m; i++) add(1, ((i + 0.5) / m) * 2 - 1, 1);
    for (const q of rows) add(q[0], q[1], 0.6, 1.4);
  });
  const nx = new Float32Array(N + 1), nh = new Float32Array(N + 1); let now = NaN, box: Point[] = [];
  const bend = (t: number): void => { // the page as a strip of short straight pieces, leaning back at its free edge
    now = t; const th = Math.PI * smooth(((t % 5) / 5) * 1.7 - 0.12), up = Math.sin(th); let x = 0, h = 0;
    for (let i = 0; i <= N; i++) { const s = i / N; nx[i] = x; nh[i] = 0.05 + h + (1 - up) * (rise(Math.abs(x)) - 0.045) + 0.004; const f = th + up * 0.95 * (0.42 - s); x += (Math.cos(f) * W) / N; h += (Math.max(0, Math.sin(f)) * W * 0.86) / N; }
    box = []; for (let i = 0; i <= N; i++) box.push(see(nx[i], -D, nh[i])); for (let i = N; i >= 0; i--) box.push(see(nx[i], D, nh[i]));
  };
  return { live: true, at(k, t, o) {
    const q = pl[k]; if (t !== now) bend(t); o.a = q.a; o.s = q.s;
    if (q.tag !== 5) { o.u = q.u; o.v = q.v; if (inside(box, q.u, q.v)) o.a = 0; return; }
    const f = q.s0! * N, i = Math.min(N - 1, Math.floor(f)), m = f - i, p = see(nx[i] + (nx[i + 1] - nx[i]) * m, q.y! * D, nh[i] + (nh[i + 1] - nh[i]) * m); o.u = p[0]; o.v = p[1];
  } };
})();

// Writing: a pencil and its handwriting. The line exists only up to the point; the dots still to come wait there.
SCENES.write = ((): Scene => {
  const tall = [1, 1, 2.3, 1, 0, 1, 2.4, 2.2, 1, 0, 1, -1.7, 1, 2.1], step = 0.15, pts: Point[] = [], T = 11; // heights of the loops; 0 is the space between two words
  for (let i = 0, x = -1.66; i < tall.length; i++) {
    const h = tall[i];
    for (let j = 0; j < 24; j++) { const f = (j / 24) * TAU, y = h * 0.075 * (1 - Math.cos(f)); pts.push([x + (step * j) / 24 + (h ? (0.05 + 0.006 * Math.abs(h)) * Math.sin(f) : 0) + 0.3 * y, 0.62 - y]); }
    x += step;
  }
  const L = [0]; for (let i = 1; i < pts.length; i++) L.push(L[i - 1] + Math.hypot(pts[i][0] - pts[i - 1][0], pts[i][1] - pts[i - 1][1]));
  const all = L[L.length - 1], here = (s: number, out: Point): Point => {
    const d = s * all; let a = 0, b = L.length - 1; while (b - a > 1) { const m = (a + b) >> 1; if (L[m] <= d) a = m; else b = m; }
    const k = clamp((d - L[a]) / (L[b] - L[a] || 1), 0, 1); out[0] = pts[a][0] + (pts[b][0] - pts[a][0]) * k; out[1] = pts[a][1] + (pts[b][1] - pts[a][1]) * k; return out;
  };
  const pl = baked('write', (out, n) => { for (let i = 0; i < n; i++) { const s = (i + 0.5) / n, q = here(s, [0, 0]); out.push({ u: q[0], v: q[1], a: 0.9, s: 1.6, tag: 1, at: s }); } });
  const tip: Point = [0, 0]; let now = NaN, pr = 0;
  return { live: true, at(k, t, o) {
    const q = pl[k]; if (t !== now) { now = t; pr = clamp(((t % T) / T) * 1.18 - 0.02, 0, 1); here(pr, tip); }
    o.a = q.a; o.s = q.s;
    if (q.tag === 2) { o.u = q.u + tip[0]; o.v = q.v + tip[1]; return; }
    if (q.at! <= pr) { o.u = q.u; o.v = q.v; } else { o.u = tip[0]; o.v = tip[1]; }
  } };
})();

// Comparing: scales that have not made up their mind. A weight on one side, a ball on the other.
SCENES.weigh = ((): Scene => {
  const pl = baked('weigh'), P0 = -0.54;
  return { live: true, at(k, t, o) {
    const q = pl[k], th = 0.13 * Math.sin(t * 1.05), c = Math.cos(th), s = Math.sin(th); o.a = q.a; o.s = q.s; o.u = q.u; o.v = q.v;
    if (q.tag === 1) { o.u = q.u * c - (q.v - P0) * s; o.v = P0 + q.u * s + (q.v - P0) * c; }
    else if (q.tag > 1) { const g = q.tag === 2 ? -1 : 1, w = 0.035 * Math.sin(t * 1.05 - 0.9) * (q.v - P0); o.u = q.u + g * (c - 1) + w; o.v = q.v + g * s; } // the pans hang, and swing a little behind
  } };
})();

// Code: real lines, in letters of 5 x 7 dots. She types the newest one; the top line's dots come down to write it.
const CODE = { rows: 9, gap: 0.236, top: -0.86, step: 1.8, text: ['def tidy(names):', '  out = []', '  for n in names:', '    n = n.strip()', '    if n in out:', '      continue', '    out.append(n)', '  return out', 'files = tidy(files)'] };
SCENES.code = ((): Scene => {
  const A: Record<string, number[]> = { a: [0, 14, 1, 15, 17, 15, 0], d: [1, 1, 15, 17, 17, 15, 0], e: [0, 14, 17, 31, 16, 14, 0], f: [6, 9, 28, 8, 8, 8, 0], i: [4, 0, 12, 4, 4, 14, 0], c: [0, 14, 16, 16, 17, 14, 0], l: [12, 4, 4, 4, 4, 14, 0], m: [0, 26, 21, 21, 21, 21, 0], n: [0, 30, 17, 17, 17, 17, 0], o: [0, 14, 17, 17, 17, 14, 0], p: [0, 30, 17, 17, 30, 16, 16], r: [0, 22, 25, 16, 16, 16, 0], s: [0, 15, 16, 14, 1, 30, 0], t: [8, 28, 8, 8, 9, 6, 0], u: [0, 17, 17, 17, 19, 13, 0], y: [0, 17, 17, 17, 15, 1, 14], '(': [2, 4, 8, 8, 4, 2, 0], ')': [8, 4, 2, 2, 4, 8, 0], '[': [14, 8, 8, 8, 8, 14, 0], ']': [14, 2, 2, 2, 2, 14, 0], ':': [0, 4, 0, 0, 4, 0, 0], '=': [0, 0, 31, 0, 31, 0, 0], '.': [0, 0, 0, 0, 12, 12, 0] };
  const p = 0.0247, wide = 6 * p, left = -1.42, pl: { j: number; u: number; dv: number; a: number; s: number }[] = [], key = /^(def|for|in|if|continue|return)$/;
  CODE.text.forEach((line, j) => {
    let at = 0;
    for (const w of line.split(/([^a-z])/)) for (const ch of w) {
      const g = A[ch]; if (g) for (let y = 0; y < 7; y++) for (let x = 0; x < 5; x++) if (g[y] & (16 >> x)) pl.push({ j, u: left + at * wide + x * p, dv: (y - 3) * p, a: key.test(w) ? 1 : /[a-z]/.test(ch) ? 0.72 : 0.45, s: key.test(w) ? 1.85 : 1.7 });
      at++;
    }
  });
  const n = pl.length; for (let i = 0; pl.length < PICTURE; i++) pl.push({ ...pl[(i * 11) % n]! }); pl.length = PICTURE;
  return { live: true, at(k, t, o) {
    const q = pl[k], turn = Math.floor(t / CODE.step), at = (t / CODE.step) % 1, row = (((q.j - turn) % CODE.rows) + CODE.rows) % CODE.rows;
    o.v = CODE.top + row * CODE.gap + q.dv; o.u = q.u; o.a = q.a; o.s = q.s;
    if (row === CODE.rows - 1) { const pen = left + (Math.floor(at * 24) + 1) * wide - p; if (q.u > pen) { o.u = pen; o.a = 1; } } // what is still to come waits as the cursor
  } };
})();

// What she made: a folded paper boat, standing still. On the water it means she is asleep.
SCENES.boat = ((): Scene => { const pl = baked('boat'); return { live: false, at(k, _t, o) { const p = pl[k]; o.u = p.u; o.v = p.v; o.a = p.a; o.s = p.s; } }; })();

// Asleep: the paper boat on the water, with its reflection. It lies still: what moves is her work, and asleep she does none.
SCENES.sleep = ((): Scene => {
  const r = rng(19), pl = baked('sleep', (out, n) => {
    const boat = out.slice(), m = Math.floor(n * 0.36), row = 0.05;
    for (let i = 0; i < m; i++) { const q = boat[(i * 37) % boat.length], v = Math.round((0.47 + (0.43 - q.v) * 0.5) / row) * row; out.push({ u: Math.round(q.u / 0.03) * 0.03, v, a: 0.2 + 0.42 * q.a * (1.2 - v), s: 1.4, tag: 3 }); } // the reflection, broken into rows by the water
    while (out.length < PICTURE) {
      const d = Math.pow(r(), 0.75), v = 0.33 + Math.round(d * 20) * 0.042, half = 0.5 + 1.25 * Math.sin(Math.PI * Math.min(1, 0.22 + d * 0.62)), c = (r() * 2 - 1) * half, len = 3 + Math.floor(r() * (5 + 9 * d));
      if (Math.abs(c) < (v < 0.46 ? 0.86 : 0.5 + 0.5 * (0.7 - v))) continue; // calm water: short bright strokes, longer the nearer they are
      for (let i = 0; i < len && out.length < PICTURE; i++) out.push({ u: c + (i - len / 2) * 0.027, v, a: 0.2 + 0.55 * Math.sin((Math.PI * (i + 0.5)) / len) * (1 - 0.5 * Math.abs(c) / half), s: 1.3 + 0.35 * d, tag: 2 });
    }
  });
  return { live: false, at(k, _t, o) {
    const q = pl[k], up = 0.02 * Math.sin(1); o.a = q.a; o.s = q.s;
    if (q.tag === 1) { o.u = q.u; o.v = q.v + up; return; }
    if (q.tag === 3) { o.u = q.u + 0.022 * Math.sin(q.v * 40) * (0.4 + (q.v - 0.4) * 2); o.v = q.v - up; return; }
    o.u = q.u + 0.03 * Math.sin(q.v * 21); o.v = q.v + 0.014 * Math.sin(q.u * 5 + q.v * 9); o.a = q.a * (0.72 + 0.28 * Math.sin(q.u * 4 + q.v * 30));
  } };
})();

// Voice: five strands that swell with the loudness of what is said.
SCENES.voice = ((): Scene => {
  const n = 5, m = PICTURE / n, level = 0.75; // how loud it is: nobody measures that here
  return { live: true, at(k, t, o) {
    const j = k % n, x = -1.75 + (3.5 * (Math.floor(k / n) + 0.5)) / m, e = Math.pow(hill(x / 1.75), 1.5), f = 1 - j * 0.2, l = level * (0.6 + 0.4 * Math.sin(t * 2.3) * Math.sin(t * 1.1 + 2));
    o.u = x; o.v = 0.05 + e * l * 0.66 * f * Math.sin(x * (5.2 + j * 0.5) + t * 4.2 + j * 0.55) * Math.cos(x * 1.7 - t * 1.3); o.a = (0.3 + 0.7 * e) * (1 - j * 0.16); o.s = 1.85 - j * 0.12;
  } };
})();

// Tasks: ringed planet with tilted ring, blush stripes, and shadow. Two dots make one bead.
export const SAT = 0.8;
export const RING = { a: 1.28, b: 0.3456, tilt: (-20 * Math.PI) / 180 } as const;
export const ringAt = (th: number, m = 1): Point => {
  const x = RING.a * m * Math.cos(th), y = RING.b * m * Math.sin(th), c = Math.cos(RING.tilt), s = Math.sin(RING.tilt);
  return [x * c - y * s, x * s + y * c];
};
/** Fixed number of ring dots (7 beads × 2 dots) lent for Saturn's small orbiting working moon when she works for you. */
export const WORKING_MOON_DOTS = 14;
/** Orbit radius multiplier on Saturn's -20° / 0.27 tilted ring plane. */
export const WORKING_MOON_ORBIT = 1.28;
/** Initial orbital phase (rad) and angular speed (rad/s) of Saturn's working moon. */
export const WORKING_MOON_PHASE = 0.15;
export const WORKING_MOON_SPEED = 0.22;
const PLANET_ROWS = 20;
const PLANET_SE = 0.27;
const PLANET_LEAN = Math.asin(PLANET_SE);
const PLANET_LAT = Array.from({ length: PLANET_ROWS }, (_, j) => PLANET_LEAN + Math.asin(1 - (2 * j + 1) / PLANET_ROWS));
const PLANET_LAT_SUM = PLANET_LAT.reduce((n, f) => n + Math.abs(Math.cos(f)), 0);
const PLANET_BEAD_COUNT = PLANET_LAT.reduce((acc, f) => acc + Math.max(3, Math.round((560 * Math.abs(Math.cos(f))) / PLANET_LAT_SUM)), 0);
const PLANET_RING_Q = Math.floor((PICTURE - PLANET_BEAD_COUNT * 2) / 6);
/** Seven evenly spaced outer-ring pairs (14 dots) lent from Saturn's existing 1,600 picture dots so the ring stays continuous. */
export const WORKING_MOON_SLOTS: readonly number[] = (() => {
  const outerStart = PLANET_BEAD_COUNT * 2 + PLANET_RING_Q * 4;
  const pairs = WORKING_MOON_DOTS >> 1;
  const out: number[] = [];
  for (let b = 0; b < pairs; b++) {
    const pair = outerStart + Math.floor(((b + 0.5) * PLANET_RING_Q) / pairs) * 2;
    out.push(pair, pair + 1);
  }
  return out;
})();
/** Computes dot `n` (0..13) of Saturn's small orbiting working moon on the -20° / 0.27 tilted ring plane at time `t`. Returns true when occluded behind Saturn's body. */
export function workingMoonAt(t: number, n: number, R: number, o: Dot): boolean {
  const th = WORKING_MOON_PHASE + t * WORKING_MOON_SPEED;
  const [hu, hv] = ringAt(th, WORKING_MOON_ORBIT);
  const behind = Math.sin(th) < 0 && Math.hypot(hu, hv) < SAT + 0.06;
  const m = n >> 1;
  const rad = R > 0 ? clamp(R * 0.048, 3.6, 5.2) / R : 0.048;
  const bth = (m - 1) * 1.0472 + t * 0.12;
  const mx = m ? rad * Math.cos(bth) : 0;
  const my = m ? rad * Math.sin(bth) : 0;
  const lit = clamp(0.66 - (mx / (rad || 1)) * 0.44 - (my / (rad || 1)) * 0.39, 0.2, 1);
  o.u = hu + mx;
  o.v = hv + my;
  o.s = 3.6 + 0.8 * lit;
  o.a = behind ? 0.12 : Math.max(0.12, 1 - Math.sqrt(1 - Math.min(0.95, 0.32 + 0.65 * lit)));
  o.c = 1;
  return behind;
}
SCENES.planet = ((): Scene => {
  const BLUSH = [3, 6, 7, 10, 14, 15], ct = Math.cos(-RING.tilt), st = Math.sin(-RING.tilt), se = PLANET_SE, ce = Math.sqrt(1 - se * se);
  const M = [ct, -st, 0] as const, P = [-st * ce, -ct * ce, se] as const, D = [st * se, ct * se, ce] as const, L = [-0.62, -0.55, 0.56] as const;
  const LP = L[0] * P[0] + L[1] * P[1] + L[2] * P[2], beads: [number, number, number, boolean][] = [], ring: [number, number, number][] = [];
  PLANET_LAT.forEach((f, j) => { const n = Math.max(3, Math.round((560 * Math.abs(Math.cos(f))) / PLANET_LAT_SUM)); for (let i = 0; i < n; i++) beads.push([Math.sin(f), Math.cos(f), (i + (j % 2) / 2) / n, BLUSH.includes(j)]); });
  const S = beads.length * 2, Q = PLANET_RING_Q;
  [[0.81, 0.85], [0.89, 1], [1, 0.82]].forEach(([m, a], j) => { for (let i = 0; i < Q; i++) ring.push([((i + (j % 2) / 2) / Q) * TAU, m, a]); });
  const NB = beads.length, NR = ring.length;
  const sGen = new Int32Array(NB), sU = new Float64Array(NB), sV = new Float64Array(NB), sS = new Float64Array(NB), sA = new Float64Array(NB), sFlag = new Uint8Array(NB);
  const rGen = new Int32Array(NR), rU = new Float64Array(NR), rV = new Float64Array(NR), rS = new Float64Array(NR), rA = new Float64Array(NR);
  let cacheT = NaN, gen = 0;
  const rc = Math.cos(RING.tilt), rs = Math.sin(RING.tilt);
  return { live: true, at(k, t, o) {
    if (t !== cacheT) {
      cacheT = t; gen++;
      if (gen === 0x7fffffff) { sGen.fill(0); rGen.fill(0); gen = 1; }
    }
    o.c = undefined;
    if (k < S) {
      const bi = k >> 1;
      if (sGen[bi] !== gen) {
        const q = beads[bi]!, f = (q[2] + t * 0.03) % 1, th = f < 0.9 ? (f / 0.9 - 0.5) * Math.PI : (0.5 + (f - 0.9) / 0.1) * Math.PI, a = q[1] * Math.sin(th), b = q[1] * Math.cos(th);
        const x = q[0] * P[0] + a * M[0] + b * D[0], y = q[0] * P[1] + a * M[1] + b * D[1], z = q[0] * P[2] + b * D[2];
        const ou = x * SAT, ov = y * SAT;
        const u = x * ct - y * st, v = x * st + y * ct, w = Math.hypot((u * SAT) / RING.a, (v * SAT) / RING.b);
        sGen[bi] = gen; sU[bi] = ou; sV[bi] = ov;
        if (z < 0.06 || (v > 0 && w > 0.72 && w < 1.12)) { sA[bi] = 0; sS[bi] = 2.9; sFlag[bi] = 0; }
        else {
          const day = Math.pow(clamp((x * L[0] + y * L[1] + z * L[2]) * 1.3 + 0.12, 0, 1), 0.8), d = -q[0] / LP; let shade = 1;
          if (d > 0) { const rr = Math.hypot(x + d * L[0], y + d * L[1], z + d * L[2]); if (rr > 1.24 && rr < 1.64) shade = 0.5; }
          const lit = day * shade;
          if (lit < 0.2) { sA[bi] = 0.16; sS[bi] = 2.9; sFlag[bi] = 1; }
          else {
            const a2 = 0.3 + 0.7 * lit, sz = 4 + 2.3 * lit * Math.sqrt(z);
            if (q[3]) { sA[bi] = a2; sS[bi] = sz * 0.88; sFlag[bi] = 2; }
            else { sA[bi] = 1 - Math.sqrt(1 - Math.min(0.97, a2)); sS[bi] = sz; sFlag[bi] = 0; }
          }
        }
      }
      o.u = sU[bi]!; o.v = sV[bi]!; o.s = sS[bi]!;
      const fl = sFlag[bi]!;
      if (fl === 2) { if (k & 1) o.c = 1; o.a = sA[bi]! * (k & 1 ? 0.7 : 0.45); }
      else { if (fl === 1) o.c = 1; o.a = sA[bi]!; }
      return;
    }
    const ri = Math.min(NR - 1, (k - S) >> 1);
    if (rGen[ri] !== gen) {
      const g = ring[ri]!, th = g[0] + t * 0.1, sn = Math.sin(th), cs = Math.cos(th), gm = g[1];
      const rx = RING.a * gm * cs, ry = RING.b * gm * sn, qu = rx * rc - ry * rs, qv = rx * rs + ry * rc;
      const r = (gm * RING.a) / SAT, X0 = r * (cs * M[0] + sn * D[0]), X1 = r * (cs * M[1] + sn * D[1]), X2 = r * sn * D[2];
      const l = X0 * L[0] + X1 * L[1] + X2 * L[2], off = Math.hypot(X0 - l * L[0], X1 - l * L[1], X2 - l * L[2]);
      rGen[ri] = gen; rU[ri] = qu; rV[ri] = qv;
      rS[ri] = g[2] === 1 ? 4.5 + sn : 3.3 + 0.6 * sn;
      rA[ri] = sn < 0 && Math.hypot(qu, qv) < SAT + 0.05 ? 0 : g[2] * (l < 0 && off < 1 ? 0.16 : 0.5 + 0.12 * sn);
    }
    o.u = rU[ri]!; o.v = rV[ri]!; o.s = rS[ri]!; o.a = rA[ri]!; o.c = 1;
  } };
})();

// Diary: tonight's real moon, still. Always built from the date on open via `moonPicture` so it never goes stale over midnight.
const MOON_PLACES: readonly Dot[] = baked('moon').map((p) => ({ u: p.u, v: p.v, s: p.s, a: p.a }));
export const MOON_LINE: readonly [number, number, number] = [20, 0.74, 0.6];

const LINE: Record<SceneName, [number, number, number]> = { rest: [10, 0.5, 0.75], look: [12, 0.5, 0.7], read: [12, 0.5, 0.7], write: [12, 0.5, 0.7], weigh: [12, 0.5, 0.7], code: [0, 0.5, 1], boat: [12, 0.5, 0.7], sleep: [0, 0.5, 1], voice: [0, 0.5, 1], planet: [4, 0.5, 0.9] };
const picture = (name: SceneName): Picture => {
  const { at, live } = SCENES[name];
  return { dots: Array.from({ length: PICTURE }, (_, k) => { const o: Dot = { u: 0, v: 0, s: 1.75, a: 1 }; at(k, 0, o); return o; }), line: LINE[name], ...(name === 'code' ? { letters: true } : {}), ...(name === 'planet' ? { planet: true } : {}), ...(live ? { move: at } : {}) };
};
/** Every picture there is, by its name. A page only ever says the name. */
export const PICTURES = Object.fromEntries(Object.keys(SCENES).map((n) => [n, picture(n as SceneName)])) as Record<SceneName, Picture>;
/** Tonight's moon lit for `date`. Returns the sun if the date cannot be read. */
export function moonPicture(date: Date = new Date()): Picture {
  const phase = moonPhase(date);
  if (phase === null) return PICTURES.rest;
  return { dots: litMoon(MOON_PLACES, phase), line: MOON_LINE };
}
