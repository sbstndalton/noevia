// Harness H40/H51a unified /t3/* bridge client for Noevia's /next modes.
// Strictly fail-closed: rejects invalid origins, protocol-relative, javascript:/data:, and Diary-targeting paths.
import { useCallback, useEffect, useRef, useState } from 'react';
import { postT3Handover } from '../../../../shared/api';

export const CANONICAL_T3_BASE_PATH = '/t3';
export const T3_STATUS_ENDPOINT = '/api/t3/status';
export const BACK_TO_TASK_MESSAGE_TYPE = 'noevia:back-to-task';
export const WATCH_IN_CODE_MESSAGE_TYPE = 'noevia:watch-in-code';
export const MAX_LINK_ID_LENGTH = 128;
export const MAX_HANDOVER_TARGET_BYTES = 1024;
export const MAX_TOP_LEVEL_TARGET_BYTES = 512;
export const MAX_HANDOVER_REQUEST_BYTES = 2048;

export type T3Mode = 'code' | 'chat' | 'settings' | 'tasks';

export const T3_SETTINGS_SECTIONS = [
  'providers',
  'models',
  'ai',
  'schedules',
  'notices',
  'usage',
  'environments',
  'agent',
  'integrations',
  'engine',
] as const;

export type T3SettingsSection = (typeof T3_SETTINGS_SECTIONS)[number];
const T3_SETTINGS_SECTION_SET = new Set<string>(T3_SETTINGS_SECTIONS);

export interface T3BridgeStatus {
  enabled: boolean;
  ready: boolean;
  basePath: string;
  origin?: string | null;
  handoverPath?: string | null;
  topLevel?: boolean;
  authMode?: string;
  modes?: string[];
}

export interface T3TopLevelStatus {
  basePath: string;
  origin: string;
  handoverPath: string;
}

export type T3BridgeState =
  | { status: 'loading' }
  | { status: 'ready'; basePath: string; authMode?: string; modes: string[]; origin?: string; handoverPath?: string; topLevel?: boolean }
  | { status: 'not-ready'; basePath: string; authMode?: string; modes: string[]; origin?: string; handoverPath?: string; topLevel?: boolean }
  | { status: 'off' }
  | { status: 'error'; code?: number };

export interface T3HandoverResponse {
  handoverUrl: string;
  frameOrigin: string;
  expiresInSec?: number;
  expiresAtMs?: number;
}

export type T3HandoverResult =
  | ({ ok: true } & T3HandoverResponse)
  | { ok: false; code?: number };

export interface T3HandoverRequest {
  handoverPath: string;
  expectedOrigin: string;
  basePath: string;
  targetPath: string;
  signal?: AbortSignal;
}

export type T3FrameSrcState =
  | { status: 'off' }
  | { status: 'loading' }
  | { status: 'ready'; src: string; expectedOrigin: string }
  | { status: 'error'; code?: number };

export interface UseT3FrameSrcOptions {
  basePath: string;
  frameOrigin?: string | null;
  handoverPath?: string | null;
  targetPath: string | null;
  enabled: boolean;
  retryNonce: number;
}

const SAME_ORIGIN_BASE = 'https://noevia.invalid';
const SAFE_BASE_PATH_RE = /^\/[A-Za-z0-9._-]+(?:\/[A-Za-z0-9._-]+)*$/;
const SAFE_LINK_ID_RE = /^[A-Za-z0-9._:@-]+$/;
const SAFE_TICKET_RE = /^[A-Za-z0-9._~-]+={0,2}$/;
const FORBIDDEN_PATH_RE = /diary|journal|notes[-_.]*to[-_.]*check/i;
const CONTROL_CHAR_RE = /[\u0000-\u001f\u007f]/;
const ENCODED_SLASH_RE = /%2f|%5c/i;
const DIARY_HASH_RE = /^#\/?diary(?:\/|\?|#|$)/i;

function utf8ByteLength(value: string): number {
  if (typeof TextEncoder !== 'undefined') return new TextEncoder().encode(value).byteLength;
  return unescape(encodeURIComponent(value)).length;
}

/** Returns true when the live browser hash targets the sealed Diary surface. */
export function isOnDiaryHash(): boolean {
  return typeof window !== 'undefined' && DIARY_HASH_RE.test(window.location.hash);
}

const NOEVIA_EXCLUSIVE_SETTINGS_PREFIXES = [
  '/settings/privacy',
  '/settings/appearance',
  '/settings/about',
  '/settings/account',
] as const;

const LOCKED_NOVIE_TASKS_PREFIXES = [
  '/agents/our-tasks',
  '/agents/tasks',
] as const;

function matchesPathOrPrefix(normalizedPath: string, prefixes: readonly string[]): boolean {
  return prefixes.some((prefix) => normalizedPath === prefix || normalizedPath.startsWith(`${prefix}/`));
}

function normalizeHandoverGuardPath(candidate: string): string {
  const raw = candidate.trim();
  const withoutHash = raw.startsWith('#') ? raw.slice(1) : raw;
  const qIdx = withoutHash.indexOf('?');
  const noQuery = qIdx >= 0 ? withoutHash.slice(0, qIdx) : withoutHash;
  const sIdx = noQuery.indexOf('#');
  const noFrag = sIdx >= 0 ? noQuery.slice(0, sIdx) : noQuery;
  const collapsed = noFrag.replace(/\/+/g, '/');
  const withLeadingSlash = collapsed.startsWith('/') ? collapsed : `/${collapsed}`;
  return (withLeadingSlash.replace(/\/+$/, '') || '/').toLowerCase();
}

