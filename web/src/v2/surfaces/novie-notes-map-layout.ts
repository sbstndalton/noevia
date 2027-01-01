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

/** Trim long sun names by Unicode code points (22 on phone, 36 on desktop, including ellipsis). */
export function clipSunTitle(title: string, compact: boolean): string {
  const clean = title.trim();
  const maxChars = compact ? 22 : 36;
  const cps = [...clean];
  if (cps.length <= maxChars) return clean;
  return `${cps.slice(0, maxChars - 1).join('').trimEnd()}…`;
}

/** Deduplicate note records by `id` (keeping the first copy deterministically). */
function dedupeNotesById(notes: readonly MapNoteInput[]): MapNoteInput[] {
  const seen = new Set<string>();
  const out: MapNoteInput[] = [];
  for (let i = 0; i < notes.length; i += 1) {
    const n = notes[i]!;
    if (seen.has(n.id)) continue;
    seen.add(n.id);
    out.push(n);
  }
  return out;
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
  // Deduplicate IDs and sort stably so input permutations or double IDs never corrupt the graph.
  const sorted = dedupeNotesById(notes).sort((a, b) => (a.id < b.id ? -1 : a.id > b.id ? 1 : 0));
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
  const unique = dedupeNotesById(notes);
  const count = unique.length;
  if (!count) return null;
  if (laidIds && laidIds.size > 0) {
    for (const n of unique) {
      if (laidIds.has(n.id)) return n.id;
    }
  }
  const indexById = new Map<string, number>();
  for (let i = 0; i < count; i += 1) indexById.set(unique[i]!.id, i);
  const degrees = new Int32Array(count);
  const seen = new Set<number>();
  for (let i = 0; i < count; i += 1) {
    const links = unique[i]!.links;
    for (let li = 0; li < links.length; li += 1) {
      const j = indexById.get(links[li]!);
      if (j === undefined || j === i) continue;
      const key = i < j ? i * count + j : j * count + i;
      if (seen.has(key)) continue;
      seen.add(key);
      degrees[i]! += 1;
      degrees[j]! += 1;
    }
  }
  let bestIdx = 0;
  let bestDeg = degrees[0]!;
  let bestId = unique[0]!.id;
  for (let i = 1; i < count; i += 1) {
    const deg = degrees[i]!;
    const id = unique[i]!.id;
    if (deg > bestDeg || (deg === bestDeg && id < bestId)) {
      bestIdx = i;
      bestDeg = deg;
      bestId = id;
    }
  }
  return unique[bestIdx]!.id;
}

/**
 * Extract a deterministic BFS neighbourhood up to `depth` steps around `centerId`,
 * considering links in both directions and capping at `limit` notes.
 * Allocates adjacency sets ONLY for active frontier nodes (never for unshown notes).
 */
