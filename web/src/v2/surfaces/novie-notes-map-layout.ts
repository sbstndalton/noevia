// Deterministic d3-force layout + neighbourhood + keyboard helpers for "Her notes" map (`NovieNotesMap.tsx`).
// Pure module (no React, no DOM, no Math.random): same notes always produce the same places.
import { forceCollide, forceLink, forceManyBody, forceX, forceY, type SimulationLinkDatum, type SimulationNodeDatum } from 'd3-force';

export const MAX_WHOLE_MAP_NOTES = 150;
export const DEFAULT_NEIGHBOURHOOD_LIMIT = 60;
export const NEIGHBOURHOOD_STEP = 30;
export const SUN_MIN_DEGREE = 6;
export const MAX_SUNS = 7;
export const HUB_DEGREE_MIN = SUN_MIN_DEGREE;

/** A sun is a note with >= 6 links (both directions), capped at the 7 most linked. */
export function getSunIds(nodes: readonly MapNode[]): Set<string> {
  const top = nodes
    .filter((n) => n.degree >= SUN_MIN_DEGREE)
    .sort((a, b) => (b.degree - a.degree) || (a.id < b.id ? -1 : 1))
    .slice(0, MAX_SUNS);
  return new Set(top.map((n) => n.id));
}

/** Trim long sun names to at most 22 characters (including ellipsis) on compact phone views. */
export function clipSunTitle(title: string, compact: boolean): string {
  const clean = title.trim();
  if (!compact || clean.length <= 22) return clean;
  return `${clean.slice(0, 21).trimEnd()}…`;
}

export interface MapNoteInput {
  id: string;
  title: string;
  kind: string | null;
  line: string | null;
  links: readonly string[];
  replaced_by: string | null;
}

export interface MapEdge {
  source: string;
  target: string;
  sourceIdx: number;
  targetIdx: number;
}

export interface MapNode extends SimulationNodeDatum {
  id: string;
  title: string;
  kind: string; // one of 11 NoteKind values or 'none'
  line: string | null;
  replaced: boolean;
  degree: number;
  radius: number;
  x: number;
  y: number;
  vx: number;
  vy: number;
}

export interface MapTransform {
  x: number;
  y: number;
  k: number;
}

export interface MapLayoutResult {
  nodes: MapNode[];
  edges: MapEdge[];
  transform: MapTransform;
  ticksRun: number;
}

interface ForceLink extends SimulationLinkDatum<MapNode> {
  source: MapNode;
  target: MapNode;
  distance: number;
  strength: number;
}

/** Deterministic 32-bit FNV-1a hash used for seed positions and gentle curve arcs (never Math.random). */
export function seedFromId(id: string): number {
  let h = 0x811c9dc5;
  for (let i = 0; i < id.length; i += 1) {
    h ^= id.charCodeAt(i);
    h = Math.imul(h, 0x01000193);
  }
  return h >>> 0;
}

/**
 * Planet radius scaled by square root of link count (both directions):
 * - Computer: 4 px (no links) up to 26 px (most linked)
 * - Phone (< 500 px wide): 3 px (no links) up to 20 px (most linked); hubs (>=5 links) >= 11 px so they carry their sign.
 */
export function planetRadius(degree: number, maxDegree = 12, compact = false): number {
  const minR = compact ? 3 : 4;
  const maxR = compact ? 20 : 26;
  const d = Math.max(0, degree);
  if (d === 0) return minR;
  const denom = Math.max(1, maxDegree);
  const t = Math.min(1, Math.sqrt(d / denom));
  const raw = minR + t * (maxR - minR);
  const floored = compact && d >= HUB_DEGREE_MIN ? Math.max(11, raw) : raw;
  return Math.round(floored * 10) / 10;
}

