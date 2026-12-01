/** Where you were when you closed the tab (user review of `ab2720a`, 2026-09-18).
 *  Reloading used to drop you on a brand new chat, which loses the thing you were
 *  reading. Per device, like the other `noevia:` preferences — appearance follows
 *  the account, placement does not.
 *
 *  The stored account id is a guard, not a permission: the server scopes every
 *  chat and project read by the session, so a restored id belonging to someone
 *  else simply does not load. It exists so a second account on the same browser
 *  starts on its own fresh chat rather than on a dead reference. */

import { safeLocal } from './safe-storage';
const KEY = 'noevia:last-view';

export type StoredView =
  | { kind: 'diary' }
  | { kind: 'projects' }
  | { kind: 'plugins' }
  | { kind: 'archived' }
  | { kind: 'models'; model?: string }
  | { kind: 'project'; id: string }
  | { kind: 'chat'; chatId: string; projectId?: string | null };

/** `fresh`: the chat was an empty new chat when the place was saved (#2691), so the next tab to restore it can claim it at once
 *  (fresh-chat-lease.ts) instead of after the workspace has loaded. */
export type LastPlace = { user: string | null; view: StoredView; settings: string | null; fresh?: boolean };

/** `preview` is deliberately absent: an unbuilt surface is never somewhere to return to. */
function parseView(value: unknown): StoredView | null {
  if (!value || typeof value !== 'object') return null;
  const v = value as Record<string, unknown>;
  if (v.kind === 'diary' || v.kind === 'projects' || v.kind === 'plugins' || v.kind === 'archived') return { kind: v.kind };
  if (v.kind === 'models') return typeof v.model === 'string' ? { kind: 'models', model: v.model } : { kind: 'models' };
  if (v.kind === 'project' && typeof v.id === 'string' && v.id) return { kind: 'project', id: v.id };
  if (v.kind === 'chat' && typeof v.chatId === 'string' && v.chatId) {
    return { kind: 'chat', chatId: v.chatId, projectId: typeof v.projectId === 'string' ? v.projectId : null };
  }
  return null;
}

export function readLastPlace(): LastPlace | null {
  try {
    const raw = safeLocal.get(KEY);
    if (!raw) return null;
    const stored = JSON.parse(raw) as Record<string, unknown>;
    const view = parseView(stored.view);
    if (!view) return null;
    return {
      user: typeof stored.user === 'string' ? stored.user : null,
      view,
      settings: typeof stored.settings === 'string' ? stored.settings : null,
      ...(stored.fresh === true && view.kind === 'chat' ? { fresh: true } : {}),
    };
  } catch {
    // Unavailable or corrupt storage: start where a first visit starts.
    return null;
  }
}

// #1643: installed by account-device-state.ts; a tab whose account another tab replaced writes nothing.
let writesBlocked: () => boolean = () => false;
export function guardLastPlaceWrites(blocked: () => boolean): void { writesBlocked = blocked; }

/** Only written for a known account: a place saved before the profile loaded (`user: null`) would
 *  read as someone else's on the next sign-in and be cleared (#791), losing this account's own. */
export function writeLastPlace(place: LastPlace): void {
  if (!place.user) return;
  if (writesBlocked()) return;
  // `fresh` stays on the same chat until `markLastPlaceFresh` takes it off: a rewrite on load must not drop what another tab is about to read.
  const { fresh, ...rest } = place;
  const was = fresh === undefined && place.view.kind === 'chat' ? readLastPlace() : null;
  const keep = place.view.kind === 'chat' && (fresh ?? (was?.fresh === true && was.view.kind === 'chat' && was.view.chatId === place.view.chatId));
  try { safeLocal.set(KEY, JSON.stringify(keep ? { ...rest, fresh: true } : rest)); } catch { /* storage off: this session only */ }
}

export function clearLastPlace(): void {
  try { safeLocal.remove(KEY); } catch { /* nothing to clear */ }
}

/** Note in the saved place that its chat is (or is no longer) an empty new chat; any other saved place is left alone. */
export function markLastPlaceFresh(chatId: string, fresh: boolean): void {
  const place = readLastPlace();
  if (!place || place.view.kind !== 'chat' || place.view.chatId !== chatId || (place.fresh === true) === fresh) return;
  writeLastPlace({ ...place, fresh });
}
