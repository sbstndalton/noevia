// Separate-origin Diary handover client (pure validation + mint/lock helpers).
// Fail-closed: never logs, persists, or surfaces handoverUrl or ticket fragments in errors.
import { apiFetch } from '../../shared/api';

export const DIARY_HANDOVER_MINT_ENDPOINT = '/api/diary/handover';
export const DIARY_LOCK_ENDPOINT = '/api/diary/lock';
export const DIARY_VAULT_CSRF_COOKIE = '__Host-noevia_diary_csrf';
export const DIARY_HANDOVER_PATH = '/diary/_handover';

const MAX_TARGET_PATH_LEN = 256;
const MAX_HANDOVER_URL_LEN = 2048;
const TARGET_PATH_RE = /^\/diary\/[A-Za-z0-9/_-]+$/;
const TICKET_RE = /^[A-Za-z0-9._~-]{16,512}$/;
const CSRF_TOKEN_RE = /^[A-Za-z0-9_-]{43}$/;
const FORBIDDEN_CHARS_RE = /[\u0000-\u001f\u007f-\u009f\s\u00ad\u061c\u180e\u200b-\u200f\u202a-\u202e\u2060-\u206f\ufeff]/;
const FORBIDDEN_PROTO_KEYS = new Set(['__proto__', 'constructor', 'prototype']);

export type DiaryFetch = (input: RequestInfo | URL, init?: RequestInit) => Promise<Response>;

export type DiaryHandoverErrorReason =
  | 'invalid_target'
  | 'invalid_response'
  | 'network'
  | 'aborted'
  | 'http_error';

export type DiaryHandoverResult =
  | { kind: 'ready'; handoverUrl: string; expiresAtMs: number }
  | { kind: 'disabled' }
  | { kind: 'step_up_required' }
  | { kind: 'diary_disabled' }
  | { kind: 'rate_limited' }
  | { kind: 'unauthorized' }
  | { kind: 'error'; reason: DiaryHandoverErrorReason };

export interface MintDiaryHandoverOptions {
  targetPath?: string;
  fetchImpl?: DiaryFetch;
  currentOrigin?: string;
  signal?: AbortSignal;
}

function isPlainObject(value: unknown): value is Record<string, unknown> {
  if (!value || typeof value !== 'object' || Array.isArray(value)) return false;
  const proto = Object.getPrototypeOf(value);
  if (proto !== Object.prototype && proto !== null) return false;
  for (const key of Object.getOwnPropertyNames(value)) {
    if (FORBIDDEN_PROTO_KEYS.has(key)) return false;
  }
  return true;
}

function resolveCurrentOrigin(rawOrigin?: string): string | null {
  const candidate = rawOrigin ?? (typeof window !== 'undefined' ? window.location.origin : '');
  if (typeof candidate !== 'string' || !candidate || candidate === 'null') return null;
  if (candidate !== candidate.trim() || FORBIDDEN_CHARS_RE.test(candidate)) return null;
  try {
    const parsed = new URL(candidate);
    if (parsed.origin === 'null') return null;
    if (parsed.protocol !== 'https:' && parsed.protocol !== 'http:') return null;
    return parsed.origin;
  } catch {
    return null;
  }
}

/** Validates the requested Diary destination path before minting a handover ticket. */
export function validateDiaryHandoverTargetPath(raw: unknown): string | null {
  if (typeof raw !== 'string') return null;
  if (raw.length === 0 || raw.length > MAX_TARGET_PATH_LEN) return null;
  if (raw !== raw.trim()) return null;
  if (FORBIDDEN_CHARS_RE.test(raw)) return null;
  if (raw.includes('?') || raw.includes('#') || raw.includes('%') || raw.includes('\\')) return null;
  if (raw.includes('//') || raw.includes('..')) return null;
  if (raw === '/diary' || raw === '/diary/') return raw;
  if (!TARGET_PATH_RE.test(raw)) return null;
  const segments = raw.slice('/diary/'.length).split('/');
  for (const seg of segments) {
    if (seg === '_handover' || seg === '.' || seg === '..') return null;
  }
  // Reject trailing empty segments other than '/diary/' (handled above).
  if (segments.some((seg) => seg.length === 0)) return null;
  return raw;
}

/** Strictly validates a server-minted separate-origin Diary handover URL.
 *  Returns the canonical URL string on pass, or `null` on any violation. */
export function validateDiaryHandoverUrl(rawUrl: unknown, currentOrigin?: string): string | null {
  if (typeof rawUrl !== 'string') return null;
  if (rawUrl.length === 0 || rawUrl.length > MAX_HANDOVER_URL_LEN) return null;
  if (rawUrl !== rawUrl.trim()) return null;
  if (FORBIDDEN_CHARS_RE.test(rawUrl)) return null;

  const baseOrigin = resolveCurrentOrigin(currentOrigin);
  if (!baseOrigin) return null;

  let parsed: URL;
  try {
    parsed = new URL(rawUrl);
  } catch {
    return null;
  }

  if (parsed.protocol !== 'https:') return null;
  if (parsed.username !== '' || parsed.password !== '') return null;
  if (parsed.origin === 'null' || parsed.origin === baseOrigin) return null;
  if (parsed.pathname !== DIARY_HANDOVER_PATH) return null;
  if (parsed.search !== '') return null;
  if (!parsed.hash.startsWith('#')) return null;

  const ticket = parsed.hash.slice(1);
  if (!TICKET_RE.test(ticket)) return null;

  const href = parsed.href;
  if (href.length > MAX_HANDOVER_URL_LEN) return null;
  return href;
}

