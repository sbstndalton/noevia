// Client state, caching, guards, and API call for Part B (POST /api/draw/blocks, mode "tiny").
// "Novie herself" stays out until there is a route for it.
// Never sends Diary words, never draws during private time or while she asks for Allow, never stores
// spoken words in browser storage, and falls back silently to today's picture on any failure or 404.
import { useSyncExternalStore } from 'react';
import { apiFetch } from '../../../shared/api';
import { readPref, writePref } from '../persist';
import type { NovieState, NovieTab } from '../../data/novie-tab';
import { isDiaryLocation } from '../../next/chat/task-offer';
import { toPlaces } from './draw-scene';
import { buildBlocksPicture } from './draw-worker-client';
import { sound, type Picture } from './pictures';

export const DRAW_BLOCKS_PATH = '/api/draw/blocks';
export const DRAW_TIMEOUT_MS = 15_000;
export const DRAW_BUSY_RETRY_MS = 3_000;
export const DRAW_MAX_BUSY_RETRIES = 2;
const MAX_CACHE = 32;

export type WhoDraws = 'off' | 'tiny';

const PREF_KEY = 'whoDraws';
const prefListeners = new Set<() => void>();

export function getWhoDraws(): WhoDraws {
  return readPref<unknown>(PREF_KEY, 'off') === 'tiny' ? 'tiny' : 'off';
}

export function setWhoDraws(choice: WhoDraws): void {
  writePref(PREF_KEY, choice === 'tiny' ? 'tiny' : 'off');
  if (choice === 'off') clearDrawCache();
  for (const fn of [...prefListeners]) fn();
}

const subscribePref = (fn: () => void) => {
  prefListeners.add(fn);
  const onStorage = () => fn();
  window.addEventListener('storage', onStorage);
  return () => {
    prefListeners.delete(fn);
    window.removeEventListener('storage', onStorage);
  };
};

export const useWhoDraws = (): WhoDraws => useSyncExternalStore(subscribePref, getWhoDraws, () => 'off');

// ── On-device photo picture (memory only, never uploaded) ───────────────────────────────────

let photoPicture: Picture | null = null;
const photoListeners = new Set<() => void>();

export function getLocalPhotoPicture(): Picture | null {
  return photoPicture;
}

export function setLocalPhotoPicture(pic: Picture | null): void {
  photoPicture = pic && sound(pic) ? pic : null;
  for (const fn of [...photoListeners]) fn();
}

const subscribePhoto = (fn: () => void) => {
  photoListeners.add(fn);
  return () => { photoListeners.delete(fn); };
};

export const useLocalPhotoPicture = (): Picture | null =>
  useSyncExternalStore(subscribePhoto, getLocalPhotoPicture, () => null);

// ── In-memory drawing cache & session 404 latch ─────────────────────────────────────────────

const cache = new Map<string, Picture>();
const disabledFor = new Set<string>();

export function clearDrawCache(): void {
  cache.clear();
}

export function resetDrawState(): void {
  cache.clear();
  disabledFor.clear();
  photoPicture = null;
}

export function isDrawDisabled(userId: string): boolean {
  return disabledFor.has(userId);
}

const cacheKey = (mode: 'tiny', words: string): string => `${mode}|${words.trim().toLowerCase()}`;

function cachePut(key: string, pic: Picture): void {
  if (cache.has(key)) cache.delete(key);
  cache.set(key, pic);
  while (cache.size > MAX_CACHE) {
    const oldest = cache.keys().next().value;
    if (oldest !== undefined) cache.delete(oldest);
    else break;
  }
}

// ── Guards ──────────────────────────────────────────────────────────────────────────────────

export interface CanDrawOptions {
  /** Must be strictly `true` from GET /api/features (`drawBlocks`). Missing or false = no request. */
  featureOn: boolean;
  whoDraws: WhoDraws;
  at: string;
  isDiary?: boolean;
  diaryJournal?: boolean;
  privateTime?: boolean;
  asksAllow?: boolean;
  words: string;
  spaceId?: string;
  userId?: string;
  location?: { hash?: string; pathname?: string };
}

export function canRequestDrawing(opts: CanDrawOptions): boolean {
  if (opts.featureOn !== true) return false;
  if (opts.whoDraws !== 'tiny') return false;
  if (opts.at !== 'open') return false;
  if (opts.isDiary || opts.diaryJournal) return false;
  if (isDiaryLocation(opts.location)) return false;
  if (opts.privateTime) return false;
  if (opts.asksAllow) return false;
  if (!opts.words.trim()) return false;
  if (opts.spaceId !== undefined && !opts.spaceId.trim()) return false;
  if (opts.userId !== undefined && disabledFor.has(opts.userId)) return false;
  return true;
}

