// Turns plain data from a model (building blocks or outlines) into a Picture of exactly PICTURE dots, with no canvas, DOM or network.
// Everything that comes in is untrusted data: readBlocks and readDrawing validate strictly with own-property checks and return null on anything wrong.
import { clamp, PICTURE, rng, type Dot, type Picture } from './pictures';

const TAU = Math.PI * 2;
const GOLDEN_ANGLE = 2.399963;
const G1 = 0.7548777;
const G2 = 0.5698403;
const TIP = 0.24; // camera pitch down, radians
const SETTLE = 1.7; // s from noise cloud to full shape

const MIN_BLOCKS = 2;
const MAX_BLOCKS = 14;
const MAX_PARTS = 48;
const MAX_POINTS = 80;
const MAX_NAME = 60;

export type Tone = 'light' | 'mid' | 'dark' | 'glow';
export type Turn = 'sway' | 'spin';
export type Half = 'up' | 'down';
export type Face = 'front' | 'up' | 'side';
export type PartMove = '' | 'sway' | 'bob' | 'spin';
export type Vec2 = [number, number];
export type Vec3 = [number, number, number];

export type Block =
  | { s: 'ball'; at: Vec3; size: Vec3; half?: Half; tone: Tone }
  | { s: 'box'; at: Vec3; size: Vec3; lean: number; tone: Tone }
  | { s: 'tube'; from: Vec3; to: Vec3; r: Vec2; tone: Tone }
  | { s: 'ring'; at: Vec3; r: Vec2; face: Face; tone: Tone };

export interface BlockDrawing {
  name: string;
  turn: Turn;
  parts: Block[];
}

export interface LinePart {
  p: Vec2[];
  curve: boolean;
  close: boolean;
  solid: boolean;
  fill: number;
  a: number;
  move: PartMove;
  at?: Vec2;
}

export interface LineDrawing {
  name: string;
  parts: LinePart[];
}

const TONE_MAP = { light: 1, mid: 0.66, dark: 0.38, glow: 2 } as const;
const TURN_SET = { sway: true, spin: true } as const;
const HALF_SET = { up: true, down: true } as const;
const FACE_SET = { front: true, up: true, side: true } as const;
const MOVE_SET = { '': true, sway: true, bob: true, spin: true } as const;
const FACE_NORMAL: Record<Face, Vec3> = { front: [0, 0, 1], up: [0, 1, 0], side: [1, 0, 0] };

// Fixed Gaussian noise offsets so every reveal starts smoothly and deterministically.
const NOISE: readonly (readonly [number, number, number])[] = (() => {
  const r = rng(33);
  return Array.from({ length: PICTURE }, () => {
    const a = r() * TAU;
    const q = Math.sqrt(-2 * Math.log(1 - r() * 0.98));
    return [q * Math.cos(a) * 0.62, q * Math.sin(a) * 0.42, r() * TAU] as const;
  });
})();

// ---- Strict own-property readers ------------------------------------------------------------

const hasOwn = (obj: object, key: string | number): boolean => Object.prototype.hasOwnProperty.call(obj, key);
const hasBadKey = (obj: object): boolean => hasOwn(obj, '__proto__') || hasOwn(obj, 'constructor') || hasOwn(obj, 'prototype');

function isPlainObject(value: unknown): value is Record<string, unknown> {
  if (value === null || typeof value !== 'object' || Array.isArray(value)) return false;
  const proto = Object.getPrototypeOf(value);
  return proto === Object.prototype || proto === null;
}

function readNum(value: unknown, min: number, max: number): number | null {
  if (typeof value !== 'number' || !Number.isFinite(value)) return null;
  return value >= min && value <= max ? value : null;
}

function readVec2(value: unknown, maxX: number, maxY: number): Vec2 | null {
  if (!Array.isArray(value) || value.length !== 2) return null;
  if (!hasOwn(value, 0) || !hasOwn(value, 1)) return null;
  const x = readNum(value[0], -maxX, maxX);
  const y = readNum(value[1], -maxY, maxY);
  return x !== null && y !== null ? [x, y] : null;
}

function readVec3(value: unknown, min: number, max: number): Vec3 | null {
  if (!Array.isArray(value) || value.length !== 3) return null;
  if (!hasOwn(value, 0) || !hasOwn(value, 1) || !hasOwn(value, 2)) return null;
  const x = readNum(value[0], min, max);
  const y = readNum(value[1], min, max);
  const z = readNum(value[2], min, max);
  return x !== null && y !== null && z !== null ? [x, y, z] : null;
}

function readEnum<T extends string>(value: unknown, allowed: Record<T, unknown>): T | null {
  return typeof value === 'string' && hasOwn(allowed, value) ? (value as T) : null;
}

function readName(obj: Record<string, unknown>): string | null {
  if (!hasOwn(obj, 'name')) return '';
  const name = obj.name;
  return typeof name === 'string' && name.length <= MAX_NAME ? name : null;
}