/** Build deduplicated undirected edges ONLY where a real link exists between known notes. */
export function buildMapGraph(notes: readonly MapNoteInput[]): {
  sorted: MapNoteInput[];
  edges: MapEdge[];
  degrees: number[];
  maxDegree: number;
} {
  // Stable ID sort guarantees identical simulation ordering regardless of input permutation.
  const sorted = [...notes].sort((a, b) => (a.id < b.id ? -1 : a.id > b.id ? 1 : 0));
  const indexById = new Map<string, number>();
  sorted.forEach((n, i) => indexById.set(n.id, i));

  const seen = new Set<string>();
  const edges: MapEdge[] = [];
  const neighbours: Set<number>[] = sorted.map(() => new Set<number>());

  for (let i = 0; i < sorted.length; i += 1) {
    const n = sorted[i]!;
    for (const targetId of n.links) {
      const j = indexById.get(targetId);
      if (j === undefined || j === i) continue;
      const lo = i < j ? i : j;
      const hi = i < j ? j : i;
      const key = `${lo}:${hi}`;
      if (seen.has(key)) continue;
      seen.add(key);
      edges.push({
        source: sorted[lo]!.id,
        target: sorted[hi]!.id,
        sourceIdx: lo,
        targetIdx: hi,
      });
      neighbours[lo]!.add(hi);
      neighbours[hi]!.add(lo);
    }
  }

  const degrees = neighbours.map((s) => s.size);
  const maxDegree = degrees.reduce((m, d) => (d > m ? d : m), 1);
  return { sorted, edges, degrees, maxDegree };
}

/** Pick a deterministic initial centre note for >150-note neighbourhoods (laid first, else biggest hub). */
export function pickDefaultCenter(notes: readonly MapNoteInput[], laidIds?: ReadonlySet<string>): string | null {
  if (!notes.length) return null;
  if (laidIds && laidIds.size > 0) {
    for (const n of notes) {
      if (laidIds.has(n.id)) return n.id;
    }
  }
  const { sorted, degrees } = buildMapGraph(notes);
  let bestIdx = 0;
  for (let i = 1; i < sorted.length; i += 1) {
    if ((degrees[i] ?? 0) > (degrees[bestIdx] ?? 0)) bestIdx = i;
  }
  return sorted[bestIdx]!.id;
}

/**
 * Extract a deterministic BFS neighbourhood up to `depth` steps around `centerId`,
 * considering links in both directions and capping at `limit` notes.
 */
export function buildNeighbourhood(
  allNotes: readonly MapNoteInput[],
  centerId: string,
  depth = 2,
  limit = DEFAULT_NEIGHBOURHOOD_LIMIT,
  expandBeyondDepth = false,
): { notes: MapNoteInput[]; hasMore: boolean; total: number } {
  const total = allNotes.length;
  if (total <= MAX_WHOLE_MAP_NOTES) {
    return { notes: [...allNotes], hasMore: false, total };
  }
  const byId = new Map<string, MapNoteInput>();
  const adj = new Map<string, Set<string>>();
  for (const n of allNotes) {
    byId.set(n.id, n);
    adj.set(n.id, new Set());
  }
  for (const n of allNotes) {
    const out = adj.get(n.id)!;
    for (const target of n.links) {
      if (target === n.id || !byId.has(target)) continue;
      out.add(target);
      adj.get(target)!.add(n.id);
    }
  }
  const start = byId.has(centerId) ? centerId : allNotes[0]?.id;
  if (!start) return { notes: [], hasMore: false, total };

  const visited = new Set<string>([start]);
  const chosen: MapNoteInput[] = [byId.get(start)!];
  let frontier: string[] = [start];
  let hasMore = false;

  for (let d = 0; (expandBeyondDepth || d < depth) && frontier.length > 0; d += 1) {
    const next: string[] = [];
    for (const id of frontier) {
      const nbrs = [...(adj.get(id) ?? [])].sort((a, b) => (a < b ? -1 : a > b ? 1 : 0));
      for (const nb of nbrs) {
        if (visited.has(nb)) continue;
        if (chosen.length >= limit) {
          hasMore = true;
          continue;
        }
        visited.add(nb);
        chosen.push(byId.get(nb)!);
        next.push(nb);
      }
    }
    frontier = next;
    if (expandBeyondDepth && chosen.length >= limit) break;
  }
  if (!hasMore && chosen.length < total) {
    // Check whether any chosen node still has unshown neighbours beyond `depth` or `limit`.
    outer: for (const n of chosen) {
      for (const nb of adj.get(n.id) ?? []) {
        if (!visited.has(nb)) { hasMore = true; break outer; }
      }
    }
  }
  return { notes: chosen, hasMore, total };
}

