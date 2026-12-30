// The pictures behind Novie's talk, made of dots. Each says one thing she is doing, and every picture gives exactly PICTURE places, so that one can become another.

/** How many dots there are, once and for all, and what they are for. The only place with these numbers. */
export const PICTURE = 1600, HORIZON = 300, FIELD = 500;
export const COUNT = PICTURE + HORIZON + FIELD; // 2400
const TAU = Math.PI * 2;

/** rest: a sun, nothing is running. look: a lens. read: a book. write: a pen. weigh: scales. code: lines of code. sleep: a boat. voice: a wave. */
export type SceneName = 'rest' | 'look' | 'read' | 'write' | 'weigh' | 'code' | 'sleep' | 'voice';
type Point = [number, number];
interface Place { u: number; v: number; a: number; tag: number }
/** One dot of a picture: where it is (1 = half the height of the box, from its middle, v downwards), how large in px and how bright (0 to 1). */
export interface Dot { u: number; v: number; s: number; a: number }
/** A picture is data: a list of exactly PICTURE dots. The engine takes any such list (`sound`), wherever it comes from. */
export interface Picture {
  dots: readonly Dot[];
  /** The horizon under it: [height of the hill, where its top is (0 to 1), half width]. */
  line: readonly [number, number, number];
  /** How it moves while she works: writes where dot k is at time t into `o`. Without it, it is a still one. */
  move?: (k: number, t: number, o: Dot) => void;
}
/** Whether a list can be drawn: every dot is there, and every number is one. */
export const sound = (p: Picture | undefined): p is Picture => !!p && Array.isArray(p.dots) && p.dots.length === PICTURE && p.dots.every((d) => !!d && [d.u, d.v, d.s, d.a].every(Number.isFinite)) && Array.isArray(p.line) && p.line.length === 3 && p.line.every(Number.isFinite) && p.line[2] > 0;

/** How the pictures below are written down; `picture` makes the list of it. */
interface Scene { live: boolean; at: (k: number, t: number, o: { u: number; v: number; a: number }) => void }
type Piece = { share: number; tag: number; a: number } & ({ kind: 'line'; pts: Point[]; w: number } | { kind: 'disc'; cu: number; cv: number; r: number; keep: ((u: number, v: number) => boolean) | null });
interface Pieces {
  list: Piece[];
  line: (pts: Point[], share: number, w?: number, tag?: number, a?: number) => Pieces;
  curve: (fn: (s: number) => Point, share: number, w?: number, tag?: number, a?: number, steps?: number) => Pieces;
  disc: (cu: number, cv: number, r: number, share: number, tag?: number, a?: number, keep?: ((u: number, v: number) => boolean) | null) => Pieces;
}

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
// A picture is made from pieces (line, disc, sphere ...). Every picture gives exactly PICTURE places.
// Units: 1 = half the stage height. v grows downwards.

function pieces(): Pieces {
  const list: Piece[] = [];
  const api: Pieces = {
    list,
    /** Points along a polyline, evenly spaced; w = thickness. */
    line(pts, share, w = 0.02, tag = 0, a = 1) { list.push({ kind: 'line', pts, share, w, tag, a }); return api; },
    curve(fn, share, w = 0.02, tag = 0, a = 1, steps = 64) {
      const pts: Point[] = []; for (let i = 0; i <= steps; i++) pts.push(fn(i / steps));
      return api.line(pts, share, w, tag, a);
    },
    disc(cu, cv, r, share, tag = 0, a = 1, keep = null) { list.push({ kind: 'disc', cu, cv, r, share, tag, a, keep }); return api; }
  };
  return api;
}
function polyLength(pts: Point[]): number { let l = 0; for (let i = 1; i < pts.length; i++) l += Math.hypot(pts[i][0] - pts[i - 1][0], pts[i][1] - pts[i - 1][1]); return l; }
function along(pts: Point[], d: number): [number, number, number, number] {
  for (let i = 1; i < pts.length; i++) {
    const dx = pts[i][0] - pts[i - 1][0], dy = pts[i][1] - pts[i - 1][1], l = Math.hypot(dx, dy);
    if (d <= l || i === pts.length - 1) { const k = l ? clamp(d / l, 0, 1) : 0; return [pts[i - 1][0] + dx * k, pts[i - 1][1] + dy * k, l ? -dy / l : 0, l ? dx / l : 0]; }
    d -= l;
  }
  return [pts[0][0], pts[0][1], 0, 0];
}
/** Turns pieces into exactly PICTURE places: {u, v, a, tag}. */
function places(p: Pieces): Place[] {
  const total = p.list.reduce((s, x) => s + x.share, 0), out: Place[] = [];
  p.list.forEach((x, n) => {
    const last = n === p.list.length - 1;
    const want = last ? PICTURE - out.length : Math.round((x.share / total) * PICTURE);
    if (x.kind === 'line') {
      const len = polyLength(x.pts);
      for (let i = 0; i < want; i++) {
        const q = along(x.pts, ((i + 0.5) / want) * len), off = (((i * 0.618034) % 1) - 0.5) * x.w; // golden-ratio steps: even, no clumps
        out.push({ u: q[0] + q[2] * off, v: q[1] + q[3] * off, a: x.a, tag: x.tag });
      }
    } else {
      // Sunflower order: how seeds fill a round head without rows or gaps.
      const seed = (all: number, i: number): Point => { const rad = x.r * Math.sqrt((i + 0.5) / all), th = i * 2.399963; return [x.cu + rad * Math.cos(th), x.cv + rad * Math.sin(th)]; };
      const fits = (all: number): number => { let c = 0; for (let i = 0; i < all; i++) { const q = seed(all, i); if (!x.keep || x.keep(q[0], q[1])) c++; } return c; };
      let all = want; while (fits(all) < want) all += Math.max(1, want - fits(all));
      for (let i = 0, made = 0; i < all && made < want; i++) { const q = seed(all, i); if (!x.keep || x.keep(q[0], q[1])) { out.push({ u: q[0], v: q[1], a: x.a, tag: x.tag }); made++; } }
    }
  });
  while (out.length < PICTURE) out.push({ ...out[out.length % 100]! });
  out.length = PICTURE;
  return out;
}
const still = (pl: Place[]): Scene['at'] => (k, _t, o) => { const p = pl[k]; o.u = p.u; o.v = p.v; o.a = p.a; };

