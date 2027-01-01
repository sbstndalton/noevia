// Pure TypeScript port of NovieDraw (prototype novie-v62 lines 890–980): fromBlocks, toPlaces, and fromImage.
// Produces exact 1,600-dot Picture objects that plug straight into MovingBackground / NoeviaDots without touching engine.ts.
// All untrusted model inputs are strictly validated (finite numbers clamped to bounds, no prototype tricks, no throws).
import { clamp, PICTURE, rng, type Dot, type Picture } from './pictures';

const DEFAULT_LINE: readonly [number, number, number] = [0.06, 0.52, 1.35];
const G1 = 0.7548777;
const G2 = 0.5698403;
const TIP = 0.24;

type V3 = [number, number, number];
type V2 = [number, number];

const NZ: readonly [number, number, number][] = (() => {
  const r = rng(33);
  return Array.from({ length: PICTURE }, () => {
    const a = r() * 6.2832;
    const q = Math.sqrt(-2 * Math.log(1 - r() * 0.98));
    return [q * Math.cos(a) * 0.62, q * Math.sin(a) * 0.42, r() * 6.2832];
  });
})();

const isPlainObject = (v: unknown): v is Record<string, unknown> => {
  if (!v || typeof v !== 'object' || Array.isArray(v)) return false;
  const proto = Object.getPrototypeOf(v);
  return proto === Object.prototype || proto === null;
};
const own = <T = unknown>(obj: Record<string, unknown>, key: string): T | undefined =>
  Object.prototype.hasOwnProperty.call(obj, key) ? (obj[key] as T) : undefined;
const fin = (v: unknown): v is number => typeof v === 'number' && Number.isFinite(v);
const num = (v: unknown, m: number): number => {
  const n = typeof v === 'number' ? v : typeof v === 'string' && v.trim() !== '' ? Number(v) : NaN;
  if (!Number.isFinite(n)) return 0;
  return clamp(n, -m, m);
};

// ── 2D Outline drawings (toPlaces) ──────────────────────────────────────────────────────────

interface OutlinePart {
  p: V2[];
  curve: boolean;
  close: boolean;
  solid: boolean;
  fill: number;
  a: number;
  move: '' | 'sway' | 'bob' | 'spin';
  at: V2 | null;
}

interface OutlineGroup {
  move: '' | 'sway' | 'bob' | 'spin';
  at: V2;
  ph: number;
}

interface OutlinePlace {
  u: number;
  v: number;
  a: number;
  s: number;
  tag: number;
}

const inside = (poly: readonly V2[], u: number, v: number): boolean => {
  let c = false;
  for (let i = 0, j = poly.length - 1; i < poly.length; j = i++) {
    const pi = poly[i]!, pj = poly[j]!;
    if ((pi[1] > v) !== (pj[1] > v) && u < ((pj[0] - pi[0]) * (v - pi[1])) / (pj[1] - pi[1]) + pi[0]) c = !c;
  }
  return c;
};

function smoothLine(p: readonly V2[], close: boolean): V2[] {
  if (p.length < 3) return [...p];
  const o: V2[] = [];
  const n = p.length;
  const g = (i: number): V2 => (close ? p[((i % n) + n) % n]! : p[Math.max(0, Math.min(n - 1, i))]!);
  for (let i = 0; i < (close ? n : n - 1); i++) {
    const a = g(i - 1), b = g(i), c = g(i + 1), d = g(i + 2);
    for (let k = 0; k < 8; k++) {
      const t = k / 8, u = t * t, w = u * t;
      o.push([
        0.5 * (2 * b[0] + (c[0] - a[0]) * t + (2 * a[0] - 5 * b[0] + 4 * c[0] - d[0]) * u + (3 * b[0] - a[0] - 3 * c[0] + d[0]) * w),
        0.5 * (2 * b[1] + (c[1] - a[1]) * t + (2 * a[1] - 5 * b[1] + 4 * c[1] - d[1]) * u + (3 * b[1] - a[1] - 3 * c[1] + d[1]) * w),
      ]);
    }
  }
  o.push(close ? p[0]! : p[n - 1]!);
  return o;
}

const OUTLINE_MOVES = new Set(['sway', 'bob', 'spin']);

/** Optional settings for `toPlaces`. */
export interface ToPlacesOptions {
  /** When true, forces strictly outline dots (solid = false, fill = 0, no interior fill dots). */
  outlineOnly?: boolean;
}

