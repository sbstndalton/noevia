// What the menus may know of her: written by the object that holds the talk, read by the shell. It asks nothing and holds none of the talk, so the shell needs none of her
// page's code for it.
import { useSyncExternalStore } from 'react';

/** What she is up to, as her door says it (novie-tab.ts, `Doing`). */
export interface HerDoing { kind: 'here' | 'elsewhere' | 'own' | 'night'; words: string | null; done: number | null; of: number | null }
/** Where something of hers still runs after "Stop everything"; `unknown`: nobody could say. */
export type HerPlace = 't3' | 'phone' | 'terminal' | 'tab' | 'beat' | 'elsewhere' | 'job' | 'helper' | 'program' | 'night' | 'unknown';
export interface HerDay { day: string; messages: number; before: string | null }

export interface Her {
  /** The page of the talk: its menu is there only when this is `open` or `unreachable`. */
  at: 'checking' | 'locked' | 'open' | 'unreachable';
  /** Null: locked, not reachable, or not asked yet. */
  mood: 'awake' | 'asleep' | null;
  /** She is at it, not asleep and not waiting for his answer. */
  working: boolean;
  /** An answer of hers runs, whatever its state: `stop` ends it. */
  running: boolean;
  /** ... but she sleeps, over the answer or before it. */
  asleepOver: boolean;
  /** Stops what she is doing, and says whether that worked. */
  stop: (() => Promise<boolean>) | null;
  /** The rest only with a door that can: null otherwise. A text is the code of a refusal. */
  stopAll: (() => Promise<{ runs: number | null; left: HerPlace[] } | string>) | null;
  doing: HerDoing | null;
  days: HerDay[] | null;
  /** The earlier day that is open, instead of now. */
  day: string | null;
  loadDays: (() => Promise<void>) | null;
  openDay: ((day: string) => Promise<void>) | null;
  backToNow: (() => void) | null;
}
/** Older than this, nobody knows any more how she is: the page asks every two minutes. */
const STALE_MS = 180_000;
let stale: ReturnType<typeof setTimeout> | undefined;
const NOBODY: Her = { at: 'checking', mood: null, working: false, running: false, asleepOver: false, stop: null, stopAll: null, doing: null, days: null, day: null, loadDays: null, openDay: null, backToNow: null };
let her = NOBODY;
const readers = new Set<() => void>();

export function tellHer(next: Her | null): void {
  clearTimeout(stale);
  if (next?.mood) {
    stale = setTimeout(() => { put({ ...her, mood: null, working: false, running: false, asleepOver: false, doing: null }); }, STALE_MS);
    (stale as { unref?: () => void }).unref?.();
  }
  put(next ?? NOBODY);
}
function put(to: Her): void {
  if ((Object.keys(to) as (keyof Her)[]).every((k) => to[k] === her[k])) return;
  her = to;
  for (const fn of [...readers]) fn();
}
export function useHer(): Her {
  return useSyncExternalStore((fn) => { readers.add(fn); return () => { readers.delete(fn); }; }, () => her, () => NOBODY);
}
