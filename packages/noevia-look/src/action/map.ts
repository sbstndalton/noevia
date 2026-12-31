// Single kind -> SceneName mapping table shared by all clients (ACTION-MOVEMENT.md §2 & §5).
// Unknown words always resolve to a quiet picture, never throw, and never invent motion.
import type { SceneName } from '../dots/pictures';
import { isActionStale, isKnownActionKind, type ActionEvent, type ActionKind } from './events';

/** `works`: the picture moves. Whatever isn't known for sure or waits for approval stands still. */
export interface Behind {
  picture: SceneName;
  works: boolean;
  /** Between two steps (or while handing off): holds the transition cleanly. */
  between?: true;
}

/** Canonical mapping from ActionEvent `kind` to background dot scene. */
export const ACTION_SCENES = {
  thinking: 'weigh',
  ranking: 'weigh',
  reading: 'read',
  searching: 'look',
  writing: 'write',
  drawing: 'write',
  code: 'code',
  testing: 'code',
  tool: 'code',
  listening: 'voice',
  speaking: 'voice',
  handing: 'planet',
  back: 'planet',
  helping: 'code',
} as const satisfies Record<ActionKind, SceneName>;

/** Legacy step aliases used by app adapters (matches web/src/v2/lib/dots/steps.ts PICTURE_OF). */
const STEP_ALIASES: Readonly<Record<string, SceneName>> = {
  ...ACTION_SCENES,
  memory: 'read',
  looking: 'look',
  browsing: 'look',
  screen: 'look',
  planning: 'weigh',
  asking: 'weigh',
  terminal: 'code',
};

/** Maps an ActionEvent kind or legacy step alias to its dot SceneName, or null if unknown. */
export function sceneForStep(step: string | null | undefined): SceneName | null {
  if (!step) return null;
  return Object.hasOwn(STEP_ALIASES, step) ? STEP_ALIASES[step]! : null;
}

/** Maps a canonical ActionEvent (or null) to the background picture and motion flag. */
export function sceneForAction(
  ev: ActionEvent | null,
  now: number,
  opts?: { quiet?: SceneName },
): Behind {
  const quiet: SceneName = opts?.quiet ?? 'planet';
  if (!ev || isActionStale(ev, now)) return { picture: quiet, works: false };
  switch (ev.state) {
    case 'needs_you':
    case 'stopping':
    case 'stopped':
    case 'failed':
    case 'unknown':
      return { picture: quiet, works: false };
    case 'ready':
    case 'done':
      return { picture: quiet, works: true };
    case 'working': {
      if (!isKnownActionKind(ev.kind)) return { picture: quiet, works: true };
      const picture = ACTION_SCENES[ev.kind];
      if (ev.kind === 'handing' || ev.kind === 'back') {
        return { picture, works: true, between: true };
      }
      return { picture, works: true };
    }
    default:
      return { picture: quiet, works: false };
  }
}