/** Fail-closed guard for Option B `/next` top-level handover: returns true when `GET /api/t3/status` must not run. */
export function isNextTopLevelHandoverBlocked(opts: {
  surface: string;
  hash: string;
  herAt?: string | null;
}): boolean {
  if (typeof opts.surface !== 'string' || typeof opts.hash !== 'string') return true;
  if (opts.surface === 'diary' || isOnDiaryOrForbiddenHash(opts.hash)) return true;

  const candidates: string[] = [opts.hash];
  let current = opts.hash;
  let exhausted = true;
  for (let pass = 0; pass < 4; pass += 1) {
    let decoded: string;
    try {
      decoded = decodeURIComponent(current);
    } catch {
      return true;
    }
    if (decoded === current) {
      exhausted = false;
      break;
    }
    candidates.push(decoded);
    current = decoded;
  }
  if (exhausted) {
    if (/%[0-9a-f]{2}/i.test(current)) return true;
    try {
      if (decodeURIComponent(current) !== current) return true;
    } catch {
      return true;
    }
  }

  for (const candidate of candidates) {
    if (isOnDiaryOrForbiddenHash(candidate)) return true;
    const normalized = normalizeHandoverGuardPath(candidate);
    if (matchesPathOrPrefix(normalized, NOEVIA_EXCLUSIVE_SETTINGS_PREFIXES)) return true;
    if (matchesPathOrPrefix(normalized, LOCKED_NOVIE_TASKS_PREFIXES) && opts.herAt !== 'open') return true;
  }
  return false;
}

/** Returns true when `hash` (default: live browser hash) targets Diary or contains forbidden/encoded/traversal/control needles. */
export function isOnDiaryOrForbiddenHash(hash?: string): boolean {
  const h = hash !== undefined ? hash : (typeof window !== 'undefined' ? window.location.hash : '');
  return DIARY_HASH_RE.test(h) || ENCODED_SLASH_RE.test(h) || hasForbiddenDecodedContent(h);
}

/** Iteratively percent-decodes a string (up to 4 passes) and fails closed if malformed encoding, traversal, control chars, or Diary needles appear. */
function hasForbiddenDecodedContent(raw: string): boolean {
  let current = raw;
  for (let pass = 0; pass < 4; pass += 1) {
    if (CONTROL_CHAR_RE.test(current) || current.includes('\\') || current.includes('..')) return true;
    if (FORBIDDEN_PATH_RE.test(current)) return true;
    if (!current.includes('%')) return false;
    let next: string;
    try {
      next = decodeURIComponent(current);
    } catch {
      return true;
    }
    if (next === current) return false;
    current = next;
  }
  return current.includes('%') || CONTROL_CHAR_RE.test(current) || current.includes('\\') || current.includes('..') || FORBIDDEN_PATH_RE.test(current);
}

/** Validates that `basePath` is a strictly same-origin, non-protocol-relative path prefix (default `/t3`). */
export function safeT3BasePath(raw: unknown): string | null {
  if (typeof raw !== 'string' || raw.length === 0) return null;
  if (!raw.startsWith('/') || raw.includes('//')) return null;
  if (CONTROL_CHAR_RE.test(raw) || raw.includes('\\') || raw.includes(':')) return null;
  if (raw.includes('?') || raw.includes('#') || raw.includes('%') || ENCODED_SLASH_RE.test(raw)) return null;
  if (hasForbiddenDecodedContent(raw)) return null;
  const trimmed = raw.endsWith('/') && raw.length > 1 ? raw.slice(0, -1) : raw;
  if (!trimmed || trimmed === '/' || !SAFE_BASE_PATH_RE.test(trimmed)) return null;
  const segments = trimmed.slice(1).split('/');
  if (segments.some((seg) => seg === '.' || seg === '..' || FORBIDDEN_PATH_RE.test(seg))) return null;
  try {
    const parsed = new URL(trimmed, SAME_ORIGIN_BASE);
    if (parsed.origin !== SAME_ORIGIN_BASE || parsed.pathname !== trimmed || parsed.search || parsed.hash) {
      return null;
    }
  } catch {
    return null;
  }
  return trimmed;
}

/** Validates that `origin` is a canonical `https:`/`http:` origin with no path, query, hash, userinfo, whitespace, or Diary needles. */
export function safeT3Origin(raw: unknown): string | null {
  if (typeof raw !== 'string' || raw.length === 0) return null;
  if (raw === 'null' || raw === '*' || raw.trim() !== raw) return null;
  if (/\s/.test(raw) || CONTROL_CHAR_RE.test(raw)) return null;
  if (raw.includes('?') || raw.includes('#') || raw.includes('\\') || raw.includes('@') || raw.includes('%')) return null;
  if (hasForbiddenDecodedContent(raw)) return null;
  let parsed: URL;
  try {
    parsed = new URL(raw);
  } catch {
    return null;
  }
  if (parsed.protocol !== 'https:' && parsed.protocol !== 'http:') return null;
  if (parsed.username !== '' || parsed.password !== '') return null;
  if (parsed.pathname !== '/' || parsed.search !== '' || parsed.hash !== '') return null;
  if (parsed.origin === 'null' || !parsed.origin) return null;
  if (raw !== parsed.origin && raw !== `${parsed.origin}/`) return null;
  if (FORBIDDEN_PATH_RE.test(parsed.origin)) return null;
  return parsed.origin;
}

/** Validates that `handoverPath` is a strictly same-origin `/api/...` path with no traversal, query, hash, encoding, or Diary needles. */
export function safeT3HandoverPath(raw: unknown): string | null {
  if (typeof raw !== 'string' || raw.length === 0) return null;
  if (!raw.startsWith('/api/') || raw.includes('//')) return null;
  if (/\s/.test(raw) || CONTROL_CHAR_RE.test(raw) || raw.includes('\\') || raw.includes(':')) return null;
  if (raw.includes('?') || raw.includes('#') || raw.includes('%') || ENCODED_SLASH_RE.test(raw)) return null;
  if (raw.endsWith('/') || !SAFE_BASE_PATH_RE.test(raw)) return null;
  if (hasForbiddenDecodedContent(raw)) return null;
  const segments = raw.slice(1).split('/');
  if (segments.some((seg) => seg === '.' || seg === '..' || FORBIDDEN_PATH_RE.test(seg))) return null;
  try {
    const parsed = new URL(raw, SAME_ORIGIN_BASE);
    if (parsed.origin !== SAME_ORIGIN_BASE || parsed.pathname !== raw || parsed.search || parsed.hash) {
      return null;
    }
  } catch {
    return null;
  }
  return raw;
}

