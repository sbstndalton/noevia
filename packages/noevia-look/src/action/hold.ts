// Pure picture-hold state machine (extracted from web/src/v2/lib/dots/shown.ts).
// Keeps quick steps from flickering: at least SHOWN_MS on screen, BETWEEN_MS between steps.
import type { SceneName } from '../dots/pictures';
import type { Behind } from './map';

/** Minimum time a step stays shown so rapid changes never flicker. */
export const SHOWN_MS = 1200;
/** Time the previous picture lingers between two steps. */
export const BETWEEN_MS = 600;
/** Pictures considered quiet (an arriving active step can switch immediately from these). */
export const QUIET_PICS: ReadonlySet<SceneName> = new Set<SceneName>(['rest', 'planet']);

export interface HoldState {
  picture: SceneName;
  since: number;
  /** Pending `between` transition target and when it first arrived (prevents BETWEEN_MS livelock). */
  pending?: { picture: SceneName; since: number };
}

export const createHoldState = (picture: SceneName, now: number): HoldState => ({ picture, since: now });

/** Returns remaining wait time (ms) before switching from `state.picture` to `next.picture`. */
export function holdDelayMs(
  state: HoldState,
  next: Behind,
  now: number,
  instantFromQuiet = true,
): number {
  if (state.picture === next.picture) return 0;
  const stepArrived =
    instantFromQuiet &&
    QUIET_PICS.has(state.picture) &&
    next.works &&
    !next.between &&
    !QUIET_PICS.has(next.picture);
  if (stepArrived) return 0;
  const betweenLeft = next.between
    ? BETWEEN_MS - (now - (state.pending?.picture === next.picture ? state.pending.since : now))
    : 0;
  return Math.max(0, Math.max(betweenLeft, SHOWN_MS - (now - state.since)));
}

/**
 * Advances the pure hold state machine at timestamp `now`.
 * Stopped motion always halts immediately even while its picture remains held.
 */
export function stepHold(
  state: HoldState,
  next: Behind,
  now: number,
  instantFromQuiet = true,
): { state: HoldState; shown: Behind; waitMs: number } {
  const waitMs = holdDelayMs(state, next, now, instantFromQuiet);
  if (state.picture !== next.picture && waitMs <= 0) {
    const updated: HoldState = { picture: next.picture, since: now };
    return {
      state: updated,
      shown: { picture: next.picture, works: next.works, ...(next.between ? { between: true as const } : {}) },
      waitMs: 0,
    };
  }
  const updated: HoldState =
    state.picture !== next.picture && next.between
      ? {
          picture: state.picture,
          since: state.since,
          pending:
            state.pending?.picture === next.picture
              ? state.pending
              : { picture: next.picture, since: now },
        }
      : state.pending
        ? { picture: state.picture, since: state.since }
        : state;
  return {
    state: updated,
    shown: {
      picture: state.picture,
      works: next.works,
      ...(next.between && state.picture === next.picture ? { between: true as const } : {}),
    },
    waitMs,
  };
}