/** True while Novie is in private time, asleep, or away. */
export function isPrivateTime(state: NovieState, tab: Pick<NovieTab, 'doing'>): boolean {
  if (state.mood === 'asleep') return true;
  if (state.live?.asleepUntil) return true;
  const doing = tab.doing();
  return doing?.kind === 'own' || doing?.kind === 'night';
}

/** Short words describing what she is working on right now, or null if nothing safe/draw-worthy is active. */
export function drawWordsOf(state: NovieState, tab: Pick<NovieTab, 'doing'>): string | null {
  if (state.at !== 'open' || state.card || state.live?.lost) return null;
  if (isPrivateTime(state, tab)) return null;
  const doing = tab.doing();
  if (doing?.kind === 'elsewhere' && doing.words?.trim()) return doing.words.trim().slice(0, 120);
  const step = state.live?.steps.at(-1)?.kind ?? (doing?.kind === 'here' ? doing.step : null);
  return step && step.trim() ? step.trim().slice(0, 60) : null;
}

export type DrawResult =
  | { status: 'ok'; picture: Picture; cached: boolean }
  | { status: 'busy' }
  | { status: 'disabled' }
  | { status: 'fallback' };

export interface RequestDrawOptions {
  /** Must be strictly `true` from GET /api/features (`drawBlocks`). */
  featureOn: boolean;
  userId: string;
  whoDraws: WhoDraws;
  at: string;
  spaceId?: string;
  projectId?: string;
  chatId?: string;
  isDiary?: boolean;
  diaryJournal?: boolean;
  privateTime?: boolean;
  asksAllow?: boolean;
  signal?: AbortSignal;
  timeoutMs?: number;
  fetcher?: (path: string, init?: RequestInit) => Promise<Response>;
  location?: { hash?: string; pathname?: string };
}

/** Calls POST /api/draw/blocks (mode "tiny"). Never throws; returns busy on reason "busy", fallback on any other error/refusal/timeout. */
export async function requestDrawBlocks(words: string, opts: RequestDrawOptions): Promise<DrawResult> {
  const clean = words.trim().slice(0, 120);
  const spaceId = (opts.spaceId ?? 'novie').trim();
  const projectId = opts.projectId?.trim();
  const chatId = opts.chatId?.trim();
  if (!spaceId || !canRequestDrawing({
    featureOn: opts.featureOn,
    whoDraws: opts.whoDraws,
    at: opts.at,
    isDiary: opts.isDiary,
    diaryJournal: opts.diaryJournal,
    privateTime: opts.privateTime,
    asksAllow: opts.asksAllow,
    words: clean,
    spaceId,
    userId: opts.userId,
    location: opts.location,
  })) {
    return { status: 'fallback' };
  }

  const key = cacheKey('tiny', clean);
  const hit = cache.get(key);
  if (hit) return { status: 'ok', picture: hit, cached: true };

  const ac = new AbortController();
  const onParentAbort = () => ac.abort();
  opts.signal?.addEventListener('abort', onParentAbort, { once: true });
  const timer = setTimeout(() => ac.abort(), opts.timeoutMs ?? DRAW_TIMEOUT_MS);
  const doFetch = opts.fetcher ?? apiFetch;

  const payload: Record<string, unknown> = {
    words: clean,
    mode: 'tiny',
    spaceId,
    isDiary: false,
    diaryJournal: false,
  };
  if (projectId) payload.projectId = projectId;
  if (chatId) payload.chatId = chatId;

  try {
    const res = await doFetch(DRAW_BLOCKS_PATH, {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify(payload),
      signal: ac.signal,
    });
    if (res.status === 404) {
      disabledFor.add(opts.userId);
      return { status: 'disabled' };
    }
    if (!res.ok) return { status: 'fallback' };
    if (ac.signal.aborted || isDiaryLocation(opts.location)) return { status: 'fallback' };
    const raw = (await res.json()) as Record<string, unknown> | null;
    if (!raw || raw.ok !== true) {
      if (raw && raw.reason === 'busy') return { status: 'busy' };
      return { status: 'fallback' };
    }
    if (raw.drawing === null || raw.drawing === undefined) return { status: 'fallback' };
    const pic = (await buildBlocksPicture(raw.drawing, ac.signal)) ?? toPlaces(raw.drawing);
    if (ac.signal.aborted || isDiaryLocation(opts.location)) return { status: 'fallback' };
    if (!pic || !sound(pic)) return { status: 'fallback' };
    cachePut(key, pic);
    return { status: 'ok', picture: pic, cached: raw.cached === true };
  } catch {
    return { status: 'fallback' };
  } finally {
    clearTimeout(timer);
    opts.signal?.removeEventListener('abort', onParentAbort);
  }
}