/** Turns a 2D outline drawing into a live 1,600-dot Picture, or null if input is invalid/empty. */
export function toPlaces(raw: unknown, opts?: ToPlacesOptions): Picture | null {
  if (!isPlainObject(raw)) return null;
  const rawParts = own(raw, 'parts');
  if (!Array.isArray(rawParts)) return null;
  const outlineOnly = opts?.outlineOnly === true;

  const parts: OutlinePart[] = [];
  for (const item of rawParts.slice(0, 48)) {
    if (!isPlainObject(item)) continue;
    const rawO = own(item, 'o');
    let p: V2[];
    let curve = Boolean(own(item, 'curve'));
    let close = outlineOnly ? Boolean(own(item, 'close')) : Boolean(own(item, 'close') || own(item, 'fill') || own(item, 'solid'));
    if (Array.isArray(rawO) && rawO.length >= 3) {
      const cx = num(rawO[0], 155);
      const cy = num(rawO[1], 95);
      const rx = Math.abs(num(rawO[2], 150));
      const ry = Math.abs(num(rawO[3] ?? rawO[2], 90));
      if (rx < 0.5 && ry < 0.5) continue;
      curve = false;
      close = true;
      p = Array.from({ length: 40 }, (_, i) => [cx + rx * Math.cos((i / 40) * 6.28319), cy + ry * Math.sin((i / 40) * 6.28319)]);
    } else {
      const rawP = own(item, 'p');
      if (!Array.isArray(rawP)) continue;
      p = [];
      for (const z of rawP.slice(0, 80)) {
        if (Array.isArray(z) && z.length >= 2) p.push([num(z[0], 155), num(z[1], 95)]);
      }
    }
    if (p.length < 2) continue;
    const mv = own(item, 'move');
    const rawAt = own(item, 'at');
    parts.push({
      p,
      curve,
      close,
      solid: outlineOnly ? false : Boolean(own(item, 'solid')),
      fill: outlineOnly ? 0 : clamp(num(own(item, 'fill'), 1), 0, 1),
      a: clamp(fin(own(item, 'a')) ? Number(own(item, 'a')) : 1, 0.25, 1),
      move: typeof mv === 'string' && OUTLINE_MOVES.has(mv) ? (mv as OutlinePart['move']) : '',
      at: Array.isArray(rawAt) && rawAt.length >= 2 ? [num(rawAt[0], 155), num(rawAt[1], 95)] : null,
    });
  }
  if (!parts.length) return null;

  let x0 = Infinity, x1 = -Infinity, y0 = Infinity, y1 = -Infinity;
  for (const q of parts) {
    for (const z of q.p) {
      x0 = Math.min(x0, z[0]); x1 = Math.max(x1, z[0]);
      y0 = Math.min(y0, z[1]); y1 = Math.max(y1, z[1]);
    }
  }
  const k = Math.min(3.1 / Math.max(20, x1 - x0), 1.95 / Math.max(20, y1 - y0));
  const cx = (x0 + x1) / 2, cy = (y0 + y1) / 2;
  const to = (z: V2): V2 => [(z[0] - cx) * k, (z[1] - cy) * k];

  const groups: OutlineGroup[] = [];
  let lines: { g: number; p: V2[]; a: number }[] = [];
  const fills: { g: number; l: V2[]; b: [number, number, number, number]; area: number; k: number; a: number }[] = [];
  let total = 0;

  parts.forEach((q, g) => {
    let l = q.p.map(to);
    if (q.curve) l = smoothLine(l, q.close);
    if (q.close) l = [...l, l[0]!];
    let length = 0, areaVal = 0;
    const b: [number, number, number, number] = [Infinity, Infinity, -Infinity, -Infinity];
    l.forEach((z, i) => {
      b[0] = Math.min(b[0], z[0]); b[1] = Math.min(b[1], z[1]);
      b[2] = Math.max(b[2], z[0]); b[3] = Math.max(b[3], z[1]);
      if (i) {
        const prev = l[i - 1]!;
        length += Math.hypot(z[0] - prev[0], z[1] - prev[1]);
        areaVal += prev[0] * z[1] - z[0] * prev[1];
      }
    });
    areaVal = Math.abs(areaVal) / 2;
    groups.push({ move: q.move, at: q.at ? to(q.at) : [(b[0] + b[2]) / 2, q.move === 'sway' ? b[3] : (b[1] + b[3]) / 2], ph: g * 1.7 });
    if (!outlineOnly && q.close && areaVal > 0.004) {
      fills.push({ g, l, b, area: areaVal, k: q.fill || (q.solid ? 0.3 : 0), a: q.a });
      if (q.solid) lines = lines.map((z) => ({ ...z, p: z.p.filter((w) => !inside(l, w[0], w[1])) }));
    }
    if (length > 0.01) {
      const n = Math.max(2, Math.round(length / 0.0245));
      const resampled: V2[] = [];
      let i = 1, d = 0;
      for (let m = 0; m < n; m++) {
        const want = ((m + 0.5) / n) * length;
        for (;;) {
          const prev = l[i - 1]!, cur = l[i]!;
          const e = Math.hypot(cur[0] - prev[0], cur[1] - prev[1]);
          if (d + e >= want || i === l.length - 1) {
            const f = e ? Math.min(1, (want - d) / e) : 0;
            resampled.push([prev[0] + (cur[0] - prev[0]) * f, prev[1] + (cur[1] - prev[1]) * f]);
            break;
          }
          d += e;
          i++;
        }
      }
      lines.push({ g, p: resampled, a: q.a });
    }
  });

  const pl: OutlinePlace[] = [];
  const solidAfter = parts.map((_, g) => fills.filter((f) => f.g > g && parts[f.g]!.solid));
  const shade = (f: (typeof fills)[number], u: number, v: number): number => {
    const w = Math.max(0.05, f.b[2] - f.b[0]), h = Math.max(0.05, f.b[3] - f.b[1]);
    return clamp(1.02 - 0.62 * (u - f.b[0]) / w - 0.55 * (v - f.b[1]) / h, 0, 1);
  };
  for (const z of lines) total += z.p.length;
  const keep = Math.min(1, (PICTURE * 0.8) / Math.max(1, total));
  let err = 0;
  for (const z of lines) {
    for (const w of z.p) {
      err += keep;
      if (err >= 1) {
        err -= 1;
        pl.push({ u: w[0], v: w[1], a: z.a, s: z.a > 0.8 ? 1.75 : 1.5, tag: z.g });
      }
    }
  }
  if (!outlineOnly && !fills.some((f) => f.k)) fills.forEach((f) => { f.k = 0.18; });
  const mass = outlineOnly ? 0 : fills.reduce((acc, f) => acc + f.area * f.k, 0);
  const rest = PICTURE - pl.length;
  if (mass > 0 && rest > 0) {
    for (const f of fills) {
      if (!f.k) continue;
      const want = Math.min(Math.round((rest * f.area * f.k) / mass), Math.round(f.area * 2600));
      const w = f.b[2] - f.b[0], h = f.b[3] - f.b[1];
      for (let i = 1, got = 0; got < want && i < want * 14; i++) {
        const u = f.b[0] + w * ((i * G1) % 1);
        const v = f.b[1] + h * ((i * G2) % 1);
        if (!inside(f.l, u, v)) continue;
        const sh = shade(f, u, v);
        if (Math.abs(Math.sin(i * 12.9898) * 43758.5453) % 1 > 0.35 + 0.65 * sh) continue;
        if (solidAfter[f.g]!.some((o) => inside(o.l, u, v))) continue;
        pl.push({ u, v, a: Math.min(1, f.a * (0.22 + 0.75 * sh) * (0.6 + 0.4 * f.k)), s: 1.2 + 0.5 * sh, tag: f.g });
        got++;
      }
    }
  }
  if (!pl.length) return null;
  const have = pl.length;
  for (let i = 0; pl.length < PICTURE; i++) pl.push({ ...pl[(i * 7) % have]! });
  pl.length = PICTURE;

  const hasMove = groups.some((g) => g.move !== '');
  const dots: Dot[] = pl.map((q) => ({ u: q.u, v: q.v, a: q.a, s: q.s }));
  const move = hasMove
    ? (idx: number, t: number, o: Dot) => {
        const q = pl[idx]!;
        const g = groups[q.tag]!;
        const n = NZ[idx]!;
        let u = q.u, v = q.v;
        if (g.move === 'bob') v += 0.035 * Math.sin(t * 1.5 + g.ph);
        else if (g.move) {
          const th = g.move === 'spin' ? t * 0.9 : 0.07 * Math.sin(t * 1.25 + g.ph);
          const co = Math.cos(th), si = Math.sin(th);
          const a = u - g.at[0], b = v - g.at[1];
          u = g.at[0] + a * co - b * si;
          v = g.at[1] + a * si + b * co;
        }
        o.u = u + 0.007 * Math.sin(t * 1.1 + n[2]);
        o.v = v + 0.007 * Math.cos(t * 0.9 + n[2] * 2);
        o.a = q.a;
        o.s = q.s;
      }
    : undefined;
  return { dots, line: DEFAULT_LINE, ...(move ? { move } : {}) };
}

