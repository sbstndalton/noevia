// What the navigation may know of her tasks: written by the object that holds them (data/novie-tasks.ts), read by the shell. Like data/novie-mood.ts it asks nothing and holds no
// task, so no page needs their code for the bar.
import { useEffect, useSyncExternalStore } from 'react';
import { readPref, writePref } from '../lib/persist';

export interface NavTasks {
  /** Her door has tasks at all. */
  on: boolean;
  /** How many wait for his answer. Null: locked, out of reach, or not known. Then no number is shown. */
  count: number | null;
}
export { TASKS_SUB } from './nav-list';
const HAS = 'hasTasks.';
let told: NavTasks | null = null;
const readers = new Set<() => void>();

/** Null: nobody holds her tasks any more (another account, a sign-out), or her door hasn't said yet. */
export function tellNavTasks(next: NavTasks | null): void {
  if (told?.on === next?.on && told?.count === next?.count) return;
  told = next && { on: next.on, count: next.count };
  for (const fn of [...readers]) fn();
}
/** Clears only the waiting count without fabricating `on: true` for a locked or taskless door. */
export function clearNavTasksCount(): void {
  if (told && told.count !== null) tellNavTasks({ on: told.on, count: null });
}
const NOTHING = () => null;

/** Before her door has said it, the place is there if it was there the last time, so the bar doesn't move once he unlocks her; it leads to her lock. Never a number then. */
export function useNavTasks(userId: string): NavTasks {
  const now = useSyncExternalStore((fn) => { readers.add(fn); return () => { readers.delete(fn); }; }, () => told, NOTHING);
  const on = now?.on;
  useEffect(() => { if (on !== undefined && readPref<unknown>(HAS + userId, false) !== on) writePref(HAS + userId, on); }, [on, userId]);
  return now ?? { on: readPref<unknown>(HAS + userId, false) === true, count: null };
}

/** Plain digits 0..999 for data-noevia-tasks-waiting on <html>, or null when locked, signed out, unreachable, or unknown. */
export function tasksWaitingAttribute(state: {
  next: boolean;
  signedIn: boolean;
  novieKnown: boolean;
  novieOn: boolean;
  herOpen: boolean;
  hasTasks: boolean;
  count: number | null;
}): string | null {
  if (!state.next || !state.signedIn || !state.novieKnown || !state.novieOn || !state.herOpen || !state.hasTasks) {
    return null;
  }
  if (typeof state.count !== 'number' || !Number.isFinite(state.count) || state.count < 0) return null;
  return String(Math.min(999, Math.floor(state.count)));
}
