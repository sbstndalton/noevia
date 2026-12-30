// Client helpers for the Agents waiting room (/api/agents/waiting-room).
// Unreadable payloads throw so the tab never mistakes a failed read for "no suggestions".
import { apiFetch } from '../../shared/api';
import { t } from '../i18n';

export type DeferredReason = 'quiet_hours' | 'interruption_budget' | 'attention_cap' | 'promise_cap';

export interface WaitingRoomItem {
  id: string;
  kind: string;
  family: string;
  title: string;
  summary: string;
  priority: number | null;
  deferredReason: DeferredReason | string | null;
  hasActionProposal: boolean;
  ageHours: number | null;
  fadesInHours: number | null;
  createdAt: number | null;
  expiresAt: number | null;
}

export interface PromoteWaitingRoomResult {
  id: string;
  runId: string | null;
  approvalId: string | null;
  feedItemId: string | null;
}

const isObj = (v: unknown): v is Record<string, unknown> => typeof v === 'object' && v !== null && !Array.isArray(v);
const str = (v: unknown, fallback = ''): string => (typeof v === 'string' ? v : fallback);
const strOrNull = (v: unknown): string | null => (typeof v === 'string' && v.length > 0 ? v : null);
const numOrNull = (v: unknown): number | null => (typeof v === 'number' && Number.isFinite(v) ? v : null);

function serverError(data: Record<string, unknown> | null): string | null {
  return typeof data?.error === 'string' && data.error.trim().length > 0 ? data.error.trim() : null;
}

export function parseWaitingRoomItem(raw: unknown): WaitingRoomItem | null {
  if (!isObj(raw) || typeof raw.id !== 'string' || !raw.id) return null;
  return {
    id: raw.id,
    kind: str(raw.kind),
    family: str(raw.family),
    title: str(raw.title, raw.id),
    summary: str(raw.summary),
    priority: numOrNull(raw.priority),
    deferredReason: strOrNull(raw.deferred_reason),
    hasActionProposal: raw.has_action_proposal === true,
    ageHours: numOrNull(raw.age_hours),
    fadesInHours: numOrNull(raw.fades_in_hours),
    createdAt: numOrNull(raw.created_at),
    expiresAt: numOrNull(raw.expires_at),
  };
}

/** Null when the response shape itself is unreadable (missing `items` array), never silently empty. */
export function parseWaitingRoomResponse(raw: unknown): WaitingRoomItem[] | null {
  if (!isObj(raw) || !Array.isArray(raw.items)) return null;
  return raw.items.map(parseWaitingRoomItem).filter((item): item is WaitingRoomItem => item !== null);
}

async function readJson(res: Response): Promise<Record<string, unknown> | null> {
  const ct = res.headers.get('content-type') || '';
  if (!ct.includes('application/json')) {
    await res.body?.cancel?.().catch(() => undefined);
    return null;
  }
  try {
    const data = await res.json();
    return isObj(data) ? data : null;
  } catch {
    return null;
  }
}

/** Null means the waiting room is turned off or not allowed for this account (403 or 404). */
export async function fetchWaitingRoom(): Promise<WaitingRoomItem[] | null> {
  const res = await apiFetch('/api/agents/waiting-room');
  if (res.status === 403 || res.status === 404) {
    await res.body?.cancel?.().catch(() => undefined);
    return null;
  }
  const data = await readJson(res);
  if (!res.ok) {
    throw new Error(serverError(data) ?? t('agents.tasksPanel.suggestedLoadError'));
  }
  const items = parseWaitingRoomResponse(data);
  if (items === null) {
    throw new Error(t('agents.tasksPanel.suggestedLoadError'));
  }
  return items;
}

export async function promoteWaitingRoomItem(id: string): Promise<PromoteWaitingRoomResult> {
  const res = await apiFetch(`/api/agents/waiting-room/${encodeURIComponent(id)}/promote`, {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({}),
  });
  const data = await readJson(res);
  if (!res.ok) {
    throw new Error(serverError(data) ?? t('agents.tasksPanel.suggestedActionError'));
  }
  return {
    id: str(data?.id, id),
    runId: strOrNull(data?.runId),
    approvalId: strOrNull(data?.approvalId),
    feedItemId: strOrNull(data?.feedItemId),
  };
}

export async function dismissWaitingRoomItem(id: string): Promise<void> {
  const res = await apiFetch(`/api/agents/waiting-room/${encodeURIComponent(id)}/dismiss`, {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({}),
  });
  const data = await readJson(res);
  if (!res.ok) {
    throw new Error(serverError(data) ?? t('agents.tasksPanel.suggestedActionError'));
  }
}

export async function deferWaitingRoomItem(
  id: string,
  extendHours?: number,
): Promise<{ id: string; expiresAt: number | null }> {
  const body = extendHours === undefined ? {} : { extendHours };
  const res = await apiFetch(`/api/agents/waiting-room/${encodeURIComponent(id)}/defer`, {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify(body),
  });
  const data = await readJson(res);
  if (!res.ok) {
    throw new Error(serverError(data) ?? t('agents.tasksPanel.suggestedActionError'));
  }
  return {
    id: str(data?.id, id),
    expiresAt: numOrNull(data?.expiresAt),
  };
}
