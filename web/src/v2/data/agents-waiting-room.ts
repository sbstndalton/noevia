// Client helpers for the Agents waiting room (/api/agents/waiting-room).
// Unreadable payloads throw so the tab never mistakes a failed read for "no suggestions".
// The server answers in English only, so every message thrown here is in our own words.
import { AccountChangedError, apiFetch } from '../../shared/api';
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

/** Null when the answer is unreadable (no `items` array, or none of its rows can be read), never silently empty. */
export function parseWaitingRoomResponse(raw: unknown): WaitingRoomItem[] | null {
  if (!isObj(raw) || !Array.isArray(raw.items)) return null;
  const items = raw.items.map(parseWaitingRoomItem).filter((item): item is WaitingRoomItem => item !== null);
  return raw.items.length > 0 && items.length === 0 ? null : items;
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

/** `gone`: the suggestion no longer waits (shown, dismissed or faded meanwhile), so the list on screen is old. */
export class WaitingRoomError extends Error {
  readonly gone: boolean;
  constructor(message: string, gone = false) {
    super(message);
    this.name = 'WaitingRoomError';
    this.gone = gone;
  }
}

type FailedKey = 'agents.tasksPanel.suggestedLoadError' | 'agents.tasksPanel.suggestedActionError';

/** What the browser says when the network fails is English too. Only the sentence about a changed account is ours already. */
async function ask(path: string, failed: FailedKey, init?: RequestInit): Promise<Response> {
  try {
    return await apiFetch(`/api/agents/waiting-room${path}`, init);
  } catch (e) {
    throw e instanceof AccountChangedError ? e : new WaitingRoomError(t(failed));
  }
}

/** Null means the waiting room is turned off or not allowed for this account (403 or 404). */
export async function fetchWaitingRoom(): Promise<WaitingRoomItem[] | null> {
  const res = await ask('', 'agents.tasksPanel.suggestedLoadError');
  if (res.status === 403 || res.status === 404) {
    await res.body?.cancel?.().catch(() => undefined);
    return null;
  }
  const data = await readJson(res);
  const items = res.ok ? parseWaitingRoomResponse(data) : null;
  if (items === null) throw new WaitingRoomError(t('agents.tasksPanel.suggestedLoadError'));
  return items;
}

/** Why the server refused (agents_routes.rs, waiting_room_*). A 409 with a `status` is "already decided"; one with a `code` comes from the agents' settings. */
function refusal(status: number, data: Record<string, unknown> | null): WaitingRoomError {
  if (status === 404 || (status === 409 && typeof data?.status === 'string')) return new WaitingRoomError(t('agents.tasksPanel.suggestedGone'), true);
  if (status === 409 && typeof data?.code === 'string') return new WaitingRoomError(t('agents.tasksPanel.suggestedNotAllowed'));
  if (data?.code === 'diary_forbidden') return new WaitingRoomError(t('agents.tasksPanel.suggestedDiary'));
  return new WaitingRoomError(t('agents.tasksPanel.suggestedActionError'));
}

async function act(id: string, action: 'promote' | 'dismiss' | 'defer'): Promise<Record<string, unknown>> {
  const res = await ask(`/${encodeURIComponent(id)}/${action}`, 'agents.tasksPanel.suggestedActionError', {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: '{}',
  });
  const data = await readJson(res);
  // Done only when the server says so, not for any 200.
  if (!res.ok || data?.ok !== true) throw refusal(res.status, data);
  return data;
}

/** Puts it in the agents' feed or, when it wants to do something, opens the question for approval. */
export async function promoteWaitingRoomItem(id: string): Promise<PromoteWaitingRoomResult> {
  const data = await act(id, 'promote');
  return {
    id: str(data.id, id),
    runId: strOrNull(data.runId),
    approvalId: strOrNull(data.approvalId),
    feedItemId: strOrNull(data.feedItemId),
  };
}

export async function dismissWaitingRoomItem(id: string): Promise<void> { await act(id, 'dismiss'); }

/** Starts its waiting time anew. It stays in the list. */
export async function deferWaitingRoomItem(id: string): Promise<void> { await act(id, 'defer'); }
