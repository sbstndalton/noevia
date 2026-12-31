// Pure contract, validation, state mapping, merge, and scheduling helpers for Code thread lights.
// No React, DOM, or network imports so it runs identically in browser and Node tests.

export const CODE_LIGHTS_PATH = '/api/code/threads/lights';
export const CODE_LIGHTS_PREFIX = 'code:';
export const CODE_LIGHTS_MAX_ROWS = 50;
export const CODE_LIGHTS_MAX_ID = 128;
export const CODE_LIGHTS_MAX_TITLE = 120;
export const CODE_LIGHTS_MAX_DOTS = 8;
export const CODE_LIGHTS_POLL_ACTIVE_MS = 15_000;
export const CODE_LIGHTS_POLL_IDLE_MS = 30_000;
export const CODE_LIGHTS_POLL_BACKOFF_CAP_MS = 60_000;
export const CODE_LIGHTS_RETURN_COOLDOWN_MS = 5_000;
export const CODE_LIGHTS_TIMEOUT_MS = 8_000;

export type CodeThreadState = 'working' | 'needs' | 'ready';

export interface CodeThreadLight {
  id: string;
  title: string;
  state: CodeThreadState;
  since: string;
}

export interface CodeLightsResponse {
  ok: true;
  environmentId: string;
  threads: CodeThreadLight[];
}

export interface DotsLightItem {
  id: string;
  state: CodeThreadState;
}

export type CodeLightsStatus = 'off' | 'loading' | 'ready' | 'error';

export interface CodeLightsSnapshot {
  status: CodeLightsStatus;
  enabled: boolean;
  origin: string;
  environmentId: string;
  threads: readonly CodeThreadLight[];
  lights: readonly DotsLightItem[];
  error: boolean;
  lastAttemptAt: number;
}

export const EMPTY_CODE_LIGHTS: CodeLightsSnapshot = {
  status: 'off',
  enabled: false,
  origin: '',
  environmentId: '',
  threads: [],
  lights: [],
  error: false,
  lastAttemptAt: 0,
};

const STATE_RANK: Record<CodeThreadState, number> = { needs: 0, ready: 1, working: 2 };
const VALID_STATES = new Set<string>(['working', 'needs', 'ready']);
const SAFE_ID_RE = /^[^\s/?#\\\u0000-\u001f\u007f]+$/;
const ISO_UTC_RE = /^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}(?:\.\d+)?(?:Z|[+-]\d{2}:\d{2})$/;

/** Bare https origin with no path, query, hash, or userinfo (matches lib/continue-model.ts). */
export function safeCodeOrigin(value: unknown): string {
  if (typeof value !== 'string') return '';
  try {
    const url = new URL(value);
    return url.protocol === 'https:' && url.origin === value ? value : '';
  } catch {
    return '';
  }
}

/** Opaque environment or thread ID safe to place in a single URL path segment. */
export function isSafeCodeId(raw: unknown): raw is string {
  return typeof raw === 'string' && raw.length > 0 && raw.length <= CODE_LIGHTS_MAX_ID && SAFE_ID_RE.test(raw);
}

export function isCodeThreadState(raw: unknown): raw is CodeThreadState {
  return typeof raw === 'string' && VALID_STATES.has(raw);
}

export function parseIsoUtc(raw: unknown): string | null {
  if (typeof raw !== 'string' || !ISO_UTC_RE.test(raw)) return null;
  const ms = Date.parse(raw);
  return Number.isFinite(ms) ? raw : null;
}

export function cleanCodeTitle(raw: unknown): string {
  if (typeof raw !== 'string') return '';
  const cleaned = raw.replace(/[\u0000-\u001f\u007f]+/g, ' ').trim();
  return cleaned.length > CODE_LIGHTS_MAX_TITLE ? cleaned.slice(0, CODE_LIGHTS_MAX_TITLE).trimEnd() : cleaned;
}

/** Checks whether /api/features enables Code lights and gives a valid bare https origin. */
export function isCodeLightsCapabilityOn(
  features: { flags?: Record<string, unknown> | null; continue?: { origin?: unknown } | null } | null | undefined,
): { on: boolean; origin: string } {
  const flag = features?.flags?.codeLights === true;
  const origin = safeCodeOrigin(features?.continue?.origin);
  return flag && origin ? { on: true, origin } : { on: false, origin: '' };
}

function compareThreads(a: CodeThreadLight, b: CodeThreadLight): number {
  const rank = STATE_RANK[a.state] - STATE_RANK[b.state];
  if (rank !== 0) return rank;
  const diff = Date.parse(b.since) - Date.parse(a.since);
  if (diff !== 0) return diff;
  return a.id.localeCompare(b.id);
}

/**
 * Validates and strips a response from GET /api/code/threads/lights.
 * Allowlists only { id, title, state, since } and throws if the envelope is invalid or every row is malformed.
 */
