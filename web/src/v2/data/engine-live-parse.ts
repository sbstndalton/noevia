// The Engine page's Live section, as plain functions (no imports, same style as autotune-parse.ts): what the server's existing routes say, turned into
// what the screen draws. Honesty rules: a number the server did not send is `null` (shown as "not measured"), never 0 and never guessed; a number
// worked out here from other numbers (model file sizes) is marked `estimate`. A role chip comes from what the server reports for a role or from
// its explicit system flag, never from a model's name.

export type ChipId = 'fast' | 'smart' | 'code' | 'creative' | 'vision' | 'embedding' | 'reranker' | 'decision' | 'system';
/** The order chips are shown in. */
export const CHIP_ORDER: readonly ChipId[] = ['fast', 'smart', 'code', 'creative', 'vision', 'embedding', 'reranker', 'decision', 'system'];

const GIB_PER_GB = 1e9 / 1073741824;
const finite = (v: unknown): v is number => typeof v === 'number' && Number.isFinite(v);
const num = (v: unknown): number | null => (finite(v) ? v : null);

// ---------- /api/stats ----------

export interface StatsReading {
  up: boolean;
  tokPerSec: number | null;
  firstTokenSec: number | null;
  requests: number | null;
  /** Memory the engine's GPU reports in use, in GiB (the server says GB; converted here). Null when the server could not read it. */
  vramGib: number | null;
}

export function parseStats(raw: unknown): StatsReading | null {
  if (!raw || typeof raw !== 'object') return null;
  const r = raw as Record<string, unknown>;
  if (typeof r.up !== 'boolean') return null;
  const vram = num(r.vramGb);
  return { up: r.up, tokPerSec: num(r.tokensPerSecond), firstTokenSec: num(r.timeToFirstToken), requests: num(r.requestCount), vramGib: vram == null ? null : vram * GIB_PER_GB };
}

// ---------- The readings behind the sparkline ----------

/** One speed reading and the time it was taken (ms). `value` is null when the server was up but measured nothing. A tick that failed, or was skipped
 *  because the tab was hidden, adds no point at all: the time between two points is what shows as a gap. */
export interface SparkPoint { at: number; value: number | null }
/** Fewer measured points than this draw no line at all (a blip says nothing); the screen says it is collecting readings instead. */
export const SPARK_MIN_POINTS = 4;

/** Appends a reading taken at `at` and drops the ones older than `windowMs` before it. Returns a new array. */
export function pushReading(buffer: readonly SparkPoint[], at: number, value: number | null, windowMs: number): SparkPoint[] {
  const next = [...buffer, { at, value }];
  const from = at - windowMs;
  let i = 0;
  while (i < next.length - 1 && next[i].at < from) i += 1;
  return i > 0 ? next.slice(i) : next;
}

/** How many of the points carry a measured number. */
export const measuredCount = (points: readonly SparkPoint[]): number => points.filter((p) => finite(p.value)).length;

/** Is there enough to draw a line: at least `minPoints` measured readings that together span at least `minSpanMs` (four readings a few seconds apart
 *  would be a blip hugging the right edge of a five-minute chart). */
export function sparkReady(points: readonly SparkPoint[], minPoints = SPARK_MIN_POINTS, minSpanMs = 0): boolean {
  const real = points.filter((p) => finite(p.value));
  return real.length >= minPoints && real[real.length - 1].at - real[0].at >= minSpanMs;
}

export interface SparkSummary { latest: number | null; min: number; max: number }
/** The latest, lowest and highest of the readings that were measured; null when there are none. */
export function summariseReadings(points: readonly SparkPoint[]): SparkSummary | null {
  const real = points.map((p) => p.value).filter(finite);
  if (real.length === 0) return null;
  const last = points.length ? points[points.length - 1].value : null;
  return { latest: finite(last) ? last : null, min: Math.min(...real), max: Math.max(...real) };
}

/** Polyline point lists for an svg: one list per unbroken run of measured readings. A reading with no number, or a stretch longer than `gapMs`
 *  between two readings (a failed or hidden-tab tick), ends the run, so the line leaves a gap instead of a made-up stretch. x is the time: the newest
 *  reading sits at the right edge and `windowMs` fills the width, so a young buffer grows in from the right. Fewer than `minPoints` measured
 *  readings, or readings spanning less than `minSpanMs`, give no line (nothing worth drawing yet). y is flipped so a bigger number is higher. */
