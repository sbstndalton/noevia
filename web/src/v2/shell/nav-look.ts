// Which look the navigation has here, and the page the next visit opens on. The one navigation is one of the things not everybody has yet (data/try-new.ts, `nav`).
import type { Trying } from '../data/try-new';
import { readPref, writePref } from '../lib/persist';
import type { NavLook } from './nav-list';
import { parseHash } from './routes';
import { workspaceFromHash } from '../data/workspaces';

const PAGE = 'lastPage.';

/** While the server hasn't said yet, his choice holds, and until then nothing stands in the bar. No answer at all: today's. */
export const navLook = ({ wanted, offered, failed }: Pick<Trying, 'wanted' | 'offered' | 'failed'>): NavLook => (wanted && (offered ?? !failed) ? 'one' : 'today');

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
