// Harness H40 unified same-origin /t3/* bridge client for Noevia's /next Code mode.
// Strictly fail-closed: rejects cross-origin, protocol-relative, javascript:/data:, and Diary-targeting paths.
import { useCallback, useEffect, useRef, useState } from 'react';

export const CANONICAL_T3_BASE_PATH = '/t3';
export const T3_STATUS_ENDPOINT = '/api/t3/status';
export const BACK_TO_TASK_MESSAGE_TYPE = 'noevia:back-to-task';
export const MAX_LINK_ID_LENGTH = 128;

export type T3Mode = 'code' | 'chat';

export interface T3BridgeStatus {
  enabled: boolean;
  ready: boolean;
  basePath: string;
  authMode?: string;
  modes?: string[];
}

export type T3BridgeState =
  | { status: 'loading' }
  | { status: 'ready'; basePath: string; authMode?: string; modes: string[] }
  | { status: 'not-ready'; basePath: string; authMode?: string; modes: string[] }
  | { status: 'off' }
  | { status: 'error'; code?: number };

const SAME_ORIGIN_BASE = 'https://noevia.invalid';
const SAFE_BASE_PATH_RE = /^\/[A-Za-z0-9._-]+(?:\/[A-Za-z0-9._-]+)*$/;
const SAFE_LINK_ID_RE = /^[A-Za-z0-9._:@-]+$/;
const FORBIDDEN_PATH_RE = /diary|notes[-_.]*to[-_.]*check/i;
const CONTROL_CHAR_RE = /[\u0000-\u001f\u007f]/;
const ENCODED_SLASH_RE = /%2f|%5c/i;

/** Validates that `basePath` is a strictly same-origin, non-protocol-relative path prefix (default `/t3`). */
export function safeT3BasePath(raw: unknown): string | null {
  if (typeof raw !== 'string' || raw.length === 0) return null;
  if (!raw.startsWith('/') || raw.includes('//')) return null;
  if (CONTROL_CHAR_RE.test(raw) || raw.includes('\\') || raw.includes(':')) return null;
  if (raw.includes('?') || raw.includes('#') || raw.includes('%') || ENCODED_SLASH_RE.test(raw)) return null;
  if (FORBIDDEN_PATH_RE.test(raw)) return null;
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

  const basePath = record.basePath === undefined ? CANONICAL_T3_BASE_PATH : safeT3BasePath(record.basePath);
  if (!basePath) return { status: 'error' };

  let modes: string[];
  if (record.modes === undefined) {
    // Preserve Step 1B default for Code; Chat stays OFF unless explicitly advertised.
    modes = ['code'];
  } else if (Array.isArray(record.modes)) {
    modes = record.modes.filter((m): m is string => typeof m === 'string');
  } else {
    return { status: 'off' };
  }
  if (!modes.includes(mode)) return { status: 'off' };

  const authMode = typeof record.authMode === 'string' && record.authMode.length > 0 ? record.authMode : undefined;
  if (record.ready === true) {
    return { status: 'ready', basePath, authMode, modes };
  }
  return { status: 'not-ready', basePath, authMode, modes };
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
  if (hasThread && !threadId) return null;
  if (hasTask && !fromTaskId) return null;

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

/** Builds a strictly same-origin embed URL for the real T3 Chat mode, or `null` if invalid. */
export function buildT3ChatEmbedUrl(basePath: string, threadId?: string | null): string | null {
  const safeBase = safeT3BasePath(basePath);
  if (!safeBase) return null;

  const hasThread = threadId !== undefined && threadId !== null && threadId !== '';
  const safeThread = hasThread ? safeLinkId(threadId) : null;
  if (hasThread && !safeThread) return null;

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
  if (hasThread && !safeThread) return null;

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
      const id = safeLinkId(decodeURIComponent(match[1]));
      if (id) result.threadId = id;
    } catch {
      // Ignore malformed percent-encoding.
    }
  }

  if (searchPart) {
    const params = new URLSearchParams(searchPart);
    const threadParam = safeLinkId(params.get('thread'));
    if (!result.threadId && threadParam) result.threadId = threadParam;
    const fromTaskParam = safeLinkId(params.get('fromTask'));
    if (fromTaskParam) result.fromTaskId = fromTaskParam;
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

/** Subscribes to the H40 bridge status with AbortSignal cancellation and stale-response rejection. */
export function useT3BridgeStatus(mode: T3Mode = 'code', enabled = true): [T3BridgeState, () => void] {
  const [state, setState] = useState<T3BridgeState>(() => (enabled ? { status: 'loading' } : { status: 'off' }));
  const aliveRef = useRef(true);
  const seqRef = useRef(0);
  const abortRef = useRef<AbortController | null>(null);

  const load = useCallback(() => {
    abortRef.current?.abort();
    if (!enabled) {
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