// ── On-device photo to dots (fromImage) ─────────────────────────────────────────────────────

/** Turns a local image into 1,600 dots via Floyd-Steinberg dithering. Runs strictly on this device. */
export function fromImage(
  img: { naturalWidth?: number; naturalHeight?: number; width: number; height: number },
  light = false,
): Picture | null {
  if (typeof document === 'undefined') return null;
  const W = 78, H = 50;
  const c = document.createElement('canvas');
  c.width = W; c.height = H;
  const ctx = c.getContext('2d', { willReadFrequently: true });
  if (!ctx) return null;
  const w = img.naturalWidth || img.width;
  const h = img.naturalHeight || img.height;
  if (!w || !h || !Number.isFinite(w) || !Number.isFinite(h)) return null;
  const z = Math.min(W / w, H / h);
  ctx.fillStyle = light ? 'white' : 'black';
  ctx.fillRect(0, 0, W, H);
  ctx.drawImage(img as CanvasImageSource, (W - w * z) / 2, (H - h * z) / 2, w * z, h * z);

  const d = ctx.getImageData(0, 0, W, H).data;
  const L = new Float32Array(W * H);
  let mn = 1, mx = 0;
  for (let i = 0; i < W * H; i++) {
    let v = (d[i * 4]! * 0.3 + d[i * 4 + 1]! * 0.59 + d[i * 4 + 2]! * 0.11) / 255;
    if (light) v = 1 - v;
    L[i] = v;
    mn = Math.min(mn, v);
    mx = Math.max(mx, v);
  }
  const E = new Float32Array(W * H);
  const bx = (W - w * z) / 2 + 2, by = (H - h * z) / 2 + 2;
  for (let j = 1; j < H - 1; j++) {
    for (let i = 1; i < W - 1; i++) {
      if (i < bx || i > W - 1 - bx || j < by || j > H - 1 - by) continue;
      const q = j * W + i;
      const v = (L[q]! - mn) / (mx - mn || 1);
      const edge = Math.hypot(L[q + 1]! - L[q - 1]!, L[q + W]! - L[q - W]!);
      E[q] = Math.min(1, Math.pow(v, 2.1) * 0.62 + (v > 0.3 ? edge * 0.8 : 0));
    }
  }
  const run = (gain: number): [number, number][] => {
    const e = Float32Array.from(E, (v) => Math.min(1, v * gain));
    const o: [number, number][] = [];
    for (let j = 0; j < H; j++) {
      for (let i = 0; i < W; i++) {
        const q = j * W + i;
        const on = e[q]! > 0.5;
        const er = e[q]! - (on ? 1 : 0);
        if (on) o.push([i, j]);
        if (i < W - 1) e[q + 1] = e[q + 1]! + (er * 7) / 16;
        if (j < H - 1) {
          if (i) e[q + W - 1] = e[q + W - 1]! + (er * 3) / 16;
          e[q + W] = e[q + W]! + (er * 5) / 16;
          if (i < W - 1) e[q + W + 1] = e[q + W + 1]! + (er * 1) / 16;
        }
      }
    }
    return o;
  };
  let lo = 0.05, hi = 2.2;
  for (let i = 0; i < 14; i++) {
    const mid = (lo + hi) / 2;
    if (run(mid).length > PICTURE) hi = mid;
    else lo = mid;
  }
  const out = run(lo);
  if (out.length < 40) return null;
  const dots: Dot[] = out.slice(0, PICTURE).map((q) => ({
    u: ((q[0] - W / 2) / W) * 3.1,
    v: ((q[1] - H / 2) / W) * 3.1,
    a: Math.min(1, 0.2 + 1.1 * Math.pow(E[q[1] * W + q[0]]!, 0.9)),
    s: 1.75,
  }));
  while (dots.length < PICTURE) dots.push({ ...dots[(dots.length * 7) % out.length]! });
  return { dots, line: DEFAULT_LINE };
}