export function sparkRuns(points: readonly SparkPoint[], windowMs: number, gapMs: number, width: number, height: number, pad = 2, minPoints = SPARK_MIN_POINTS, minSpanMs = 0): string[] {
  if (!sparkReady(points, minPoints, minSpanMs) || !(windowMs > 0)) return [];
  const real = points.map((p) => p.value).filter(finite);
  const lo = Math.min(...real), hi = Math.max(...real);
  const span = hi - lo || 1;
  const newest = points[points.length - 1].at;
  const runs: string[] = [];
  let current: string[] = [];
  let previous: SparkPoint | null = null;
  const flush = () => { if (current.length) { runs.push(current.join(' ')); current = []; } };
  for (const p of points) {
    if (!finite(p.value)) { flush(); previous = null; continue; }
    if (previous && p.at - previous.at > gapMs) flush();
    const x = pad + (1 - (newest - p.at) / windowMs) * (width - pad * 2);
    const y = hi === lo ? height / 2 : pad + (1 - (p.value - lo) / span) * (height - pad * 2);
    current.push(`${x.toFixed(1)},${y.toFixed(1)}`);
    previous = p;
  }
  flush();
  return runs;
}

// ---------- Machines, models and role chips ----------

export interface LiveModel { name: string; sizeGB: number | null; /** Holding its weights in memory now (loaded and not asleep). */ resident: boolean; /** The server's own system-model flag. */ system: boolean }
export interface LiveMachine { id: string; builtIn?: boolean; kind?: 'server' | 'engine'; engineHost?: boolean; roles?: string[]; name: string | null }
export interface LiveService { id: string; machine: string; model?: string | null }
export type LiveRoles = Partial<Record<'fast' | 'smart' | 'vision' | 'code' | 'creative', string | null | undefined>>;
export type LiveAssigned = Partial<Record<'embedding' | 'reranker' | 'decision' | 'sensitivity', string | null | undefined>>;
export type LiveHealth = 'up' | 'down' | 'unreachable' | 'idle' | 'unknown';

/** `resident` is null when the model is not in this server's installed list (a model on another machine): loaded or not is then not known here. */
export interface LiveEntry { name: string; chips: ChipId[]; resident: boolean | null; sizeGB: number | null }
export interface LiveCard { id: string; name: string | null; builtIn: boolean; kind?: 'server' | 'engine'; engineHost?: boolean; roles?: string[]; isEngine: boolean; health: LiveHealth; entries: LiveEntry[] }

const SERVICE_CHIP: Record<string, ChipId> = { chatFast: 'fast', chatSmart: 'smart', chatCode: 'code', chatCreative: 'creative', vision: 'vision', embedding: 'embedding', reranker: 'reranker', decision: 'decision', sensitivity: 'decision' };

/** The model the engine of the machine this server runs on uses for a service that names none (the roles and assignments the server reports). */
function localModelFor(service: string, roles: LiveRoles | null, assigned: LiveAssigned): string | null {
  const pick = (v: string | null | undefined) => (typeof v === 'string' && v ? v : null);
  switch (service) {
    case 'chatFast': return pick(roles?.fast);
    case 'chatSmart': return pick(roles?.smart);
    case 'chatCode': return pick(roles?.code);
    case 'chatCreative': return pick(roles?.creative);
    case 'vision': return pick(roles?.vision);
    case 'embedding': return pick(assigned.embedding);
    case 'reranker': return pick(assigned.reranker);
    case 'decision': return pick(assigned.decision);
    case 'sensitivity': return pick(assigned.sensitivity) ?? pick(assigned.decision);
    default: return null;
  }
}

const healthOf = (v: unknown): LiveHealth => (v === 'up' || v === 'down' || v === 'unreachable' || v === 'idle' ? v : 'unknown');

function isEngineHostMachine(m: LiveMachine): boolean {
  if (m.kind === 'server' || m.id === 'web') return false;
  if (m.engineHost === true || m.roles?.includes('engine') || (m.id === 'engine' && m.builtIn === true)) return true;
  return m.builtIn === true;
}

/** One card per machine. A machine lists the models its services use (with the chip for each role) and, for the machine this server runs on, the
 *  models loaded now. The system chip is the server's flag on the installed row, found by the model's name; a name alone never makes one. */
