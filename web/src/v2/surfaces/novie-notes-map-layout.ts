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

/** Deterministic 32-bit FNV-1a hash used for seed positions (never Math.random). */
export function seedFromId(id: string): number {
  let h = 0x811c9dc5;
  for (let i = 0; i < id.length; i += 1) {
    h ^= id.charCodeAt(i);
    h = Math.imul(h, 0x01000193);
  }
  return h >>> 0;
}

/** Planet radius scales gently with square root of link count (both directions). */
export function planetRadius(degree: number): number {
  const d = Math.max(0, degree);
  return Math.round((5.2 + Math.min(13.5, 2.75 * Math.sqrt(d))) * 10) / 10;
}

/** Build deduplicated undirected edges ONLY where a real link exists between known notes. */
export function buildMapGraph(notes: readonly MapNoteInput[]): {
  sorted: MapNoteInput[];
  edges: MapEdge[];
  degrees: number[];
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
  return { sorted, edges, degrees };
}

function initialNodes(
  sorted: readonly MapNoteInput[],
  degrees: readonly number[],
  width: number,
  height: number,
  priorPlaces?: ReadonlyMap<string, { x: number; y: number }>,
): MapNode[] {
  const n = sorted.length;
  const cx = width / 2;
  const cy = height / 2;
  const spread = Math.min(width, height) * (n <= 24 ? 0.34 : 0.48);
  const aspectX = width > height ? Math.min(1.55, width / Math.max(1, height)) : 1;
  const aspectY = height > width ? Math.min(1.45, height / Math.max(1, width)) : 1;
  const golden = 2.399963229728653;

  return sorted.map((note, idx) => {
    const deg = degrees[idx] ?? 0;
    const radius = planetRadius(deg);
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
    // Distribute deterministically on a golden-angle phyllotaxis spiral seeded by note id.
    const slot = ((seed % 997) / 997) * 0.65 + (idx / Math.max(1, n)) * 0.35;
    const angle = idx * golden + (seed % 360) * (Math.PI / 180) * 0.12;
    const r = Math.sqrt(Math.max(0.02, slot)) * spread;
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

function createSimulation(nodes: MapNode[], edges: readonly MapEdge[], width: number, height: number, ticks: number) {
  const n = nodes.length;
  const sparse = n <= 28;
  const cx = width / 2;
  const cy = height / 2;

  const forceLinks: ForceLink[] = edges.map((e) => {
    const s = nodes[e.sourceIdx]!;
    const t = nodes[e.targetIdx]!;
    const minDeg = Math.max(1, Math.min(s.degree, t.degree));
    const maxDeg = Math.max(1, Math.max(s.degree, t.degree));
    const baseGap = sparse ? 74 : 44;
    const distance = baseGap + s.radius + t.radius + Math.sqrt(maxDeg) * (sparse ? 14 : 9);
    const strength = sparse ? 0.28 / Math.pow(minDeg, 0.35) : 0.2 / Math.pow(minDeg, 0.45);
    return { source: s, target: t, distance, strength };
  });

  // Gentle aspect-weighted centering keeps both portrait (393x844) and landscape (1280x720) balanced.
  const isWide = width >= height;
  const xPull = isWide ? 0.042 : 0.088;
  const yPull = isWide ? 0.085 : 0.045;
  const charge = sparse ? -340 : -260;
  const collidePad = sparse ? 28 : 20;

  const sim = forceSimulation<MapNode, ForceLink>(nodes)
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
        .strength((d) => charge - d.degree * (sparse ? 28 : 18))
        .distanceMin(18)
        .distanceMax(sparse ? 900 : 620),
    )
    .force(
      'collide',
      forceCollide<MapNode>()
        .radius((d) => d.radius + collidePad)
        .iterations(2),
    )
    .force('x', forceX<MapNode>(cx).strength(xPull))
    .force('y', forceY<MapNode>(cy).strength(yPull));

  return sim;
}

/** Compute a clean initial transform fitting all nodes with comfortable margins. */
export function fitBoundsTransform(
  nodes: readonly MapNode[],
  width: number,
  height: number,
  pad = { top: 64, right: 44, bottom: 72, left: 44 },
): MapTransform {
  if (!nodes.length || width <= 0 || height <= 0) return { x: 0, y: 0, k: 1 };
  let minX = Infinity;
  let maxX = -Infinity;
  let minY = Infinity;
  let maxY = -Infinity;
  for (const n of nodes) {
    const r = n.radius + 14;
    if (n.x - r < minX) minX = n.x - r;
    if (n.x + r > maxX) maxX = n.x + r;
    if (n.y - r < minY) minY = n.y - r;
    if (n.y + r > maxY) maxY = n.y + r;
  }
  const bw = Math.max(1, maxX - minX);
  const bh = Math.max(1, maxY - minY);
  const availW = Math.max(80, width - pad.left - pad.right);
  const availH = Math.max(80, height - pad.top - pad.bottom);
  const k = Math.max(0.22, Math.min(1.35, Math.min(availW / bw, availH / bh)));
  const cx = (minX + maxX) / 2;
  const cy = (minY + maxY) / 2;
  return {
    k,
    x: pad.left + availW / 2 - cx * k,
    y: pad.top + availH / 2 - cy * k,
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
  const { sorted, edges, degrees } = buildMapGraph(notes);
  const nodes = initialNodes(sorted, degrees, width, height, options.priorPlaces);
  if (nodes.length > 0) {
    const sim = createSimulation(nodes, edges, width, height, ticks);
    sim.tick(ticks);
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
  const { sorted, edges, degrees } = buildMapGraph(notes);
  const nodes = initialNodes(sorted, degrees, width, height, options.priorPlaces);
  const sim = nodes.length > 0 ? createSimulation(nodes, edges, width, height, ticks) : null;
  let ticksRun = 0;
  return {
    nodes,
    edges,
    step(maxSliceMs = 8): { done: boolean; ticksRun: number; transform: MapTransform } {
      if (!sim || ticksRun >= ticks) {
        return { done: true, ticksRun, transform: fitBoundsTransform(nodes, width, height, options.pad) };
      }
      const start = typeof performance !== 'undefined' ? performance.now() : Date.now();
      while (ticksRun < ticks) {
        sim.tick(1);
        ticksRun += 1;
        const now = typeof performance !== 'undefined' ? performance.now() : Date.now();
        if (now - start >= maxSliceMs) break;
      }
      return {
        done: ticksRun >= ticks,
        ticksRun,
        transform: fitBoundsTransform(nodes, width, height, options.pad),
      };
    },
  };
}
