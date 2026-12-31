// Client rules and fetch helper for Part 8: "Shall I make this a task?" (POST /api/chat/task-offer).
// Strictly offers-only: never creates a task, never logs or persists his words, never calls in the Diary
// or while locked, and disables itself for the session when the server returns 404 (feature off by default).
import { apiFetch } from '../../../shared/api';

export const TASK_OFFER_PATH = '/api/chat/task-offer';

export type OfferHelper = 'novie' | 'code' | 'research' | 'general';

export interface TaskOffer {
  /** Short title from the server (or trimmed message fallback only when server omitted title). */
  title: string;
  /** Helper hint from the server. */
  helpers: OfferHelper;
  /** True if the server flagged shouldPlan (informational only; "Plan first" is omitted while Act::Add has no plan mode). */
  shouldPlan: boolean;
  /** Exact reason code from the server. */
  reasonCode: string;
  /** His own message in memory only, so pressing Start sends it to the existing Tasks route. Never logged or stored. */
  message: string;
}

export type TaskOfferResult =
  | { status: 'offer'; offer: TaskOffer }
  | { status: 'disabled' }
  | { status: 'none' };

/** Per-user session latch: once the server answers 404 (feature off or not enrolled), stop asking. */
const disabledFor = new Set<string>();

/** Clears the session 404 latch (tests only). */
export function resetTaskOfferDisabled(): void {
  disabledFor.clear();
}

export function isTaskOfferDisabled(userId: string): boolean {
  return disabledFor.has(userId);
}

/** True when the current URL points at the Diary. */
export function isDiaryLocation(loc: { hash?: string; pathname?: string } | undefined = typeof window !== 'undefined' ? window.location : undefined): boolean {
  if (!loc) return false;
  const hash = (loc.hash ?? '').toLowerCase();
  const path = (loc.pathname ?? '').toLowerCase();
  return /^#\/diary($|[/?#])/.test(hash) || path === '/diary' || path.startsWith('/diary/');
}

export interface CanRequestOptions {
  /** Must be strictly `true` from GET /api/features (`taskOffer`). Missing or false = no request. */
  featureOn: boolean;
  at: string;
  tasksOn: boolean;
  isDiary?: boolean;
  diaryTainted?: boolean;
  diaryJournal?: boolean;
  message: string;
  spaceId?: string;
  userId?: string;
  location?: { hash?: string; pathname?: string };
}

/** Guard evaluated before any network call leaves the browser. */
export function canRequestTaskOffer(opts: CanRequestOptions): boolean {
  if (opts.featureOn !== true) return false;
  if (opts.at !== 'open') return false;
  if (!opts.tasksOn) return false;
  if (opts.isDiary || opts.diaryTainted || opts.diaryJournal) return false;
  if (isDiaryLocation(opts.location)) return false;
  if (!opts.message.trim()) return false;
  if (opts.spaceId !== undefined && !opts.spaceId.trim()) return false;
  if (opts.userId !== undefined && disabledFor.has(opts.userId)) return false;
  return true;
}

const HELPERS = new Set<string>(['novie', 'code', 'research', 'general']);

export function normalizeHelper(raw: unknown): OfferHelper {
  return typeof raw === 'string' && HELPERS.has(raw) ? (raw as OfferHelper) : 'novie';
}

/** Strict parser: never shows an offer that the server didn't actually send. */
export function parseTaskOfferResponse(raw: unknown, message: string): TaskOffer | null {
  if (!raw || typeof raw !== 'object') return null;
  const r = raw as Record<string, unknown>;
  if (r.suggestTask !== true) return null;
  if (r.reasonCode === 'diary_excluded') return null;
  const offer = r.offer;
  if (!offer || typeof offer !== 'object') return null;
  const o = offer as Record<string, unknown>;
  const title = typeof o.title === 'string' ? o.title.trim() : '';
  if (!title) return null;
  return {
    title,
    helpers: normalizeHelper(o.helpers),
    shouldPlan: r.shouldPlan === true,
    reasonCode: typeof r.reasonCode === 'string' ? r.reasonCode : '',
    message,
  };
}

export const offerHelperKey = (_helpers: OfferHelper): 'nextChat.offer.who.novie' => 'nextChat.offer.who.novie';
export const offerOutcomeKey = (_helpers: OfferHelper): 'nextChat.offer.get.task' => 'nextChat.offer.get.task';

export interface RequestTaskOfferOptions {
  /** Must be strictly `true` from GET /api/features (`taskOffer`). */
  featureOn: boolean;
  userId: string;
  at: string;
  tasksOn: boolean;
  spaceId?: string;
  projectId?: string;
  chatId?: string;
  isDiary?: boolean;
  diaryTainted?: boolean;
  diaryJournal?: boolean;
  signal?: AbortSignal;
  fetcher?: (path: string, init?: RequestInit) => Promise<Response>;
  location?: { hash?: string; pathname?: string };
}

/** Asks `POST /api/chat/task-offer` whether his message could be a task. Sends his words nowhere else. */
export async function requestTaskOffer(message: string, opts: RequestTaskOfferOptions): Promise<TaskOfferResult> {
  const spaceId = (opts.spaceId ?? 'novie').trim();
  const projectId = opts.projectId?.trim();
  const chatId = opts.chatId?.trim();
  if (!spaceId || !canRequestTaskOffer({
    featureOn: opts.featureOn,
    at: opts.at,
    tasksOn: opts.tasksOn,
    isDiary: opts.isDiary,
    diaryTainted: opts.diaryTainted,
    diaryJournal: opts.diaryJournal,
    message,
    spaceId,
    userId: opts.userId,
    location: opts.location,
  })) {
    return { status: 'none' };
  }
  const doFetch = opts.fetcher ?? apiFetch;
  const payload: Record<string, unknown> = {
    message,
    spaceId,
    isDiary: false,
    diaryTainted: false,
    override: 'auto',
  };
  if (projectId) payload.projectId = projectId;
  if (chatId) payload.chatId = chatId;
  try {
    const res = await doFetch(TASK_OFFER_PATH, {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify(payload),
      signal: opts.signal,
    });
    if (res.status === 404) {
      disabledFor.add(opts.userId);
      return { status: 'disabled' };
    }
    if (!res.ok) return { status: 'none' };
    if (opts.signal?.aborted || isDiaryLocation(opts.location)) return { status: 'none' };
    const json: unknown = await res.json();
    const offer = parseTaskOfferResponse(json, message);
    return offer ? { status: 'offer', offer } : { status: 'none' };
  } catch {
    return { status: 'none' };
  }
}