// ── 3D building blocks (fromBlocks) ─────────────────────────────────────────────────────────

const TONE: Record<string, number> = { light: 1, mid: 0.66, dark: 0.38, glow: 2 };
const vec3 = (a: unknown, m: number, d = 0): V3 => [0, 1, 2].map((i) => num(Array.isArray(a) ? (a[i] ?? d) : d, m)) as V3;
const sub = (a: V3, b: V3): V3 => [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
const add = (a: V3, b: V3): V3 => [a[0] + b[0], a[1] + b[1], a[2] + b[2]];
const mul = (a: V3, k: number): V3 => [a[0] * k, a[1] * k, a[2] * k];
const dot = (a: V3, b: V3): number => a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
const len = (a: V3): number => Math.hypot(a[0], a[1], a[2]);
const unit = (a: V3): V3 => mul(a, 1 / (len(a) || 1));
const cross = (a: V3, b: V3): V3 => [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]];

type Block =
  | { s: 'ball'; c: V3; r: V3; half: -1 | 0 | 1; tone: number }
  | { s: 'box'; c: V3; h: V3; X: V3; Y: V3; tone: number }
  | { s: 'tube'; a: V3; b: V3; r1: number; r2: number; tone: number }
  | { s: 'ring'; c: V3; R: number; t: number; n: V3; tone: number };