async function readErrorCode(response: Response): Promise<string | null> {
  try {
    const body = await response.json();
    if (!isPlainObject(body)) return null;
    if (typeof body.code === 'string' && body.code) return body.code;
    if (typeof body.error === 'string' && body.error) return body.error;
    return null;
  } catch {
    return null;
  }
}

/** Mints a single-use handover ticket on `public_origin` (`POST /api/diary/handover`).
 *  `404` indicates Option A is OFF and the caller should fall back to same-origin Diary. */
export async function mintDiaryHandover(options: MintDiaryHandoverOptions = {}): Promise<DiaryHandoverResult> {
  const validTarget = validateDiaryHandoverTargetPath(options.targetPath ?? '/diary');
  if (!validTarget) return { kind: 'error', reason: 'invalid_target' };

  const fetchImpl = options.fetchImpl ?? apiFetch;
  let response: Response;
  try {
    response = await fetchImpl(DIARY_HANDOVER_MINT_ENDPOINT, {
      method: 'POST',
      credentials: 'same-origin',
      cache: 'no-store',
      headers: {
        'Content-Type': 'application/json',
        Accept: 'application/json',
      },
      body: JSON.stringify({ targetPath: validTarget }),
      signal: options.signal,
    });
  } catch (err) {
    if (options.signal?.aborted || (err instanceof Error && err.name === 'AbortError')) {
      return { kind: 'error', reason: 'aborted' };
    }
    return { kind: 'error', reason: 'network' };
  }

  if (response.status === 404) return { kind: 'disabled' };
  if (response.status === 401) return { kind: 'unauthorized' };
  if (response.status === 429) return { kind: 'rate_limited' };
  if (response.status === 403) {
    const code = await readErrorCode(response);
    if (code === 'step_up_required') return { kind: 'step_up_required' };
    if (code === 'diary_disabled') return { kind: 'diary_disabled' };
    return { kind: 'error', reason: 'http_error' };
  }
  if (response.status !== 200) return { kind: 'error', reason: 'http_error' };

  let data: unknown;
  try {
    data = await response.json();
  } catch {
    return { kind: 'error', reason: 'invalid_response' };
  }

  if (!isPlainObject(data)) return { kind: 'error', reason: 'invalid_response' };
  if (data.ok !== true) return { kind: 'error', reason: 'invalid_response' };

  const expiresAtMs = data.expiresAtMs;
  if (
    typeof expiresAtMs !== 'number'
    || !Number.isSafeInteger(expiresAtMs)
    || Object.is(expiresAtMs, -0)
    || expiresAtMs <= 0
  ) {
    return { kind: 'error', reason: 'invalid_response' };
  }

  const handoverUrl = validateDiaryHandoverUrl(data.handoverUrl, options.currentOrigin);
  if (!handoverUrl) return { kind: 'error', reason: 'invalid_response' };

  return { kind: 'ready', handoverUrl, expiresAtMs };
}

/** Revokes active Diary vault sessions on `diary_origin` (`POST /api/diary/lock`). */
export async function lockDiaryVault(fetchImpl?: DiaryFetch): Promise<boolean> {
  const run = fetchImpl ?? apiFetch;
  try {
    const response = await run(DIARY_LOCK_ENDPOINT, {
      method: 'POST',
      credentials: 'same-origin',
      cache: 'no-store',
      headers: {
        'Content-Type': 'application/json',
        Accept: 'application/json',
      },
      body: '{}',
    });
    return response.ok;
  } catch {
    return false;
  }
}

/** True strictly when a single valid 43-char `__Host-noevia_diary_csrf` cookie is present. */
export function hasDiaryVaultCsrfCookie(cookieStr?: string): boolean {
  const raw = cookieStr ?? (typeof document !== 'undefined' ? document.cookie : '');
  if (typeof raw !== 'string' || !raw) return false;
  let found: string | null = null;
  let count = 0;
  for (const part of raw.split(';')) {
    const trimmed = part.trim();
    if (!trimmed.startsWith(`${DIARY_VAULT_CSRF_COOKIE}=`)) continue;
    count += 1;
    if (count > 1) return false;
    found = trimmed.slice(DIARY_VAULT_CSRF_COOKIE.length + 1);
  }
  if (count !== 1 || found === null) return false;
  let decoded: string;
  try {
    decoded = decodeURIComponent(found);
  } catch {
    return false;
  }
  return decoded.length === 43 && CSRF_TOKEN_RE.test(decoded);
}

/** True strictly when running inside a Diary vault origin context (cookie + `/diary` path).
 *  Uses zero hardcoded hostnames. */
export function isDiaryVaultOriginContext(loc?: Pick<Location, 'pathname'>, cookieStr?: string): boolean {
  const pathname = loc?.pathname ?? (typeof window !== 'undefined' ? window.location.pathname : '');
  if (typeof pathname !== 'string') return false;
  if (pathname === DIARY_HANDOVER_PATH) return false;
  if (pathname !== '/diary' && !pathname.startsWith('/diary/')) return false;
  return hasDiaryVaultCsrfCookie(cookieStr);
}
