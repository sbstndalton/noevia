// Pure front cutover & "Today's Noevia" way-back logic (no React/DOM dependency required for pure helpers).
// Keeps per-account front preference in localStorage (`noevia.v2.frontChoice.<userId>`), preserves valid active
// route hashes across `/` <-> `/next` (and `/ui-v2.html` once `/` itself serves `ui-next.html`), and guards against
// redirect loops via a short sessionStorage hop marker.
import { safeLocal, safeSession } from '../../shared/safe-storage';
import type { Front } from '../front';

export const FRONT_CHOICE_PREFIX = 'noevia.v2.frontChoice.';
export const ROOT_CUTOVER_KEY = 'noevia.v2.frontCutoverRoot';
export const FRONT_HOP_KEY = 'noevia:front-hop';
export const FRONT_HOP_WINDOW_MS = 5000;

const VALID_SURFACES = new Set([
  'chat', 'agents', 'projects', 'diary', 'engine', 'spaces', 'assistants', 'ai', 'make', 'settings', 'code', 'waiting', 'workspace',
]);
const NEXT_ONLY_MORE_MAP: Record<string, string> = {
  code: '#/code',
  earlier: '#/chat',
  channels: '#/agents',
};

export interface StorageLike {
  get(key: string): string | null;
  set(key: string, value: string): void;
  remove(key: string): void;
}

const frontKey = (userId: string): string => `${FRONT_CHOICE_PREFIX}${userId}`;
const rootCutoverKey = (userId?: string | null): string => (userId ? `${ROOT_CUTOVER_KEY}.${userId}` : ROOT_CUTOVER_KEY);
const tasksPrefKey = (userId: string): string => `noevia.v2.tryNew.tasks.${userId}`;

/** True when `pathname` is the root entry (`/` or `/index.html`). */
export function isRootPathname(pathname: string): boolean {
  return pathname === '' || pathname === '/' || pathname === '/index.html';
}

/** True when the current page is the new UI served directly at `/` (post-cutover). */
export function isCutoverAtRoot(
  loc: { pathname: string } | undefined = typeof window !== 'undefined' ? window.location : undefined,
  isNextPage = typeof document !== 'undefined' && document.querySelector('meta[name="noevia-front"]')?.getAttribute('content') === 'next',
): boolean {
  return Boolean(isNextPage && loc && isRootPathname(loc.pathname));
}

/** Read this account's remembered front preference ('next' | 'today'), or null if unset/invalid. */
export function readFrontChoice(userId: string, store: StorageLike = safeLocal): Front | null {
  if (!userId) return null;
  const raw = store.get(frontKey(userId));
  return raw === 'next' || raw === 'today' ? raw : null;
}

/** Record that this account reached Today's Noevia (`ui-v2.html`) from a root-cutover `/`. */
export function markRootCutover(userId?: string | null, store: StorageLike = safeLocal): void {
  store.set(rootCutoverKey(userId), '1');
}

/** Whether Today's Noevia (`ui-v2.html`) was reached from a root-cutover `/` so "Try the new Noevia" returns to `/`. */
export function wasFromRootCutover(userId?: string | null, store: StorageLike = safeLocal): boolean {
  return store.get(rootCutoverKey(userId)) === '1';
}

/** Persist this account's explicit front choice ('next' or 'today'). Clears any stale auto-hop marker. */
export function recordFrontChoice(
  userId: string,
  choice: Front,
  opts: { fromRootCutover?: boolean; store?: StorageLike; session?: StorageLike } = {},
): void {
  const store = opts.store ?? safeLocal;
  const session = opts.session ?? safeSession;
  if (userId) store.set(frontKey(userId), choice);
  if (choice === 'today' && opts.fromRootCutover) markRootCutover(userId, store);
  else if (choice === 'next') store.remove(rootCutoverKey(userId));
  session.remove(FRONT_HOP_KEY);
}

/** Whether Today's Noevia has `tryNew.tasks` explicitly enabled on this device for this account. */
export function isTasksEnabledOnToday(userId: string, store: StorageLike = safeLocal): boolean {
  if (!userId) return false;
  try { return JSON.parse(store.get(tasksPrefKey(userId)) || 'false') === true; } catch { return false; }
}

/** Loop guard: record an automatic front hop timestamp in sessionStorage. */
export function markFrontHop(now = Date.now(), session: StorageLike = safeSession): void {
  session.set(FRONT_HOP_KEY, String(now));
}

/** Loop guard: true if an automatic front hop already ran within FRONT_HOP_WINDOW_MS. */
export function wasRecentFrontHop(now = Date.now(), session: StorageLike = safeSession): boolean {
  const raw = session.get(FRONT_HOP_KEY);
  if (!raw) return false;
  const at = Number(raw);
  return Number.isFinite(at) && at <= now && now - at < FRONT_HOP_WINDOW_MS;
}