/** Custom deterministic force pushing major hubs farther apart so separate solar systems breathe. */
function forceHubSeparation(nodes: MapNode[], minDist: number, strength: number) {
  const hubs = nodes.filter((n) => n.degree >= HUB_DEGREE_MIN);
  return (alpha: number) => {
    for (let i = 0; i < hubs.length; i += 1) {
      const a = hubs[i]!;
      for (let j = i + 1; j < hubs.length; j += 1) {
        const b = hubs[j]!;
        let dx = b.x - a.x;
        let dy = b.y - a.y;
        let dist = Math.hypot(dx, dy);
        if (dist < 0.01) { dx = 1; dy = 0; dist = 1; }
        const need = minDist + a.radius + b.radius;
        if (dist < need) {
          const push = ((need - dist) / need) * strength * alpha;
          const ox = (dx / dist) * push;
          const oy = (dy / dist) * push;
          a.vx -= ox;
          a.vy -= oy;
          b.vx += ox;
          b.vy += oy;
        }
      }
    }
  };
}

/**
 * Reserve the label box directly BELOW each sun inside the physics simulation
 * so moons stay out of the sun's own name box (no drifting names beside foreign moons).
 */
function forceReserveHubLabels(nodes: MapNode[], compact: boolean) {
  const hubs = nodes.filter((n) => n.degree >= HUB_DEGREE_MIN);
  const moons = nodes.filter((n) => n.degree < HUB_DEGREE_MIN);
  if (!hubs.length || !moons.length) return () => {};
  const labelBoxes = hubs.map((h) => {
    const estW = Math.min(compact ? 116 : 148, Math.max(54, h.title.length * (compact ? 6.6 : 7.4)));
    return {
      hub: h,
      halfW: estW / 2 + 8,
      topOff: h.radius + 3,
      botOff: h.radius + (compact ? 25 : 28),
    };
  });
  return (alpha: number) => {
    const k = 1.65 * Math.max(0.2, alpha);
    for (const box of labelBoxes) {
      const h = box.hub;
      const x1 = h.x - box.halfW;
      const x2 = h.x + box.halfW;
      const y1 = h.y + box.topOff;
      const y2 = h.y + box.botOff;
      for (const m of moons) {
        const pad = m.radius + 7;
        if (m.x + pad < x1 || m.x - pad > x2 || m.y + pad < y1 || m.y - pad > y2) continue;
        // Push moon out along shortest exit axis (preferring left/right or down below the label box).
        const penDown = (y2 + pad) - m.y;
        const penLeft = m.x - (x1 - pad);
        const penRight = (x2 + pad) - m.x;
        if (penDown <= penLeft && penDown <= penRight) {
          m.vy += Math.min(18, penDown * 0.45) * k;
        } else if (penLeft < penRight) {
          m.vx -= Math.min(18, penLeft * 0.45) * k;
        } else {
          m.vx += Math.min(18, penRight * 0.45) * k;
        }
      }
    }
  };
}

function initialNodes(
  sorted: readonly MapNoteInput[],
  degrees: readonly number[],
  maxDegree: number,
  width: number,
  height: number,
  compact: boolean,
  priorPlaces?: ReadonlyMap<string, { x: number; y: number }>,
): MapNode[] {
  const n = sorted.length;
  const cx = width / 2;
  const cy = height / 2;
  const isPortrait = height > width * 1.15;
  const spreadX = width * (n <= 24 ? 0.34 : 0.38);
  const spreadY = height * (n <= 24 ? 0.34 : isPortrait ? 0.42 : 0.38);
  const golden = 2.399963229728653;

  return sorted.map((note, idx) => {
    const deg = degrees[idx] ?? 0;
    const radius = planetRadius(deg, maxDegree, compact);
    const prior = priorPlaces?.get(note.id);
    if (prior) {
      return {
        id: note.id, title: note.title, kind: note.kind || 'none', line: note.line,
        replaced: Boolean(note.replaced_by), degree: deg, radius,
        x: prior.x, y: prior.y, vx: 0, vy: 0,
      };
    }
    const seed = seedFromId(note.id);
    const slot = ((seed % 997) / 997) * 0.65 + (idx / Math.max(1, n)) * 0.35;
    const angle = idx * golden + (seed % 360) * (Math.PI / 180) * 0.14;
    const rr = Math.sqrt(Math.max(0.03, slot));
    return {
      id: note.id, title: note.title, kind: note.kind || 'none', line: note.line,
      replaced: Boolean(note.replaced_by), degree: deg, radius,
      x: cx + Math.cos(angle) * rr * spreadX,
      y: cy + Math.sin(angle) * rr * spreadY,
      vx: 0, vy: 0,
    };
  });
}