function readBlock(raw: unknown): Block | null {
  if (!isPlainObject(raw) || hasBadKey(raw) || !hasOwn(raw, 's')) return null;
  const kind = raw.s;
  const tone: Tone | null = hasOwn(raw, 'tone') ? readEnum(raw.tone, TONE_MAP) : 'light';
  if (tone === null) return null;

  if (kind === 'ball') {
    if (!hasOwn(raw, 'at') || !hasOwn(raw, 'size')) return null;
    const at = readVec3(raw.at, -10, 10);
    const size = readVec3(raw.size, 0.15, 10);
    if (!at || !size) return null;
    if (hasOwn(raw, 'half')) {
      const half = readEnum(raw.half, HALF_SET);
      if (!half) return null;
      return { s: 'ball', at, size, half, tone };
    }
    return { s: 'ball', at, size, tone };
  }

  if (kind === 'box') {
    if (!hasOwn(raw, 'at') || !hasOwn(raw, 'size')) return null;
    const at = readVec3(raw.at, -10, 10);
    const size = readVec3(raw.size, 0.15, 20);
    if (!at || !size) return null;
    const lean = hasOwn(raw, 'lean') ? readNum(raw.lean, -90, 90) : 0;
    if (lean === null) return null;
    return { s: 'box', at, size, lean, tone };
  }

  if (kind === 'tube') {
    if (!hasOwn(raw, 'from') || !hasOwn(raw, 'to') || !hasOwn(raw, 'r')) return null;
    const from = readVec3(raw.from, -10, 10);
    const to = readVec3(raw.to, -10, 10);
    const rRaw = raw.r;
    if (!from || !to || !Array.isArray(rRaw) || rRaw.length !== 2 || !hasOwn(rRaw, 0) || !hasOwn(rRaw, 1)) return null;
    const r1 = readNum(rRaw[0], 0.12, 10);
    const r2 = readNum(rRaw[1], 0, 10);
    if (r1 === null || r2 === null) return null;
    if (vlen(sub(from, to)) < 0.1) return null;
    return { s: 'tube', from, to, r: [r1, r2], tone };
  }

  if (kind === 'ring') {
    if (!hasOwn(raw, 'at') || !hasOwn(raw, 'r') || !hasOwn(raw, 'face')) return null;
    const at = readVec3(raw.at, -10, 10);
    const rRaw = raw.r;
    const face = readEnum(raw.face, FACE_SET);
    if (!at || !face || !Array.isArray(rRaw) || rRaw.length !== 2 || !hasOwn(rRaw, 0) || !hasOwn(rRaw, 1)) return null;
    const big = readNum(rRaw[0], 0.3, 10);
    const thick = readNum(rRaw[1], 0.12, 4);
    if (big === null || thick === null) return null;
    return { s: 'ring', at, r: [big, thick], face, tone };
  }

  return null;
}

/** Validates an untrusted block-drawing answer without recursion or coercion. Drops unknown fields; returns null on any error. */
export function readBlocks(raw: unknown): BlockDrawing | null {
  if (!isPlainObject(raw) || hasBadKey(raw)) return null;
  const name = readName(raw);
  if (name === null) return null;
  const turn: Turn | null = hasOwn(raw, 'turn') ? readEnum(raw.turn, TURN_SET) : 'sway';
  if (turn === null) return null;
  if (!hasOwn(raw, 'parts') || !Array.isArray(raw.parts)) return null;
  const list = raw.parts;
  if (list.length < MIN_BLOCKS || list.length > MAX_BLOCKS) return null;
  const parts: Block[] = [];
  for (let i = 0; i < list.length; i++) {
    if (!hasOwn(list, i)) return null;
    const block = readBlock(list[i]);
    if (!block) return null;
    parts.push(block);
  }
  return { name, turn, parts };
}

function readBool(obj: Record<string, unknown>, key: string): boolean | null {
  if (!hasOwn(obj, key)) return false;
  const v = obj[key];
  return typeof v === 'boolean' ? v : null;
}

function readPart(raw: unknown): LinePart | null {
  if (!isPlainObject(raw) || hasBadKey(raw)) return null;
  const curve = readBool(raw, 'curve');
  const closeFlag = readBool(raw, 'close');
  const solid = readBool(raw, 'solid');
  if (curve === null || closeFlag === null || solid === null) return null;
  const fill = hasOwn(raw, 'fill') ? readNum(raw.fill, 0, 1) : 0;
  const a = hasOwn(raw, 'a') ? readNum(raw.a, 0.25, 1) : 1;
  if (fill === null || a === null) return null;
  const move: PartMove | null = hasOwn(raw, 'move') ? readEnum(raw.move, MOVE_SET) : '';
  if (move === null) return null;
  let at: Vec2 | undefined;
  if (hasOwn(raw, 'at')) {
    const pt = readVec2(raw.at, 155, 95);
    if (!pt) return null;
    at = pt;
  }

  let p: Vec2[];
  let isCurve = curve;
  let isClose = closeFlag || fill > 0 || solid;

  if (hasOwn(raw, 'o')) {
    const o = raw.o;
    if (!Array.isArray(o) || (o.length !== 3 && o.length !== 4)) return null;
    if (!hasOwn(o, 0) || !hasOwn(o, 1) || !hasOwn(o, 2)) return null;
    if (o.length === 4 && !hasOwn(o, 3)) return null;
    const cx = readNum(o[0], -155, 155);
    const cy = readNum(o[1], -95, 95);
    const rxRaw = readNum(o[2], -150, 150);
    const ryRaw = o.length === 4 ? readNum(o[3], -90, 90) : rxRaw;
    if (cx === null || cy === null || rxRaw === null || ryRaw === null) return null;
    const rx = Math.abs(rxRaw);
    const ry = Math.abs(ryRaw);
    p = Array.from({ length: 40 }, (_, i) => [cx + rx * Math.cos((i / 40) * TAU), cy + ry * Math.sin((i / 40) * TAU)]);
    isCurve = false;
    isClose = true;
  } else if (hasOwn(raw, 'p') && Array.isArray(raw.p)) {
    const pts = raw.p;
    if (pts.length < 2 || pts.length > MAX_POINTS) return null;
    p = [];
    for (let i = 0; i < pts.length; i++) {
      if (!hasOwn(pts, i)) return null;
      const pt = readVec2(pts[i], 155, 95);
      if (!pt) return null;
      p.push(pt);
    }
  } else {
    return null;
  }

  const out: LinePart = { p, curve: isCurve, close: isClose, solid, fill, a, move };
  if (at) out.at = at;
  return out;
}