const SCENES = {} as Record<SceneName, Scene>;

// Nothing is running: the sun half up, resting on the horizon.
SCENES.rest = ((): Scene => {
  const p = pieces().disc(0, 1.06, 1.3, 1500, 0, 1, (_u, v) => v <= 1.05);
  return { at: still(places(p)), live: false };
})();

// Looking: a lens moves over lines of text; the words under it light up.
SCENES.look = ((): Scene => {
  const p = pieces();
  for (let i = 0; i < 6; i++) p.line([[-1.35, -0.66 + i * 0.27], [[1.3, 1.05, 1.3, 0.7, 1.2, 0.35][i], -0.66 + i * 0.27]], 110, 0.018, 1, 0.34);
  p.curve((s) => [0.5 * Math.cos(s * TAU), 0.5 * Math.sin(s * TAU)], 620, 0.035, 2);
  p.line([[0.37, 0.37], [0.84, 0.84]], 260, 0.085, 2);
  p.curve((s) => [0.36 * Math.cos(3.5 + s * 0.9), 0.36 * Math.sin(3.5 + s * 0.9)], 60, 0.02, 2);
  const pl = places(p);
  return { live: true, at(k, t, o) {
    const q = pl[k], cu = 0.62 * Math.sin(t * 0.8), cv = -0.12 + 0.24 * Math.sin(t * 1.23);
    if (q.tag === 2) { o.u = q.u + cu; o.v = q.v + cv; o.a = 1; return; }
    o.u = q.u; o.v = q.v; o.a = Math.hypot(q.u - cu, q.v - cv) < 0.46 ? 1 : q.a;
  } };
})();

// Reading: an open book, and a page that turns.
SCENES.read = ((): Scene => {
  const p = pieces(), sag = (s: number) => 0.12 * hill(s * 2 - 1), W = 1.12;
  const edge = (side: number, y: number) => (s: number): Point => [side * s * W, y - sag(s) + 0.1 * s];
  for (const side of [-1, 1]) {
    p.curve(edge(side, -0.72), 170, 0.02); p.curve(edge(side, 0.66), 200, 0.024); p.curve(edge(side, 0.74), 130, 0.016, 0, 0.6);
    p.line([[side * W, -0.62], [side * W, 0.76]], 150, 0.02);
    for (let i = 0; i < 5; i++) p.curve((s) => { const x = 0.14 + s * [0.74, 0.8, 0.62, 0.78, 0.4][(i + (side > 0 ? 2 : 0)) % 5]; const q = edge(side, -0.44 + i * 0.22)(x); return q; }, 42, 0.014, 0, 0.5);
  }
  p.line([[0, -0.72], [0, 0.72]], 120, 0.02);
  p.curve((s) => [s * W, -0.72], 70, 0.016, 5); p.curve((s) => [s * W, 0.66], 70, 0.016, 5); p.line([[W, -0.72], [W, 0.66]], 110, 0.02, 5);
  const pl = places(p);
  return { live: true, at(k, t, o) {
    const q = pl[k]; o.a = q.a; o.u = q.u; o.v = q.v;
    if (q.tag !== 5) return;
    const th = Math.PI * smooth(((t % 3.2) / 3.2) * 1.5), s = q.u / W;
    o.u = Math.cos(th) * q.u; o.v = q.v + 0.1 * s - sag(s) - Math.sin(th) * 0.34 * s;
  } };
})();