/**
 * Run d3-force's exact force modules (link, many-body, collide, x, y, hubs, hubLabels)
 * without calling `forceSimulation()`, because d3-force's constructor unconditionally starts
 * `d3-timer` (`setInterval(poke, 1000)` + `requestAnimationFrame(wake)`). Calling `.stop()`
 * on a simulation does NOT cancel a pending frame in jsdom/Node after window close, and
 * leaves a needless 1 s poke interval active during synchronous/sliced runs.
 */
type MapForce = { (alpha: number): void; initialize?: (nodes: MapNode[], random: () => number) => void };

function createForceStepper(nodes: MapNode[], ticks: number, velocityDecayFrac: number, forces: MapForce[]) {
  // Match d3-force's seeded LCG (a=1664525, c=1013904223, m=2^32, seed=1) for bit-identical determinism.
  let lcgState = 1;
  const random = () => (lcgState = (1664525 * lcgState + 1013904223) % 4294967296) / 4294967296;
  const alphaDecay = 1 - Math.pow(0.001, 1 / Math.max(1, ticks));
  const velocityDecay = 1 - velocityDecayFrac;
  let alpha = 1;

  for (let i = 0; i < nodes.length; i += 1) {
    const node = nodes[i]!;
    node.index = i;
    if (Number.isNaN(node.vx) || Number.isNaN(node.vy)) {
      node.vx = 0;
      node.vy = 0;
    }
  }
  for (const force of forces) {
    if (typeof force.initialize === 'function') force.initialize(nodes, random);
  }

  return {
    tick(iterations = 1) {
      for (let k = 0; k < iterations; k += 1) {
        alpha += (0 - alpha) * alphaDecay;
        for (const force of forces) force(alpha);
        for (let i = 0; i < nodes.length; i += 1) {
          const node = nodes[i]!;
          if (node.fx == null) node.x += node.vx *= velocityDecay;
          else { node.x = node.fx; node.vx = 0; }
          if (node.fy == null) node.y += node.vy *= velocityDecay;
          else { node.y = node.fy; node.vy = 0; }
        }
      }
    },
  };
}

function createSimulation(
  nodes: MapNode[],
  edges: readonly MapEdge[],
  width: number,
  height: number,
  ticks: number,
  compact: boolean,
) {
  const connected = nodes.filter((n) => n.degree > 0);
  const n = connected.length;
  const sparse = n <= 28;
  const cx = width / 2;
  const cy = height / 2;
  const byId = new Map(nodes.map((node) => [node.id, node]));

  const forceLinks: ForceLink[] = [];
  for (const e of edges) {
    const s = byId.get(e.source);
    const t = byId.get(e.target);
    if (!s || !t) continue;
    const minDeg = Math.max(1, Math.min(s.degree, t.degree));
    const maxDeg = Math.max(1, Math.max(s.degree, t.degree));
    const isBridge = s.degree >= HUB_DEGREE_MIN && t.degree >= HUB_DEGREE_MIN;
    const distance = isBridge
      ? (compact ? 130 : 185) + s.radius + t.radius
      : sparse
        ? (compact ? 46 : 70) + s.radius + t.radius + Math.sqrt(maxDeg) * 5
        : (compact ? 36 : 48) + s.radius + t.radius + Math.sqrt(maxDeg) * 4.5;
    const strength = isBridge
      ? 0.08
      : sparse
        ? 0.34 / Math.pow(minDeg, 0.32)
        : 0.32 / Math.pow(minDeg, 0.36);
    forceLinks.push({ source: s, target: t, distance, strength });
  }

  // Pull strongly along the shorter axis and weakly along the longer axis so systems fill the viewport's shape.
  const isWide = width >= height;
  const xPull = isWide ? 0.028 : 0.13;
  const yPull = isWide ? 0.11 : 0.022;
  const charge = sparse ? (compact ? -220 : -340) : (compact ? -155 : -235);
  const collidePad = sparse ? (compact ? 22 : 28) : (compact ? 14 : 18);
  const hubGap = sparse ? 115 : compact ? 115 : 160;

  return createForceStepper(connected, ticks, 0.38, [
    forceLink<MapNode, ForceLink>(forceLinks)
      .distance((l) => l.distance)
      .strength((l) => l.strength),
    forceManyBody<MapNode>()
      .strength((d) => charge - d.degree * (sparse ? 22 : 14))
      .distanceMin(16)
      .distanceMax(sparse ? 900 : 620),
    forceCollide<MapNode>()
      .radius((d) => d.radius + collidePad)
      .iterations(3),
    forceHubSeparation(connected, hubGap, sparse ? 18 : 28),
    forceReserveHubLabels(connected, compact),
    forceX<MapNode>(cx).strength(xPull),
    forceY<MapNode>(cy).strength(yPull),
  ]);
}