/** Validates an untrusted outline-drawing answer without recursion or coercion. Drops unknown fields; returns null on any error. */
export function readDrawing(raw: unknown): LineDrawing | null {
  if (!isPlainObject(raw) || hasBadKey(raw)) return null;
  const name = readName(raw);
  if (name === null) return null;
  if (!hasOwn(raw, 'parts') || !Array.isArray(raw.parts)) return null;
  const list = raw.parts;
  if (list.length < 1 || list.length > MAX_PARTS) return null;
  const parts: LinePart[] = [];
  for (let i = 0; i < list.length; i++) {
    if (!hasOwn(list, i)) return null;
    const part = readPart(list[i]);
    if (!part) return null;
    parts.push(part);
  }
  return { name, parts };
}

// ---- Outlines -> Picture --------------------------------------------------------------------

function inside(poly: readonly Vec2[], u: number, v: number): boolean {
  let c = false;
  for (let i = 0, j = poly.length - 1; i < poly.length; j = i++) {
    if ((poly[i][1] > v) !== (poly[j][1] > v) && u < ((poly[j][0] - poly[i][0]) * (v - poly[i][1])) / (poly[j][1] - poly[i][1]) + poly[i][0]) c = !c;
  }
  return c;
}

function smoothLine(p: readonly Vec2[], close: boolean): Vec2[] {
  if (p.length < 3) return [...p];
  const o: Vec2[] = [];
  const n = p.length;
  const g = (i: number): Vec2 => (close ? p[(i + n) % n] : p[Math.max(0, Math.min(n - 1, i))]);
  for (let i = 0; i < (close ? n : n - 1); i++) {
    const a = g(i - 1);
    const b = g(i);
    const c = g(i + 1);
    const d = g(i + 2);
    for (let k = 0; k < 8; k++) {
      const t = k / 8;
      const u = t * t;
      const w = u * t;
      const x = 0.5 * (2 * b[0] + (c[0] - a[0]) * t + (2 * a[0] - 5 * b[0] + 4 * c[0] - d[0]) * u + (3 * b[0] - a[0] - 3 * c[0] + d[0]) * w);
      const y = 0.5 * (2 * b[1] + (c[1] - a[1]) * t + (2 * a[1] - 5 * b[1] + 4 * c[1] - d[1]) * u + (3 * b[1] - a[1] - 3 * c[1] + d[1]) * w);
      o.push([x, y]);
    }
  }
  o.push(close ? p[0] : p[n - 1]);
  return o;
}

interface OutlinePlace { u: number; v: number; a: number; s: number; tag: number }
interface OutlineGroup { move: PartMove; at: Vec2; ph: number }
interface OutlineFill { g: number; l: Vec2[]; b: [number, number, number, number]; area: number; k: number; a: number }

