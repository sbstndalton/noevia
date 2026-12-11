// The Engine page's model placement, as plain functions (no imports, same style as engine-devices-parse.ts): what GET /api/engine/placement says
// (the Backend plan's row #9), turned into what the layer strip draws. Honesty rules: a field the server left out is absent here, never guessed; a model
// whose `layers` list is missing, empty or not trustworthy has `layers: null` and the strip is simply not shown (it is never drawn from a bad list);
// anything extra the server adds is ignored. Nothing here looks at a device's or a model's name.

export type PlacementSource = 'measured' | 'estimated' | 'unknown';
/** How the per-layer map was found: 'measured' from a load log with per-layer lines, 'derived' from the offload settings, null when the server did not say. */
export type LayersSource = 'measured' | 'derived' | null;

export interface PlacementPart { deviceId: string; weightsBytes: number | null; kvBytes: number | null; computeBytes: number | null }
export interface PlacementModel {
  model: string;
  machineId: string | null;
  source: PlacementSource;
  parts: PlacementPart[];
  /** The device of each layer in order (first layer first), or null when there is no usable per-layer list. Position is the layer's number minus one. */
  layers: string[] | null;
  layersSource: LayersSource;
}
export interface PlacementReading { version: string | null; models: PlacementModel[] }

/** A model with more layers than this is not a model: the list is treated as untrustworthy (no strip) instead of being drawn. */
export const MAX_LAYERS = 4096;
/** Layers beyond this are never drawn one by one: the strip groups them into runs (and the text says "N layers"). */
export const RENDER_CAP = 512;
/** Up to this many layers each get a cell of their own; a longer list is drawn as contiguous runs per device. */
export const CELL_LIMIT = 96;
/** The strip tells at most this many devices apart (one tone and one mark each). */
export const MAX_DEVICES = 6;

const finite = (v: unknown): v is number => typeof v === 'number' && Number.isFinite(v);
const nonNegative = (v: unknown): number | null => (finite(v) && v >= 0 ? v : null);
const text = (v: unknown): string | null => (typeof v === 'string' && v.trim() ? v.trim() : null);

/** The device of each layer in order, or null when the list cannot be trusted. Entries may come in any order; they are sorted by `i`. An exact repeat of
 *  an entry is merged; anything else wrong (a layer number that is negative, fractional, not a number or missing, no device, one layer on two different
 *  devices, a hole in the numbering, a list that does not start at layer 0 or 1, more than MAX_LAYERS) makes the whole list untrustworthy: no strip. */
export function parseLayers(raw: unknown): string[] | null {
  if (!Array.isArray(raw) || raw.length === 0 || raw.length > MAX_LAYERS) return null;
  const byIndex = new Map<number, string>();
  for (const item of raw) {
    if (!item || typeof item !== 'object') return null;
    const e = item as Record<string, unknown>;
    const i = e.i;
    const device = text(e.deviceId);
    if (!finite(i) || !Number.isInteger(i) || i < 0 || device == null) return null;
    const had = byIndex.get(i);
    if (had !== undefined && had !== device) return null;
    byIndex.set(i, device);
  }
  const keys = [...byIndex.keys()].sort((a, b) => a - b);
  if (keys[0] !== 0 && keys[0] !== 1) return null;
  for (let k = 1; k < keys.length; k += 1) if (keys[k] !== keys[k - 1] + 1) return null;
  return keys.map((k) => byIndex.get(k) as string);
}

function parsePart(raw: unknown): PlacementPart | null {
  if (!raw || typeof raw !== 'object') return null;
  const p = raw as Record<string, unknown>;
  const deviceId = text(p.deviceId);
  return deviceId ? { deviceId, weightsBytes: nonNegative(p.weightsBytes), kvBytes: nonNegative(p.kvBytes), computeBytes: nonNegative(p.computeBytes) } : null;
}

function parseModel(raw: unknown): PlacementModel | null {
  if (!raw || typeof raw !== 'object') return null;
  const m = raw as Record<string, unknown>;
  const model = text(m.model);
  if (!model) return null;
  const source: PlacementSource = m.source === 'measured' || m.source === 'estimated' ? m.source : 'unknown';
  const parts = (Array.isArray(m.parts) ? m.parts : []).map(parsePart).filter((p): p is PlacementPart => p !== null);
  const layersSource: LayersSource = m.layersSource === 'measured' || m.layersSource === 'derived' ? m.layersSource : null;
  return { model, machineId: text(m.machineId), source, parts, layers: parseLayers(m.layers), layersSource };
}

/** Null when the answer is not the placement shape at all (no `models` list). Models without a usable name are dropped. */
export function parsePlacement(raw: unknown): PlacementReading | null {
  if (!raw || typeof raw !== 'object') return null;
  const r = raw as Record<string, unknown>;
  if (!Array.isArray(r.models)) return null;
  return { version: text(r.version), models: r.models.map(parseModel).filter((m): m is PlacementModel => m !== null) };
}

/** The placement of one model on one machine, when the reading has it. A placement sent without a machine id is found only by asking for null (the engine's card does). */
export function placementFor(reading: PlacementReading | null, machineId: string | null, model: string): PlacementModel | null {
  return reading?.models.find((m) => m.model === model && m.machineId === machineId) ?? null;
}

// ---------- What the strip draws ----------

/** A stretch of neighbouring layers on one device. `from` and `to` are layer NUMBERS (1-based, both included); `count` is how many layers it holds. */
export interface LayerRun { device: string; from: number; to: number; count: number }

/** Neighbouring layers on the same device, in order. */
export function layerRuns(layers: readonly string[]): LayerRun[] {
  const runs: LayerRun[] = [];
  layers.forEach((device, index) => {
    const last = runs[runs.length - 1];
    if (last && last.device === device) { last.to = index + 1; last.count += 1; } else runs.push({ device, from: index + 1, to: index + 1, count: 1 });
  });
  return runs;
}

/** The devices in the order their first layer comes. */
export function layerDevices(layers: readonly string[]): string[] {
  return [...new Set(layers)];
}

export interface DeviceShare { device: string; count: number; /** 0 to 100 */ pct: number }
/** Each device's number of layers and share of all of them, in the order their first layer comes. */
export function deviceShares(layers: readonly string[]): DeviceShare[] {
  const counts = new Map<string, number>();
  for (const d of layers) counts.set(d, (counts.get(d) ?? 0) + 1);
  return [...counts].map(([device, count]) => ({ device, count, pct: (count / layers.length) * 100 }));
}

/** How the strip is drawn. `cells`: one cell per layer. `runs`: one block per run (a long model). `text`: no drawing at all, only the words (more
 *  devices than the strip can tell apart, or more runs than can be drawn); null when there is nothing to show. */
export type StripMode = 'cells' | 'runs' | 'text';
export function stripMode(layers: readonly string[] | null): StripMode | null {
  if (!layers || layers.length === 0) return null;
  if (layerDevices(layers).length > MAX_DEVICES || layerRuns(layers).length > RENDER_CAP) return 'text';
  return layers.length <= CELL_LIMIT ? 'cells' : 'runs';
}

/** The steps a token flow takes: at most `maxSteps`, each covering `stride` neighbouring layers (a long model is stepped through in strides so the
 *  whole flow still takes the same time). The last step always reaches the last layer. */
export function flowSteps(total: number, maxSteps = 48): { steps: number; stride: number } {
  if (!(total > 0)) return { steps: 0, stride: 1 };
  const stride = Math.max(1, Math.ceil(total / Math.max(1, maxSteps)));
  return { steps: Math.ceil(total / stride), stride };
}