function parseBlocks(raw: unknown): Block[] {
  if (!isPlainObject(raw)) return [];
  const list = own(raw, 'parts');
  if (!Array.isArray(list)) return [];
  const out: Block[] = [];
  for (const q of list.slice(0, 24)) {
    if (!isPlainObject(q)) continue;
    const toneName = own(q, 'tone');
    const tone = typeof toneName === 'string' && Object.prototype.hasOwnProperty.call(TONE, toneName) ? TONE[toneName]! : 1;
    const s = own(q, 's');
    if (s === 'ball') {
      const r = vec3(own(q, 'size'), 12, 2).map((v) => Math.max(0.15, Math.abs(v))) as V3;
      const halfRaw = own(q, 'half');
      out.push({ s: 'ball', c: vec3(own(q, 'at'), 14), r, half: halfRaw === 'up' ? 1 : halfRaw === 'down' ? -1 : 0, tone });
    } else if (s === 'box') {
      const h = vec3(own(q, 'size'), 24, 2).map((v) => Math.max(0.15, Math.abs(v) / 2)) as V3;
      const a = (num(own(q, 'lean'), 180) * Math.PI) / 180;
      out.push({ s: 'box', c: vec3(own(q, 'at'), 14), h, X: [Math.cos(a), Math.sin(a), 0], Y: [-Math.sin(a), Math.cos(a), 0], tone });
    } else if (s === 'tube') {
      const a = vec3(own(q, 'from'), 14);
      const b = vec3(own(q, 'to'), 14);
      if (len(sub(a, b)) < 0.1) continue;
      const rawR = own(q, 'r');
      const rPair = Array.isArray(rawR) ? rawR : [rawR, rawR];
      out.push({ s: 'tube', a, b, r1: Math.max(0.12, Math.abs(num(rPair[0], 12))), r2: Math.abs(num(rPair[1] ?? rPair[0], 12)), tone });
    } else if (s === 'ring') {
      const rawR = own(q, 'r');
      const rPair = Array.isArray(rawR) ? rawR : [rawR, 0.4];
      const face = own(q, 'face');
      const n: V3 = face === 'up' ? [0, 1, 0] : face === 'side' ? [1, 0, 0] : [0, 0, 1];
      out.push({ s: 'ring', c: vec3(own(q, 'at'), 14), R: Math.max(0.3, Math.abs(num(rPair[0], 12))), t: Math.max(0.12, Math.abs(num(rPair[1] ?? 0.4, 4))), n, tone });
    }
  }
  return out;
}

function far(q: Block, p: V3): number {
  if (q.s === 'ball') {
    const d = sub(p, q.c);
    const k0 = Math.hypot(d[0] / q.r[0], d[1] / q.r[1], d[2] / q.r[2]);
    const k1 = Math.hypot(d[0] / (q.r[0] ** 2), d[1] / (q.r[1] ** 2), d[2] / (q.r[2] ** 2));
    const e = k1 < 1e-6 ? -Math.min(...q.r) : (k0 * (k0 - 1)) / k1;
    return q.half ? Math.max(e, -q.half * d[1]) : e;
  }
  if (q.s === 'box') {
    const d = sub(p, q.c);
    const x = Math.abs(dot(d, q.X)) - q.h[0];
    const y = Math.abs(dot(d, q.Y)) - q.h[1];
    const z = Math.abs(d[2]) - q.h[2];
    return Math.hypot(Math.max(x, 0), Math.max(y, 0), Math.max(z, 0)) + Math.min(0, Math.max(x, y, z));
  }
  if (q.s === 'ring') {
    const d = sub(p, q.c);
    const h = dot(d, q.n);
    const f = Math.sqrt(Math.max(0, dot(d, d) - h * h)) - q.R;
    return Math.hypot(f, h) - q.t;
  }
  const ba = sub(q.b, q.a);
  const L = len(ba);
  const u = mul(ba, 1 / L);
  const d = sub(p, q.a);
  const h = dot(d, u);
  const w = Math.sqrt(Math.max(0, dot(d, d) - h * h));
  const r = q.r1 + (q.r2 - q.r1) * clamp(h / L, 0, 1);
  const side = (w - r) / Math.hypot(1, (q.r2 - q.r1) / L);
  const cap = Math.max(-h, h - L);
  return side > 0 && cap > 0 ? Math.hypot(side, cap) : Math.max(side, cap);
}

type SurfacePt = [V3, V3, 0 | 1];

