// What the menus may know of her: written by the object that holds the talk, read by the shell. It asks nothing and holds none of the talk, so the shell needs none of her
// page's code for it.
import { useSyncExternalStore } from 'react';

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
  /** Earlier days that have messages, newest first; null when nobody has said. The newest one is the talk itself and not among them. */
  days: readonly { day: string; messages: number }[] | null;
  moreDays: boolean;
  /** The earlier day that is open. */
  day: string | null;
  /** Opens the talk at that day; null is now. */
  openDay: ((day: string | null) => void) | null;
  loadDays: (() => void) | null;
  /** Stops everything of hers, also in her other chats, and says what still goes on (or a code when nobody knows). Null with a door that can't. */
  stopAll: (() => Promise<{ left: string[] } | string>) | null;
  /** Stops what she is doing, and says whether that worked. */
  /** A long message waits of which the page has only the beginning: "Stop everything" costs its end, and says so first. */
  long: boolean;
  /** 'waits': stopped, but a long message still waits, and only he can decide to lose its end. */
  stop: (() => Promise<boolean | 'waits'>) | null;
}
/** Older than this, nobody knows any more how she is: the page asks every two minutes. */
const STALE_MS = 180_000;
let stale: ReturnType<typeof setTimeout> | undefined;
const NOBODY: Her = { at: 'checking', mood: null, working: false, running: false, asleepOver: false, days: null, moreDays: false, day: null, openDay: null, loadDays: null, long: false, stopAll: null, stop: null };
let her = NOBODY;
const readers = new Set<() => void>();

export function tellHer(next: Her | null): void {
  clearTimeout(stale);
  if (next?.mood) {
    stale = setTimeout(() => { put({ ...her, mood: null, working: false, running: false, asleepOver: false }); }, STALE_MS);
    (stale as { unref?: () => void }).unref?.();
  }
  put(next ?? NOBODY);
}
function put(to: Her): void {
  if (to.at === her.at && to.mood === her.mood && to.working === her.working && to.running === her.running && to.asleepOver === her.asleepOver && to.days === her.days && to.moreDays === her.moreDays && to.day === her.day && to.stopAll === her.stopAll && to.long === her.long && to.stop === her.stop) return;
  her = to;
  for (const fn of [...readers]) fn();
}
export function useHer(): Her {
  return useSyncExternalStore((fn) => { readers.add(fn); return () => { readers.delete(fn); }; }, () => her, () => NOBODY);
}