/** Turns an outline drawing into a Picture of exactly PICTURE dots, lit from the upper left with solid shapes hiding lines behind them. */
export function toPlaces(input: unknown, born = 0): Picture | null {
  const checked = readDrawing(input);
  if (!checked) return null;
  const parts = checked.parts;

  let x0 = 1e9;
  let x1 = -1e9;
  let y0 = 1e9;
  let y1 = -1e9;
  for (const q of parts) {
    for (const z of q.p) {
      if (z[0] < x0) x0 = z[0];
      if (z[0] > x1) x1 = z[0];
      if (z[1] < y0) y0 = z[1];
      if (z[1] > y1) y1 = z[1];
    }
  }
  const k = Math.min(3.1 / Math.max(20, x1 - x0), 1.95 / Math.max(20, y1 - y0));
  const cx = (x0 + x1) / 2;
  const cy = (y0 + y1) / 2;
  const to = (z: Vec2): Vec2 => [(z[0] - cx) * k, (z[1] - cy) * k];

  const groups: OutlineGroup[] = [];
  let lines: { g: number; p: Vec2[]; a: number }[] = [];
  const fills: OutlineFill[] = [];
  let total = 0;

  parts.forEach((q, g) => {
    let l: Vec2[] = q.p.map(to);
    if (q.curve) l = smoothLine(l, q.close);
    if (q.close) l = [...l, l[0]];
    let len = 0;
    let area = 0;
    const b: [number, number, number, number] = [1e9, 1e9, -1e9, -1e9];
    l.forEach((z, i) => {
      if (z[0] < b[0]) b[0] = z[0];
      if (z[1] < b[1]) b[1] = z[1];
      if (z[0] > b[2]) b[2] = z[0];
      if (z[1] > b[3]) b[3] = z[1];
      if (i) {
        len += Math.hypot(z[0] - l[i - 1][0], z[1] - l[i - 1][1]);
        area += l[i - 1][0] * z[1] - z[0] * l[i - 1][1];
      }
    });
    area = Math.abs(area) / 2;
    groups.push({ move: q.move, at: q.at ? to(q.at) : [(b[0] + b[2]) / 2, q.move === 'sway' ? b[3] : (b[1] + b[3]) / 2], ph: g * 1.7 });

    if (q.close && area > 0.004) {
      fills.push({ g, l, b, area, k: q.fill || (q.solid ? 0.3 : 0), a: q.a });
      if (q.solid) lines = lines.map((z) => ({ ...z, p: z.p.filter((w) => !inside(l, w[0], w[1])) }));
    }

    if (len > 0.01) {
      const n = Math.max(2, Math.round(len / 0.0245));
      const p: Vec2[] = [];
      let i = 1;
      let d = 0;
      for (let m = 0; m < n; m++) {
        const want = ((m + 0.5) / n) * len;
        for (;;) {
          const e = Math.hypot(l[i][0] - l[i - 1][0], l[i][1] - l[i - 1][1]);
          if (d + e >= want || i === l.length - 1) {
            const f = e ? clamp((want - d) / e, 0, 1) : 0;
            p.push([l[i - 1][0] + (l[i][0] - l[i - 1][0]) * f, l[i - 1][1] + (l[i][1] - l[i - 1][1]) * f]);
            break;
          }
          d += e;
          i++;
        }
      }
      lines.push({ g, p, a: q.a });
    }
  });

  // Outline first; remaining dots fill closed shapes, denser and brighter towards the upper left.
  const pl: OutlinePlace[] = [];
  const solidAfter = parts.map((_q, g) => fills.filter((f) => f.g > g && parts[f.g].solid));
  const shade = (f: OutlineFill, u: number, v: number): number => {
    const w = Math.max(0.05, f.b[2] - f.b[0]);
    const h = Math.max(0.05, f.b[3] - f.b[1]);
    return clamp(1.02 - (0.62 * (u - f.b[0])) / w - (0.55 * (v - f.b[1])) / h, 0, 1);
  };

  for (const z of lines) total += z.p.length;
  const keep = Math.min(1, (PICTURE * 0.8) / Math.max(1, total));
  let acc = 0;
  for (const z of lines) {
    for (const w of z.p) {
      acc += keep;
      if (acc >= 1) {
        acc -= 1;
        pl.push({ u: w[0], v: w[1], a: z.a, s: z.a > 0.8 ? 1.75 : 1.5, tag: z.g });
      }
    }
  }

  if (!fills.some((f) => f.k)) {
    for (const f of fills) f.k = 0.18;
  }
  const mass = fills.reduce((x, f) => x + f.area * f.k, 0);
  const rest = PICTURE - pl.length;
  if (mass > 0 && rest > 0) {
    for (const f of fills) {
      if (!f.k) continue;
      const want = Math.min(Math.round((rest * f.area * f.k) / mass), Math.round(f.area * 2600));
      const w = f.b[2] - f.b[0];
      const h = f.b[3] - f.b[1];
      for (let i = 1, got = 0; got < want && i < want * 14; i++) {
        const u = f.b[0] + w * ((i * G1) % 1);
        const v = f.b[1] + h * ((i * G2) % 1);
        if (!inside(f.l, u, v)) continue;
        const t = shade(f, u, v);
        if ((Math.abs(Math.sin(i * 12.9898) * 43758.5453) % 1) > 0.35 + 0.65 * t) continue;
        if (solidAfter[f.g].some((o) => inside(o.l, u, v))) continue;
        pl.push({ u, v, a: Math.min(1, f.a * (0.22 + 0.75 * t) * (0.6 + 0.4 * f.k)), s: 1.2 + 0.5 * t, tag: f.g });
        got++;
      }
    }
  }

  const have = pl.length;
  if (!have) return null;
  for (let i = 0; pl.length < PICTURE; i++) pl.push({ ...pl[(i * 7) % have] });
  pl.length = PICTURE;

  // Settled snapshot for still / reduced-motion display; move() runs the reveal and gentle motion.
  const dots: Dot[] = pl.map((q) => ({ u: q.u, v: q.v, s: q.s, a: q.a }));
  const move = (idx: number, t: number, o: Dot): void => {
    const q = pl[idx];
    const g = groups[q.tag];
    const p = clamp((t - born) / SETTLE, 0, 1);
    const n = NOISE[idx];
    const m = (1 - p) * (1 - p);
    let u = q.u;
    let v = q.v;
    if (g.move === 'bob') {
      v += 0.035 * Math.sin(t * 1.5 + g.ph);
    } else if (g.move === 'sway' || g.move === 'spin') {
      const th = g.move === 'spin' ? t * 0.9 : 0.07 * Math.sin(t * 1.25 + g.ph);
      const c = Math.cos(th);
      const z = Math.sin(th);
      const a = u - g.at[0];
      const b = v - g.at[1];
      u = g.at[0] + a * c - b * z;
      v = g.at[1] + a * z + b * c;
    }
    o.u = u + n[0] * m + 0.007 * Math.sin(t * 1.1 + n[2]);
    o.v = v + n[1] * m + 0.007 * Math.cos(t * 0.9 + n[2] * 2);
    o.a = q.a * (0.4 + 0.6 * p);
    o.s = q.s;
  };
  return { dots, line: [0, 0.5, 1], move };
}

// ---- 3D blocks -> Picture -------------------------------------------------------------------