function skin(q: Block, count: number, edges: number): SurfacePt[] {
  const o: SurfacePt[] = [];
  let n = count;
  if (q.s === 'ball' && q.half) {
    const f = Math.round(n * 0.33);
    const m = Math.round(edges * 3.14 * (q.r[0] + q.r[2]));
    for (let i = 0; i < f; i++) {
      const w = Math.sqrt((i + 0.5) / Math.max(1, f));
      const t = i * 2.399963;
      o.push([add(q.c, [Math.cos(t) * w * q.r[0], 0, Math.sin(t) * w * q.r[2]]), [0, -q.half, 0], 0]);
    }
    for (let i = 0; i < m; i++) {
      const t = (i / m) * 6.28319;
      o.push([add(q.c, [Math.cos(t) * q.r[0], 0, Math.sin(t) * q.r[2]]), unit([Math.cos(t), -q.half * 0.6, Math.sin(t)]), 1]);
    }
    n -= f;
  }
  if (q.s === 'ball') {
    for (let i = 0; i < n; i++) {
      const y = q.half ? (q.half * (i + 0.5)) / n : 1 - (2 * (i + 0.5)) / n;
      const w = Math.sqrt(Math.max(0, 1 - y * y));
      const t = i * 2.399963;
      const d: V3 = [Math.cos(t) * w, y, Math.sin(t) * w];
      o.push([add(q.c, [d[0] * q.r[0], d[1] * q.r[1], d[2] * q.r[2]]), unit([d[0] / q.r[0], d[1] / q.r[1], d[2] / q.r[2]]), 0]);
    }
  } else if (q.s === 'ring') {
    const e = unit(cross(q.n, Math.abs(q.n[1]) > 0.5 ? [1, 0, 0] : [0, 1, 0]));
    const f = cross(q.n, e);
    for (let i = 0; i < n; i++) {
      const a = ((i * G1) % 1) * 6.28319;
      const b = ((i * G2) % 1) * 6.28319;
      const outDir = add(mul(e, Math.cos(a)), mul(f, Math.sin(a)));
      const d = add(mul(outDir, Math.cos(b)), mul(q.n, Math.sin(b)));
      o.push([add(add(q.c, mul(outDir, q.R)), mul(d, q.t)), d, 0]);
    }
  } else if (q.s === 'tube') {
    const ba = sub(q.b, q.a);
    const L = len(ba);
    const u = mul(ba, 1 / L);
    const e = unit(cross(u, Math.abs(u[1]) > 0.9 ? [1, 0, 0] : [0, 1, 0]));
    const f = cross(u, e);
    const A = L * (q.r1 + q.r2) * Math.PI;
    const C1 = Math.PI * q.r1 * q.r1;
    const C2 = Math.PI * q.r2 * q.r2;
    const all = A + C1 + C2;
    const slope = (q.r1 - q.r2) / L;
    const at = (t: number, k: number, r: number): V3 => add(add(q.a, mul(u, k * L)), add(mul(e, Math.cos(t) * r), mul(f, Math.sin(t) * r)));
    for (let i = 0; i < n; i++) {
      const x = ((i + 0.5) / n) * all;
      const t = i * 2.399963;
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
        const t = (i / m) * 6.28319;
        o.push([at(t, k, r), unit(add(add(mul(e, Math.cos(t)), mul(f, Math.sin(t))), mul(u, k ? 1 : -1))), 1]);
      }
    }
  } else {
    const [a, b, c] = q.h;
    const F: [number, 0 | 1 | 2, -1 | 1][] = [[b * c, 0, 1], [b * c, 0, -1], [a * c, 1, 1], [a * c, 1, -1], [a * b, 2, 1], [a * b, 2, -1]];
    const all = 2 * (a * b + b * c + a * c);
    const N3: [V3, V3, V3] = [q.X, q.Y, [0, 0, 1]];
    const to = (x: number, y: number, z: number): V3 => add(q.c, add(add(mul(q.X, x * a), mul(q.Y, y * b)), [0, 0, z * c]));
    let j = 0, sum = F[0]![0];
    for (let i = 0; i < n; i++) {
      const x = ((i + 0.5) / n) * all;
      while (x > sum && j < 5) sum += F[++j]![0];
      const s = ((i * G1) % 1) * 2 - 1;
      const t = ((i * G2) % 1) * 2 - 1;
      const [, k, w] = F[j]!;
      o.push([k === 0 ? to(w, s, t) : k === 1 ? to(s, w, t) : to(s, t, w), mul(N3[k], w), 0]);
    }
    for (let k = 0; k < 3; k++) {
      for (const s of [-1, 1] as const) {
        for (const t of [-1, 1] as const) {
          const m = Math.round(edges * q.h[k]! * 2);
          for (let i = 0; i < m; i++) {
            const w = ((i + 0.5) / m) * 2 - 1;
            const p: V3 = k === 0 ? [w, s, t] : k === 1 ? [s, w, t] : [s, t, w];
            const d: V3 = [k === 0 ? 0 : p[0], k === 1 ? 0 : p[1], k === 2 ? 0 : p[2]];
            o.push([to(p[0], p[1], p[2]), unit(add(add(mul(q.X, d[0]), mul(q.Y, d[1])), [0, 0, d[2]])), 1]);
          }
        }
      }
    }
  }
  return o;
}

