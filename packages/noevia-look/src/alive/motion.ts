// Prototype motion constants and pure safety/privacy helpers for /next liveliness.
// All durations, curves, and distances match the prototype (version 62, data-g=d).
// Structural match for dots/engine TaskItem so motion.ts never imports the dots engine graph.
type TaskItem = { id: string; state: 'working' | 'needs' | 'ready' };

export const ALIVE = {
  // Primary spring curve: fast departure, soft settle, zero overshoot.
  easeSpring: 'cubic-bezier(0.16, 1, 0.3, 1)',
  // Page enter curve.
  easeIn: 'cubic-bezier(0.2, 0, 0, 1)',
  // State wash pool curve.
  easePool: 'cubic-bezier(0.2, 0, 0.3, 1)',
  // FLIP glide durations (ms).
  glideMs: 340,
  shotGlideMs: 420,
  glideMinPx: 1,
  glideMaxPx: 420,
  // Arriving rows/messages/sub-views (<= 200 ms, <= 6 px per spec rule 10).
  arriveMs: 200,
  arriveDelayMs: 40,
  arriveStaggerMs: 30,
  arriveMaxY: 6,
  // Status line change (<= 200 ms, subtle 3 px rise).
  statusMs: 200,
  statusY: 3,
  // Radial state wash pool inside a task row, question card, or message box.
  poolMs: 1500,
  poolDelayMs: 650,
  // Logo light fill/opacity fade.
  logoLitMs: 300,
} as const;

export type WashState = 'needs' | 'ready';

export interface ActiveWash {
  state: WashState;
  /** Performance/epoch ms when the wash starts (may be in the future by poolDelayMs). */
  at: number;
}

const GUARD_SELECTOR = '[data-novie-ask], [data-approval], [data-action-end], [data-armed]';

/**
 * Hard safety gate: returns true if the element is inside, is, or contains an Allow/permission card
 * or armed button. Those surfaces, their text, and their buttons never move, blur, or fade.
 */
export function hasApprovalGuard(el: Element | null | undefined): boolean {
  if (!el) return false;
  if (typeof el.matches === 'function' && el.matches(GUARD_SELECTOR)) return true;
  if (typeof el.closest === 'function' && el.closest(GUARD_SELECTOR)) return true;
  if (typeof el.querySelector === 'function' && el.querySelector(GUARD_SELECTOR)) return true;
  return false;
}

/** Hard privacy gate: Diary never receives task-driven lights or movement about tasks. */
export function isDiaryHash(hash: string): boolean {
  const clean = hash.replace(/^#\/?/, '').split(/[?#]/, 1)[0] ?? '';
  return clean === 'diary' || clean.startsWith('diary/');
}

/** True when OS prefers-reduced-motion OR Settings -> Appearance -> Reduce motion is active. */
export function isReducedMotion(): boolean {
  if (typeof document !== 'undefined' && document.documentElement?.dataset?.motion === 'reduce') {
    return true;
  }
  if (typeof window !== 'undefined' && typeof window.matchMedia === 'function') {
    return window.matchMedia('(prefers-reduced-motion: reduce)').matches === true;
  }
  return false;
}

/**
 * Computes which tasks transitioned into `needs` or `ready` since the last snapshot.
 * - Initial snapshot (`prev === null`) never triggers washes (no invented entrance).
 * - Transitions from `needs -> needs` or `ready -> ready` never re-trigger.
 * - Unknown state (`known === false`) leaves `prev` untouched and emits no new washes.
 * - When `reduced` is true, returns empty additions (reduced motion turns movement off).
 * - Each real transition starts after `ALIVE.poolDelayMs` (650 ms) to sync with the dot wave.
 */
export function diffTaskWashes(
  prev: ReadonlyMap<string, TaskItem['state']> | null,
  next: readonly TaskItem[],
  known: boolean,
  now: number,
  reduced: boolean,
  existing: ReadonlyMap<string, ActiveWash>,
): { states: Map<string, TaskItem['state']>; washes: Map<string, ActiveWash>; changed: boolean } {
  if (!known) {
    return {
      states: prev ? new Map(prev) : new Map(),
      washes: new Map(existing),
      changed: false,
    };
  }
  const states = new Map<string, TaskItem['state']>();
  for (const t of next) states.set(t.id, t.state);

  // Prune washes whose pool animation has already finished (or whose task left).
  const washes = new Map<string, ActiveWash>();
  let changed = false;
  for (const [id, w] of existing) {
    const alive = now - w.at < ALIVE.poolMs && states.get(id) === w.state;
    if (alive) washes.set(id, w);
    else changed = true;
  }

  if (prev !== null && !reduced) {
    for (const t of next) {
      const before = prev.get(t.id);
      if (before && before !== t.state && (t.state === 'needs' || t.state === 'ready')) {
        washes.set(t.id, { state: t.state, at: now + ALIVE.poolDelayMs });
        changed = true;
      }
    }
  }

  return { states, washes, changed };
}

/**
 * Computes the CSS `animationDelay` (in ms) for a wash active at `now`.
 * Positive means it waits for the dot swarm to condense; negative resumes mid-pool across re-renders.
 * Returns null if the wash has already expired.
 */
export function washDelayMs(wash: ActiveWash, now: number): number | null {
  const elapsed = now - wash.at;
  if (elapsed >= ALIVE.poolMs) return null;
  return Math.round(-elapsed);
}
