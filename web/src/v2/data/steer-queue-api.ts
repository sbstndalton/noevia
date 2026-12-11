import { apiFetch } from '../../shared/api';

// Client for the gateway steer & persistent session queue routes (noevia-rs crates/hermes-gateway).
// All paths sit under /hermes/api/sessions/{session_id}/... behind the same-origin auth + CSRF gate.

const SESSION_ID_RE = /^[A-Za-z0-9._-]{1,128}$/;
const QUEUE_ITEM_ID_RE = /^q_[0-9a-f]{32}$/;

export interface SessionQueueItem {
  id: string;
  text: string;
  position: number;
  created_at_ms: number;
  updated_at_ms: number;
}

export interface SessionQueueState {
  session_id: string;
  active_run_id: string | null;
  items: SessionQueueItem[];
}

export interface SteerResult {
  session_id: string;
  run_id: string;
  mode: 'steered' | 'started';
  accepted: boolean;
}

export interface PromoteResult {
  session_id: string;
  item_id: string;
  run_id: string;
  mode: 'steered' | 'started';
  accepted: boolean;
}

export interface DrainResult {
  session_id: string;
  drained: boolean;
  item_id: string | null;
  run_id: string | null;
}

export type IdlePolicy = 'start' | 'reject';

export class SteerQueueApiError extends Error {
  readonly status: number;
  readonly code: string;

  constructor(status: number, code: string, message?: string) {
    super(message || code);
    this.name = 'SteerQueueApiError';
    this.status = status;
    this.code = code;
  }
}

export function isValidSessionId(sessionId: string): boolean {
  return SESSION_ID_RE.test(sessionId) && sessionId !== '.' && sessionId !== '..';
}

export function isValidQueueItemId(itemId: string): boolean {
  return QUEUE_ITEM_ID_RE.test(itemId);
}

function sessionBase(sessionId: string): string {
  if (!isValidSessionId(sessionId)) {
    throw new SteerQueueApiError(400, 'invalid_session_id', 'invalid_session_id');
  }
  return `/hermes/api/sessions/${sessionId}`;
}

function itemPath(sessionId: string, itemId: string): string {
  const base = sessionBase(sessionId);
  if (!isValidQueueItemId(itemId)) {
    throw new SteerQueueApiError(400, 'invalid_item_id', 'invalid_item_id');
  }
  return `${base}/queue/${itemId}`;
}

function normalizeItem(raw: unknown): SessionQueueItem | null {
  if (!raw || typeof raw !== 'object') return null;
  const r = raw as Record<string, unknown>;
  if (typeof r.id !== 'string' || typeof r.text !== 'string') return null;
  return {
    id: r.id,
    text: r.text,
    position: typeof r.position === 'number' && Number.isFinite(r.position) ? r.position : 0,
    created_at_ms: typeof r.created_at_ms === 'number' && Number.isFinite(r.created_at_ms) ? r.created_at_ms : 0,
    updated_at_ms: typeof r.updated_at_ms === 'number' && Number.isFinite(r.updated_at_ms) ? r.updated_at_ms : 0,
  };
}

export function normalizeQueueItems(raw: unknown): SessionQueueItem[] {
  if (!Array.isArray(raw)) return [];
  return raw
    .map(normalizeItem)
    .filter((x): x is SessionQueueItem => x !== null)
    .sort((a, b) => a.position - b.position);
}

async function readGatewayJson<T>(response: Response): Promise<T> {
  let body: unknown = null;
  let parsed = false;
  try {
    body = await response.json();
    parsed = true;
  } catch {
    body = null;
  }
  if (!response.ok) {
    const rec = body && typeof body === 'object' ? (body as Record<string, unknown>) : null;
    const errObj = rec?.error && typeof rec.error === 'object' ? (rec.error as Record<string, unknown>) : null;
    const code =
      (typeof errObj?.code === 'string' && errObj.code) ||
      (typeof rec?.code === 'string' && rec.code) ||
      (typeof rec?.error === 'string' && rec.error) ||
      `http_${response.status}`;
    const msg = (typeof errObj?.message === 'string' && errObj.message) || code;
    throw new SteerQueueApiError(response.status, code, msg);
  }
  if (!parsed || !body || typeof body !== 'object') {
    throw new SteerQueueApiError(response.status, 'bad_response', 'bad_response');
  }
  return body as T;
}

export async function listSessionQueue(sessionId: string, opts?: { signal?: AbortSignal }): Promise<SessionQueueState> {
  const res = await apiFetch(`${sessionBase(sessionId)}/queue`, { method: 'GET', signal: opts?.signal });
  const body = await readGatewayJson<{ session_id?: string; active_run_id?: string | null; items?: unknown }>(res);
  return {
    session_id: typeof body.session_id === 'string' ? body.session_id : sessionId,
    active_run_id: typeof body.active_run_id === 'string' ? body.active_run_id : null,
    items: normalizeQueueItems(body.items),
  };
}