/** Returns true when `frameOrigin` is a valid origin distinct from the current window origin (or when no window exists). */
export function isCrossOriginT3(frameOrigin?: string | null): boolean {
  if (!frameOrigin) return false;
  const safeOrig = safeT3Origin(frameOrigin);
  if (!safeOrig) return false;
  if (typeof window === 'undefined') return true;
  return safeOrig !== window.location.origin;
}

/** Validates an opaque thread or task identifier against a strict allowlist before placing it into a URL or route hash. */
export function safeLinkId(raw: unknown): string | null {
  if (typeof raw !== 'string') return null;
  if (raw.length === 0 || raw.length > MAX_LINK_ID_LENGTH) return null;
  if (raw === '.' || raw.includes('..')) return null;
  if (!SAFE_LINK_ID_RE.test(raw)) return null;
  return raw;
}

/** Parses `GET /api/t3/status` fail-closed for the requested mode (`code` by default). Invalid `basePath` yields `error`; missing mode yields `off`. */
export function parseT3StatusForMode(
  raw: unknown,
  mode: T3Mode,
): Exclude<T3BridgeState, { status: 'loading' }> {
  if (!raw || typeof raw !== 'object') return { status: 'off' };
  const record = raw as Record<string, unknown>;
  if (record.enabled !== true) return { status: 'off' };
  // Option B top-level handover owns navigation when topLevel === true; legacy iframe hosts stay OFF.
  if (record.topLevel === true) return { status: 'off' };

  const basePath = record.basePath === undefined ? CANONICAL_T3_BASE_PATH : safeT3BasePath(record.basePath);
  if (!basePath) return { status: 'error' };

  let modes: string[];
  if (record.modes === undefined) {
    // Preserve Step 1B default for Code; Chat/Settings/Tasks stay OFF unless explicitly advertised.
    modes = ['code'];
  } else if (Array.isArray(record.modes)) {
    modes = record.modes.filter((m): m is string => typeof m === 'string');
  } else {
    return { status: 'off' };
  }
  if (!modes.includes(mode)) return { status: 'off' };

  let origin: string | undefined;
  if (record.origin !== undefined && record.origin !== null) {
    const safeOrigin = safeT3Origin(record.origin);
    if (!safeOrigin) return { status: 'error' };
    origin = safeOrigin;
  }

  let handoverPath: string | undefined;
  if (record.handoverPath !== undefined && record.handoverPath !== null) {
    const safeHp = safeT3HandoverPath(record.handoverPath);
    if (!safeHp) return { status: 'error' };
    handoverPath = safeHp;
  }

  // Option C contract: whenever `origin` is configured, a validated same-origin `handoverPath` is required.
  if (origin !== undefined && !handoverPath) {
    return { status: 'error' };
  }

  const authMode = typeof record.authMode === 'string' && record.authMode.length > 0 ? record.authMode : undefined;
  const extras = {
    ...(origin !== undefined ? { origin } : {}),
    ...(handoverPath !== undefined ? { handoverPath } : {}),
  };
  if (record.ready === true) {
    return { status: 'ready', basePath, authMode, modes, ...extras };
  }
  return { status: 'not-ready', basePath, authMode, modes, ...extras };
}

/** Fail-closed parser for Option B `/next` 1-hop top-level handover status.
 *  Returns non-null ONLY when `enabled === true && ready === true && topLevel === true`,
 *  `basePath`, `origin`, and `handoverPath` pass strict validation, AND `origin` is strictly cross-origin. */
export function parseT3TopLevelStatus(
  raw: unknown,
  currentOrigin?: string,
): T3TopLevelStatus | null {
  if (!raw || typeof raw !== 'object') return null;
  const record = raw as Record<string, unknown>;
  if (record.enabled !== true || record.ready !== true || record.topLevel !== true) return null;

  const basePath = safeT3BasePath(record.basePath ?? CANONICAL_T3_BASE_PATH);
  if (!basePath) return null;

  const origin = safeT3Origin(record.origin);
  if (!origin) return null;

  const effectiveCurrent =
    currentOrigin !== undefined
      ? currentOrigin
      : (typeof window !== 'undefined' ? window.location.origin : '');
  const safeCurrent = safeT3Origin(effectiveCurrent);
  if (!safeCurrent || origin === safeCurrent) return null;

  const handoverPath = safeT3HandoverPath(record.handoverPath);
  if (!handoverPath) return null;

  return { basePath, origin, handoverPath };
}