// Writing: the line exists only up to the nib; the dots still to come wait at the nib.
SCENES.write = ((): Scene => {
  const script = (s: number): Point => { const u = -1.6 + s * 2.3; return [u, 0.5 + 0.13 * Math.sin(s * 34) * (0.55 + 0.45 * Math.sin(s * 9 + 1)) - 0.05 * Math.sin(s * 68)]; };
  const p = pieces();
  const a: Point = [0.0, 0.0], b: Point = [0.16, -0.2], c: Point = [0.86, -1.24], d: Point = [1.02, -1.12], e: Point = [0.3, -0.09];
  p.line([a, b, c, d, e, a], 620, 0.02, 2); p.line([b, e], 60, 0.016, 2); p.line([[0.27, -0.19], [0.9, -1.12]], 150, 0.014, 2, 0.6);
  p.line([[0.78, -1.12], [0.94, -1.0]], 60, 0.016, 2);
  p.curve(script, 710, 0.016, 1, 1, 260);
  const pl: (Place & { s?: number })[] = places(p), T = 5.2;
  pl.forEach((q) => { if (q.tag === 1) q.s = clamp((q.u + 1.6) / 2.3, 0, 1); });
  return { live: true, at(k, t, o) {
    const q = pl[k], pr = smooth(((t % T) / T) * 1.12), nib = script(pr);
    o.a = q.a;
    if (q.tag === 2) { o.u = q.u + nib[0]; o.v = q.v + nib[1]; return; }
    if (q.s! <= pr) { o.u = q.u; o.v = q.v; } else { o.u = nib[0]; o.v = nib[1]; }
  } };
})();

// Comparing: a pair of scales that has not made up its mind.
SCENES.weigh = ((): Scene => {
  const p = pieces();
  p.line([[0, -0.86], [0, 0.72]], 260, 0.04); p.line([[-0.42, 0.74], [0.42, 0.74]], 150, 0.045);
  p.curve((s) => [0.07 * Math.cos(s * TAU), -0.9 + 0.07 * Math.sin(s * TAU)], 60, 0.03);
  p.line([[-1, -0.72], [1, -0.72]], 330, 0.035, 1);
  for (const g of [-1, 1]) {
    const tag = g < 0 ? 2 : 3;
    p.line([[g, -0.72], [g - 0.36, 0.1]], 95, 0.012, tag, 0.7); p.line([[g, -0.72], [g + 0.36, 0.1]], 95, 0.012, tag, 0.7);
    p.curve((s) => { const th = Math.PI * s; return [g + 0.4 * Math.cos(th), 0.1 + 0.2 * Math.sin(th)]; }, 190, 0.026, tag);
    p.line([[g - 0.4, 0.1], [g + 0.4, 0.1]], 120, 0.02, tag);
  }
  const pl = places(p);
  return { live: true, at(k, t, o) {
    const q = pl[k], th = 0.17 * Math.sin(t * 1.15); o.a = q.a; o.u = q.u; o.v = q.v;
    if (q.tag === 1) { o.u = q.u * Math.cos(th) - (q.v + 0.72) * Math.sin(th); o.v = -0.72 + q.u * Math.sin(th) + (q.v + 0.72) * Math.cos(th); }
    else if (q.tag > 1) { const g = q.tag === 2 ? -1 : 1; o.u = q.u + g * (Math.cos(th) - 1); o.v = q.v + g * Math.sin(th); }
  } };
})();

