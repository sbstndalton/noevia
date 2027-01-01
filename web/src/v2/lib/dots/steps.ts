// Which picture stands behind the talk: only from what her page says in words already (NovieChat.tsx, `doingNow` and the line under her name). What it has no words for,
// a step in his Diary too, looks like any quiet moment: the sun.
import type { Doing, NovieState } from '../../data/novie-tab';
import type { SceneName } from './pictures';
import type { Her } from '../../data/novie-mood';
import type { TaskRow } from '../../data/novie-tasks';
import { isNext } from '../../front';
import type { TaskLightsSnapshot } from './task-lights';

const PICTURE_OF = {
  reading: 'read', memory: 'read', looking: 'look', searching: 'look', browsing: 'look', screen: 'look', writing: 'write', drawing: 'write', planning: 'weigh', thinking: 'weigh', asking: 'weigh',
  terminal: 'code', tool: 'code', helping: 'code', listening: 'voice',
} as const satisfies Record<NonNullable<Doing['step']>, SceneName>;
const of = (step: string | null | undefined): SceneName | null => (step && Object.hasOwn(PICTURE_OF, step) ? PICTURE_OF[step as keyof typeof PICTURE_OF] : null);
/** Maps a task or round step kind to its thinking picture scene name, or null if unmapped. */
export const stepPicture = of;

/** `works`: the picture moves. Whatever isn't known for sure stands still. */
export interface Behind { picture: SceneName; works: boolean; /** Between two steps, and while she writes. One without a word (his Diary) is the same, so the picture tells nothing of it. */ between?: true }
const REST: Behind = { picture: 'rest', works: false }, QUIET: Behind = { picture: 'planet', works: true }, STILL_PLANET: Behind = { picture: 'planet', works: false }, SLEEPS: Behind = { picture: 'sleep', works: true, between: true }, TASK: Behind = { picture: 'planet', works: true }, ANSWERS: Behind = { picture: 'weigh', works: true, between: true };

/** `doing`, `away` and `sure` as the page reads them (NovieTab.doing, awayUntil, sure): old news is none. null: nobody can tell just now (she is away without a time, or her line is
 *  gone). Then the last picture stays, still: the sun would say "nothing for you right now". */
export function pictureOf(state: NovieState, { doing, away, sure, tasks }: { doing: Doing | null; away: string | null; sure: boolean; /** The lights of his tasks (task-lights.ts), in the next face. */ tasks?: TaskLightsSnapshot }): Behind | null {
  const { live, card, mood } = state, nextFace = isNext();
  if (state.at !== 'open') return nextFace ? STILL_PLANET : REST;
  if (live) {
    if (live.asleepUntil || away) return SLEEPS;
    if (live.stopping) return nextFace ? STILL_PLANET : REST; // "Stopping": standing Saturn on /next
    if (!live.run || live.began === false) return nextFace ? QUIET : REST; // "Sending", "She has your message": Saturn stays alive on /next
    if (mood === 'away') return null; // "She isn't there"
    const step = live.steps.at(-1)?.kind ?? (!live.attached && doing?.kind === 'here' ? doing.step : null), picture = of(step);
    // She waits for him, or her line is gone: the picture stays what it was, and still.
    return picture ? { picture, works: !card && !live.lost } : live.lost ? null : !card && nextFace ? ANSWERS : nextFace ? STILL_PLANET : REST; // the next face: never the sun while she answers
  }
  if (away) return SLEEPS;
  if (card) return nextFace ? STILL_PLANET : REST;
  if (!sure || mood === 'away') return null;
  if (mood === 'asleep') return SLEEPS;
  if (mood === 'awake' && (doing?.kind === 'elsewhere' || doing?.kind === 'own')) { const picture = of(doing.step); if (picture) return { picture, works: true }; }
  // She works at a task of his, and he is somewhere else: the planet, as on the page of the tasks. The sun would say that there is nothing for him. Which step it is isn't known here.
  if (mood === 'awake' && nextFace && tasks?.tasks.some((k) => k.state === 'working')) return tasks.known ? TASK : null;
  // On the next face, when she is simply here and awake, show the living Saturn (never a flat grey half sun).
  return nextFace ? QUIET : REST;
}

/** Behind his tasks: the planet, and behind one that is working (hers or any agent's/helper's), the step picture it is at. `works`: whether any of them is worked at. Between two steps the last picture goes on for a moment. */
export function behindTask(row: Pick<TaskRow, 'state' | 'why' | 'step'> | null, works: boolean): Behind {
  const at = !!row && row.state === 'working', picture = at ? of(row.step) : null;
  return picture ? { picture, works: true } : { picture: 'planet', works, ...(at ? { between: true as const } : {}) };
}

/** The same for the other pages of the next face, from what the menus know of her (data/novie-mood.ts): the picture says what the header says (next/Frame.tsx, `herState`). A step in his Diary has no name there either. */
export function behindHer(her: Pick<Her, 'at' | 'mood' | 'asks' | 'working' | 'asleepOver' | 'step'>, tasks: TaskLightsSnapshot): Behind | null {
  if (her.asks || her.at === 'checking' || her.at === 'locked') return STILL_PLANET;
  if (her.asleepOver || her.mood === 'asleep') return SLEEPS;
  if (her.at !== 'open' || !her.mood) return null;
  const picture = of(her.step);
  if (picture) return { picture, works: true };
  if (her.working) return ANSWERS;
  if (tasks.tasks.some((k) => k.state === 'working')) return tasks.known ? TASK : null;
  return QUIET;
}