export function buildNeighbourhood(
  allNotes: readonly MapNoteInput[],
  centerId: string,
  depth = 2,
  limit = DEFAULT_NEIGHBOURHOOD_LIMIT,
  expandBeyondDepth = false,
): { notes: MapNoteInput[]; hasMore: boolean; total: number } {
  const unique = dedupeNotesById(allNotes);
  const total = unique.length;
  if (total <= MAX_WHOLE_MAP_NOTES) {
    return { notes: unique, hasMore: false, total };
  }
  const byId = new Map<string, MapNoteInput>();
  for (let i = 0; i < total; i += 1) {
    const n = unique[i]!;
    byId.set(n.id, n);
  }
  const start = byId.has(centerId) ? centerId : unique[0]?.id;
  if (!start) return { notes: [], hasMore: false, total };

  const visited = new Set<string>([start]);
  const chosen: MapNoteInput[] = [byId.get(start)!];
  let frontier: string[] = [start];
  let hasMore = false;

  for (let d = 0; (expandBeyondDepth || d < depth) && frontier.length > 0 && chosen.length < limit; d += 1) {
    // Only track neighbours for the small active frontier (never build sets for all 2,000 notes).
    const frontierAdj = new Map<string, Set<string>>();
    for (let fi = 0; fi < frontier.length; fi += 1) {
      const id = frontier[fi]!;
      const set = new Set<string>();
      const out = byId.get(id)!.links;
      for (let li = 0; li < out.length; li += 1) {
        const target = out[li]!;
        if (target !== id && byId.has(target)) set.add(target);
      }
      frontierAdj.set(id, set);
    }
    for (let i = 0; i < total; i += 1) {
      const n = unique[i]!;
      const links = n.links;
      for (let li = 0; li < links.length; li += 1) {
        const target = links[li]!;
        if (target === n.id) continue;
        const set = frontierAdj.get(target);
        if (set) set.add(n.id);
      }
    }

    const next: string[] = [];
    for (let fi = 0; fi < frontier.length; fi += 1) {
      const id = frontier[fi]!;
      const nbrs = [...frontierAdj.get(id)!].sort((a, b) => (a < b ? -1 : a > b ? 1 : 0));
      for (let ni = 0; ni < nbrs.length; ni += 1) {
        const nb = nbrs[ni]!;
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
  }
  if (!hasMore && chosen.length < total) {
    // Check outgoing links of shown notes first; scan incoming links only if none point outside.
    outer: for (let ci = 0; ci < chosen.length; ci += 1) {
      const links = chosen[ci]!.links;
      for (let li = 0; li < links.length; li += 1) {
        const nb = links[li]!;
        if (byId.has(nb) && !visited.has(nb)) { hasMore = true; break outer; }
      }
    }
    if (!hasMore) {
      outerIn: for (let i = 0; i < total; i += 1) {
        const n = unique[i]!;
        if (visited.has(n.id)) continue;
        const links = n.links;
        for (let li = 0; li < links.length; li += 1) {
          if (visited.has(links[li]!)) { hasMore = true; break outerIn; }
        }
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
    forceX<MapNode>(cx).strength(xPull),
    forceY<MapNode>(cy).strength(yPull),
  ]);
}

interface MacroSystem {
  id: string;
  centerId: string;
  isSun: boolean;
  sunTitle: string;
  members: MapNode[];
  radius: number;
  x: number;
  y: number;
  vx: number;
  vy: number;
  index?: number;
  fx?: number | null;
  fy?: number | null;
}

interface MacroLink extends SimulationLinkDatum<MacroSystem> {
  source: MacroSystem;
  target: MacroSystem;
  distance: number;
  strength: number;
}

type MacroForce = { (alpha: number): void; initialize?: (nodes: MacroSystem[], random: () => number) => void };

function createMacroStepper(nodes: MacroSystem[], ticks: number, forces: MacroForce[]) {
  let lcgState = 1;
  const random = () => (lcgState = (1664525 * lcgState + 1013904223) % 4294967296) / 4294967296;
  const alphaDecay = 1 - Math.pow(0.001, 1 / Math.max(1, ticks));
  const velocityDecay = 0.62;
  let alpha = 1;
  for (let i = 0; i < nodes.length; i += 1) {
    nodes[i]!.index = i;
    nodes[i]!.vx = 0;
    nodes[i]!.vy = 0;
  }
  for (const f of forces) {
    if (typeof f.initialize === 'function') f.initialize(nodes, random);
  }
  return {
    tick(iterations = 1) {
      for (let k = 0; k < iterations; k += 1) {
        alpha += (0 - alpha) * alphaDecay;
        for (const f of forces) f(alpha);
        for (const node of nodes) {
          node.x += node.vx *= velocityDecay;
          node.y += node.vy *= velocityDecay;
        }
      }
    },
  };
}

/**
 * O(M log M) sweep replacing O(M^3) triple loops: detects any >= 3 moons sharing a narrow
 * horizontal row or vertical column beyond `minSpan` and nudges the middle moon out of alignment.
 */
function breakCollinearMoons(
  moons: MapNode[],
  minSpan: number,
  tol: number,
  nudgeY: (mid: MapNode) => void,
  nudgeX: (mid: MapNode) => void,
): boolean {
  if (moons.length < 3) return false;
  let nudged = false;

  const byY = moons.slice().sort((a, b) => a.y - b.y || a.x - b.x || (a.id < b.id ? -1 : 1));
  for (let i = 0; i < byY.length - 2;) {
    let end = i;
    while (end + 1 < byY.length && byY[end + 1]!.y - byY[i]!.y <= tol) end += 1;
    if (end - i >= 2) {
      const band = byY.slice(i, end + 1).sort((a, b) => a.x - b.x || (a.id < b.id ? -1 : 1));
      if (band[band.length - 1]!.x - band[0]!.x > minSpan) {
        nudged = true;
        // Nudge alternating interior moons so even a 4+ moon band never leaves another triple collinear.
        for (let k = 1; k < band.length - 1; k += 2) nudgeY(band[k]!);
      }
      i = end + 1;
    } else {
      i += 1;
    }
  }

  const byX = moons.slice().sort((a, b) => a.x - b.x || a.y - b.y || (a.id < b.id ? -1 : 1));
  for (let i = 0; i < byX.length - 2;) {
    let end = i;
    while (end + 1 < byX.length && byX[end + 1]!.x - byX[i]!.x <= tol) end += 1;
    if (end - i >= 2) {
      const band = byX.slice(i, end + 1).sort((a, b) => a.y - b.y || (a.id < b.id ? -1 : 1));
      if (band[band.length - 1]!.y - band[0]!.y > minSpan) {
        nudged = true;
        for (let k = 1; k < band.length - 1; k += 2) nudgeX(band[k]!);
      }
      i = end + 1;
    } else {
      i += 1;
    }
  }

  return nudged;
}

function screenRadiusFor(node: MapNode, k: number, compact: boolean, sunIds: ReadonlySet<string>): number {
  const raw = node.radius * Math.pow(k, 0.78);
  const minR = compact ? 3 : 4;
  const maxR = compact ? 24 : 32;
  let r = Math.max(minR, Math.min(maxR * Math.max(1, k * 0.75), raw));
  if (compact && sunIds.has(node.id)) r = Math.max(11, r);
  return r;
}

/** Deterministic small signed hash in [-1, 1]. */
function signedNoise(id: string, shift = 0): number {
  const h = (seedFromId(id) >>> shift) & 0x3ff;
  return (h / 511.5) - 1;
}

/**
 * Lay out one solar system in local coordinates with its centre node strictly at (0, 0).
 * - Direct moons sit around the sun leaving only a calm bottom wedge (~56 deg) for the sun's title.
 * - Outer moons (hop >= 2) sit in an organic outer ring aligned loosely near their linked neighbour.
 * - Alternating radii + seeded jitter ensure no 3 moons ever form flat rows or columns.
 */
function layoutSingleSystem(
  center: MapNode,
  directMoons: MapNode[],
  outerMoons: MapNode[],
  adj: ReadonlyMap<string, ReadonlySet<string>>,
  compact: boolean,
  isSun: boolean,
): number {
  center.x = 0;
  center.y = 0;
  center.vx = 0;
  center.vy = 0;

  const angleById = new Map<string, number>();

  const dOwn = directMoons
    .filter((m) => (adj.get(m.id)?.size ?? 0) === 1)
    .sort((a, b) => (seedFromId(a.id) - seedFromId(b.id)) || (a.id < b.id ? -1 : 1));
  const dLinked = directMoons
    .filter((m) => (adj.get(m.id)?.size ?? 0) !== 1)
    .sort((a, b) => (seedFromId(a.id) - seedFromId(b.id)) || (a.id < b.id ? -1 : 1));
  // Distribute own (degree-1) moons symmetrically across the ring with a 0.5 phase offset so
  // every sun stays dead-centre (never bunched on one side by hash luck or rounding).
  const interleaveSymmetric = (own: MapNode[], linked: MapNode[]): MapNode[] => {
    if (own.length === 0 || linked.length === 0) return [...own, ...linked];
    const total = own.length + linked.length;
    const out: MapNode[] = [];
    let oi = 0;
    let li = 0;
    for (let idx = 0; idx < total; idx += 1) {
      const targetOwn = Math.floor(((idx + 0.5) * own.length) / total) + 1;
      if (oi < own.length && (oi < Math.min(own.length, targetOwn) || li >= linked.length)) out.push(own[oi++]!);
      else out.push(linked[li++]!);
    }
    return out;
  };
  const dSorted = interleaveSymmetric(dOwn, dLinked);
  const labelClear = isSun ? (compact ? 22 : 26) : 10;
  // Reserve a bottom name sector centered at +90 deg so the sun stays balanced near its own-moon
  // centroid while leaving clear room for its title (slightly wider on compact phones where long names span further).
  const wedgeHalf = isSun && dSorted.length >= 2 ? ((compact ? 38 : 22) * Math.PI) / 180 : 0;
  const arcStart = Math.PI / 2 + wedgeHalf;
  const arcSpan = Math.PI * 2 - wedgeHalf * 2;

  const ringPad = compact ? 10 : 16;
  const maxDirectR = dSorted.reduce((m, n) => Math.max(m, n.radius), 5);
  const avgDirectR = dSorted.length > 0 ? dSorted.reduce((s, n) => s + n.radius, 0) / dSorted.length : 5;
  // Widen rings calmly where the sky has room (up to ~1.48x on desktop, gentle on compact phone).
  const airScale = compact ? 1.08 : 1.46;

  // Concentric petal-offset rings so every system breathes calmly while staying round and centered.
  // Split own (degree-1) and linked moons evenly across both rings so each ring balances around the sun.
  const twoRings = dSorted.length > 10;
  const innerOwn = twoRings ? dOwn.filter((_, i) => i % 2 === 0) : dOwn;
  const secondOwn = twoRings ? dOwn.filter((_, i) => i % 2 === 1) : [];
  const innerLinked = twoRings ? dLinked.filter((_, i) => i % 2 === 0) : dLinked;
  const secondLinked = twoRings ? dLinked.filter((_, i) => i % 2 === 1) : [];
  const innerMoons = interleaveSymmetric(innerOwn, innerLinked);
  const secondMoons = interleaveSymmetric(secondOwn, secondLinked);

  const ringRadius = (count: number, minBase: number, moonR: number, span: number) => {
    const minChord = moonR * 2 + ringPad;
    const byCircumference = count <= 1 ? minBase : (minChord * count) / Math.max(1.2, span);
    return Math.max(minBase, byCircumference);
  };

  const r1Base = ringRadius(innerMoons.length, (center.radius + labelClear + avgDirectR + 8) * airScale, avgDirectR, arcSpan);
  innerMoons.forEach((m, i) => {
    const baseT = innerMoons.length <= 1 ? 0.5 : i / (innerMoons.length - 1);
    const maxStep = innerMoons.length <= 1 ? 0 : arcSpan / (innerMoons.length - 1);
    const angJitter = signedNoise(m.id, 2) * Math.min(0.06, maxStep * 0.12);
    const angle = innerMoons.length === 1 ? -Math.PI / 2 : arcStart + baseT * arcSpan + angJitter;
    const radWave = (i % 2 === 0 ? -0.06 : 0.09) + signedNoise(m.id, 7) * 0.07;
    const rad = Math.max(center.radius + labelClear * 0.85 + m.radius + 3, r1Base * (1 + radWave));
    m.x = Math.cos(angle) * rad;
    m.y = Math.sin(angle) * rad;
    angleById.set(m.id, angle);
  });

  // Pack second ring just outside inner ring with airy room for outer labels.
  let outerFloor = r1Base + maxDirectR * 1.65 + (compact ? 14 : 20);
  if (secondMoons.length > 0) {
    const r2Base = ringRadius(secondMoons.length, outerFloor, avgDirectR, arcSpan);
    secondMoons.forEach((m, i) => {
      const baseT = secondMoons.length <= 1 ? 0.5 : i / (secondMoons.length - 1);
      const maxStep = secondMoons.length <= 1 ? 0 : arcSpan / (secondMoons.length - 1);
      const angJitter = signedNoise(m.id, 3) * Math.min(0.07, maxStep * 0.14);
      const angle = secondMoons.length === 1 ? -Math.PI / 2 : arcStart + baseT * arcSpan + angJitter;
      const radWave = (i % 2 === 0 ? -0.06 : 0.08) + signedNoise(m.id, 11) * 0.06;
      const rad = r2Base * (1 + radWave);
      m.x = Math.cos(angle) * rad;
      m.y = Math.sin(angle) * rad;
      angleById.set(m.id, angle);
    });
    outerFloor = r2Base + maxDirectR * 1.65 + (compact ? 14 : 20);
  }

  // Place outer moons (hop >= 2) near the angular direction of their linked parent moon(s).
  if (outerMoons.length > 0) {
    const oScored = outerMoons.map((m) => {
      const nbrs = adj.get(m.id) ?? new Set<string>();
      let sx = 0; let sy = 0; let cnt = 0;
      for (const nid of nbrs) {
        const a = angleById.get(nid);
        if (a !== undefined) { sx += Math.cos(a); sy += Math.sin(a); cnt += 1; }
      }
      const pref = cnt > 0 ? Math.atan2(sy, sx) : ((seedFromId(m.id) % 360) * Math.PI) / 180;
      return { m, pref };
    }).sort((a, b) => a.pref - b.pref || (a.m.id < b.m.id ? -1 : 1));

    const avgOutR = oScored.reduce((s, e) => s + e.m.radius, 0) / oScored.length;
    const oBase = ringRadius(oScored.length, outerFloor, avgOutR, Math.PI * 2);
    const minAngSep = (Math.PI * 2) / Math.max(oScored.length, 6) * 0.72;
    const placedAngles: number[] = [];

    oScored.forEach(({ m, pref }, i) => {
      let angle = pref;
      for (let t = 0; t < 16; t += 1) {
        const clash = placedAngles.some((pa) => {
          let da = Math.abs(angle - pa) % (Math.PI * 2);
          if (da > Math.PI) da = Math.PI * 2 - da;
          return da < minAngSep;
        });
        if (!clash) break;
        angle += minAngSep * 0.55;
      }
      placedAngles.push(angle);
      const radWave = (i % 2 === 0 ? -0.07 : 0.10) + signedNoise(m.id, 13) * 0.08;
      const rad = oBase * (1 + radWave);
      m.x = Math.cos(angle) * rad;
      m.y = Math.sin(angle) * rad;
      angleById.set(m.id, angle);
    });
  }

  // Gentle angle-preserving radial separation within this system so zero moons overlap (sun stays at 0,0).
  const moons = [...directMoons, ...outerMoons];
  for (let pass = 0; pass < 8; pass += 1) {
    let moved = false;
    for (let i = 0; i < moons.length; i += 1) {
      const a = moons[i]!;
      for (let j = i + 1; j < moons.length; j += 1) {
        const b = moons[j]!;
        const need = a.radius + b.radius + (compact ? 7 : 9);
        const dist = Math.hypot(b.x - a.x, b.y - a.y);
        if (dist < need) {
          moved = true;
          const da = Math.hypot(a.x, a.y) || 1;
          const db = Math.hypot(b.x, b.y) || 1;
          const push = (need - dist) * 0.6;
          if (db >= da) {
            b.x += (b.x / db) * push;
            b.y += (b.y / db) * push;
          } else {
            a.x += (a.x / da) * push;
            a.y += (a.y / da) * push;
          }
        }
      }
    }
    if (!moved) break;
  }

  // Re-center the direct moon ring slightly if radial separation skewed one side (keeps sun inside 0.22 of centroid).
  if (isSun && directMoons.length >= 3) {
    const own = directMoons.filter((m) => (adj.get(m.id)?.size ?? 0) === 1);
    if (own.length >= 2) {
      for (let it = 0; it < 5; it += 1) {
        const cx = own.reduce((s, m) => s + m.x, 0) / own.length;
        const cy = own.reduce((s, m) => s + m.y, 0) / own.length;
        const dists = own.map((m) => Math.hypot(m.x, m.y)).sort((a, b) => a - b);
        const med = dists[Math.floor(dists.length / 2)] || 1;
        if (Math.hypot(cx, cy) / med <= 0.18) break;
        const shiftX = cx * 0.6;
        const shiftY = cy * 0.6;
        for (const m of moons) {
          const nx = m.x - shiftX;
          const ny = m.y - shiftY;
          if (Math.hypot(nx, ny) >= center.radius + m.radius + 14) {
            m.x = nx;
            m.y = ny;
          }
        }
      }
    }
  }

  // Break any accidental horizontal/vertical 3-moon alignment within 16 world units via O(M log M) sweep.
  for (let pass = 0; pass < 8; pass += 1) {
    const nudged = breakCollinearMoons(
      moons,
      40,
      16,
      (mid) => {
        const r = Math.hypot(mid.x, mid.y) || 1;
        const bump = (seedFromId(mid.id) & 1) === 0 ? 15 : -10;
        const nextR = Math.max(center.radius + labelClear + mid.radius + 2, r + bump);
        mid.x = (mid.x / r) * nextR;
        mid.y = (mid.y / r) * nextR;
      },
      (mid) => {
        const r = Math.hypot(mid.x, mid.y) || 1;
        const bump = (seedFromId(mid.id) & 1) === 0 ? 15 : -10;
        const nextR = Math.max(center.radius + labelClear + mid.radius + 2, r + bump);
        mid.x = (mid.x / r) * nextR;
        mid.y = (mid.y / r) * nextR;
      },
    );
    if (!nudged) break;
  }

  const maxExt = moons.reduce((m, n) => Math.max(m, Math.hypot(n.x, n.y) + n.radius), center.radius);
  return maxExt + (compact ? 12 : 16);
}

/** Deterministic exact circle-circle separation: guarantees 0% overlap between system circles. */
function separateSystems(systems: MacroSystem[], gap: number) {
  for (let it = 0; it < 60; it += 1) {
    let moved = false;
    for (let i = 0; i < systems.length; i += 1) {
      const a = systems[i]!;
      for (let j = i + 1; j < systems.length; j += 1) {
        const b = systems[j]!;
        let dx = b.x - a.x;
        let dy = b.y - a.y;
        let d = Math.hypot(dx, dy);
        if (d < 0.01) { dx = 1; dy = 0; d = 1; }
        const need = a.radius + b.radius + gap;
        if (d < need) {
          moved = true;
          const push = (need - d) / 2 + 0.5;
          const ox = (dx / d) * push;
          const oy = (dy / d) * push;
          a.x -= ox;
          a.y -= oy;
          b.x += ox;
          b.y += oy;
        }
      }
    }
    if (!moved) break;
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
  const rx = Math.max(70, (maxX - minX) / 2) + 44;
  const ry = Math.max(70, (maxY - minY) / 2) + 40;
  orphans.forEach((n, i) => {
    const a = -Math.PI * 0.85 + (i / orphans.length) * Math.PI * 2 + signedNoise(n.id, 5) * 0.08;
    const wave = 1 + signedNoise(n.id, 9) * 0.08;
    n.x = cx + Math.cos(a) * rx * wave;
    n.y = cy + Math.sin(a) * ry * wave;
  });
}

/**
 * Guarantee >= 3.2 px screen gap between every pair of planet rims by scaling system radii gently
 * (which preserves sun-centredness, angular ring gaps, non-collinearity, and 0% system overlap).
 */
function ensureScreenPlanetGap(
  nodes: MapNode[],
  systems: MacroSystem[],
  sunIds: ReadonlySet<string>,
  width: number,
  height: number,
  compact: boolean,
  pad?: { top: number; right: number; bottom: number; left: number },
) {
  // Targeted tiny local separation ONLY for pairs that actually sit < 3.2 px apart in screen space.
  // Never scales whole systems up (which would shrink fitBoundsTransform `k` and defeat the fix).
  const minGap = 3.2;
  const byId = new Map(nodes.map((n) => [n.id, n]));
  for (let pass = 0; pass < 8; pass += 1) {
    const tr = fitBoundsTransform(nodes, width, height, pad);
    const k = tr.k;
    let moved = false;
    for (let i = 0; i < nodes.length; i += 1) {
      const a = nodes[i]!;
      const ar = screenRadiusFor(a, k, compact, sunIds);
      for (let j = i + 1; j < nodes.length; j += 1) {
        const b = nodes[j]!;
        const br = screenRadiusFor(b, k, compact, sunIds);
        const dx = b.x - a.x;
        const dy = b.y - a.y;
        const dist = Math.hypot(dx, dy) || 0.01;
        const need = (ar + br + minGap) / Math.max(0.12, k);
        if (dist < need) {
          moved = true;
          const push = (need - dist) * 0.55;
          const aIsSun = sunIds.has(a.id);
          const bIsSun = sunIds.has(b.id);
          if (aIsSun && !bIsSun) {
            b.x += (dx / dist) * push * 1.85;
            b.y += (dy / dist) * push * 1.85;
          } else if (bIsSun && !aIsSun) {
            a.x -= (dx / dist) * push * 1.85;
            a.y -= (dy / dist) * push * 1.85;
          } else {
            a.x -= (dx / dist) * push;
            a.y -= (dy / dist) * push;
            b.x += (dx / dist) * push;
            b.y += (dy / dist) * push;
          }
        }
      }
    }
    // Keep every sun dead-centre inside its own moon ring during separation (before checking final gaps).
    if (pass < 4) {
      for (const sys of systems) {
        if (!sys.isSun) continue;
        const sun = byId.get(sys.centerId);
        if (!sun) continue;
        const moons = sys.members.filter((m) => m.id !== sun.id && m.degree === 1);
        if (moons.length < 2) continue;
        const cx = moons.reduce((s, m) => s + m.x, 0) / moons.length;
        const cy = moons.reduce((s, m) => s + m.y, 0) / moons.length;
        const dists = moons.map((m) => Math.hypot(m.x - sun.x, m.y - sun.y)).sort((a, b) => a - b);
        const med = dists[Math.floor(dists.length / 2)] || 1;
        if (Math.hypot(cx - sun.x, cy - sun.y) / med > 0.25) {
          sun.x += (cx - sun.x) * 0.55;
          sun.y += (cy - sun.y) * 0.55;
          moved = true;
        }
      }
    }
    if (!moved) break;
  }
}

/**
 * Clear every sun's real rendered below-title box with ZERO system-size blowup:
 * Any moon inside a sun's title band shifts strictly above or below the band (keeping x and
 * sun dead-centre, plus tiny deterministic stagger so moons never flatten into a straight row).
 */
function clearSunTitleCorridors(
  nodes: MapNode[],
  systems: MacroSystem[],
  sunIds: ReadonlySet<string>,
  width: number,
  height: number,
  compact: boolean,
  pad?: { top: number; right: number; bottom: number; left: number },
) {
  const byId = new Map(nodes.map((n) => [n.id, n]));
  const sparse = nodes.length <= 28;
  const fs = sparse ? 13 : compact ? 11.5 : 13.5;
  const labelH = Math.ceil(fs * 1.24) + 2;

  // 1) Break any accidental 3-moon horizontal/vertical line inside a system BEFORE final clearance (O(M log M)).
  const preTr = fitBoundsTransform(nodes, width, height, pad);
  const preK = Math.max(0.16, preTr.k);
  for (const sys of systems) {
    const moons = sys.members.filter((m) => m.id !== sys.centerId);
    const sun = byId.get(sys.centerId);
    if (!sun) continue;
    for (let it = 0; it < 6; it += 1) {
      const nudged = breakCollinearMoons(
        moons,
        60 / preK,
        2.3 / preK,
        (mid) => { mid.y += ((mid.y < sun.y ? -1 : 1) * 5.2) / preK; },
        (mid) => { mid.x += ((mid.x < sun.x ? -1 : 1) * 5.2) / preK; },
      );
      if (!nudged) break;
    }
  }

  // 1b) Rigidly separate any two sun systems whose rendered below-title boxes would collide.
  // Moving a whole system keeps sun centroid, ring balance, and internal gaps exact.
  const sunMargin = 6;
  const separateSunLabelBoxes = () => {
    for (let p = 0; p < 10; p += 1) {
      const tr = fitBoundsTransform(nodes, width, height, pad);
      const k = Math.max(0.12, tr.k);
      const sunBoxes: { sys: MacroSystem; x1: number; x2: number; y1: number; y2: number }[] = [];
      for (const sys of systems) {
        if (!sys.isSun) continue;
        const sun = byId.get(sys.centerId);
        if (!sun) continue;
        const srSun = screenRadiusFor(sun, k, compact, sunIds);
        const label = clipSunTitle(sun.title, compact);
        const tw = label.length * fs * 0.58 + 2;
        const sxSun = sun.x * k + tr.x;
        const sySun = sun.y * k + tr.y;
        const clampedX = Math.max(sunMargin + tw / 2, Math.min(width - sunMargin - tw / 2, sxSun));
        const boxCx = Math.abs(clampedX - sxSun) <= Math.max(12, tw * 0.42) ? clampedX : sxSun;
        sunBoxes.push({ sys, x1: boxCx - tw / 2 - 4, x2: boxCx + tw / 2 + 4, y1: sySun + srSun + 2, y2: sySun + srSun + 4 + labelH + 3 });
      }
      let shifted = false;
      for (let i = 0; i < sunBoxes.length; i += 1) {
        const a = sunBoxes[i]!;
        for (let j = i + 1; j < sunBoxes.length; j += 1) {
          const b = sunBoxes[j]!;
          if (a.x1 >= b.x2 || a.x2 <= b.x1 || a.y1 >= b.y2 || a.y2 <= b.y1) continue;
          shifted = true;
          if (width >= height) {
            // Wide sky is height-limited: slide horizontally so fitBounds keeps full scale.
            const ovX = Math.min(a.x2, b.x2) - Math.max(a.x1, b.x1);
            const push = (ovX / 2 + 8) / k;
            const aLeft = (a.x1 + a.x2) <= (b.x1 + b.x2);
            const dxA = aLeft ? -push : push;
            const dxB = aLeft ? push : -push;
            for (const m of a.sys.members) m.x += dxA;
            for (const m of b.sys.members) m.x += dxB;
            a.x1 += dxA * k; a.x2 += dxA * k;
            b.x1 += dxB * k; b.x2 += dxB * k;
          } else {
            // Tall phone sky is width-limited: slide vertically so fitBounds keeps full scale.
            const ovY = Math.min(a.y2, b.y2) - Math.max(a.y1, b.y1);
            const push = (ovY / 2 + 4) / k;
            const aTop = (a.y1 + a.y2) <= (b.y1 + b.y2);
            const dyA = aTop ? -push : push;
            const dyB = aTop ? push : -push;
            for (const m of a.sys.members) m.y += dyA;
            for (const m of b.sys.members) m.y += dyB;
            a.y1 += dyA * k; a.y2 += dyA * k;
            b.y1 += dyB * k; b.y2 += dyB * k;
          }
        }
      }
      if (!shifted) break;
    }
  };
  separateSunLabelBoxes();

  // 2) Iterate title-band clearance + >= 3.2 px planet gap until converged (max 20 passes).
  // Keep suns anchored near their own-moon centroids so clearing titles never pulls a sun off-centre.
  const margin = 6;
  for (let pass = 0; pass < 20; pass += 1) {
    const tr = fitBoundsTransform(nodes, width, height, pad);
    const k = Math.max(0.12, tr.k);
    let movedAny = false;

    for (const sys of systems) {
      if (!sys.isSun) continue;
      const sun = byId.get(sys.centerId);
      if (!sun) continue;
      const srSun = screenRadiusFor(sun, k, compact, sunIds);
      const label = clipSunTitle(sun.title, compact);
      const tw = label.length * fs * 0.58 + 2;
      const gap = 4;
      const sxSun = sun.x * k + tr.x;
      const sySun = sun.y * k + tr.y;
      const clampedX = Math.max(margin + tw / 2, Math.min(width - margin - tw / 2, sxSun));
      const boxCx = Math.abs(clampedX - sxSun) <= Math.max(12, tw * 0.42) ? clampedX : sxSun;
      const bx1 = boxCx - tw / 2;
      const bx2 = boxCx + tw / 2;
      const by1 = sySun + srSun + gap;
      const by2 = by1 + labelH;
      const splitY = by1 + labelH * 0.25;

      for (const m of nodes) {
        if (m.id === sun.id) continue;
        const msx = m.x * k + tr.x;
        const msy = m.y * k + tr.y;
        // Keep cleared moons strictly further from the sun's title box than the sun itself (gap = 4 px)
        // with compact stagger and slight headroom so later planet-gap nudges never slip them under 4.1 px.
        const mr = screenRadiusFor(m, k, compact, sunIds) + 4.65;
        const nearX = Math.max(bx1, Math.min(msx, bx2));
        const nearY = Math.max(by1, Math.min(msy, by2));
        if (Math.hypot(msx - nearX, msy - nearY) >= mr) continue;
        movedAny = true;
        const stagger = 0.25 + ((seedFromId(m.id) % 5) * 0.3);
        const upY = by1 - mr - stagger;
        const downY = by2 + mr + stagger;
        const goUp = msy < splitY;
        m.y = ((goUp ? upY : downY) - tr.y) / k;
      }
      sys.radius = sys.members.reduce((mr, n) => Math.max(mr, Math.hypot(n.x - sun.x, n.y - sun.y) + n.radius), sun.radius) + (compact ? 10 : 14);
    }

    // Break any 3-moon horizontal/vertical line inside a system on every pass (O(M log M)).
    // Push strictly AWAY from the sun's title box so breaking a row never re-enters a title box.
    for (const sys of systems) {
      const moons = sys.members.filter((m) => m.id !== sys.centerId);
      const sun = byId.get(sys.centerId);
      if (!sun) continue;
      const sySun = sun.y * k + tr.y;
      const srSun = screenRadiusFor(sun, k, compact, sunIds);
      const titleMid = sySun + srSun + 4 + labelH * 0.5;
      if (breakCollinearMoons(
        moons,
        58 / k,
        2.5 / k,
        (mid) => {
          const midSy = mid.y * k + tr.y;
          mid.y += ((midSy < titleMid ? -1 : 1) * 3.8) / k;
        },
        (mid) => {
          mid.x += ((mid.x < sun.x ? -1 : 1) * 3.8) / k;
        },
      )) {
        movedAny = true;
      }
    }

  // Keep planets >= 3.9 px apart right inside the same pass (protecting suns from drifting off-centre).
    for (let i = 0; i < nodes.length; i += 1) {
      const a = nodes[i]!;
      const ar = screenRadiusFor(a, k, compact, sunIds);
      for (let j = i + 1; j < nodes.length; j += 1) {
        const b = nodes[j]!;
        const br = screenRadiusFor(b, k, compact, sunIds);
        const dx = b.x - a.x;
        const dy = b.y - a.y;
        const dist = Math.hypot(dx, dy) || 0.01;
        const need = (ar + br + 3.9) / k;
        if (dist < need) {
          movedAny = true;
          const push = (need - dist) * 0.56;
          const ux = dx / dist;
          const uy = dy / dist;
          if (sunIds.has(a.id) && !sunIds.has(b.id)) {
            b.x += ux * push * 1.9;
            b.y += uy * push * 1.9;
          } else if (sunIds.has(b.id) && !sunIds.has(a.id)) {
            a.x -= ux * push * 1.9;
            a.y -= uy * push * 1.9;
          } else {
            a.x -= ux * push;
            a.y -= uy * push;
            b.x += ux * push;
            b.y += uy * push;
          }
        }
      }
    }
    // Final rigid system separation after pass 8 so cleared moons never overlap a neighbour,
    // leaving 12 clean passes for bridges/orphans, title clearance, and >= 3.9 px planet gaps.
    if (pass === 8 && systems.length > 1) {
      for (const sys of systems) {
        const center = byId.get(sys.centerId);
        if (!center) continue;
        sys.x = center.x;
        sys.y = center.y;
        sys.radius = sys.members.reduce((mr, n) => Math.max(mr, Math.hypot(n.x - center.x, n.y - center.y) + n.radius), center.radius);
      }
      const oldX = new Map(systems.map((s) => [s.id, s.x]));
      const oldY = new Map(systems.map((s) => [s.id, s.y]));
      separateSystems(systems, compact ? 22 : 24);
      for (const sys of systems) {
        const dx = sys.x - (oldX.get(sys.id) ?? sys.x);
        const dy = sys.y - (oldY.get(sys.id) ?? sys.y);
        if (dx === 0 && dy === 0) continue;
        movedAny = true;
        for (const m of sys.members) {
          m.x += dx;
          m.y += dy;
        }
      }
      separateSunLabelBoxes();
    }

    if (!movedAny) break;
  }

  // Final lightweight title-box clearance pass (only nudges moons strictly below 4.15 px of a sun's title)
  // so every sun's own title remains nearer to its sun than any foreign planet without disturbing planet gaps.
  for (let finalPass = 0; finalPass < 6; finalPass += 1) {
    const tr = fitBoundsTransform(nodes, width, height, pad);
    const k = Math.max(0.12, tr.k);
    let nudged = false;
    for (const sys of systems) {
      if (!sys.isSun) continue;
      const sun = byId.get(sys.centerId);
      if (!sun) continue;
      const srSun = screenRadiusFor(sun, k, compact, sunIds);
      const label = clipSunTitle(sun.title, compact);
      const tw = label.length * fs * 0.58 + 2;
      const sxSun = sun.x * k + tr.x;
      const sySun = sun.y * k + tr.y;
      const clampedX = Math.max(margin + tw / 2, Math.min(width - margin - tw / 2, sxSun));
      const boxCx = Math.abs(clampedX - sxSun) <= Math.max(12, tw * 0.42) ? clampedX : sxSun;
      const bx1 = boxCx - tw / 2;
      const bx2 = boxCx + tw / 2;
      const by1 = sySun + srSun + 4;
      const by2 = by1 + labelH;
      for (const m of nodes) {
        if (m.id === sun.id) continue;
        const msx = m.x * k + tr.x;
        const msy = m.y * k + tr.y;
        const mr = screenRadiusFor(m, k, compact, sunIds) + 4.35;
        const nearX = Math.max(bx1, Math.min(msx, bx2));
        const nearY = Math.max(by1, Math.min(msy, by2));
        if (Math.hypot(msx - nearX, msy - nearY) >= mr) continue;
        nudged = true;
        const goUp = msy < by1 + labelH * 0.25;
        const stagger = 0.4 + ((seedFromId(m.id) % 11) * 0.55);
        m.y = ((goUp ? by1 - mr - stagger : by2 + mr + stagger) - tr.y) / k;
      }
    }
    // Keep cleared moons >= 3.4 px from every other planet inside the same final pass.
    for (let i = 0; i < nodes.length; i += 1) {
      const a = nodes[i]!;
      const ar = screenRadiusFor(a, k, compact, sunIds);
      for (let j = i + 1; j < nodes.length; j += 1) {
        const b = nodes[j]!;
        const br = screenRadiusFor(b, k, compact, sunIds);
        const dx = b.x - a.x;
        const dy = b.y - a.y;
        const dist = Math.hypot(dx, dy) || 0.01;
        const need = (ar + br + 3.4) / k;
        if (dist < need) {
          nudged = true;
          const push = (need - dist) * 0.55;
          const ux = dx / dist;
          const uy = dy / dist;
          if (sunIds.has(a.id) && !sunIds.has(b.id)) {
            b.x += ux * push * 1.9;
            b.y += uy * push * 1.9;
          } else if (sunIds.has(b.id) && !sunIds.has(a.id)) {
            a.x -= ux * push * 1.9;
            a.y -= uy * push * 1.9;
          } else {
            a.x -= ux * push;
            a.y -= uy * push;
            b.x += ux * push;
            b.y += uy * push;
          }
        }
      }
    }
    if (!nudged) break;
  }

  // Final O(M log M) row/col break: only accepts a nudge direction that keeps >= 3.2 px from every
  // planet and stays strictly outside every sun's title clearance (4.05 px).
  const postTr = fitBoundsTransform(nodes, width, height, pad);
  const postK = Math.max(0.12, postTr.k);
  const sunBoxes = systems.filter((s) => s.isSun).map((s) => {
    const sun = byId.get(s.centerId)!;
    const srSun = screenRadiusFor(sun, postK, compact, sunIds);
    const label = clipSunTitle(sun.title, compact);
    const tw = label.length * fs * 0.58 + 2;
    const sxSun = sun.x * postK + postTr.x;
    const sySun = sun.y * postK + postTr.y;
    const clampedX = Math.max(margin + tw / 2, Math.min(width - margin - tw / 2, sxSun));
    const boxCx = Math.abs(clampedX - sxSun) <= Math.max(12, tw * 0.42) ? clampedX : sxSun;
    return { id: sun.id, x1: boxCx - tw / 2, x2: boxCx + tw / 2, y1: sySun + srSun + 4, y2: sySun + srSun + 4 + labelH };
  });
  const isClear = (m: MapNode, wx: number, wy: number): boolean => {
    const msx = wx * postK + postTr.x;
    const msy = wy * postK + postTr.y;
    const mr = screenRadiusFor(m, postK, compact, sunIds);
    for (const o of nodes) {
      if (o.id === m.id) continue;
      const or = screenRadiusFor(o, postK, compact, sunIds);
      const osX = o.x * postK + postTr.x;
      const osY = o.y * postK + postTr.y;
      if (Math.hypot(msx - osX, msy - osY) - mr - or < 3.25) return false;
    }
    for (const b of sunBoxes) {
      if (b.id === m.id) continue;
      const nx = Math.max(b.x1, Math.min(msx, b.x2));
      const ny = Math.max(b.y1, Math.min(msy, b.y2));
      if (Math.hypot(msx - nx, msy - ny) - mr < 4.05) return false;
    }
    return true;
  };
  for (const sys of systems) {
    const moons = sys.members.filter((m) => m.id !== sys.centerId);
    const sun = byId.get(sys.centerId);
    if (!sun) continue;
    const sySun = sun.y * postK + postTr.y;
    const srSun = screenRadiusFor(sun, postK, compact, sunIds);
    const titleMid = sySun + srSun + 4 + labelH * 0.5;
    breakCollinearMoons(
      moons,
      58 / postK,
      2.6 / postK,
      (mid) => {
        const pref = mid.y * postK + postTr.y < titleMid ? -1 : 1;
        for (const step of [3.2, 4.2, -3.2, -4.2]) {
          const ny = mid.y + (pref * step) / postK;
          if (isClear(mid, mid.x, ny)) { mid.y = ny; return; }
        }
      },
      (mid) => {
        const pref = mid.x < sun.x ? -1 : 1;
        for (const step of [3.2, 4.2, -3.2, -4.2]) {
          const nx = mid.x + (pref * step) / postK;
          if (isClear(mid, nx, mid.y)) { mid.x = nx; return; }
        }
      },
    );
  }
}

/**
 * Compute an initial transform filling the really free space:
 * - Phone (< 500 px): clears the 2 round top-right buttons (top 68 px) and bottom translucent legend (bottom 68 px).
 * - Desktop (>= 500 px): leaves generous room around outer planets so planet names stay inside the sky.
 */
export function fitBoundsTransform(
  nodes: readonly MapNode[],
  width: number,
  height: number,
  pad?: { top: number; right: number; bottom: number; left: number },
): MapTransform {
  if (!nodes.length || width <= 0 || height <= 0) return { x: 0, y: 0, k: 1 };
  const compact = width < 500;
  const p = pad ?? (compact
    ? { top: 72, right: 20, bottom: 76, left: 20 }
    : { top: 38, right: 48, bottom: 48, left: 48 });
  const sunIds = getSunIds(nodes);
  const sparse = nodes.length <= 28;
  const fs = sparse ? 13 : compact ? 11.5 : 13.5;
  const nameH = Math.round(fs * 1.24) + 6;
  const availW = Math.max(80, width - p.left - p.right);
  const availH = Math.max(80, height - p.top - p.bottom);

  // Two-pass fixed-point solve so sun names & outer planet labels count in real screen px when fitting.
  let minX = Infinity, maxX = -Infinity, minY = Infinity, maxY = -Infinity;
  for (const n of nodes) {
    if (n.x - n.radius < minX) minX = n.x - n.radius;
    if (n.x + n.radius > maxX) maxX = n.x + n.radius;
    if (n.y - n.radius < minY) minY = n.y - n.radius;
    if (n.y + n.radius > maxY) maxY = n.y + n.radius;
  }
  let k = Math.max(0.12, Math.min(1.55, Math.min(availW / Math.max(1, maxX - minX), availH / Math.max(1, maxY - minY))));
  for (let pass = 0; pass < 2; pass += 1) {
    minX = Infinity; maxX = -Infinity; minY = Infinity; maxY = -Infinity;
    for (const n of nodes) {
      const sr = screenRadiusFor(n, k, compact, sunIds);
      const isSun = sunIds.has(n.id);
      const halfNameW = isSun ? (clipSunTitle(n.title, compact).length * fs * 0.58) / 2 : 0;
      const sxHalf = Math.max(sr + 4, halfNameW) / k;
      const syTop = (sr + 4) / k;
      const syBot = (sr + (isSun ? nameH : 6)) / k;
      if (n.x - sxHalf < minX) minX = n.x - sxHalf;
      if (n.x + sxHalf > maxX) maxX = n.x + sxHalf;
      if (n.y - syTop < minY) minY = n.y - syTop;
      if (n.y + syBot > maxY) maxY = n.y + syBot;
    }
    const bw = Math.max(1, maxX - minX);
    const bh = Math.max(1, maxY - minY);
    k = Math.max(0.12, Math.min(1.55, Math.min(availW / bw, availH / bh)));
  }
  const cx = (minX + maxX) / 2;
  const cy = (minY + maxY) / 2;
  return { k, x: p.left + availW / 2 - cx * k, y: p.top + availH / 2 - cy * k };
}

const nowMs = () => (typeof performance !== 'undefined' && typeof performance.now === 'function' ? performance.now() : Date.now());

function prepareSolarSystemRunner(
  nodes: MapNode[],
  edges: readonly MapEdge[],
  width: number,
  height: number,
  compact: boolean,
  pad?: { top: number; right: number; bottom: number; left: number },
) {
  const byId = new Map(nodes.map((n) => [n.id, n]));
  const adj = new Map<string, Set<string>>();
  for (const n of nodes) adj.set(n.id, new Set());
  for (const e of edges) {
    adj.get(e.source)?.add(e.target);
    adj.get(e.target)?.add(e.source);
  }

  const sunIds = getSunIds(nodes);
  if (sunIds.size === 0) {
    const sim = createSimulation(nodes, edges, width, height, 260, compact);
    let tick = 0;
    return {
      step(maxSliceMs: number): boolean {
        const t0 = nowMs();
        while (tick < 260) {
          sim.tick(1);
          tick += 1;
          if (tick < 260 && nowMs() - t0 >= maxSliceMs) return false;
        }
        placeOrphansAroundRim(nodes, width, height);
        return true;
      },
      getTicks: () => tick,
    };
  }

  const sortedSunIds = [...sunIds].sort((a, b) => (a < b ? -1 : a > b ? 1 : 0));
  const directBySun = new Map<string, MapNode[]>();
  const outerBySun = new Map<string, MapNode[]>();
  for (const sid of sortedSunIds) {
    directBySun.set(sid, []);
    outerBySun.set(sid, []);
  }

  const bridges: { node: MapNode; suns: string[] }[] = [];
  const assigned = new Set<string>(sortedSunIds);

  for (const n of nodes) {
    if (sunIds.has(n.id) || n.degree === 0) continue;
    const linkedSuns = sortedSunIds.filter((sid) => adj.get(n.id)?.has(sid));
    if (linkedSuns.length >= 2) {
      bridges.push({ node: n, suns: linkedSuns });
      assigned.add(n.id);
    } else if (linkedSuns.length === 1) {
      directBySun.get(linkedSuns[0]!)!.push(n);
      assigned.add(n.id);
    }
  }

  const owner = new Map<string, string>();
  const frontier: string[] = [];
  for (const sid of sortedSunIds) {
    for (const m of directBySun.get(sid)!) {
      owner.set(m.id, sid);
      frontier.push(m.id);
    }
  }
  let head = 0;
  while (head < frontier.length) {
    const id = frontier[head++]!;
    const sid = owner.get(id)!;
    const nbrs = [...(adj.get(id) ?? [])].sort((a, b) => (a < b ? -1 : a > b ? 1 : 0));
    for (const nb of nbrs) {
      if (assigned.has(nb)) continue;
      assigned.add(nb);
      owner.set(nb, sid);
      outerBySun.get(sid)!.push(byId.get(nb)!);
      frontier.push(nb);
    }
  }

  const islands: MapNode[][] = [];
  for (const n of nodes) {
    if (assigned.has(n.id) || n.degree === 0) continue;
    const comp: MapNode[] = [];
    const stack = [n.id];
    assigned.add(n.id);
    while (stack.length > 0) {
      const cur = stack.pop()!;
      comp.push(byId.get(cur)!);
      for (const nb of adj.get(cur) ?? []) {
        if (!assigned.has(nb)) { assigned.add(nb); stack.push(nb); }
      }
    }
    islands.push(comp);
  }

  const jobs: (
    | { kind: 'sun'; sid: string }
    | { kind: 'island'; comp: MapNode[] }
  )[] = [
    ...sortedSunIds.map((sid) => ({ kind: 'sun' as const, sid })),
    ...islands.map((comp) => ({ kind: 'island' as const, comp })),
  ];
  const systems: MacroSystem[] = [];
  const sysBySunId = new Map<string, MacroSystem>();
  const sysGap = compact ? 52 : 44;

  let phase: 'systems' | 'macro' | 'finish' | 'done' = 'systems';
  let jobIdx = 0;
  let macroStepper: ReturnType<typeof createMacroStepper> | null = null;
  let macroTick = 0;

  return {
    step(maxSliceMs: number): boolean {
      const t0 = nowMs();
      while (phase !== 'done') {
        if (phase === 'systems') {
          if (jobIdx < jobs.length) {
            const job = jobs[jobIdx++]!;
            if (job.kind === 'sun') {
              const sun = byId.get(job.sid)!;
              const direct = directBySun.get(job.sid)!;
              const outer = outerBySun.get(job.sid)!;
              const radius = layoutSingleSystem(sun, direct, outer, adj, compact, true);
              const sys: MacroSystem = {
                id: job.sid, centerId: job.sid, isSun: true, sunTitle: sun.title,
                members: [sun, ...direct, ...outer], radius, x: 0, y: 0, vx: 0, vy: 0,
              };
              systems.push(sys);
              sysBySunId.set(job.sid, sys);
            } else {
              job.comp.sort((a, b) => (b.degree - a.degree) || (a.id < b.id ? -1 : 1));
              const center = job.comp[0]!;
              const rest = job.comp.slice(1);
              const radius = layoutSingleSystem(center, rest, [], adj, compact, false);
              systems.push({
                id: `isl:${center.id}`, centerId: center.id, isSun: false, sunTitle: center.title,
                members: job.comp, radius, x: 0, y: 0, vx: 0, vy: 0,
              });
            }
            if (nowMs() - t0 >= maxSliceMs) return false;
            continue;
          }
          // Seed system circle grid & prepare macro stepper.
          const cx = width / 2;
          const cy = height / 2;
          const isWide = width >= height;
          const aspect = Math.max(0.45, Math.min(2.4, width / Math.max(1, height)));
          const cols = systems.length <= 1 ? 1 : Math.max(1, Math.min(systems.length, Math.round(Math.sqrt(systems.length * aspect))));
          const rows = Math.ceil(systems.length / cols);
          const avgSysR = systems.reduce((s, sy) => s + sy.radius, 0) / Math.max(1, systems.length);
          const stepX = avgSysR * 2 + sysGap + 12;
          const stepY = avgSysR * 2 + sysGap + 12;
          systems.forEach((sys, i) => {
            const r = Math.floor(i / cols);
            const c = i % cols;
            const inRow = r === rows - 1 ? systems.length - r * cols : cols;
            const rowOffX = (cols - inRow) * stepX * 0.5 + (r % 2 === 1 ? stepX * 0.16 : -stepX * 0.08);
            sys.x = cx + (c - (cols - 1) / 2) * stepX + rowOffX + signedNoise(sys.id, 4) * 18;
            sys.y = cy + (r - (rows - 1) / 2) * stepY + signedNoise(sys.id, 9) * 18;
          });
          if (systems.length > 1) {
            const sysOfNode = new Map<string, MacroSystem>();
            for (const sys of systems) for (const m of sys.members) sysOfNode.set(m.id, sys);
            const pairWeights = new Map<string, { a: MacroSystem; b: MacroSystem; w: number }>();
            const addPair = (a: MacroSystem, b: MacroSystem, w = 1) => {
              if (a.id === b.id) return;
              const key = a.id < b.id ? `${a.id}|${b.id}` : `${b.id}|${a.id}`;
              const cur = pairWeights.get(key);
              if (cur) cur.w += w;
              else pairWeights.set(key, { a, b, w });
            };
            for (const e of edges) {
              const sa = sysOfNode.get(e.source);
              const sb = sysOfNode.get(e.target);
              if (sa && sb) addPair(sa, sb, 1);
            }
            for (const br of bridges) {
              for (let i = 0; i < br.suns.length; i += 1) {
                for (let j = i + 1; j < br.suns.length; j += 1) {
                  addPair(sysBySunId.get(br.suns[i]!)!, sysBySunId.get(br.suns[j]!)!, 2);
                }
              }
            }
            const macroLinks: MacroLink[] = [...pairWeights.values()].map(({ a, b, w }) => ({
              source: a, target: b, distance: a.radius + b.radius + sysGap + 10, strength: Math.min(0.28, 0.08 + w * 0.03),
            }));
            macroStepper = createMacroStepper(systems, 120, [
              forceLink<MacroSystem, MacroLink>(macroLinks).distance((l) => l.distance).strength((l) => l.strength),
              forceCollide<MacroSystem>().radius((s) => s.radius + sysGap / 2).iterations(6),
              forceX<MacroSystem>(cx).strength(isWide ? 0.025 : 0.24),
              forceY<MacroSystem>(cy).strength(isWide ? 0.24 : 0.025),
            ]);
            phase = 'macro';
            if (nowMs() - t0 >= maxSliceMs) return false;
          } else {
            phase = 'finish';
          }
        } else if (phase === 'macro') {
          while (macroStepper && macroTick < 120) {
            macroStepper.tick(1);
            macroTick += 1;
            if (macroTick < 120 && nowMs() - t0 >= maxSliceMs) return false;
          }
          separateSystems(systems, sysGap);
          phase = 'finish';
          if (nowMs() - t0 >= maxSliceMs) return false;
        } else if (phase === 'finish') {
          for (const sys of systems) {
            for (const m of sys.members) {
              m.x += sys.x;
              m.y += sys.y;
            }
          }
          const placedNodes = nodes.filter((n) => !bridges.some((b) => b.node.id === n.id) && n.degree > 0);
          for (const br of bridges) {
            const linked = br.suns.map((sid) => sysBySunId.get(sid)!);
            br.node.x = linked.reduce((s, sy) => s + sy.x, 0) / linked.length + signedNoise(br.node.id, 3) * 14;
            br.node.y = linked.reduce((s, sy) => s + sy.y, 0) / linked.length + signedNoise(br.node.id, 8) * 14;
            for (let it = 0; it < 20; it += 1) {
              let moved = false;
              for (const other of placedNodes) {
                const dx = br.node.x - other.x;
                const dy = br.node.y - other.y;
                const d = Math.hypot(dx, dy) || 1;
                const need = br.node.radius + other.radius + 18;
                if (d < need) {
                  moved = true;
                  br.node.x += (dx / d) * (need - d + 1);
                  br.node.y += (dy / d) * (need - d + 1);
                }
              }
              if (!moved) break;
            }
            placedNodes.push(br.node);
          }
          placeOrphansAroundRim(nodes, width, height);
          ensureScreenPlanetGap(nodes, systems, sunIds, width, height, compact, pad);
          clearSunTitleCorridors(nodes, systems, sunIds, width, height, compact, pad);
          phase = 'done';
        }
      }
      return true;
    },
    getTicks: () => (macroTick > 0 ? macroTick : 1),
  };
}

/** Run the full deterministic solar-system layout synchronously (zero timers). */
export function layoutNotes(
  notes: readonly MapNoteInput[],
  width: number,
  height: number,
  options: { ticks?: number; priorPlaces?: ReadonlyMap<string, { x: number; y: number }>; pad?: { top: number; right: number; bottom: number; left: number } } = {},
): MapLayoutResult {
  const runner = createSlicedLayout(notes, width, height, options);
  let res = runner.step(Infinity);
  while (!res.done) res = runner.step(Infinity);
  return { nodes: runner.nodes, edges: runner.edges, transform: res.transform, ticksRun: res.ticksRun };
}

/** Sliced layout runner honoring `maxSliceMs` (default 8 ms) with bit-identical output to `layoutNotes`. */
export function createSlicedLayout(
  notes: readonly MapNoteInput[],
  width: number,
  height: number,
  options: { ticks?: number; priorPlaces?: ReadonlyMap<string, { x: number; y: number }>; pad?: { top: number; right: number; bottom: number; left: number } } = {},
) {
  const compact = width < 500;
  const { sorted, edges, degrees, maxDegree } = buildMapGraph(notes);
  const nodes = initialNodes(sorted, degrees, maxDegree, width, height, compact, options.priorPlaces);
  const stepper = nodes.length > 0 ? prepareSolarSystemRunner(nodes, edges, width, height, compact, options.pad) : null;
  let done = nodes.length === 0;
  return {
    nodes,
    edges,
    step(maxSliceMs = 8): { done: boolean; ticksRun: number; transform: MapTransform } {
      if (!done && stepper) {
        done = stepper.step(Math.max(0.5, maxSliceMs));
      }
      return {
        done,
        ticksRun: stepper ? stepper.getTicks() : 0,
        transform: fitBoundsTransform(nodes, width, height, options.pad),
      };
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