// Code: lines of code. She types the newest one; the top line's dots come down to write it.
const CODE = { rows: 9, gap: 0.215, top: -0.88, step: 1.5 };
SCENES.code = ((): Scene => {
  const r = rng(18), rows: [number, number][][] = [], indent = [0, 1, 1, 2, 2, 1, 0, 1, 2];
  for (let j = 0; j < CODE.rows; j++) {
    const words: [number, number][] = []; let x = -1.5 + indent[j] * 0.24; const end = x + 1.1 + r() * 1.2;
    while (x < end) { const w = 0.14 + r() * 0.4; words.push([x, Math.min(x + w, end)]); x += w + 0.09; }
    rows.push(words);
  }
  const pl: { j: number; u: number; dv: number; a: number }[] = [], total = rows.reduce((s, w) => s + w.reduce((q, z) => q + z[1] - z[0], 0), 0);
  rows.forEach((words, j) => words.forEach((w, n) => {
    const want = Math.round(((w[1] - w[0]) / total) * PICTURE);
    for (let i = 0; i < want; i++) pl.push({ j, u: w[0] + ((i + 0.5) / want) * (w[1] - w[0]), dv: (i % 2 ? 0.5 : -0.5) * 0.05, a: n === 0 ? 0.95 : 0.6 });
  }));
  while (pl.length < PICTURE) pl.push({ ...pl[pl.length % 200]! }); pl.length = PICTURE;
  return { live: true, at(k, t, o) {
    const q = pl[k], turn = Math.floor(t / CODE.step), at = (t / CODE.step) % 1, row = (((q.j - turn) % CODE.rows) + CODE.rows) % CODE.rows;
    o.v = CODE.top + row * CODE.gap + q.dv; o.u = q.u; o.a = q.a;
    if (row === CODE.rows - 1) { const pen = -1.5 + at * 1.25 * 3; o.u = Math.min(q.u, pen); o.a = 1; }
  } };
})();

// Asleep: a paper boat on the water. It lies still: what moves is her work, and asleep she does none.
SCENES.sleep = ((): Scene => {
  const p = pieces();
  p.line([[-0.82, 0.12], [0.82, 0.12], [0.5, 0.52], [-0.5, 0.52], [-0.82, 0.12]], 520, 0.02, 1);
  p.line([[-0.44, 0.12], [0, -0.78], [0.44, 0.12]], 420, 0.02, 1); p.line([[0, -0.78], [0, 0.12]], 130, 0.014, 1, 0.6); p.line([[-0.5, 0.52], [0, 0.12], [0.5, 0.52]], 160, 0.014, 1, 0.5);
  for (let i = 0; i < 3; i++) p.line([[-1.7 + i * 0.1, 0.56 + i * 0.13], [1.7 - i * 0.1, 0.56 + i * 0.13]], 150, 0.012, 2, 0.55 - i * 0.12);
  const pl = places(p);
  return { live: false, at(k, t, o) {
    const q = pl[k]; o.a = q.a;
    if (q.tag === 2) { o.u = q.u; o.v = q.v + 0.035 * Math.sin(q.u * 4 + t * 0.7 + q.v * 9); return; }
    const th = 0.05 * Math.sin(t * 0.7), y = q.v - 0.5; o.u = q.u * Math.cos(th) - y * Math.sin(th); o.v = 0.5 + q.u * Math.sin(th) + y * Math.cos(th) + 0.03 * Math.sin(t * 0.7 + 1);
  } };
})();

// Voice: the loudness of what is said.
SCENES.voice = ((): Scene => {
  const r = rng(20), pl: Point[] = []; for (let i = 0; i < PICTURE; i++) pl.push([-1.75 + (3.5 * (i + 0.5)) / PICTURE, (r() - 0.5)]);
  const level = 0.75; // how loud it is: nobody measures that here
  return { live: true, at(k, t, o) {
    const q = pl[k], e = Math.pow(hill(q[0] / 1.75), 1.6), l = level * (0.6 + 0.4 * Math.sin(t * 2.3) * Math.sin(t * 1.1 + 2));
    o.u = q[0]; o.v = 0.05 + e * l * 0.62 * Math.sin(q[0] * 9 + t * 5) * Math.cos(q[0] * 3.1 - t * 2.2) + q[1] * (0.03 + 0.1 * e * l); o.a = 0.4 + 0.6 * e;
  } };
})();

const LINE: Record<SceneName, [number, number, number]> = { rest: [10, 0.5, 0.75], look: [12, 0.5, 0.7], read: [12, 0.5, 0.7], write: [12, 0.5, 0.7], weigh: [12, 0.5, 0.7], code: [0, 0.5, 1], sleep: [0, 0.5, 1], voice: [0, 0.5, 1] };
const picture = (name: SceneName): Picture => {
  const { at, live } = SCENES[name];
  return { dots: Array.from({ length: PICTURE }, (_, k) => { const o: Dot = { u: 0, v: 0, s: 1.75, a: 1 }; at(k, 0, o); return o; }), line: LINE[name], ...(live ? { move: at } : {}) };
};
/** Every picture there is, by its name. A page only ever says the name. */
export const PICTURES = Object.fromEntries(Object.keys(SCENES).map((n) => [n, picture(n as SceneName)])) as Record<SceneName, Picture>;
