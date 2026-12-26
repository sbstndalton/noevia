// What this browser writes down of the talk with Novie: his own words that she doesn't have, and nothing else. First, something he has told her in the middle of an answer and she hasn't read yet
// (`told` on her page). Her door holds it in its memory only, so after a restart of the door nobody else has his words. From the press until she has read
// it, it has become a message of its own, or it is back in his box; for his account only, and gone with a sign-out.
// Second, his draft: what stands in her box, and a message of which nobody knows yet whether it has arrived. What he typed is never lost with a reload. It goes
// once it is sent, a day after he last wrote, with a sign-out and with another account. A locked page says nothing about it.
import { safeLocal } from './safe-storage';

const KEY = 'noevia.v2.novieTab.hints';
/** Her door takes five for one answer; a few more in case two answers are under way. */
const MOST = 12;
/** Older than this, no answer runs any more that it could belong to (the door ends one after three hours). */
const OLDEST_MS = 24 * 3_600_000;
export interface KeptHint { id: string; text: string; since: number; run: string }

let blocked: () => boolean = () => false;
/** A tab whose account was replaced by another tab's sign-in writes nothing (account-device-state.ts). */
export function guardNovieHintWrites(fn: () => boolean): void { blocked = fn; }

/** When the browser has no room for it, what stood there before must not come back in its place after a reload. Without the old one there may be room. */
function store(key: string, value: string): void {
  if (safeLocal.set(key, value)) return;
  safeLocal.remove(key);
  safeLocal.set(key, value);
}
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
  if (hints.length) store(KEY, JSON.stringify({ user, hints: hints.slice(-MOST) })); else safeLocal.remove(KEY);
}
const of = (user: string): KeptHint[] => { const kept = read(); return kept?.user === user ? kept.hints : []; };

export const keptHints = (user: string, now: number): KeptHint[] => of(user).filter((h) => Math.abs(now - h.since) < OLDEST_MS);
/** One at a time, so two tabs of his don't take each other's away. */
export const keepHint = (user: string, { id, text, since, run }: KeptHint): void => write(user, [...of(user).filter((h) => h.id !== id), { id, text, since, run }]);
export function dropHint(user: string, id: string): void { const all = of(user); if (all.some((h) => h.id === id)) write(user, all.filter((h) => h.id !== id)); }
/** Somebody else signed in: nothing of the one before stays. */
export function claimNovieHints(user: string): void {
  const kept = safeLocal.get(KEY);
  if (kept !== null && read()?.user !== user) safeLocal.remove(KEY);
  if (safeLocal.get(DRAFT) !== null && readDraft()?.user !== user) safeLocal.remove(DRAFT);
}
export function clearNovieHints(): void { safeLocal.remove(KEY); safeLocal.remove(DRAFT); }

const DRAFT = 'noevia.v2.novieTab.draft';
/** Five messages that wait and what he types behind them (64 KB is the most she takes of one). Longer than that is not written down: the browser gives all of Noevia about 5 MB. */
export const MOST_DRAFT = 400_000;
/** `sent`: the message at its beginning that may have arrived. Its number goes along, so that it can't be said twice. `since` is on the server's clock. */
export interface KeptDraft { text: string; at: number; sent?: { id: string; text: string; since: number } }
function readDraft(raw = safeLocal.get(DRAFT)): (KeptDraft & { user: string }) | null {
  try {
    const kept = JSON.parse(raw ?? 'null') as (KeptDraft & { user?: unknown }) | null;
    if (typeof kept?.user !== 'string' || typeof kept.text !== 'string' || typeof kept.at !== 'number') return null;
    const { user, text, at, sent } = kept;
    const good = typeof sent?.id === 'string' && typeof sent.text === 'string' && typeof sent.since === 'number';
    return { user, text, at, ...(good ? { sent } : {}) };
  } catch { return null; }
}
export function keptDraft(user: string, now: number): KeptDraft | null {
  const kept = readDraft();
  if (kept?.user !== user) return null;
  if (Math.abs(now - kept.at) < OLDEST_MS) return kept;
  safeLocal.remove(DRAFT);
  return null;
}
/** null: there is nothing any more. */
export function keepDraft(user: string, draft: KeptDraft | null): void {
  if (blocked()) return;
  if (draft && draft.text.length <= MOST_DRAFT) store(DRAFT, JSON.stringify({ user, ...draft })); else if (readDraft()?.user === user) safeLocal.remove(DRAFT);
}
/** Another tab of this browser has written his draft down, or it is gone there: what stood there, and what stands there now. Only his own, never another account's. */
export function watchDraft(user: () => string | undefined, changed: (was: KeptDraft | null, now: KeptDraft | null) => void): void {
  window.addEventListener('storage', (e) => {
    if (e.key !== DRAFT || blocked()) return;
    const [was, now] = [e.oldValue, e.newValue].map((raw) => (raw === null ? null : readDraft(raw))), me = user();
    if (me && [was, now].every((x) => !x || x.user === me)) changed(was ?? null, now ?? null);
  });
}