/**
 * Deterministic post-simulation clearance in screen-pixel-equivalent units:
 * 1) Push overlapping suns apart so two suns (and their name boxes) never fight.
 * 2) Push every moon out of each sun's reserved below-label box (+ safety margin)
 *    so the sun's own planet is strictly nearest to its label and gap stays <= 8 px.
 */
function enforceSunLabelBoxes(
  nodes: MapNode[],
  width: number,
  height: number,
  compact: boolean,
  pad?: { top: number; right: number; bottom: number; left: number },
) {
  const sunIds = getSunIds(nodes);
  if (sunIds.size === 0) return;
  const suns = nodes.filter((n) => sunIds.has(n.id));
  const moons = nodes.filter((n) => !sunIds.has(n.id));
  const sparse = nodes.length <= 28;
  const fs = sparse ? 13 : compact ? 11.5 : 13.5;

  const boxHalfW = (s: MapNode, k: number) => {
    const label = clipSunTitle(s.title, compact);
    // Match actual rendered width (never under-estimate long German compound words) + safety margin.
    const screenW = Math.max(44, label.length * fs * 0.68);
    return (screenW / 2 + 8) / k;
  };
  const screenR = (n: MapNode, k: number) => {
    const raw = n.radius * Math.pow(k, 0.78);
    const minR = compact ? 3 : 4;
    const maxR = compact ? 24 : 32;
    let r = Math.max(minR, Math.min(maxR * Math.max(1, k * 0.75), raw));
    if (compact && sunIds.has(n.id)) r = Math.max(11, r);
    return r;
  };

  for (let pass = 0; pass < 5; pass += 1) {
    const tr = fitBoundsTransform(nodes, width, height, pad);
    const k = Math.max(0.25, tr.k);
    const gapW = 4 / k;
    const boxHW = (s: MapNode) => boxHalfW(s, k);
    const boxH = (Math.ceil(fs * 1.24) + 6) / k;
    const radW = (n: MapNode) => screenR(n, k) / k;

    // 1. Separate any pair of suns whose circles + name boxes come too close.
    for (let it = 0; it < 36; it += 1) {
      let moved = false;
      for (let i = 0; i < suns.length; i += 1) {
        const a = suns[i]!;
        const ax1 = a.x - Math.max(radW(a), boxHW(a)) - 8 / k;
        const ax2 = a.x + Math.max(radW(a), boxHW(a)) + 8 / k;
        const ay1 = a.y - radW(a) - 8 / k;
        const ay2 = a.y + radW(a) + gapW + boxH + 8 / k;
        for (let j = i + 1; j < suns.length; j += 1) {
          const b = suns[j]!;
          const bx1 = b.x - Math.max(radW(b), boxHW(b)) - 8 / k;
          const bx2 = b.x + Math.max(radW(b), boxHW(b)) + 8 / k;
          const by1 = b.y - radW(b) - 8 / k;
          const by2 = b.y + radW(b) + gapW + boxH + 8 / k;
          const ox = Math.min(ax2, bx2) - Math.max(ax1, bx1);
          const oy = Math.min(ay2, by2) - Math.max(ay1, by1);
          if (ox > 0 && oy > 0) {
            moved = true;
            // On narrow phones (< 400 px), prefer stacking suns vertically so 22-char labels never fight for width.
            if (width >= 400 && ox < oy) {
              const sgn = a.x <= b.x ? 1 : -1;
              const shift = ox / 2 + 2 / k;
              a.x -= sgn * shift;
              b.x += sgn * shift;
            } else {
              const sgn = a.y <= b.y ? 1 : -1;
              const shift = oy / 2 + 2 / k;
              a.y -= sgn * shift;
              b.y += sgn * shift;
            }
          }
        }
      }
      if (!moved) break;
    }

    // 2. Push moons radially outside every sun's reserved below-label box (never flattening into straight rows).
    for (let it = 0; it < 20; it += 1) {
      let moved = false;
      for (const s of suns) {
        const srw = radW(s);
        const hw = boxHW(s);
        const y1 = s.y + srw + gapW;
        const y2 = y1 + boxH;
        const x1 = s.x - hw;
        const x2 = s.x + hw;
        const bcx = s.x;
        const bcy = (y1 + y2) / 2;
        for (const m of moons) {
          // Ensure moon stays strictly farther from the box than the sun's own gap (+ 9 px margin).
          const clear = radW(m) + 12 / k;
          if (m.x + clear <= x1 || m.x - clear >= x2 || m.y + clear <= y1 || m.y - clear >= y2) continue;
          moved = true;
          let dx = m.x - bcx;
          let dy = m.y - bcy;
          let dist = Math.hypot(dx, dy);
          if (dist < 0.01) {
            const h = seedFromId(m.id);
            const a = ((h % 360) / 180) * Math.PI;
            dx = Math.cos(a);
            dy = Math.abs(Math.sin(a)) + 0.3;
            dist = Math.hypot(dx, dy);
          }
          // Step smoothly outward radially + tiny deterministic jitter so moons keep organic curved orbits.
          const step = Math.max(4 / k, (clear + boxH * 0.52) * 0.22);
          m.x += (dx / dist) * step;
          m.y += (dy / dist) * step;
        }
      }
      if (!moved) break;
    }
  }
}

