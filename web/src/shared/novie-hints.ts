// What this browser writes down of the talk with Novie. First, something he has told her in the middle of an answer and she hasn't read yet
// (`told` on her page). Her door holds it in its memory only, so after a restart of the door nobody else has his words. From the press until she has read
// it, it has become a message of its own, or it is back in his box; for his account only, and gone with a sign-out.
// Second, the files that stand in his box: what they are called, how large they are and the ids her door has given them, so that they are still there after a
// reload. Never what is in them, and no word of his. They go once they are sent or taken out, after a day, and with a sign-out.
import { safeLocal } from './safe-storage';

const KEY = 'noevia.v2.novieTab.hints';
/** Her door takes five for one answer; a few more in case two answers are under way. */
const MOST = 12;
/** Older than this, no answer runs any more that it could belong to (the door ends one after three hours). */
const OLDEST_MS = 24 * 3_600_000;
export interface KeptHint { id: string; text: string; since: number; run: string; /** How often the same words stood in the talk just before. A number, no words. */ before?: number }

let blocked: () => boolean = () => false;
/** A tab whose account was replaced by another tab's sign-in writes nothing (account-device-state.ts). */
export function guardNovieHintWrites(fn: () => boolean): void { blocked = fn; }

function read(): { user: string; hints: KeptHint[] } | null {
  try {
    const kept = JSON.parse(safeLocal.get(KEY) ?? 'null') as { user?: unknown; hints?: unknown } | null;
    if (typeof kept?.user !== 'string' || !Array.isArray(kept.hints)) return null;
    const good = (h: KeptHint | null) => typeof h?.id === 'string' && typeof h.text === 'string' && typeof h.since === 'number' && typeof h.run === 'string';
    return { user: kept.user, hints: (kept.hints as KeptHint[]).filter(good) };
  } catch { return null; }
}
function write(user: string, hints: KeptHint[]): void {
  if (blocked()) return;
  if (hints.length) safeLocal.set(KEY, JSON.stringify({ user, hints: hints.slice(-MOST) })); else safeLocal.remove(KEY);
}
const of = (user: string): KeptHint[] => { const kept = read(); return kept?.user === user ? kept.hints : []; };

export const keptHints = (user: string, now: number): KeptHint[] => of(user).filter((h) => Math.abs(now - h.since) < OLDEST_MS);
/** One at a time, so two tabs of his don't take each other's away. */
export const keepHint = (user: string, { id, text, since, run, before }: KeptHint): void => write(user, [...of(user).filter((h) => h.id !== id), { id, text, since, run, before }]);
export function dropHint(user: string, id: string): void { const all = of(user); if (all.some((h) => h.id === id)) write(user, all.filter((h) => h.id !== id)); }
/** Somebody else signed in: nothing of the one before stays. */
export function claimNovieHints(user: string): void {
  const kept = safeLocal.get(KEY);
  if (kept !== null && read()?.user !== user) safeLocal.remove(KEY);
  if (safeLocal.get(FILES) !== null && readFiles()?.user !== user) safeLocal.remove(FILES);
}
export function clearNovieHints(): void { safeLocal.remove(KEY); safeLocal.remove(FILES); }

const FILES = 'noevia.v2.novieTab.files';
export interface KeptFile { id: string; name: string; size: number; at: number }
function readFiles(): { user: string; files: KeptFile[] } | null {
  try {
    const kept = JSON.parse(safeLocal.get(FILES) ?? 'null') as { user?: unknown; files?: unknown } | null;
    if (typeof kept?.user !== 'string' || !Array.isArray(kept.files)) return null;
    const good = (f: KeptFile | null) => typeof f?.id === 'string' && typeof f.name === 'string' && typeof f.size === 'number' && typeof f.at === 'number';
    return { user: kept.user, files: (kept.files as KeptFile[]).filter(good) };
  } catch { return null; }
}
/** Her door keeps them for a day. */
export const keptFiles = (user: string, now: number): KeptFile[] => { const kept = readFiles(); return kept?.user === user ? kept.files.filter((f) => Math.abs(now - f.at) < OLDEST_MS) : []; };
/** What has come into this page's box and what has left it; another tab's files stay. */
export function keepFiles(user: string, come: readonly KeptFile[], gone: readonly string[]): void {
  if (blocked() || (!come.length && !gone.length)) return;
  const names = new Set([...gone, ...come.map((f) => f.id)]), files = [...keptFiles(user, Date.now()).filter((f) => !names.has(f.id)), ...come].slice(-MOST);
  if (files.length) safeLocal.set(FILES, JSON.stringify({ user, files })); else safeLocal.remove(FILES);
}