const blockArea = (q: Block): number => {
  if (q.s === 'ball') {
    const [a, b, c] = q.r, p = 1.6;
    return (q.half ? 0.75 : 1) * 12.566 * Math.pow((Math.pow(a * b, p) + Math.pow(a * c, p) + Math.pow(b * c, p)) / 3, 1 / p);
  }
  if (q.s === 'box') return 8 * (q.h[0] * q.h[1] + q.h[1] * q.h[2] + q.h[0] * q.h[2]);
  if (q.s === 'ring') return 39.48 * q.R * q.t;
  return Math.PI * (len(sub(q.a, q.b)) * (q.r1 + q.r2) + q.r1 * q.r1 + q.r2 * q.r2);
};

const view = (yaw: number): [V3, V3, V3] => {
  const c = Math.cos(yaw), s = Math.sin(yaw), C = Math.cos(TIP), S = Math.sin(TIP);
  return [[c, 0, s], [S * s, C, -S * c], [-C * s, S, C * c]];
};

function clear(Q: readonly Block[], p: V3, n: V3, toEye: V3, size: number): boolean {
  if (dot(n, toEye) < -0.02) return false;
  let t = size * 0.012;
  const o = add(p, mul(n, size * 0.006));
  for (let i = 0; i < 14; i++) {
    const x = add(o, mul(toEye, t));
    let m = Infinity;
    for (const q of Q) {
      const e = far(q, x);
      if (e < m) m = e;
    }
    if (m < size * 0.002) return false;
    t += Math.max(m, size * 0.01);
    if (t > size * 1.6) return true;
  }
  return true;
}

export interface BlocksPoint {
  p: V3;
  q: V3;
  n: V3;
  e: 0 | 1;
  tone: number;
}

/** Pure, structured-cloneable output of computeBlocksData so it can be produced inside a Web Worker. */
export interface BlocksData {
  blocks: Block[];
  spin: boolean;
  k: number;
  size: number;
  pl: BlocksPoint[];
  dots: Dot[];
}