export async function enqueueSessionMessage(sessionId: string, text: string): Promise<{ item: SessionQueueItem; queue_len?: number }> {
  const res = await apiFetch(`${sessionBase(sessionId)}/queue`, {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({ text }),
  });
  const body = await readGatewayJson<{ item?: unknown; queue_len?: number }>(res);
  const item = normalizeItem(body.item);
  if (!item) {
    throw new SteerQueueApiError(502, 'bad_response', 'bad_response');
  }
  return {
    item,
    queue_len: typeof body.queue_len === 'number' ? body.queue_len : undefined,
  };
}

export async function editSessionQueueItem(
  sessionId: string,
  itemId: string,
  patch: { text?: string; position?: number },
): Promise<SessionQueueItem | null> {
  const payload: Record<string, unknown> = {};
  if (patch.text !== undefined) payload.text = patch.text;
  if (patch.position !== undefined) payload.position = patch.position;
  const res = await apiFetch(itemPath(sessionId, itemId), {
    method: 'PATCH',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify(payload),
  });
  const body = await readGatewayJson<{ item?: unknown }>(res);
  return normalizeItem(body.item);
}

export async function reorderSessionQueue(sessionId: string, order: string[]): Promise<SessionQueueState> {
  if (!Array.isArray(order) || order.some((id) => !isValidQueueItemId(id))) {
    throw new SteerQueueApiError(400, 'invalid_item_id', 'invalid_item_id');
  }
  const res = await apiFetch(`${sessionBase(sessionId)}/queue`, {
    method: 'PATCH',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({ order }),
  });
  const body = await readGatewayJson<{ session_id?: string; active_run_id?: string | null; items?: unknown }>(res);
  return {
    session_id: typeof body.session_id === 'string' ? body.session_id : sessionId,
    active_run_id: typeof body.active_run_id === 'string' ? body.active_run_id : null,
    items: normalizeQueueItems(body.items),
  };
}

export async function removeSessionQueueItem(sessionId: string, itemId: string): Promise<boolean> {
  const res = await apiFetch(itemPath(sessionId, itemId), { method: 'DELETE' });
  const body = await readGatewayJson<{ deleted?: boolean }>(res);
  return body.deleted !== false;
}

export async function clearSessionQueue(sessionId: string): Promise<number> {
  const res = await apiFetch(`${sessionBase(sessionId)}/queue`, { method: 'DELETE' });
  const body = await readGatewayJson<{ removed?: number }>(res);
  return typeof body.removed === 'number' ? body.removed : 0;
}

function parseSteerOrPromoteBody(
  body: Record<string, unknown>,
  fallbackSessionId: string,
): { session_id: string; run_id: string; mode: 'steered' | 'started'; accepted: true } {
  if (
    body.accepted !== true
    || (body.mode !== 'steered' && body.mode !== 'started')
    || typeof body.run_id !== 'string'
    || body.run_id.length === 0
  ) {
    throw new SteerQueueApiError(502, 'bad_response', 'bad_response');
  }
  return {
    session_id: typeof body.session_id === 'string' && body.session_id ? body.session_id : fallbackSessionId,
    run_id: body.run_id,
    mode: body.mode,
    accepted: true,
  };
}

export async function promoteSessionQueueItem(
  sessionId: string,
  itemId: string,
  ifIdle: IdlePolicy = 'start',
): Promise<PromoteResult> {
  const res = await apiFetch(`${itemPath(sessionId, itemId)}/promote`, {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({ if_idle: ifIdle }),
  });
  const body = await readGatewayJson<Record<string, unknown>>(res);
  const parsed = parseSteerOrPromoteBody(body, sessionId);
  const returnedItemId = typeof body.item_id === 'string' && body.item_id ? body.item_id : itemId;
  return {
    ...parsed,
    item_id: returnedItemId,
  };
}

export async function drainSessionQueue(sessionId: string): Promise<DrainResult> {
  const res = await apiFetch(`${sessionBase(sessionId)}/queue/drain`, {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({}),
  });
  const body = await readGatewayJson<Record<string, unknown>>(res);
  if (typeof body.drained !== 'boolean') {
    throw new SteerQueueApiError(502, 'bad_response', 'bad_response');
  }
  if (body.drained) {
    if (
      typeof body.item_id !== 'string'
      || body.item_id.length === 0
      || typeof body.run_id !== 'string'
      || body.run_id.length === 0
    ) {
      throw new SteerQueueApiError(502, 'bad_response', 'bad_response');
    }
    return {
      session_id: typeof body.session_id === 'string' && body.session_id ? body.session_id : sessionId,
      drained: true,
      item_id: body.item_id,
      run_id: body.run_id,
    };
  }
  return {
    session_id: typeof body.session_id === 'string' && body.session_id ? body.session_id : sessionId,
    drained: false,
    item_id: null,
    run_id: null,
  };
}

export async function steerSession(
  sessionId: string,
  text: string,
  opts?: { runId?: string; ifIdle?: IdlePolicy },
): Promise<SteerResult> {
  const payload: Record<string, unknown> = {
    text,
    if_idle: opts?.ifIdle ?? 'start',
  };
  if (opts?.runId && isValidSessionId(opts.runId)) payload.run_id = opts.runId;
  const res = await apiFetch(`${sessionBase(sessionId)}/steer`, {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify(payload),
  });
  const body = await readGatewayJson<Record<string, unknown>>(res);
  return parseSteerOrPromoteBody(body, sessionId);
}