const sub = (a: Vec3, b: Vec3): Vec3 => [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
const add = (a: Vec3, b: Vec3): Vec3 => [a[0] + b[0], a[1] + b[1], a[2] + b[2]];
const mul = (a: Vec3, k: number): Vec3 => [a[0] * k, a[1] * k, a[2] * k];
const vdot = (a: Vec3, b: Vec3): number => a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
const vlen = (a: Vec3): number => Math.hypot(a[0], a[1], a[2]);
const unit = (a: Vec3): Vec3 => mul(a, 1 / (vlen(a) || 1));
const cross = (a: Vec3, b: Vec3): Vec3 => [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]];

type Solid =
  | { s: 'ball'; c: Vec3; r: Vec3; half: -1 | 0 | 1; tone: number }
  | { s: 'box'; c: Vec3; h: Vec3; X: Vec3; Y: Vec3; tone: number }
  | { s: 'tube'; a: Vec3; b: Vec3; r1: number; r2: number; tone: number }
  | { s: 'ring'; c: Vec3; R: number; t: number; n: Vec3; tone: number };

function toSolid(b: Block): Solid {
  const tone = TONE_MAP[b.tone];
  if (b.s === 'ball') {
    return { s: 'ball', c: [b.at[0], b.at[1], b.at[2]], r: [b.size[0], b.size[1], b.size[2]], half: b.half === 'up' ? 1 : b.half === 'down' ? -1 : 0, tone };
  }
  if (b.s === 'box') {
    const h: Vec3 = [Math.max(0.15, b.size[0] / 2), Math.max(0.15, b.size[1] / 2), Math.max(0.15, b.size[2] / 2)];
    const a = (b.lean * Math.PI) / 180;
    return { s: 'box', c: [b.at[0], b.at[1], b.at[2]], h, X: [Math.cos(a), Math.sin(a), 0], Y: [-Math.sin(a), Math.cos(a), 0], tone };
  }
  if (b.s === 'tube') {
    return { s: 'tube', a: [b.from[0], b.from[1], b.from[2]], b: [b.to[0], b.to[1], b.to[2]], r1: b.r[0], r2: b.r[1], tone };
  }
  const n = FACE_NORMAL[b.face];
  return { s: 'ring', c: [b.at[0], b.at[1], b.at[2]], R: b.r[0], t: b.r[1], n: [n[0], n[1], n[2]], tone };
}

/** Signed distance to a solid; below 0 is inside. */
function far(q: Solid, p: Vec3): number {
  if (q.s === 'ball') {
    const d = sub(p, q.c);
    const k0 = Math.hypot(d[0] / q.r[0], d[1] / q.r[1], d[2] / q.r[2]);
    const k1 = Math.hypot(d[0] / (q.r[0] * q.r[0]), d[1] / (q.r[1] * q.r[1]), d[2] / (q.r[2] * q.r[2]));
    const e = k1 < 1e-6 ? -Math.min(q.r[0], q.r[1], q.r[2]) : (k0 * (k0 - 1)) / k1;
    return q.half ? Math.max(e, -q.half * d[1]) : e;
  }
  if (q.s === 'box') {
    const d = sub(p, q.c);
    const x = Math.abs(vdot(d, q.X)) - q.h[0];
    const y = Math.abs(vdot(d, q.Y)) - q.h[1];
    const z = Math.abs(d[2]) - q.h[2];
    return Math.hypot(Math.max(x, 0), Math.max(y, 0), Math.max(z, 0)) + Math.min(0, Math.max(x, y, z));
  }
  if (q.s === 'ring') {
    const d = sub(p, q.c);
    const h = vdot(d, q.n);
    const f = Math.sqrt(Math.max(0, vdot(d, d) - h * h)) - q.R;
    return Math.hypot(f, h) - q.t;
  }
  const ba = sub(q.b, q.a);
  const L = vlen(ba);
  const u = mul(ba, 1 / L);
  const d = sub(p, q.a);
  const h = vdot(d, u);
  const w = Math.sqrt(Math.max(0, vdot(d, d) - h * h));
  const r = q.r1 + (q.r2 - q.r1) * clamp(h / L, 0, 1);
  const side = (w - r) / Math.hypot(1, (q.r2 - q.r1) / L);
  const cap = Math.max(-h, h - L);
  return side > 0 && cap > 0 ? Math.hypot(side, cap) : Math.max(side, cap);
}

type SurfacePoint = [Vec3, Vec3, 0 | 1];