/** Maps a `/next` hash route to its non-embedded top-level T3 target path, or `null` on Diary/forbidden/unsafe input. */
export function mapNextHashToT3TopLevelTarget(basePath: string, hash: string): string | null {
  const safeBase = safeT3BasePath(basePath);
  if (!safeBase) return null;
  if (typeof hash !== 'string') return null;

  // HARD DIARY WALL: reject Diary hashes and forbidden/traversal/control/malformed-encoded content before any mapping.
  if (DIARY_HASH_RE.test(hash)) return null;
  if (ENCODED_SLASH_RE.test(hash)) return null;
  if (hasForbiddenDecodedContent(hash)) return null;

  const raw = hash.trim();
  const withoutHash = raw.startsWith('#') ? raw.slice(1) : raw;
  const qIdx = withoutHash.indexOf('?');
  const rawPath = qIdx >= 0 ? withoutHash.slice(0, qIdx) : withoutHash;
  const pathPart = (rawPath.replace(/\/+$/, '') || '/');
  const lowerPath = pathPart.toLowerCase();

  let result: string;
  if (lowerPath === '/chat' || lowerPath.startsWith('/chat/')) {
    result = `${safeBase}/?room=chat`;
  } else if (
    lowerPath === '/code'
    || lowerPath.startsWith('/code/')
    || lowerPath === '/agents/more/code'
    || lowerPath.startsWith('/agents/more/code/')
  ) {
    let threadId = readCodeLinkParams(raw.startsWith('#') ? raw : `#${raw}`).threadId;
    if (!threadId && lowerPath.startsWith('/code/')) {
      const seg = pathPart.slice('/code/'.length);
      if (seg && !seg.includes('/')) {
        try {
          const decoded = decodeURIComponent(seg);
          const validated = safeLinkId(decoded);
          if (validated && !hasForbiddenDecodedContent(decoded)) threadId = validated;
        } catch {
          // Ignore malformed percent-encoding.
        }
      }
    }
    result = threadId ? `${safeBase}/threads/${encodeURIComponent(threadId)}` : `${safeBase}/`;
  } else if (
    lowerPath === '/agents/tasks'
    || lowerPath.startsWith('/agents/tasks/')
    || lowerPath === '/agents/our-tasks'
    || lowerPath.startsWith('/agents/our-tasks/')
    || lowerPath === '/tasks'
    || lowerPath.startsWith('/tasks/')
  ) {
    result = `${safeBase}/tasks`;
  } else if (
    lowerPath === '/agents/more/made'
    || lowerPath.startsWith('/agents/more/made/')
    || lowerPath === '/make'
    || lowerPath.startsWith('/make/')
  ) {
    result = `${safeBase}/make`;
  } else if (
    lowerPath === '/workspace/novie-computer'
    || lowerPath.startsWith('/workspace/novie-computer/')
    || lowerPath === '/novie-computer'
    || lowerPath.startsWith('/novie-computer/')
  ) {
    result = `${safeBase}/novie-computer`;
  } else if (lowerPath === '/agents') {
    result = `${safeBase}/novie`;
  } else if (lowerPath === '/settings/usage' || lowerPath.startsWith('/settings/usage/')) {
    result = `${safeBase}/usage`;
  } else if (lowerPath === '/settings' || lowerPath.startsWith('/settings/')) {
    result = `${safeBase}/settings`;
  } else {
    result = `${safeBase}/`;
  }

  if (!result.startsWith(`${safeBase}/`)) return null;
  if (utf8ByteLength(result) > MAX_TOP_LEVEL_TARGET_BYTES) return null;
  if (CONTROL_CHAR_RE.test(result) || /\s/.test(result)) return null;
  if (result.includes('#') || result.includes('..') || result.includes('\\') || result.includes('//') || result.includes('://')) {
    return null;
  }
  if (hasForbiddenDecodedContent(result)) return null;
  const resultPath = result.split('?')[0];
  if (pathTargetsHandover(resultPath, safeBase)) return null;
  if (!isSafeHandoverTargetPath(result, safeBase)) return null;
  return result;
}

/** Parses `GET /api/t3/status` fail-closed. Invalid `basePath` yields `error`; missing `mode` (default `'code'`) yields `off`. */
export function parseT3Status(
  raw: unknown,
  mode: T3Mode = 'code',
): Exclude<T3BridgeState, { status: 'loading' }> {
  return parseT3StatusForMode(raw, mode);
}

/** Builds a strictly same-origin embed URL for the real T3 Code web app, or `null` if invalid. */
export function buildT3EmbedUrl(
  basePath: string,
  opts?: { threadId?: string | null; fromTaskId?: string | null },
): string | null {
  const safeBase = safeT3BasePath(basePath);
  if (!safeBase) return null;

  const rawThread = opts?.threadId;
  const rawTask = opts?.fromTaskId;

  const hasThread = rawThread !== undefined && rawThread !== null && rawThread !== '';
  const hasTask = rawTask !== undefined && rawTask !== null && rawTask !== '';

  const threadId = hasThread ? safeLinkId(rawThread) : null;
  const fromTaskId = hasTask ? safeLinkId(rawTask) : null;
  if (hasThread && (!threadId || hasForbiddenDecodedContent(rawThread as string))) return null;
  if (hasTask && (!fromTaskId || hasForbiddenDecodedContent(rawTask as string))) return null;

  const pathPart = threadId ? `${safeBase}/threads/${encodeURIComponent(threadId)}` : `${safeBase}/`;
  const queryPart = fromTaskId ? `?embed=noevia&fromTask=${encodeURIComponent(fromTaskId)}` : '?embed=noevia';
  const result = `${pathPart}${queryPart}`;

  if (!result.startsWith('/') || result.startsWith('//')) return null;
  try {
    const parsed = new URL(result, SAME_ORIGIN_BASE);
    if (parsed.origin !== SAME_ORIGIN_BASE) return null;
  } catch {
    return null;
  }
  return result;
}

/** Builds a strictly same-origin non-embedded full-screen URL for the real T3 Code web app, or `null` if invalid. */
export function buildT3FullUrl(
  basePath: string,
  opts?: { threadId?: string | null; fromTaskId?: string | null },
): string | null {
  const safeBase = safeT3BasePath(basePath);
  if (!safeBase) return null;

  const rawThread = opts?.threadId;
  const rawTask = opts?.fromTaskId;

  const hasThread = rawThread !== undefined && rawThread !== null && rawThread !== '';
  const hasTask = rawTask !== undefined && rawTask !== null && rawTask !== '';

  const threadId = hasThread ? safeLinkId(rawThread) : null;
  const fromTaskId = hasTask ? safeLinkId(rawTask) : null;
  if (hasThread && (!threadId || hasForbiddenDecodedContent(rawThread as string))) return null;
  if (hasTask && (!fromTaskId || hasForbiddenDecodedContent(rawTask as string))) return null;

  const pathPart = threadId ? `${safeBase}/threads/${encodeURIComponent(threadId)}` : `${safeBase}/`;
  const queryPart = fromTaskId ? `?fromTask=${encodeURIComponent(fromTaskId)}` : '';
  const result = `${pathPart}${queryPart}`;

  if (!result.startsWith('/') || result.startsWith('//') || hasForbiddenDecodedContent(result)) return null;
  try {
    const parsed = new URL(result, SAME_ORIGIN_BASE);
    if (parsed.origin !== SAME_ORIGIN_BASE) return null;
  } catch {
    return null;
  }
  return result;
}

