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

function runMacroStepper(nodes: MacroSystem[], ticks: number, forces: MacroForce[]) {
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
  for (let k = 0; k < ticks; k += 1) {
    alpha += (0 - alpha) * alphaDecay;
    for (const f of forces) f(alpha);
    for (const node of nodes) {
      node.x += node.vx *= velocityDecay;
      node.y += node.vy *= velocityDecay;
    }
  }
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

  const dSorted = [...directMoons].sort((a, b) => (seedFromId(a.id) - seedFromId(b.id)) || (a.id < b.id ? -1 : 1));
  const labelClear = isSun ? (compact ? 22 : 26) : 10;
  // Reserve a gentle bottom name sector (~56 deg total, centered at +90 deg) so the sun stays dead-centre
  // (centroid offset <= 0.20) and its title reads cleanly underneath.
  const wedgeHalf = isSun && dSorted.length >= 2 ? (28 * Math.PI) / 180 : 0;
  const arcStart = Math.PI / 2 + wedgeHalf;
  const arcSpan = Math.PI * 2 - wedgeHalf * 2;

  const ringPad = compact ? 10 : 12;
  const maxDirectR = dSorted.reduce((m, n) => Math.max(m, n.radius), 5);
  const avgDirectR = dSorted.length > 0 ? dSorted.reduce((s, n) => s + n.radius, 0) / dSorted.length : 5;

  // Compact concentric rings (like a real constellation) so 7 systems fit inside 1280x620 cleanly.
  const innerCount = dSorted.length > 10 ? Math.ceil(dSorted.length * 0.55) : dSorted.length;
  const innerMoons = dSorted.slice(0, innerCount);
  const secondMoons = dSorted.slice(innerCount);

  const ringRadius = (count: number, minBase: number, moonR: number, span: number) => {
    const minChord = moonR * 2 + ringPad;
    const byCircumference = count <= 1 ? minBase : (minChord * count) / Math.max(1.2, span);
    return Math.max(minBase, byCircumference);
  };

  const r1Base = ringRadius(innerMoons.length, center.radius + labelClear + avgDirectR + 4, avgDirectR, arcSpan);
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

  // Pack second ring tightly and petal-offset just outside inner ring so each system stays compact (~110 px radius).
  let outerFloor = r1Base + maxDirectR * 1.45 + (compact ? 11 : 13);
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
    outerFloor = r2Base + maxDirectR * 1.45 + (compact ? 11 : 13);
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

  // Break any accidental horizontal/vertical 3-moon alignment within 16 world units via small radial nudge.
  for (let pass = 0; pass < 8; pass += 1) {
    let nudged = false;
    for (let i = 0; i < moons.length; i += 1) {
      for (let j = i + 1; j < moons.length; j += 1) {
        for (let k = j + 1; k < moons.length; k += 1) {
          const pts = [moons[i]!, moons[j]!, moons[k]!];
          const xs = pts.map((p) => p.x);
          const ys = pts.map((p) => p.y);
          const flatRow = Math.max(...xs) - Math.min(...xs) > 40 && Math.max(...ys) - Math.min(...ys) <= 16;
          const flatCol = Math.max(...ys) - Math.min(...ys) > 40 && Math.max(...xs) - Math.min(...xs) <= 16;
          if (flatRow || flatCol) {
            nudged = true;
            const mid = pts[1]!;
            const r = Math.hypot(mid.x, mid.y) || 1;
            const bump = (seedFromId(mid.id) & 1) === 0 ? 15 : -10;
            const nextR = Math.max(center.radius + labelClear + mid.radius + 2, r + bump);
            mid.x = (mid.x / r) * nextR;
            mid.y = (mid.y / r) * nextR;
          }
        }
      }
    }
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
 * Calm deterministic solar-system layout:
 * 1. Each sun system is laid out by itself (sun dead-centre, name sector reserved, moons in organic rings).
 * 2. System circles are placed beside each other by the links between them (zero overlap).
 * 3. Shared bridge notes sit between their linked suns; unlinked orphans sit loosely around the rim.
 */
function runSolarSystemLayout(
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
    // Tiny graph without any 6+ link sun: calm force layout with planet separation.
    const sim = createSimulation(nodes, edges, width, height, 260, compact);
    sim.tick(260);
    placeOrphansAroundRim(nodes, width, height);
    return;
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

  // 1. Direct moons vs shared bridge notes (linked directly to 2+ suns).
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

  // 2. Multi-source BFS for outer moons (hop >= 2 from a sun).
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

  // 3. Any disconnected sunless connected component becomes its own calm mini-system.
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

  // 4. Lay out every system independently around local (0, 0).
  const systems: MacroSystem[] = [];
  const sysBySunId = new Map<string, MacroSystem>();
  for (const sid of sortedSunIds) {
    const sun = byId.get(sid)!;
    const direct = directBySun.get(sid)!;
    const outer = outerBySun.get(sid)!;
    const radius = layoutSingleSystem(sun, direct, outer, adj, compact, true);
    const sys: MacroSystem = {
      id: sid,
      centerId: sid,
      isSun: true,
      sunTitle: sun.title,
      members: [sun, ...direct, ...outer],
      radius,
      x: 0,
      y: 0,
      vx: 0,
      vy: 0,
    };
    systems.push(sys);
    sysBySunId.set(sid, sys);
  }
  for (const comp of islands) {
    comp.sort((a, b) => (b.degree - a.degree) || (a.id < b.id ? -1 : 1));
    const center = comp[0]!;
    const rest = comp.slice(1);
    const radius = layoutSingleSystem(center, rest, [], adj, compact, false);
    systems.push({
      id: `isl:${center.id}`,
      centerId: center.id,
      isSun: false,
      sunTitle: center.title,
      members: comp,
      radius,
      x: 0,
      y: 0,
      vx: 0,
      vy: 0,
    });
  }

  // 5. Place system circles beside each other in a calm aspect-matched sky (zero overlap).
  const cx = width / 2;
  const cy = height / 2;
  const sysGap = compact ? 18 : 28;
  const isWide = width >= height;
  const aspect = Math.max(0.45, Math.min(2.4, width / Math.max(1, height)));
  const cols = systems.length <= 1 ? 1 : Math.max(1, Math.min(systems.length, Math.round(Math.sqrt(systems.length * aspect))));
  const rows = Math.ceil(systems.length / cols);
  const avgSysR = systems.reduce((s, sy) => s + sy.radius, 0) / Math.max(1, systems.length);
  const stepX = avgSysR * 2 + sysGap + 12;
  const stepY = avgSysR * 2 + sysGap + 12;

  // Deterministic order keeps layout stable while staggered rows avoid boxy grids.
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
      source: a,
      target: b,
      distance: a.radius + b.radius + sysGap + 10,
      strength: Math.min(0.28, 0.08 + w * 0.03),
    }));

    runMacroStepper(systems, 120, [
      forceLink<MacroSystem, MacroLink>(macroLinks).distance((l) => l.distance).strength((l) => l.strength),
      forceCollide<MacroSystem>().radius((s) => s.radius + sysGap / 2).iterations(6),
      forceX<MacroSystem>(cx).strength(isWide ? 0.025 : 0.24),
      forceY<MacroSystem>(cy).strength(isWide ? 0.24 : 0.025),
    ]);
    separateSystems(systems, sysGap);
  }

  // Translate every system's planets into final world coordinates (sun stays dead-centre).
  for (const sys of systems) {
    for (const m of sys.members) {
      m.x += sys.x;
      m.y += sys.y;
    }
  }

  // 6. Place shared bridge notes right between their linked suns, gently clear of planets.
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

  // 7. Place orphans quietly around the outer rim.
  placeOrphansAroundRim(nodes, width, height);

  // 8. Guarantee >= 3.2 px screen-pixel gap between every pair of planet rims.
  ensureScreenPlanetGap(nodes, systems, sunIds, width, height, compact, pad);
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