export function parseCodeLightsResponse(raw: unknown): CodeLightsResponse {
  if (!raw || typeof raw !== 'object' || Array.isArray(raw)) {
    throw new Error('Malformed code lights response');
  }
  const body = raw as Record<string, unknown>;
  if (body.ok !== true) {
    throw new Error('Code lights unavailable');
  }
  if (!isSafeCodeId(body.environmentId)) {
    throw new Error('Invalid code lights environmentId');
  }
  if (!Array.isArray(body.threads)) {
    throw new Error('Invalid code lights list');
  }
  const seen = new Set<string>();
  const threads: CodeThreadLight[] = [];
  for (const item of body.threads) {
    if (!item || typeof item !== 'object' || Array.isArray(item)) continue;
    const row = item as Record<string, unknown>;
    if (!isSafeCodeId(row.id) || !isCodeThreadState(row.state)) continue;
    const since = parseIsoUtc(row.since);
    if (!since) continue;
    const title = cleanCodeTitle(row.title);
    if (!title) continue;
    if (seen.has(row.id)) continue;
    seen.add(row.id);
    threads.push({ id: row.id, title, state: row.state, since });
  }
  if (body.threads.length > 0 && threads.length === 0) {
    throw new Error('No valid code light rows');
  }
  threads.sort(compareThreads);
  return {
    ok: true,
    environmentId: body.environmentId,
    threads: threads.slice(0, CODE_LIGHTS_MAX_ROWS),
  };
}

/** Builds the URL that opens one thread in the Code room, or null if any piece is unsafe. */
export function codeThreadHref(origin: string, environmentId: string, threadId: string): string | null {
  const base = safeCodeOrigin(origin);
  if (!base || !isSafeCodeId(environmentId) || !isSafeCodeId(threadId)) return null;
  return `${base}/${encodeURIComponent(environmentId)}/${encodeURIComponent(threadId)}`;
}

/** Prefixes IDs with `code:` so Code lights can never collide with Novie task UUIDs. */
export function toDotsCodeLights(threads: readonly CodeThreadLight[]): DotsLightItem[] {
  return threads.map((t) => ({ id: `${CODE_LIGHTS_PREFIX}${t.id}`, state: t.state }));
}

/**
 * Merges Novie task lights and Code thread lights for the existing dots engine interface.
 * Returns no lights on the Diary moon picture. Orders needs -> ready -> working and caps at `max` (8).
 */
export function mergeDotsLights(
  picture: string,
  taskLights: readonly DotsLightItem[],
  codeLights: readonly DotsLightItem[],
  max: number = CODE_LIGHTS_MAX_DOTS,
): DotsLightItem[] {
  if (picture === 'moon' || max <= 0) return [];
  const seen = new Set<string>();
  const all: DotsLightItem[] = [];
  for (const item of [...taskLights, ...codeLights]) {
    if (!item?.id || !isCodeThreadState(item.state) || seen.has(item.id)) continue;
    seen.add(item.id);
    all.push({ id: item.id, state: item.state });
  }
  return all
    .map((item, idx) => ({ item, idx }))
    .sort((a, b) => STATE_RANK[a.item.state] - STATE_RANK[b.item.state] || a.idx - b.idx)
    .slice(0, max)
    .map(({ item }) => item);
}

/** Case-insensitive word match on thread titles only (no content is ever returned). */
export function findCodeThreads(
  threads: readonly CodeThreadLight[],
  query: string,
  locale?: string,
): CodeThreadLight[] {
  const norm = (s: string) => s.normalize('NFC').toLocaleLowerCase(locale);
  const words = norm(query).split(/\s+/).filter(Boolean);
  if (!words.length) return [];
  return threads.filter((t) => {
    const title = norm(t.title);
    return words.every((w) => title.includes(w));
  });
}

export function isDiaryRoute(surface: string | null | undefined, hash?: string | null): boolean {
  if (surface === 'diary') return true;
  if (typeof hash === 'string') {
    const cleaned = hash.replace(/^#/, '');
    if (cleaned === '/diary' || cleaned.startsWith('/diary/') || cleaned.startsWith('/diary?')) return true;
  }
  return false;
}

export function shouldPollCodeLights(input: { enabled: boolean; visible: boolean; onDiary: boolean }): boolean {
  return input.enabled && input.visible && !input.onDiary;
}

export function nextCodePollDelayMs(input: {
  status: CodeLightsStatus;
  threads: readonly CodeThreadLight[];
  searchOpen: boolean;
  failures: number;
}): number {
  if (input.status === 'error' || input.failures > 0) {
    const step = Math.max(0, input.failures - 1);
    return Math.min(CODE_LIGHTS_POLL_BACKOFF_CAP_MS, CODE_LIGHTS_POLL_ACTIVE_MS * 2 ** step);
  }
  const active = input.searchOpen || input.threads.some((t) => t.state === 'working' || t.state === 'needs');
  return active ? CODE_LIGHTS_POLL_ACTIVE_MS : CODE_LIGHTS_POLL_IDLE_MS;
}