export function buildCards(input: { machines: readonly LiveMachine[]; services: readonly LiveService[]; health?: Record<string, string> | null; roles: LiveRoles | null; assigned: LiveAssigned; installed: readonly LiveModel[] }): LiveCard[] {
  const byName = new Map(input.installed.map((m) => [m.name, m] as const));
  return input.machines.map((machine) => {
    const builtIn = machine.builtIn === true;
    const isEngine = isEngineHostMachine(machine);
    const here = input.services.filter((s) => s.machine === machine.id || (isEngine && s.machine === 'local'));
    const found = new Map<string, Set<ChipId>>();
    const add = (name: string, chip?: ChipId) => { let set = found.get(name); if (!set) { set = new Set(); found.set(name, set); } if (chip) set.add(chip); };
    for (const s of here) {
      const chip = SERVICE_CHIP[s.id];
      if (!chip) continue;
      const name = typeof s.model === 'string' && s.model ? s.model : isEngine ? localModelFor(s.id, input.roles, input.assigned) : null;
      if (name) add(name, chip);
    }
    if (isEngine) {
      // What the engine host has loaded now, with the roles the server says that model holds (a role set without a machine service still counts).
      for (const m of input.installed) {
        if (!m.resident) continue;
        add(m.name);
        const roles = input.roles;
        for (const [role, chip] of [['fast', 'fast'], ['smart', 'smart'], ['code', 'code'], ['creative', 'creative'], ['vision', 'vision']] as const) if (roles?.[role] === m.name) add(m.name, chip);
        if (input.assigned.embedding === m.name) add(m.name, 'embedding');
        if (input.assigned.reranker === m.name) add(m.name, 'reranker');
        if (input.assigned.decision === m.name || input.assigned.sensitivity === m.name) add(m.name, 'decision');
      }
    }
    const entries: LiveEntry[] = [...found].map(([name, set]) => {
      const row = byName.get(name);
      if (row?.system) set.add('system');
      return { name, chips: CHIP_ORDER.filter((c) => set.has(c)), resident: row ? row.resident : null, sizeGB: row ? row.sizeGB : null };
    }).sort((a, b) => Number(b.resident === true) - Number(a.resident === true) || a.name.localeCompare(b.name));
    return {
      id: machine.id,
      name: machine.name,
      builtIn,
      ...(machine.kind ? { kind: machine.kind } : {}),
      ...(machine.engineHost !== undefined ? { engineHost: machine.engineHost } : {}),
      ...(machine.roles ? { roles: machine.roles } : {}),
      isEngine,
      health: healthOf(input.health?.[machine.id]),
      entries,
    };
  });
}

// ---------- Memory against the budget ----------

export interface MemoryBar {
  /** What the bar is scaled to, in GiB: the budget when the server has one, else the larger of the two readings. */
  totalGib: number;
  budgetGib: number | null;
  /** Estimate: the model files of what is loaded (the weights; their size on disk). */
  filesGib: number;
  /** Estimate: the engine's measured use beyond those files (cache and working memory), when the server measured the use. */
  otherGib: number | null;
  /** Measured by the server: memory in use. Null when it could not read it. */
  measuredGib: number | null;
}

/** Null when there is nothing to draw (nothing loaded and nothing measured). Sizes come in GB (the server's), results are GiB. */
export function memoryBar(input: { resident: readonly Pick<LiveModel, 'sizeGB'>[]; vramGib: number | null; budgetGib: number | null }): MemoryBar | null {
  const filesGib = input.resident.reduce((sum, m) => sum + (finite(m.sizeGB) ? m.sizeGB * GIB_PER_GB : 0), 0);
  const measuredGib = finite(input.vramGib) ? input.vramGib : null;
  const budgetGib = finite(input.budgetGib) && input.budgetGib > 0 ? input.budgetGib : null;
  if (filesGib <= 0 && measuredGib == null) return null;
  const otherGib = measuredGib == null ? null : Math.max(0, measuredGib - filesGib);
  const totalGib = budgetGib ?? Math.max(measuredGib ?? 0, filesGib);
  return { totalGib, budgetGib, filesGib, otherGib, measuredGib };
}

/** Widths in percent of the bar for the drawn segments; they never add up to more than 100. */
export function segmentWidths(bar: MemoryBar): { files: number; other: number } {
  if (!(bar.totalGib > 0)) return { files: 0, other: 0 };
  const files = Math.min(100, (bar.filesGib / bar.totalGib) * 100);
  const other = Math.min(100 - files, ((bar.otherGib ?? 0) / bar.totalGib) * 100);
  return { files, other };
}