/** Points spread over a solid's surface: [position, outward normal, 1 on an edge]. */
function skin(q: Solid, count: number, edges: number): SurfacePoint[] {
  const o: SurfacePoint[] = [];
  let n = count;
  if (q.s === 'ball' && q.half) {
    const f = Math.round(n * 0.33);
    const m = Math.round(edges * 3.14 * (q.r[0] + q.r[2]));
    for (let i = 0; i < f; i++) {
      const w = Math.sqrt((i + 0.5) / f);
      const t = i * GOLDEN_ANGLE;
      o.push([add(q.c, [Math.cos(t) * w * q.r[0], 0, Math.sin(t) * w * q.r[2]]), [0, -q.half, 0], 0]);
    }
    for (let i = 0; i < m; i++) {
      const t = (i / m) * TAU;
      o.push([add(q.c, [Math.cos(t) * q.r[0], 0, Math.sin(t) * q.r[2]]), unit([Math.cos(t), -q.half * 0.6, Math.sin(t)]), 1]);
    }
    n -= f;
  }
  if (q.s === 'ball') {
    for (let i = 0; i < n; i++) {
      const y = q.half ? (q.half * (i + 0.5)) / n : 1 - (2 * (i + 0.5)) / n;
      const w = Math.sqrt(Math.max(0, 1 - y * y));
      const t = i * GOLDEN_ANGLE;
      const d: Vec3 = [Math.cos(t) * w, y, Math.sin(t) * w];
      o.push([add(q.c, [d[0] * q.r[0], d[1] * q.r[1], d[2] * q.r[2]]), unit([d[0] / q.r[0], d[1] / q.r[1], d[2] / q.r[2]]), 0]);
    }
  } else if (q.s === 'ring') {
    const e = unit(cross(q.n, Math.abs(q.n[1]) > 0.5 ? [1, 0, 0] : [0, 1, 0]));
    const f = cross(q.n, e);
    for (let i = 0; i < n; i++) {
      const a = ((i * G1) % 1) * TAU;
      const b = ((i * G2) % 1) * TAU;
      const out = add(mul(e, Math.cos(a)), mul(f, Math.sin(a)));
      const d = add(mul(out, Math.cos(b)), mul(q.n, Math.sin(b)));
      o.push([add(add(q.c, mul(out, q.R)), mul(d, q.t)), d, 0]);
    }
  } else if (q.s === 'tube') {
    const ba = sub(q.b, q.a);
    const L = vlen(ba);
    const u = mul(ba, 1 / L);
    const e = unit(cross(u, Math.abs(u[1]) > 0.9 ? [1, 0, 0] : [0, 1, 0]));
    const f = cross(u, e);
    const A = L * (q.r1 + q.r2) * Math.PI;
    const C1 = Math.PI * q.r1 * q.r1;
    const C2 = Math.PI * q.r2 * q.r2;
    const all = A + C1 + C2;
    const slope = (q.r1 - q.r2) / L;
    const at = (t: number, k: number, r: number): Vec3 => add(add(q.a, mul(u, k * L)), add(mul(e, Math.cos(t) * r), mul(f, Math.sin(t) * r)));
    for (let i = 0; i < n; i++) {
      const x = ((i + 0.5) / n) * all;
      const t = i * GOLDEN_ANGLE;
      if (x < A) {
        const s = (i * G1) % 1;
        const k = Math.abs(q.r1 - q.r2) < 1e-3 ? s : (q.r1 - Math.sqrt(Math.max(0, q.r1 * q.r1 - s * (q.r1 * q.r1 - q.r2 * q.r2)))) / (q.r1 - q.r2);
        o.push([at(t, k, q.r1 + (q.r2 - q.r1) * k), unit(add(add(mul(e, Math.cos(t)), mul(f, Math.sin(t))), mul(u, slope))), 0]);
      } else {
        const top = x > A + C1;
        const r = (top ? q.r2 : q.r1) * Math.sqrt((i * G1) % 1);
        o.push([at(t, top ? 1 : 0, r), mul(u, top ? 1 : -1), 0]);
      }
    }
    for (const [k, r] of [[0, q.r1], [1, q.r2]] as const) {
      const m = Math.round(edges * r * 6.283);
      for (let i = 0; i < m; i++) {
        const t = (i / m) * TAU;
        o.push([at(t, k, r), unit(add(add(mul(e, Math.cos(t)), mul(f, Math.sin(t))), mul(u, k ? 1 : -1))), 1]);
      }
    }
  } else {
    const [a, b, c] = q.h;
    const F: readonly [number, 0 | 1 | 2, -1 | 1][] = [[b * c, 0, 1], [b * c, 0, -1], [a * c, 1, 1], [a * c, 1, -1], [a * b, 2, 1], [a * b, 2, -1]];
    const all = 2 * (a * b + b * c + a * c);
    const N3: readonly [Vec3, Vec3, Vec3] = [q.X, q.Y, [0, 0, 1]];
    const to = (x: number, y: number, z: number): Vec3 => add(q.c, add(add(mul(q.X, x * a), mul(q.Y, y * b)), [0, 0, z * c]));
    let j = 0;
    let sum = F[0][0];
    for (let i = 0; i < n; i++) {
      const x = ((i + 0.5) / n) * all;
      while (x > sum && j < 5) sum += F[++j][0];
      const s = ((i * G1) % 1) * 2 - 1;
      const t = ((i * G2) % 1) * 2 - 1;
      const k = F[j][1];
      const w = F[j][2];
      o.push([k === 0 ? to(w, s, t) : k === 1 ? to(s, w, t) : to(s, t, w), mul(N3[k], w), 0]);
    }
    for (let k = 0; k < 3; k++) {
      for (const s of [-1, 1] as const) {
        for (const t of [-1, 1] as const) {
          const l = q.h[k] * 2;
          const m = Math.round(edges * l);
          for (let i = 0; i < m; i++) {
            const w = ((i + 0.5) / m) * 2 - 1;
            const p: Vec3 = k === 0 ? [w, s, t] : k === 1 ? [s, w, t] : [s, t, w];
            const d: Vec3 = [k === 0 ? 0 : p[0], k === 1 ? 0 : p[1], k === 2 ? 0 : p[2]];
            o.push([to(p[0], p[1], p[2]), unit(add(add(mul(q.X, d[0]), mul(q.Y, d[1])), [0, 0, d[2]])), 1]);
          }
        }
      }
    }
  }
  return o;
}