/** Builds a strictly same-origin embed URL for the real T3 Chat mode, or `null` if invalid. */
export function buildT3ChatEmbedUrl(basePath: string, threadId?: string | null): string | null {
  const safeBase = safeT3BasePath(basePath);
  if (!safeBase) return null;

  const hasThread = threadId !== undefined && threadId !== null && threadId !== '';
  const safeThread = hasThread ? safeLinkId(threadId) : null;
  if (hasThread && (!safeThread || hasForbiddenDecodedContent(threadId as string))) return null;

  const pathPart = safeThread ? `${safeBase}/threads/${encodeURIComponent(safeThread)}` : `${safeBase}/`;
  const result = `${pathPart}?embed=noevia&room=chat`;

  if (!result.startsWith('/') || result.startsWith('//')) return null;
  try {
    const parsed = new URL(result, SAME_ORIGIN_BASE);
    if (parsed.origin !== SAME_ORIGIN_BASE) return null;
  } catch {
    return null;
  }
  return result;
}

/** Builds a strictly same-origin full-screen URL for the real T3 Chat mode, or `null` if invalid. */
export function buildT3ChatFullUrl(basePath: string, threadId?: string | null): string | null {
  const safeBase = safeT3BasePath(basePath);
  if (!safeBase) return null;

  const hasThread = threadId !== undefined && threadId !== null && threadId !== '';
  const safeThread = hasThread ? safeLinkId(threadId) : null;
  if (hasThread && (!safeThread || hasForbiddenDecodedContent(threadId as string))) return null;

  const pathPart = safeThread ? `${safeBase}/threads/${encodeURIComponent(safeThread)}` : `${safeBase}/`;
  const result = `${pathPart}?room=chat`;

  if (!result.startsWith('/') || result.startsWith('//')) return null;
  try {
    const parsed = new URL(result, SAME_ORIGIN_BASE);
    if (parsed.origin !== SAME_ORIGIN_BASE) return null;
  } catch {
    return null;
  }
  return result;
}