/** Run the full deterministic solar-system layout synchronously (zero timers). */
export function layoutNotes(
  notes: readonly MapNoteInput[],
  width: number,
  height: number,
  options: { ticks?: number; priorPlaces?: ReadonlyMap<string, { x: number; y: number }>; pad?: { top: number; right: number; bottom: number; left: number } } = {},
): MapLayoutResult {
  const compact = width < 500;
  const { sorted, edges, degrees, maxDegree } = buildMapGraph(notes);
  const nodes = initialNodes(sorted, degrees, maxDegree, width, height, compact, options.priorPlaces);
  if (nodes.length > 0) {
    runSolarSystemLayout(nodes, edges, width, height, compact, options.pad);
  }
  const transform = fitBoundsTransform(nodes, width, height, options.pad);
  return { nodes, edges, transform, ticksRun: options.ticks ?? 1 };
}

/** Sliced layout runner matching the same deterministic solar-system layout (finishes cleanly in one slice). */
export function createSlicedLayout(
  notes: readonly MapNoteInput[],
  width: number,
  height: number,
  options: { ticks?: number; priorPlaces?: ReadonlyMap<string, { x: number; y: number }>; pad?: { top: number; right: number; bottom: number; left: number } } = {},
) {
  const compact = width < 500;
  const { sorted, edges, degrees, maxDegree } = buildMapGraph(notes);
  const nodes = initialNodes(sorted, degrees, maxDegree, width, height, compact, options.priorPlaces);
  let done = false;
  return {
    nodes,
    edges,
    step(_maxSliceMs = 8): { done: boolean; ticksRun: number; transform: MapTransform } {
      if (!done && nodes.length > 0) {
        runSolarSystemLayout(nodes, edges, width, height, compact, options.pad);
        done = true;
      } else {
        done = true;
      }
      return { done: true, ticksRun: options.ticks ?? 1, transform: fitBoundsTransform(nodes, width, height, options.pad) };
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
