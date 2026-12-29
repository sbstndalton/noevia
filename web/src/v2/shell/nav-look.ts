// Which look the navigation has here. The one navigation is offered to the accounts the server names (`oneNav`, rs one_nav.rs), and on only where one of them has
// switched it on, on this device. Everybody else has today's.
import { useCallback, useRef, useSyncExternalStore } from 'react';
import { useFeature } from '../data/features';
import { readPref, writePref } from '../lib/persist';
import type { NavLook } from './nav-list';
import { parseHash } from './routes';
import { workspaceFromHash } from '../data/workspaces';

const WANTED = 'oneNav.', PAGE = 'lastPage.';
const readers = new Set<() => void>();

export function useNavLook(userId: string): { look: NavLook; offered: boolean; choose: (one: boolean) => void } {
  const { on, known, failed } = useFeature('oneNav');
  // A question that got no answer takes back none that was there.
  const last = useRef<boolean | null>(null);
  if (known && !failed) last.current = on;
  const wanted = useSyncExternalStore((fn) => { readers.add(fn); return () => { readers.delete(fn); }; }, () => readPref<unknown>(WANTED + userId, false) === true, () => false);
  const choose = useCallback((one: boolean) => { writePref(WANTED + userId, one); for (const fn of [...readers]) fn(); }, [userId]);
  // Not said yet: his choice holds, and until then nothing stands in the bar. No answer at all: today's.
  return { look: wanted && (last.current ?? !failed) ? 'one' : 'today', offered: last.current === true, choose };
}

/** The page the next visit opens on, as an address, or null for one that isn't kept. Of the Diary only that it was the Diary: a note's address holds its name. */
export function pageToKeep(hash: string): string | null {
  if (workspaceFromHash(hash) === 'novie-computer') return hash;
  const { known, surface } = parseHash(hash);
  if (!known) return null;
  return surface === 'diary' ? '#/diary' : surface === 'chat' || surface === 'projects' || surface === 'code' || surface === 'agents' ? hash : null;
}
export function keepPage(userId: string, hash: string): void { const page = pageToKeep(hash); if (page) writePref(PAGE + userId, page); }
/** Read back with the same rule: what stands in the browser is not believed. */
export function lastPage(userId: string): string | null { const was = readPref<unknown>(PAGE + userId, null); return typeof was === 'string' ? pageToKeep(was) : null; }