/** Maps a Noevia Settings page/subroute to its strict closed-allowlist unified section, or `null` for Noevia-exclusive / Diary / unknown panes. */
export function t3SettingsSectionForPage(page: string, subroute?: string): T3SettingsSection | null {
  if (typeof page !== 'string') return null;
  if (subroute !== undefined && typeof subroute !== 'string') return null;

  const pageRaw = page.trim();
  const subRaw = (subroute ?? '').trim();
  if ((pageRaw && hasForbiddenDecodedContent(pageRaw)) || (subRaw && hasForbiddenDecodedContent(subRaw))) {
    return null;
  }

  const pageNorm = pageRaw.toLowerCase();
  const cleanedSub = subRaw.replace(/^#/, '').replace(/^\/+/, '').toLowerCase();
  const hashIdx = cleanedSub.indexOf('#');
  const head = (hashIdx >= 0 ? cleanedSub.slice(0, hashIdx) : cleanedSub).trim();
  const frag = (hashIdx >= 0 ? cleanedSub.slice(hashIdx + 1) : '').trim();

  if (cleanedSub) {
    if (frag) {
      if (frag === 'usage' && (head === 'engine' || head === 'accounts-ai' || pageNorm === 'engine' || pageNorm === 'providers')) {
        return 'usage';
      }
      if (frag === 'models' && (head === 'engine' || head === 'accounts-ai' || pageNorm === 'engine')) {
        return 'models';
      }
      if (frag === 'ai' && (head === 'engine' || head === 'accounts-ai' || pageNorm === 'engine')) {
        return 'ai';
      }
      if ((frag === 'providers' || frag === 'api-providers' || frag === 'agent-providers') && (head === 'accounts-ai' || head === 'providers' || pageNorm === 'providers')) {
        return 'providers';
      }
      if (frag === 'engine' && (head === 'accounts-ai' || head === 'engine' || pageNorm === 'engine')) {
        return 'engine';
      }
      if (frag === 'agent' && (head === 'agents-automation' || head === 'agent' || pageNorm === 'agent')) {
        return 'agent';
      }
      if ((frag === 'environments' || frag === 'workspaces') && (head === 'agents-automation' || head === 'environments' || pageNorm === 'environments')) {
        return 'environments';
      }
      if (frag === 'integrations' && (head === 'agents-automation' || head === 'integrations' || pageNorm === 'integrations')) {
        return 'integrations';
      }
      if (frag === 'schedules' && (head === 'agents-automation' || head === 'agent' || head === 'schedules' || pageNorm === 'agent' || pageNorm === 'environments')) {
        return 'schedules';
      }
      if (frag === 'notices' && (head === 'system' || head === 'about' || head === 'notices' || pageNorm === 'about')) {
        return 'notices';
      }
      return null;
    }

    if (head === 'api-providers' || head === 'agent-providers') return 'providers';
    if (head === 'workspaces') return 'environments';
    if (T3_SETTINGS_SECTION_SET.has(head)) return head as T3SettingsSection;
    return null;
  }

  return T3_SETTINGS_SECTION_SET.has(pageNorm) ? (pageNorm as T3SettingsSection) : null;
}

/** Builds a strictly same-origin embed URL for the unified Settings workspace, or `null` if `basePath` or `section` is invalid. */
export function t3SettingsFrameUrl(basePath: string, section?: T3SettingsSection | null): string | null {
  const safeBase = safeT3BasePath(basePath);
  if (!safeBase) return null;

  let query = '?embed=noevia';
  if (section !== undefined && section !== null) {
    if (typeof section !== 'string' || !T3_SETTINGS_SECTION_SET.has(section)) return null;
    query = `?embed=noevia&section=${encodeURIComponent(section)}`;
  }

  const result = `${safeBase}/settings${query}`;
  if (!result.startsWith('/') || result.startsWith('//')) return null;
  if (hasForbiddenDecodedContent(result)) return null;
  try {
    const parsed = new URL(result, SAME_ORIGIN_BASE);
    if (parsed.origin !== SAME_ORIGIN_BASE) return null;
  } catch {
    return null;
  }
  return result;
}

export type T3TasksTab = 'tasks' | 'routines';

/** Builds a strictly same-origin embed URL for the unified Tasks workspace, or `null` if `basePath`, `taskId`, or `tab` is invalid. */
export function t3TasksFrameUrl(
  basePath: string,
  opts?: { taskId?: string; tab?: T3TasksTab },
): string | null {
  const safeBase = safeT3BasePath(basePath);
  if (!safeBase) return null;

  const params: string[] = ['embed=noevia'];

  const rawTask = opts?.taskId;
  if (rawTask !== undefined && rawTask !== null && rawTask !== '') {
    const safeTask = safeLinkId(rawTask);
    if (!safeTask || hasForbiddenDecodedContent(rawTask)) return null;
    params.push(`task=${encodeURIComponent(safeTask)}`);
  }

  const rawTab = opts?.tab;
  if (rawTab !== undefined && rawTab !== null) {
    if (rawTab !== 'tasks' && rawTab !== 'routines') return null;
    params.push(`tab=${encodeURIComponent(rawTab)}`);
  }

  const result = `${safeBase}/tasks?${params.join('&')}`;
  if (!result.startsWith('/') || result.startsWith('//')) return null;
  if (hasForbiddenDecodedContent(result)) return null;
  try {
    const parsed = new URL(result, SAME_ORIGIN_BASE);
    if (parsed.origin !== SAME_ORIGIN_BASE) return null;
  } catch {
    return null;
  }
  return result;
}

/** Validates a same-origin `noevia:back-to-task` postMessage payload and returns its task id, or `null`. */
export function parseBackToTaskMessage(
  ev: { origin: string; data: unknown },
  expectedOrigin: string,
): string | null {
  if (typeof expectedOrigin !== 'string' || expectedOrigin.length === 0 || expectedOrigin === 'null') return null;
  if (ev.origin !== expectedOrigin) return null;
  if (!ev.data || typeof ev.data !== 'object') return null;
  const data = ev.data as Record<string, unknown>;
  if (data.type !== BACK_TO_TASK_MESSAGE_TYPE) return null;
  return safeLinkId(data.taskId);
}

/** Target route hash when returning from an embedded T3 thread back to a Noevia task. */
export function backToTaskHash(taskId: string): string {
  return `#/agents/our-tasks/${encodeURIComponent(taskId)}`;
}

/** Validates a `noevia:watch-in-code` postMessage payload strictly fail-closed against `expectedOrigin`, allowlist IDs, and Diary/traversal needles. */
export function parseWatchInCodeMessage(
  ev: { origin: string; data: unknown },
  expectedOrigin: string,
): { threadId: string; taskId?: string } | null {
  if (
    typeof expectedOrigin !== 'string'
    || expectedOrigin.length === 0
    || expectedOrigin === 'null'
    || expectedOrigin === '*'
  ) {
    return null;
  }
  if (ev.origin !== expectedOrigin) return null;
  if (!ev.data || typeof ev.data !== 'object') return null;
  const data = ev.data as Record<string, unknown>;
  if (data.type !== WATCH_IN_CODE_MESSAGE_TYPE) return null;
  if (typeof data.threadId !== 'string') return null;
  const threadId = safeLinkId(data.threadId);
  if (!threadId || hasForbiddenDecodedContent(data.threadId)) return null;
  if (data.taskId !== undefined && data.taskId !== null && data.taskId !== '') {
    if (typeof data.taskId !== 'string') return null;
    const taskId = safeLinkId(data.taskId);
    if (!taskId || hasForbiddenDecodedContent(data.taskId)) return null;
    return { threadId, taskId };
  }
  return { threadId };
}

/** Builds a strictly validated `#/agents/more/code/<threadId>[?fromTask=<taskId>]` route hash, or `null` if invalid/forbidden. */
export function watchInCodeHash(threadId: string, taskId?: string | null): string | null {
  if (typeof threadId !== 'string') return null;
  const safeThread = safeLinkId(threadId);
  if (!safeThread || hasForbiddenDecodedContent(threadId)) return null;
  if (taskId !== undefined && taskId !== null && taskId !== '') {
    if (typeof taskId !== 'string') return null;
    const safeTask = safeLinkId(taskId);
    if (!safeTask || hasForbiddenDecodedContent(taskId)) return null;
    return `#/agents/more/code/${encodeURIComponent(safeThread)}?fromTask=${encodeURIComponent(safeTask)}`;
  }
  return `#/agents/more/code/${encodeURIComponent(safeThread)}`;
}

/** Safely extracts optional `threadId` and `fromTaskId` deep-link parameters from `#/agents/more/code...`. */
export function readCodeLinkParams(hash: string): { threadId?: string; fromTaskId?: string } {
  const clean = hash.replace(/^#/, '');
  const qIndex = clean.indexOf('?');
  const pathPart = qIndex >= 0 ? clean.slice(0, qIndex) : clean;
  const searchPart = qIndex >= 0 ? clean.slice(qIndex + 1) : '';
  const result: { threadId?: string; fromTaskId?: string } = {};

  const match = /^\/agents\/more\/code\/([^/]+)$/.exec(pathPart);
  if (match) {
    try {
      const decoded = decodeURIComponent(match[1]);
      const id = safeLinkId(decoded);
      if (id && !hasForbiddenDecodedContent(decoded)) result.threadId = id;
    } catch {
      // Ignore malformed percent-encoding.
    }
  }

  if (searchPart) {
    const params = new URLSearchParams(searchPart);
    const rawThread = params.get('thread');
    const threadParam = rawThread ? safeLinkId(rawThread) : null;
    if (!result.threadId && threadParam && rawThread && !hasForbiddenDecodedContent(rawThread)) {
      result.threadId = threadParam;
    }
    const rawFromTask = params.get('fromTask');
    const fromTaskParam = rawFromTask ? safeLinkId(rawFromTask) : null;
    if (fromTaskParam && rawFromTask && !hasForbiddenDecodedContent(rawFromTask)) {
      result.fromTaskId = fromTaskParam;
    }
  }
  return result;
}

/** Reads `GET /api/t3/status` over same-origin credentials without logging response contents. */
export async function fetchT3Status(signal?: AbortSignal, mode: T3Mode = 'code'): Promise<T3BridgeState> {
  let res: Response;
  try {
    res = await fetch(T3_STATUS_ENDPOINT, {
      credentials: 'same-origin',
      cache: 'no-store',
      headers: { Accept: 'application/json' },
      signal,
    });
  } catch {
    return { status: 'error' };
  }
  if (res.status === 404) return { status: 'off' };
  if (!res.ok) return { status: 'error', code: res.status };
  try {
    const body: unknown = await res.json();
    return parseT3StatusForMode(body, mode);
  } catch {
    return { status: 'error' };
  }
}

function pathTargetsHandover(pathOnly: string, safeBase: string): boolean {
  let current = pathOnly;
  const handoverExact = `${safeBase}/_handover`.toLowerCase();
  const handoverPrefix = `${handoverExact}/`;
  for (let pass = 0; pass < 4; pass += 1) {
    const lower = current.toLowerCase();
    if (lower === handoverExact || lower.startsWith(handoverPrefix)) return true;
    if (!current.includes('%')) return false;
    let next: string;
    try {
      next = decodeURIComponent(current);
    } catch {
      return true;
    }
    if (next === current) return false;
    current = next;
  }
  return true;
}

/** Validates a handover `targetPath` relative to `basePath` before sending `POST <handoverPath>`. */
export function isSafeHandoverTargetPath(targetPath: unknown, basePath: string): boolean {
  const safeBase = safeT3BasePath(basePath);
  if (!safeBase) return false;
  if (typeof targetPath !== 'string' || targetPath.length === 0) return false;
  if (utf8ByteLength(targetPath) > MAX_HANDOVER_TARGET_BYTES) return false;
  if (CONTROL_CHAR_RE.test(targetPath) || /\s/.test(targetPath)) return false;
  if (targetPath.includes('#') || targetPath.includes('..') || targetPath.includes('\\') || targetPath.includes('//') || targetPath.includes('://')) {
    return false;
  }
  if (ENCODED_SLASH_RE.test(targetPath)) return false;
  const normalized = targetPath === safeBase ? `${safeBase}/` : targetPath;
  if (!normalized.startsWith(`${safeBase}/`)) return false;
  if (hasForbiddenDecodedContent(normalized)) return false;
  const qIdx = normalized.indexOf('?');
  const pathOnly = qIdx >= 0 ? normalized.slice(0, qIdx) : normalized;
  if (pathTargetsHandover(pathOnly, safeBase)) return false;
  try {
    const parsed = new URL(normalized, SAME_ORIGIN_BASE);
    if (parsed.origin !== SAME_ORIGIN_BASE || parsed.hash !== '' || !parsed.pathname.startsWith(`${safeBase}/`)) {
      return false;
    }
    if (pathTargetsHandover(parsed.pathname, safeBase)) return false;
  } catch {
    return false;
  }
  return true;
}

/** Fail-closed validator for `POST <handoverPath>` JSON responses. Never logs or leaks the ticket. */
export function validateHandoverResponse(
  raw: unknown,
  expectedOrigin: string,
  basePath: string,
): T3HandoverResponse | null {
  const safeOrigin = safeT3Origin(expectedOrigin);
  const safeBase = safeT3BasePath(basePath);
  if (!safeOrigin || !safeBase || !raw || typeof raw !== 'object') return null;

  const rec = raw as Record<string, unknown>;
  if (typeof rec.handoverUrl !== 'string' || rec.handoverUrl.length === 0) return null;
  if (CONTROL_CHAR_RE.test(rec.handoverUrl) || /\s/.test(rec.handoverUrl)) return null;

  const hashIdx = rec.handoverUrl.indexOf('#');
  if (hashIdx < 0) return null;
  if (rec.handoverUrl.slice(0, hashIdx).includes('?')) return null;

  let parsed: URL;
  try {
    parsed = new URL(rec.handoverUrl);
  } catch {
    return null;
  }
  if (parsed.protocol !== 'https:' && parsed.protocol !== 'http:') return null;
  if (parsed.username !== '' || parsed.password !== '') return null;
  if (parsed.origin !== safeOrigin) return null;
  if (parsed.pathname !== `${safeBase}/_handover`) return null;
  if (parsed.search !== '') return null;
  if (parsed.hash.length <= 1) return null;
  const ticket = parsed.hash.slice(1);
  if (!SAFE_TICKET_RE.test(ticket)) return null;

  if (rec.frameOrigin !== undefined) {
    if (typeof rec.frameOrigin !== 'string' || rec.frameOrigin !== safeOrigin) return null;
  }

  const out: T3HandoverResponse = {
    handoverUrl: rec.handoverUrl,
    frameOrigin: safeOrigin,
  };
  if (typeof rec.expiresInSec === 'number' && Number.isFinite(rec.expiresInSec) && rec.expiresInSec > 0) {
    out.expiresInSec = rec.expiresInSec;
  }
  if (typeof rec.expiresAtMs === 'number' && Number.isFinite(rec.expiresAtMs) && rec.expiresAtMs > 0) {
    out.expiresAtMs = rec.expiresAtMs;
  }
  return out;
}

/** Mints a single-use cross-origin handover ticket via same-origin `POST <handoverPath>` with CSRF header. Never logs or stores the ticket. */
export async function requestT3Handover(req: T3HandoverRequest): Promise<T3HandoverResult> {
  if (isOnDiaryHash()) return { ok: false };
  const safeHp = safeT3HandoverPath(req.handoverPath);
  const safeOrigin = safeT3Origin(req.expectedOrigin);
  const safeBase = safeT3BasePath(req.basePath);
  if (!safeHp || !safeOrigin || !safeBase) return { ok: false };

  const normalizedTarget = req.targetPath === safeBase ? `${safeBase}/` : req.targetPath;
  if (!isSafeHandoverTargetPath(normalizedTarget, safeBase)) return { ok: false };

  const body = JSON.stringify({ targetPath: normalizedTarget });
  if (utf8ByteLength(body) > MAX_HANDOVER_REQUEST_BYTES) return { ok: false };

  let res: Response;
  try {
    res = await postT3Handover(safeHp, body, req.signal);
  } catch {
    return { ok: false };
  }
  if (!res.ok) return { ok: false, code: res.status };

  try {
    const data: unknown = await res.json();
    const validated = validateHandoverResponse(data, safeOrigin, safeBase);
    if (!validated) return { ok: false };
    return { ok: true, ...validated };
  } catch {
    return { ok: false };
  }
}

/** Resolves an iframe `src` and exact expected `postMessage` origin for same-origin or Option C cross-origin mode. */
export function useT3FrameSrc({
  basePath,
  frameOrigin,
  handoverPath,
  targetPath,
  enabled,
  retryNonce,
}: UseT3FrameSrcOptions): T3FrameSrcState {
  const hasRawOrigin = frameOrigin !== undefined && frameOrigin !== null && frameOrigin !== '';
  const safeOrig = hasRawOrigin ? safeT3Origin(frameOrigin) : null;
  const selfOrigin = typeof window !== 'undefined' ? window.location.origin : '';
  const invalidOrigin = hasRawOrigin && !safeOrig;
  const isCrossOrigin = Boolean(safeOrig && (!selfOrigin || safeOrig !== selfOrigin));
  const safeHp = handoverPath ? safeT3HandoverPath(handoverPath) : null;
  const onDiary = isOnDiaryHash();
  const reqKey = enabled && !onDiary && isCrossOrigin && targetPath && safeOrig && safeHp
    ? `${basePath}|${safeOrig}|${safeHp}|${targetPath}|${retryNonce}`
    : '';

  const [minted, setMinted] = useState<{ key: string; state: T3FrameSrcState } | null>(null);
  const aliveRef = useRef(true);
  const seqRef = useRef(0);

  useEffect(() => {
    aliveRef.current = true;
    if (!reqKey || !safeOrig || !safeHp || !targetPath) {
      return () => {
        aliveRef.current = false;
        seqRef.current += 1;
      };
    }

    const controller = typeof AbortController !== 'undefined' ? new AbortController() : null;
    const mine = (seqRef.current += 1);

    requestT3Handover({
      handoverPath: safeHp,
      expectedOrigin: safeOrig,
      basePath,
      targetPath,
      signal: controller?.signal,
    })
      .then((res) => {
        if (!aliveRef.current || mine !== seqRef.current || controller?.signal.aborted) return;
        if (res.ok) {
          setMinted({
            key: reqKey,
            state: { status: 'ready', src: res.handoverUrl, expectedOrigin: res.frameOrigin },
          });
        } else {
          setMinted({
            key: reqKey,
            state: res.code !== undefined ? { status: 'error', code: res.code } : { status: 'error' },
          });
        }
      })
      .catch(() => {
        if (!aliveRef.current || mine !== seqRef.current || controller?.signal.aborted) return;
        setMinted({ key: reqKey, state: { status: 'error' } });
      });

    return () => {
      aliveRef.current = false;
      seqRef.current += 1;
      controller?.abort();
      setMinted(null);
    };
  }, [reqKey, basePath, safeOrig, safeHp, targetPath]);

  if (!enabled || !targetPath || onDiary) return { status: 'off' };
  if (invalidOrigin) return { status: 'error' };
  if (!isCrossOrigin) {
    return { status: 'ready', src: targetPath, expectedOrigin: safeOrig ?? selfOrigin };
  }
  if (!safeHp) return { status: 'error' };
  if (minted && minted.key === reqKey) return minted.state;
  return { status: 'loading' };
}

/** Subscribes to the H40 bridge status with AbortSignal cancellation and stale-response rejection. */
export function useT3BridgeStatus(mode: T3Mode = 'code', enabled = true): [T3BridgeState, () => void] {
  const [state, setState] = useState<T3BridgeState>(() => (enabled ? { status: 'loading' } : { status: 'off' }));
  const aliveRef = useRef(true);
  const seqRef = useRef(0);
  const abortRef = useRef<AbortController | null>(null);

  const load = useCallback(() => {
    abortRef.current?.abort();
    if (!enabled || isOnDiaryHash()) {
      setState({ status: 'off' });
      return;
    }
    const controller = typeof AbortController !== 'undefined' ? new AbortController() : null;
    abortRef.current = controller;
    const mine = (seqRef.current += 1);
    setState({ status: 'loading' });
    fetchT3Status(controller?.signal, mode)
      .then((next) => {
        if (aliveRef.current && mine === seqRef.current && !controller?.signal.aborted) {
          setState(next);
        }
      })
      .catch(() => {
        if (aliveRef.current && mine === seqRef.current && !controller?.signal.aborted) {
          setState({ status: 'error' });
        }
      });
  }, [enabled, mode]);

  useEffect(() => {
    aliveRef.current = true;
    load();
    return () => {
      aliveRef.current = false;
      seqRef.current += 1;
      abortRef.current?.abort();
    };
  }, [load]);

  return [state, load];
}
