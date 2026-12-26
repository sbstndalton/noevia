// Deterministic d3-force layout for "Her notes" map (`NovieNotesMap.tsx`).
// Pure module (no React, no DOM, no Math.random): same notes always produce the same places.
import { forceCollide, forceLink, forceManyBody, forceSimulation, forceX, forceY, type SimulationLinkDatum, type SimulationNodeDatum } from 'd3-force';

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
 * - Phone (< 500 px wide): 3 px (no links) up to 20 px (most linked)
 */
export function planetRadius(degree: number, maxDegree = 12, compact = false): number {
  const minR = compact ? 3 : 4;
  const maxR = compact ? 20 : 26;
  const d = Math.max(0, degree);
  if (d === 0) return minR;
  const denom = Math.max(1, maxDegree);
  const t = Math.min(1, Math.sqrt(d / denom));
  return Math.round((minR + t * (maxR - minR)) * 10) / 10;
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

/** Custom deterministic force pushing major hubs farther apart so separate solar systems breathe. */
function forceHubSeparation(nodes: MapNode[], minDist: number, strength: number) {
  const hubs = nodes.filter((n) => n.degree >= 5);
  return (alpha: number) => {
    for (let i = 0; i < hubs.length; i += 1) {
      const a = hubs[i]!;
      for (let j = i + 1; j < hubs.length; j += 1) {
        const b = hubs[j]!;
        let dx = b.x - a.x;
        let dy = b.y - a.y;
        let dist = Math.hypot(dx, dy);
        if (dist < 0.01) {
          dx = 1;
          dy = 0;
          dist = 1;
        }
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
  const spread = Math.min(width, height) * (n <= 24 ? 0.36 : 0.44);
  const aspectX = width > height ? Math.min(1.75, width / Math.max(1, height)) : 1;
  const aspectY = height > width ? Math.min(1.65, height / Math.max(1, width)) : 1;
  const golden = 2.399963229728653;

  return sorted.map((note, idx) => {
    const deg = degrees[idx] ?? 0;
    const radius = planetRadius(deg, maxDegree, compact);
    const prior = priorPlaces?.get(note.id);
    if (prior) {
      return {
        id: note.id,
        title: note.title,
        kind: note.kind || 'none',
        line: note.line,
        replaced: Boolean(note.replaced_by),
        degree: deg,
        radius,
        x: prior.x,
        y: prior.y,
        vx: 0,
        vy: 0,
      };
    }
    const seed = seedFromId(note.id);
    const slot = ((seed % 997) / 997) * 0.65 + (idx / Math.max(1, n)) * 0.35;
    const angle = idx * golden + (seed % 360) * (Math.PI / 180) * 0.14;
    const r = Math.sqrt(Math.max(0.03, slot)) * spread;
    return {
      id: note.id,
      title: note.title,
      kind: note.kind || 'none',
      line: note.line,
      replaced: Boolean(note.replaced_by),
      degree: deg,
      radius,
      x: cx + Math.cos(angle) * r * aspectX,
      y: cy + Math.sin(angle) * r * aspectY,
      vx: 0,
      vy: 0,
    };
  });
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
    // Intra-group links pull moons smoothly around their sun; inter-hub bridges stay long and relaxed.
    const isBridge = s.degree >= 5 && t.degree >= 5;
    const distance = isBridge
      ? (compact ? 115 : 175) + s.radius + t.radius
      : sparse
        ? (compact ? 42 : 68) + s.radius + t.radius + Math.sqrt(maxDeg) * 5
        : (compact ? 34 : 46) + s.radius + t.radius + Math.sqrt(maxDeg) * 4.5;
    const strength = isBridge
      ? 0.08
      : sparse
        ? 0.34 / Math.pow(minDeg, 0.32)
        : 0.32 / Math.pow(minDeg, 0.36);
    forceLinks.push({ source: s, target: t, distance, strength });
  }

  // Spread across the viewport's aspect ratio so systems fill up to the margin.
  const isWide = width >= height;
  const xPull = isWide ? 0.032 : 0.095;
  const yPull = isWide ? 0.095 : 0.032;
  const charge = sparse ? (compact ? -220 : -340) : (compact ? -145 : -230);
  const collidePad = sparse ? (compact ? 20 : 28) : (compact ? 12 : 16);
  const hubGap = sparse ? 110 : compact ? 95 : 150;

  const sim = forceSimulation<MapNode, ForceLink>(connected)
    .stop()
    .alpha(1)
    .alphaDecay(1 - Math.pow(0.001, 1 / Math.max(1, ticks)))
    .velocityDecay(0.38)
    .force(
      'link',
      forceLink<MapNode, ForceLink>(forceLinks)
        .distance((l) => l.distance)
        .strength((l) => l.strength),
    )
    .force(
      'charge',
      forceManyBody<MapNode>()
        .strength((d) => charge - d.degree * (sparse ? 22 : 14))
        .distanceMin(16)
        .distanceMax(sparse ? 900 : 620),
    )
    .force(
      'collide',
      forceCollide<MapNode>()
        .radius((d) => d.radius + collidePad)
        .iterations(3),
    )
    .force('hubs', forceHubSeparation(connected, hubGap, sparse ? 18 : 26))
    .force('x', forceX<MapNode>(cx).strength(xPull))
    .force('y', forceY<MapNode>(cy).strength(yPull));

  return sim;
}

/** Place unlinked notes evenly and quietly on a loose ring around the connected systems. */
function placeOrphansAroundRim(nodes: MapNode[]) {
  const orphans = nodes
    .filter((n) => n.degree === 0)
    .sort((a, b) => (seedFromId(a.id) - seedFromId(b.id)) || (a.id < b.id ? -1 : 1));
  if (!orphans.length) return;
  const connected = nodes.filter((n) => n.degree > 0);
  if (!connected.length) {
    // All notes isolated: gentle even phyllotaxis disk.
    const golden = 2.399963229728653;
    orphans.forEach((n, i) => {
      const r = 42 * Math.sqrt(i + 1);
      n.x = Math.cos(i * golden) * r;
      n.y = Math.sin(i * golden) * r;
    });
    return;
  }
  let minX = Infinity;
  let maxX = -Infinity;
  let minY = Infinity;
  let maxY = -Infinity;
  for (const n of connected) {
    if (n.x - n.radius < minX) minX = n.x - n.radius;
    if (n.x + n.radius > maxX) maxX = n.x + n.radius;
    if (n.y - n.radius < minY) minY = n.y - n.radius;
    if (n.y + n.radius > maxY) maxY = n.y + n.radius;
  }
  const cx = (minX + maxX) / 2;
  const cy = (minY + maxY) / 2;
  const rx = Math.max(80, (maxX - minX) / 2) + 46;
  const ry = Math.max(80, (maxY - minY) / 2) + 42;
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
  const p = pad ?? { top: m + 8, right: m, bottom: m + 6, left: m };
  let minX = Infinity;
  let maxX = -Infinity;
  let minY = Infinity;
  let maxY = -Infinity;
  for (const n of nodes) {
    const r = n.radius + 10;
    if (n.x - r < minX) minX = n.x - r;
    if (n.x + r > maxX) maxX = n.x + r;
    if (n.y - r < minY) minY = n.y - r;
    if (n.y + r > maxY) maxY = n.y + r;
  }
  const bw = Math.max(1, maxX - minX);
  const bh = Math.max(1, maxY - minY);
  const availW = Math.max(80, width - p.left - p.right);
  const availH = Math.max(80, height - p.top - p.bottom);
  const k = Math.max(0.25, Math.min(1.55, Math.min(availW / bw, availH / bh)));
  const cx = (minX + maxX) / 2;
  const cy = (minY + maxY) / 2;
  return {
    k,
    x: p.left + availW / 2 - cx * k,
    y: p.top + availH / 2 - cy * k,
  };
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
    placeOrphansAroundRim(nodes);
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
        if (!orphansPlaced) { placeOrphansAroundRim(nodes); orphansPlaced = true; }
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
      if (done && !orphansPlaced) { placeOrphansAroundRim(nodes); orphansPlaced = true; }
      return {
        done,
        ticksRun,
        transform: fitBoundsTransform(nodes, width, height, options.pad),
      };
    },
  };
}