/** Parse a safe `#/<surface>/...` hash; returns null for empty, malformed, or unknown hashes. */
function cleanHash(hash: string): { raw: string; surface: string; rest: string[] } | null {
  if (typeof hash !== 'string' || !hash.startsWith('#/') || hash.length > 512 || /[\u0000-\u001f\u007f\s]/.test(hash)) return null;
  const body = hash.slice(2);
  const pathPart = body.includes('#') ? body.slice(0, body.indexOf('#')) : body;
  const [surface = '', ...rawRest] = pathPart.split('/');
  if (!VALID_SURFACES.has(surface)) return null;
  const rest = rawRest.filter(Boolean);
  return { raw: hash, surface, rest };
}

/** Choose the active route context when switching fronts: Settings carries the underlying working room beneath it. */
export function activeRouteForSwitch(currentHash: string, beneathHash: string): string {
  const parsed = cleanHash(currentHash);
  if (parsed?.surface === 'settings') return beneathHash;
  return currentHash;
}

/** Preserve a valid route hash when moving to the new UI (`/next` or cutover `/`). Bare home stays clean (empty). */
export function preserveHashForNext(hash: string): string {
  const parsed = cleanHash(hash);
  if (!parsed) return '';
  const { surface, rest, raw } = parsed;
  // Bare default homes land on `/next` cleanly (keeps links minimal and matches existing tests).
  if ((surface === 'chat' || surface === 'agents' || surface === 'settings') && rest.length === 0) return '';
  // Mods is retired on `/next`: land on Appearance instead of a redirect hop.
  if (surface === 'settings' && rest[0] === 'mods') return '#/settings/appearance';
  return raw;
}

/** Preserve a valid route hash when returning to "Today's Noevia", mapping `/next`-only routes safely. */
export function preserveHashForToday(hash: string, opts: { tasksEnabledOnToday?: boolean } = {}): string {
  const parsed = cleanHash(hash);
  if (!parsed) return '';
  const { surface, rest, raw } = parsed;
  if ((surface === 'chat' || surface === 'agents' || surface === 'settings') && rest.length === 0) return '';
  if (surface === 'agents') {
    if (rest[0] === 'more') {
      const sub = rest[1] ?? '';
      return NEXT_ONLY_MORE_MAP[sub] ?? '';
    }
    if (rest[0] === 'our-tasks') {
      return opts.tasksEnabledOnToday ? raw : '';
    }
  }
  return raw;
}

/** Full target URL for moving to the new UI. */
export function nextFrontUrl(hash: string, opts: { cutoverAtRoot?: boolean } = {}): string {
  const base = opts.cutoverAtRoot ? '/' : '/next';
  return `${base}${preserveHashForNext(hash)}`;
}

/** Full target URL for the 1-tap "Today's Noevia" way back. */
export function todayFrontUrl(hash: string, opts: { cutoverAtRoot?: boolean; tasksEnabledOnToday?: boolean } = {}): string {
  const base = opts.cutoverAtRoot ? '/ui-v2.html' : '/';
  return `${base}${preserveHashForToday(hash, opts)}`;
}

export type FrontSwitchDecision =
  | { action: 'stay' }
  | { action: 'navigate'; url: string };

/**
 * Decide whether the current root load should route to the user's persisted front preference:
 * - Pre-cutover (`/` = Today): only navigates `/` -> `/next` when `nextPageOffered` is true AND user explicitly opted into `'next'`.
 * - Post-cutover (`/` = Next): navigates `/` -> `/ui-v2.html` when user explicitly chose `'today'`.
 * - Never navigates when `recentHop` is true, when on a non-root path, or when no opt-in/override is saved.
 */
export function frontSwitchDecision(input: {
  pathname: string;
  hash: string;
  isNextPage: boolean;
  nextPageOffered: boolean;
  choice: Front | null;
  recentHop: boolean;
  tasksEnabledOnToday?: boolean;
}): FrontSwitchDecision {
  if (input.recentHop || !isRootPathname(input.pathname)) return { action: 'stay' };
  if (!input.isNextPage && input.nextPageOffered && input.choice === 'next') {
    return { action: 'navigate', url: nextFrontUrl(input.hash, { cutoverAtRoot: false }) };
  }
  if (input.isNextPage && input.choice === 'today') {
    return { action: 'navigate', url: todayFrontUrl(input.hash, { cutoverAtRoot: true, tasksEnabledOnToday: input.tasksEnabledOnToday }) };
  }
  return { action: 'stay' };
}
