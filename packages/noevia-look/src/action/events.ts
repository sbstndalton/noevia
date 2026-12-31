// Shared action -> movement event contract (ACTION-MOVEMENT.md §5).
// Carries public kind/state/who only — never prompts, file paths, URLs, task titles, or private content.

export const ACTION_KINDS = [
  'thinking',
  'ranking',
  'reading',
  'searching',
  'writing',
  'drawing',
  'code',
  'testing',
  'tool',
  'listening',
  'speaking',
  'handing',
  'back',
  'helping',
] as const;

export type ActionKind = (typeof ACTION_KINDS)[number];

export const ACTION_STATES = [
  'working',
  'needs_you',
  'ready',
  'done',
  'stopping',
  'stopped',
  'failed',
  'unknown',
] as const;

export type ActionState = (typeof ACTION_STATES)[number];

export interface ActionEvent {
  readonly run: string;
  readonly task?: string;
  /** Epoch milliseconds when the event was emitted; older than ACTION_STALE_MS is treated as unknown. */
  readonly at: number;
  /** Public action kind; unknown values fall back to the quiet picture without throwing. */
  readonly kind: string;
  readonly state: ActionState;
  /** Public model or helper name only; never a path, URL, or task text. */
  readonly who?: string;
  /** Monotonic per-run sequence number. */
  readonly n?: number;
}

/** Events older than 15 s are stale and never drive active motion as if they were current. */
export const ACTION_STALE_MS = 15_000;

const KIND_SET: ReadonlySet<string> = new Set(ACTION_KINDS);
const STATE_SET: ReadonlySet<string> = new Set(ACTION_STATES);
const UNSAFE_WHO_RE = /(?:https?:\/\/|file:\/\/|[\\/@]|[\x00-\x1f\x7f])/i;
const MAX_WHO_LEN = 64;

export const isKnownActionKind = (kind: string): kind is ActionKind => KIND_SET.has(kind);
export const isActionState = (state: string): state is ActionState => STATE_SET.has(state);

export function isActionStale(ev: Pick<ActionEvent, 'at'>, now: number): boolean {
  if (!Number.isFinite(ev.at) || !Number.isFinite(now)) return true;
  return now - ev.at > ACTION_STALE_MS;
}

/** Rejects URLs, file paths, `@` handles, ASCII control chars, or oversized labels in `who`. */
export function isSafeWho(who: string): boolean {
  const trimmed = who.trim();
  return trimmed.length > 0 && trimmed.length <= MAX_WHO_LEN && !UNSAFE_WHO_RE.test(who);
}

/**
 * Validates and normalizes an incoming ActionEvent without throwing.
 * Returns null if required fields are invalid; strips unsafe `who` values and marks stale events `unknown`.
 */
export function sanitizeActionEvent(raw: unknown, now: number): ActionEvent | null {
  if (!raw || typeof raw !== 'object' || Array.isArray(raw)) return null;
  const r = raw as Record<string, unknown>;
  if (typeof r.run !== 'string' || r.run.trim() === '') return null;
  if (typeof r.at !== 'number' || !Number.isFinite(r.at)) return null;
  if (typeof r.kind !== 'string') return null;
  if (typeof r.state !== 'string' || !isActionState(r.state)) return null;
  const state: ActionState = isActionStale({ at: r.at }, now) ? 'unknown' : r.state;
  const task = typeof r.task === 'string' && r.task.trim() !== '' ? r.task : undefined;
  const who = typeof r.who === 'string' && isSafeWho(r.who) ? r.who.trim() : undefined;
  const n = typeof r.n === 'number' && Number.isInteger(r.n) && r.n >= 0 ? r.n : undefined;
  return {
    run: r.run,
    ...(task !== undefined ? { task } : {}),
    at: r.at,
    kind: r.kind,
    state,
    ...(who !== undefined ? { who } : {}),
    ...(n !== undefined ? { n } : {}),
  };
}

/** Rejects out-of-order duplicates within the same run when sequence numbers are present. */
export function shouldAcceptEvent(prev: ActionEvent | null, next: ActionEvent): boolean {
  if (!prev || prev.run !== next.run) return true;
  if (prev.n !== undefined && next.n !== undefined) return next.n > prev.n;
  return next.at >= prev.at;
}
