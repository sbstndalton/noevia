// "Show unfinished features" (docs/qa/v2-ia-proposal-2026-11-29.md): pure rules, no imports, so the
// unit tests in tests/client/v2-unfinished.test.cjs load this file directly (Node type stripping).
// Anything that looks real but does nothing stays hidden unless an administrator switches this on.

/** Stored under the shared `noevia.v2.` prefix (lib/persist.ts): the full key is `noevia.v2.showUnfinished`. */
export const SHOW_UNFINISHED_PREF = 'showUnfinished';
export const SHOW_UNFINISHED_KEY = `noevia.v2.${SHOW_UNFINISHED_PREF}`;

/** The stored text is JSON (`true`); anything else, including nothing at all, means OFF. */
export function parseShowUnfinished(raw: string | null | undefined): boolean {
  return raw === 'true';
}

/** The switch is an administrator's tool: for anyone else the stored value is ignored. */
export function effectiveShowUnfinished(stored: boolean, isAdmin: boolean): boolean {
  return stored && isAdmin;
}

export type SurfaceId = 'chat' | 'agents' | 'projects' | 'diary' | 'engine';

export interface NavFacts {
  /** The effective switch (stored value and administrator). */
  unfinished: boolean;
  /** `/api/agents/*` answered (a 404 means the backend is off, or this account is not allowed). */
  agentsAvailable: boolean;
  isAdmin: boolean;
  diaryEnabled: boolean;
}

/**
 * Which surfaces have something real to show.
 * Agents: the feed and runs need the backend; an administrator keeps it for the live code tasks.
 * Diary: only for an account that has Diary switched on.
 */
export function surfaceVisible(surface: SurfaceId, f: NavFacts): boolean {
  switch (surface) {
    case 'agents': return f.unfinished || f.agentsAvailable || f.isAdmin;
    case 'diary': return f.unfinished || f.diaryEnabled;
    default: return true;
  }
}

/** A surface that is hidden (deep link, old bookmark, switch turned off while open) falls back to Chat. */
export function resolveSurface(surface: SurfaceId, f: NavFacts): SurfaceId {
  return surfaceVisible(surface, f) ? surface : 'chat';
}

export type QuickActionId = 'new' | 'scheduled' | 'brief';

/** The rail's quick actions: New chat always; the brief only with a backend; Scheduled has no backend at all yet. */
export function quickActionVisible(id: QuickActionId, f: Pick<NavFacts, 'unfinished' | 'agentsAvailable'>): boolean {
  if (id === 'new') return true;
  if (id === 'brief') return f.unfinished || f.agentsAvailable;
  return f.unfinished;
}