/** Exact extreme points (corners, rims, poles) so sharp shapes stay inside the bounding fit. */
function extremes(q: Solid): Vec3[] {
  if (q.s === 'box') {
    const out: Vec3[] = [];
    for (const sx of [-1, 1]) {
      for (const sy of [-1, 1]) {
        for (const sz of [-1, 1]) {
          out.push(add(q.c, add(add(mul(q.X, sx * q.h[0]), mul(q.Y, sy * q.h[1])), [0, 0, sz * q.h[2]])));
        }
      }
    }
    return out;
  }
  if (q.s === 'ball') {
    const out: Vec3[] = [
      add(q.c, [q.r[0], 0, 0]), add(q.c, [-q.r[0], 0, 0]),
      add(q.c, [0, 0, q.r[2]]), add(q.c, [0, 0, -q.r[2]]),
    ];
    if (q.half !== -1) out.push(add(q.c, [0, q.r[1], 0]));
    if (q.half !== 1) out.push(add(q.c, [0, -q.r[1], 0]));
    return out;
  }
  if (q.s === 'ring') {
    const e = unit(cross(q.n, Math.abs(q.n[1]) > 0.5 ? [1, 0, 0] : [0, 1, 0]));
    const f = cross(q.n, e);
    const out: Vec3[] = [];
    for (let i = 0; i < 8; i++) {
      const a = (i / 8) * TAU;
      const dir = add(mul(e, Math.cos(a)), mul(f, Math.sin(a)));
      out.push(add(q.c, mul(dir, q.R + q.t)));
    }
    out.push(add(q.c, mul(q.n, q.t)), add(q.c, mul(q.n, -q.t)));
    return out;
  }
  const ba = sub(q.b, q.a);
  const L = vlen(ba);
  const u = mul(ba, 1 / L);
  const e = unit(cross(u, Math.abs(u[1]) > 0.9 ? [1, 0, 0] : [0, 1, 0]));
  const f = cross(u, e);
  const out: Vec3[] = [];
  for (const [base, r] of [[q.a, q.r1], [q.b, q.r2]] as const) {
    out.push(add(base, mul(e, r)), add(base, mul(e, -r)), add(base, mul(f, r)), add(base, mul(f, -r)));
  }
  return out;
}

function area(q: Solid): number {
  if (q.s === 'ball') {
    const [a, b, c] = q.r;
    const p = 1.6;
    return (q.half ? 0.75 : 1) * 12.566 * Math.pow((Math.pow(a * b, p) + Math.pow(a * c, p) + Math.pow(b * c, p)) / 3, 1 / p);
  }
  if (q.s === 'box') return 8 * (q.h[0] * q.h[1] + q.h[1] * q.h[2] + q.h[0] * q.h[2]);
  if (q.s === 'ring') return 39.48 * q.R * q.t;
  return Math.PI * (vlen(sub(q.a, q.b)) * (q.r1 + q.r2) + q.r1 * q.r1 + q.r2 * q.r2);
}

/** Right, up, towards-viewer axes in the object's own frame. */
function viewAxes(yaw: number): [Vec3, Vec3, Vec3] {
  const c = Math.cos(yaw);
  const s = Math.sin(yaw);
  const C = Math.cos(TIP);
  const S = Math.sin(TIP);
  return [[c, 0, s], [S * s, C, -S * c], [-C * s, S, C * c]];
}

/** Light from the upper left of the viewer. */
function lightDir(eye: readonly [Vec3, Vec3, Vec3]): Vec3 {
  return unit(add(add(mul(eye[0], -0.55), mul(eye[1], 0.6)), mul(eye[2], 0.58)));
}

/** Marches from a surface point toward the viewer; false if a solid blocks the ray. */
function clear(solids: readonly Solid[], p: Vec3, n: Vec3, to: Vec3, size: number): boolean {
  if (vdot(n, to) < -0.02) return false;
  let t = size * 0.012;
  const o = add(p, mul(n, size * 0.006));
  for (let i = 0; i < 14; i++) {
    const x = add(o, mul(to, t));
    let m = 1e9;
    for (const q of solids) {
      const e = far(q, x);
      if (e < m) m = e;
    }
    if (m < size * 0.002) return false;
    t += Math.max(m, size * 0.01);
    if (t > size * 1.6) return true;
  }
  return true;
}

interface BlockDot { p: Vec3; q: Vec3; n: Vec3; e: 0 | 1; tone: number; see: 0 | 1 }

function shadeBlockDot(q: BlockDot, eye: readonly [Vec3, Vec3, Vec3], light: Vec3): number {
  const l = Math.max(0, vdot(q.n, light));
  const rim = 1 - Math.max(0, vdot(q.n, eye[2]));
  if (q.tone > 1) return 1;
  if (q.e) return 0.62 + 0.38 * l;
  return Math.min(1, 0.13 + 0.85 * Math.pow(l, 0.85) + 0.3 * rim * rim * rim) * (0.35 + 0.65 * q.tone);
}