/** Place unlinked notes evenly and quietly on a loose ellipse matching the view around connected systems. */
function placeOrphansAroundRim(nodes: MapNode[], width: number, height: number) {
  const orphans = nodes
    .filter((n) => n.degree === 0)
    .sort((a, b) => (seedFromId(a.id) - seedFromId(b.id)) || (a.id < b.id ? -1 : 1));
  if (!orphans.length) return;
  const connected = nodes.filter((n) => n.degree > 0);
  if (!connected.length) {
    const golden = 2.399963229728653;
    const isPortrait = height > width;
    orphans.forEach((n, i) => {
      const r = 42 * Math.sqrt(i + 1);
      n.x = Math.cos(i * golden) * r * (isPortrait ? 0.78 : 1.15);
      n.y = Math.sin(i * golden) * r * (isPortrait ? 1.2 : 0.85);
    });
    return;
  }
  let minX = Infinity, maxX = -Infinity, minY = Infinity, maxY = -Infinity;
  for (const n of connected) {
    if (n.x - n.radius < minX) minX = n.x - n.radius;
    if (n.x + n.radius > maxX) maxX = n.x + n.radius;
    if (n.y - n.radius < minY) minY = n.y - n.radius;
    if (n.y + n.radius > maxY) maxY = n.y + n.radius;
  }
  const cx = (minX + maxX) / 2;
  const cy = (minY + maxY) / 2;
  const rx = Math.max(70, (maxX - minX) / 2) + 40;
  const ry = Math.max(70, (maxY - minY) / 2) + 38;
  orphans.forEach((n, i) => {
    const a = -Math.PI * 0.85 + (i / orphans.length) * Math.PI * 2;
    n.x = cx + Math.cos(a) * rx;
    n.y = cy + Math.sin(a) * ry;
  });
}

/** Compute an initial transform filling the view cleanly up to a 32 px (desktop) / 24 px (phone) margin. */
export function fitBoundsTransform(
  nodes: readonly MapNode[],
  width: number,
  height: number,
  pad?: { top: number; right: number; bottom: number; left: number },
): MapTransform {
  if (!nodes.length || width <= 0 || height <= 0) return { x: 0, y: 0, k: 1 };
  const m = width < 500 ? 24 : 32;
  const p = pad ?? { top: m + 8, right: m, bottom: m + 22, left: m };
  let minX = Infinity, maxX = -Infinity, minY = Infinity, maxY = -Infinity;
  for (const n of nodes) {
    const r = n.radius + 8;
    if (n.x - r < minX) minX = n.x - r;
    if (n.x + r > maxX) maxX = n.x + r;
    if (n.y - r < minY) minY = n.y - r;
    if (n.y + r > maxY) maxY = n.y + r;
  }
  const bw = Math.max(1, maxX - minX);
  const bh = Math.max(1, maxY - minY);
  const availW = Math.max(80, width - p.left - p.right);
  const availH = Math.max(80, height - p.top - p.bottom);
  const k = Math.max(0.12, Math.min(1.55, Math.min(availW / bw, availH / bh)));
  const cx = (minX + maxX) / 2;
  const cy = (minY + maxY) / 2;
  return { k, x: p.left + availW / 2 - cx * k, y: p.top + availH / 2 - cy * k };
}