/** Heavy SDF surface sampling & multi-view visibility check. Zero DOM use; safe to run in a Web Worker. */
export function computeBlocksData(raw: unknown): BlocksData | null {
  const Q = parseBlocks(raw);
  if (!Q.length) return null;
  const spin = isPlainObject(raw) && own(raw, 'turn') === 'spin';
  const angles = spin ? [0, 1.05, 2.09, 3.14, 4.19, 5.24] : [-0.42, -0.2, 0.02, 0.24, 0.46];
  const sums = Q.map(blockArea);
  const all = sums.reduce((a, b) => a + b, 0) || 1;
  const rough = Q.flatMap((q) => skin(q, 60, 0).map((z) => z[0]));
  if (!rough.length) return null;

  const lo: V3 = [Infinity, Infinity, Infinity];
  const hi: V3 = [-Infinity, -Infinity, -Infinity];
  for (const p of rough) {
    for (let k = 0; k < 3; k++) {
      lo[k] = Math.min(lo[k]!, p[k]!);
      hi[k] = Math.max(hi[k]!, p[k]!);
    }
  }
  const mid = mul(add(lo, hi), 0.5);
  const size = Math.max(0.5, len(sub(hi, lo)));
  const eyes = angles.map(view);
  let sx = 0.1, sy = 0.1;
  for (const p of rough) {
    const w = sub(p, mid);
    for (const e of eyes) {
      sx = Math.max(sx, Math.abs(dot(w, e[0])));
      sy = Math.max(sy, Math.abs(dot(w, e[1])));
    }
  }
  const k = Math.min(1.5 / sx, 1 / sy);
  const edges = Math.min(16, k / 0.034);

  const take = (n: number): [V3, V3, 0 | 1, number][] => {
    const res: [V3, V3, 0 | 1, number][] = [];
    Q.forEach((q, i) => {
      const cnt = Math.max(q.tone > 1 ? 60 : 24, Math.round((n * sums[i]!) / all));
      for (const z of skin(q, cnt, edges)) {
        if (Q.some((w, j) => j !== i && far(w, z[0]) < -size * 0.002)) continue;
        const seen = eyes.filter((e) => clear(Q, z[0], z[1], e[2], size)).length;
        if (seen >= (spin ? 1 : 2)) res.push([z[0], z[1], z[2], i]);
      }
    });
    return res;
  };

  let pts = take(1500);
  const e0 = pts.filter((z) => z[2]).length;
  const f0 = pts.length - e0;
  pts = take(Math.min(9000, 1500 * Math.max(0.2, (PICTURE - Math.min(e0, 900)) / Math.max(20, f0)) * 1.03));
  const thin = <T>(list: readonly T[], max: number): T[] =>
    list.length <= max ? [...list] : Array.from({ length: max }, (_, i) => list[Math.floor((i * list.length) / max)]!);
  const E = thin(pts.filter((z) => z[2]), 900);
  const F = thin(pts.filter((z) => !z[2]), PICTURE - E.length);
  const chosen = [...E, ...F];
  if (!chosen.length) return null;
  const have = chosen.length;
  for (let i = 0; chosen.length < PICTURE; i++) chosen.push(chosen[(i * 7) % have]!);
  chosen.length = PICTURE;

  const pl: BlocksPoint[] = chosen.map((z) => ({ p: sub(z[0], mid), q: z[0], n: z[1], e: z[2], tone: Q[z[3]]!.tone }));
  const eye = view(0.02);
  const light = unit(add(add(mul(eye[0], -0.55), mul(eye[1], 0.6)), mul(eye[2], 0.58)));
  const dots: Dot[] = pl.map((q) => {
    const l = Math.max(0, dot(q.n, light));
    const rim = 1 - Math.max(0, dot(q.n, eye[2]));
    const lit = q.tone > 1 ? 1 : q.e ? 0.62 + 0.38 * l : Math.min(1, 0.13 + 0.85 * Math.pow(l, 0.85) + 0.3 * rim * rim * rim) * (0.35 + 0.65 * q.tone);
    return {
      u: dot(q.p, eye[0]) * k,
      v: -dot(q.p, eye[1]) * k,
      a: clear(Q, q.q, q.n, eye[2], size) ? Math.max(0.14, lit) : 0.12,
      s: q.e ? 1.7 : 1.25 + 0.6 * lit,
    };
  });
  return { blocks: Q, spin, k, size, pl, dots };
}

/** Wraps worker-computed BlocksData into a live rotating, lit, occluded 1,600-dot Picture. */
export function pictureFromBlocksData(data: BlocksData): Picture {
  const { blocks: Q, spin, k, size, dots } = data;
  const pl = data.pl.map((z) => ({ ...z, see: 1 as 0 | 1 }));
  let lastT = NaN;
  let frameN = 0;
  let eye = view(0.02);
  let light = unit(add(add(mul(eye[0], -0.55), mul(eye[1], 0.6)), mul(eye[2], 0.58)));

  const update = (t: number) => {
    if (lastT === t) return;
    lastT = t;
    frameN += 1;
    const yaw = spin ? t * 0.45 : 0.02 + 0.4 * Math.sin(t * 0.42);
    eye = view(yaw);
    light = unit(add(add(mul(eye[0], -0.55), mul(eye[1], 0.6)), mul(eye[2], 0.58)));
    for (let i = frameN % 6; i < PICTURE; i += 6) {
      const q = pl[i]!;
      q.see = clear(Q, q.q, q.n, eye[2], size) ? 1 : 0;
    }
  };

  const move = (idx: number, t: number, o: Dot) => {
    update(t);
    const q = pl[idx]!;
    const l = Math.max(0, dot(q.n, light));
    const rim = 1 - Math.max(0, dot(q.n, eye[2]));
    const lit = q.tone > 1 ? 1 : q.e ? 0.62 + 0.38 * l : Math.min(1, 0.13 + 0.85 * Math.pow(l, 0.85) + 0.3 * rim * rim * rim) * (0.35 + 0.65 * q.tone);
    o.u = dot(q.p, eye[0]) * k;
    o.v = -dot(q.p, eye[1]) * k + 0.02 * Math.sin(t * 1.1);
    o.a = q.see ? Math.max(0.14, lit) : 0.12;
    o.s = q.e ? 1.7 : 1.25 + 0.6 * lit;
  };

  return { dots, line: DEFAULT_LINE, move };
}

/** Turns 3D building blocks into a live rotating, lit, occluded 1,600-dot Picture, or null if empty/invalid. */
export function fromBlocks(raw: unknown): Picture | null {
  const data = computeBlocksData(raw);
  return data ? pictureFromBlocksData(data) : null;
}