/** Turns 2 to 14 checked blocks into a live Picture of exactly PICTURE dots, lit from the upper left with solid occlusion. */
export function fromBlocks(input: unknown, born = 0): Picture | null {
  const checked = readBlocks(input);
  if (!checked) return null;
  const solids = checked.parts.map(toSolid);
  const spin = checked.turn === 'spin';
  const angles = spin ? [0, 1.05, 2.09, 3.14, 4.19, 5.24] : [-0.42, -0.2, 0.02, 0.24, 0.46];
  const sums = solids.map(area);
  const totalArea = sums.reduce((a, b) => a + b, 0);
  if (!(totalArea > 0 && Number.isFinite(totalArea))) return null;

  const rough: Vec3[] = solids.flatMap((q) => [...skin(q, 60, 0).map((z) => z[0]), ...extremes(q)]);
  const lo: Vec3 = [1e9, 1e9, 1e9];
  const hi: Vec3 = [-1e9, -1e9, -1e9];
  for (const p of rough) {
    for (let k = 0; k < 3; k++) {
      if (p[k] < lo[k]) lo[k] = p[k];
      if (p[k] > hi[k]) hi[k] = p[k];
    }
  }
  const mid = mul(add(lo, hi), 0.5);
  const size = vlen(sub(hi, lo));
  if (!(size > 0 && Number.isFinite(size))) return null;

  const eyes = angles.map(viewAxes);
  let sx = 0.1;
  let sy = 0.1;
  for (const p of rough) {
    const w = sub(p, mid);
    for (const e of eyes) {
      const px = Math.abs(vdot(w, e[0]));
      const py = Math.abs(vdot(w, e[1]));
      if (px > sx) sx = px;
      if (py > sy) sy = py;
    }
  }
  const scale = Math.min(1.5 / sx, 1 / sy);
  const edges = scale / 0.034; // dots along an edge per unit length (~3.5 px apart)

  type Sample = [Vec3, Vec3, 0 | 1, number];
  const take = (n: number): Sample[] => {
    const out: Sample[] = [];
    solids.forEach((q, i) => {
      const want = Math.max(q.tone > 1 ? 60 : 24, Math.round((n * sums[i]) / totalArea));
      for (const z of skin(q, want, edges)) {
        if (solids.some((w, j) => j !== i && far(w, z[0]) < -size * 0.002)) continue;
        const seen = eyes.filter((e) => clear(solids, z[0], z[1], e[2], size)).length;
        if (seen >= (spin ? 1 : 2)) out.push([z[0], z[1], z[2], i]);
      }
    });
    return out;
  };

  let picked = take(1500);
  const e0 = picked.filter((z) => z[2]).length;
  const f0 = picked.length - e0;
  picked = take(Math.min(9000, 1500 * Math.max(0.2, (PICTURE - Math.min(e0, 900)) / Math.max(20, f0)) * 1.03));

  const edgePts = picked.filter((z) => z[2]);
  const facePts = picked.filter((z) => !z[2]);
  const thin = (list: Sample[], max: number): Sample[] => (list.length <= max ? list : Array.from({ length: max }, (_, i) => list[Math.floor((i * list.length) / max)]));
  const keptEdges = thin(edgePts, 900);
  picked = [...keptEdges, ...thin(facePts, PICTURE - keptEdges.length)];
  const have = picked.length;
  if (!have) return null;
  for (let i = 0; picked.length < PICTURE; i++) picked.push(picked[(i * 7) % have]);
  picked.length = PICTURE;

  const startYaw = spin ? 0 : 0.02;
  let eye = viewAxes(startYaw);
  let light = lightDir(eye);
  const pl: BlockDot[] = picked.map((z) => ({
    p: sub(z[0], mid),
    q: z[0],
    n: z[1],
    e: z[2],
    tone: solids[z[3]].tone,
    see: clear(solids, z[0], z[1], eye[2], size) ? 1 : 0,
  }));

  // Settled snapshot for still / reduced-motion display; all visibility checks are exact at startYaw.
  const dots: Dot[] = pl.map((q) => {
    const lit = shadeBlockDot(q, eye, light);
    return {
      u: vdot(q.p, eye[0]) * scale,
      v: -vdot(q.p, eye[1]) * scale + 0.02 * Math.sin(born * 1.1),
      a: q.see ? Math.max(0.14, lit) : 0,
      s: q.e ? 1.7 : 1.25 + 0.6 * lit,
    };
  });

  // One frame of turning, lighting and refreshing occlusion for one sixth of the dots.
  let lastT: number | null = null;
  let step = 0;
  const turned = (t: number): void => {
    if (lastT === t) return;
    lastT = t;
    step += 1;
    const yaw = spin ? (t - born) * 0.45 : 0.02 + 0.4 * Math.sin((t - born) * 0.42);
    eye = viewAxes(yaw);
    light = lightDir(eye);
    for (let i = step % 6; i < PICTURE; i += 6) {
      const q = pl[i];
      q.see = clear(solids, q.q, q.n, eye[2], size) ? 1 : 0;
    }
  };

  const move = (idx: number, t: number, o: Dot): void => {
    const q = pl[idx];
    turned(t);
    const p = clamp((t - born) / SETTLE, 0, 1);
    const m = (1 - p) * (1 - p);
    const n = NOISE[idx];
    const lit = shadeBlockDot(q, eye, light);
    o.u = vdot(q.p, eye[0]) * scale + n[0] * m;
    o.v = -vdot(q.p, eye[1]) * scale + n[1] * m + 0.02 * Math.sin(t * 1.1);
    o.a = q.see ? Math.max(0.14, lit) * (0.4 + 0.6 * p) : 0;
    o.s = q.e ? 1.7 : 1.25 + 0.6 * lit;
  };
  return { dots, line: [0, 0.5, 1], move };
}