/** Run the full deterministic layout synchronously (fixed ticks, zero timers). */
export function layoutNotes(
  notes: readonly MapNoteInput[],
  width: number,
  height: number,
  options: { ticks?: number; priorPlaces?: ReadonlyMap<string, { x: number; y: number }>; pad?: { top: number; right: number; bottom: number; left: number } } = {},
): MapLayoutResult {
  const ticks = options.ticks ?? 300;
  const compact = width < 500;
  const { sorted, edges, degrees, maxDegree } = buildMapGraph(notes);
  const nodes = initialNodes(sorted, degrees, maxDegree, width, height, compact, options.priorPlaces);
  if (nodes.length > 0) {
    const sim = createSimulation(nodes, edges, width, height, ticks, compact);
    sim.tick(ticks);
    placeOrphansAroundRim(nodes, width, height);
    enforceSunLabelBoxes(nodes, width, height, compact, options.pad);
  }
  const transform = fitBoundsTransform(nodes, width, height, options.pad);
  return { nodes, edges, transform, ticksRun: ticks };
}

/** Sliced layout runner: executes <= maxSliceMs per call so the main thread never blocks. */
export function createSlicedLayout(
  notes: readonly MapNoteInput[],
  width: number,
  height: number,
  options: { ticks?: number; priorPlaces?: ReadonlyMap<string, { x: number; y: number }>; pad?: { top: number; right: number; bottom: number; left: number } } = {},
) {
  const ticks = options.ticks ?? 300;
  const compact = width < 500;
  const { sorted, edges, degrees, maxDegree } = buildMapGraph(notes);
  const nodes = initialNodes(sorted, degrees, maxDegree, width, height, compact, options.priorPlaces);
  const sim = nodes.length > 0 ? createSimulation(nodes, edges, width, height, ticks, compact) : null;
  let ticksRun = 0;
  let orphansPlaced = false;
  return {
    nodes,
    edges,
    step(maxSliceMs = 8): { done: boolean; ticksRun: number; transform: MapTransform } {
      if (!sim || ticksRun >= ticks) {
        if (!orphansPlaced) { placeOrphansAroundRim(nodes, width, height); orphansPlaced = true; }
        return { done: true, ticksRun, transform: fitBoundsTransform(nodes, width, height, options.pad) };
      }
      const start = typeof performance !== 'undefined' ? performance.now() : Date.now();
      while (ticksRun < ticks) {
        sim.tick(1);
        ticksRun += 1;
        const now = typeof performance !== 'undefined' ? performance.now() : Date.now();
        if (now - start >= maxSliceMs) break;
      }
      const done = ticksRun >= ticks;
      if (done && !orphansPlaced) {
        placeOrphansAroundRim(nodes, width, height);
        enforceSunLabelBoxes(nodes, width, height, compact, options.pad);
        orphansPlaced = true;
      }
      return { done, ticksRun, transform: fitBoundsTransform(nodes, width, height, options.pad) };
    },
  };
}

/** Find the nearest note in the pressed arrow direction using angular cone weighting. */
export function findNearestInDirection(
  nodes: readonly MapNode[],
  fromId: string | null,
  dir: 'left' | 'right' | 'up' | 'down',
): MapNode | null {
  if (!nodes.length) return null;
  const from = fromId ? nodes.find((n) => n.id === fromId) : null;
  if (!from) {
    // Pick highest-degree hub when nothing is focused yet.
    return [...nodes].sort((a, b) => (b.degree - a.degree) || (a.id < b.id ? -1 : 1))[0] ?? null;
  }
  const vx = dir === 'right' ? 1 : dir === 'left' ? -1 : 0;
  const vy = dir === 'down' ? 1 : dir === 'up' ? -1 : 0;
  let best: MapNode | null = null;
  let bestScore = Infinity;
  for (const n of nodes) {
    if (n.id === from.id) continue;
    const dx = n.x - from.x;
    const dy = n.y - from.y;
    const along = dx * vx + dy * vy;
    if (along <= 1) continue;
    const perp = Math.abs(dx * -vy + dy * vx);
    // Favour notes in the direction's forward cone; penalise sideways drift heavily.
    const score = along + perp * 2.1;
    if (score < bestScore) {
      bestScore = score;
      best = n;
    }
  }
  return best;
}
