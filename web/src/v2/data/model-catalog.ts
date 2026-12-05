// S5 "Get a model with fit" (plan 2026-12-02-single-pane-models-providers §5 S5, A3, A5, A7): searching the hub through the server, and the auto-tune queue a
// finished download joins. The browser never calls the hub: the model service's `search` route does (administrators only, through /api/model-manager).
import { apiFetch } from '../../shared/api';
import { mm } from '../../shared/models/mm';
import { GetModelError, hubRefusal } from './engine-api';

/** Sent when a download was queued from this browser, so the downloads tray reads the server again at once. */
export const DOWNLOADS_CHANGED = 'noevia:downloads-changed';
export const notifyDownloadsChanged = () => window.dispatchEvent(new Event(DOWNLOADS_CHANGED));

/** One repository the search found: its id, how often it was downloaded, the files of it already in the models folder, and its smallest file's size. */
export interface HubResult { repo: string; downloads: number; have: string[]; smallest: number | null; smallestFit: string | null }

const num = (v: unknown) => (typeof v === 'number' && Number.isFinite(v) ? v : 0);

export async function searchHub(q: string): Promise<HubResult[]> {
  let v: { results?: unknown; error?: unknown };
  // showUnsuitable: every result comes back, and the "only show models that fit" switch decides here, from the engine machine's own readings.
  try { v = await mm(`search?q=${encodeURIComponent(q)}&limit=20&showUnsuitable=true`); } catch (e) {
    const status = (e as { status?: number })?.status ?? 0;
    throw new GetModelError(status, status === 429 ? 'rateLimited' : undefined);
  }
  if (typeof v.error === 'string' && v.error) throw new GetModelError(502, hubRefusal(v.error));
  const rows = Array.isArray(v.results) ? v.results : [];
  return rows.filter((r): r is Record<string, unknown> => !!r && typeof r === 'object' && typeof (r as { id?: unknown }).id === 'string').map((r) => {
    const options = (Array.isArray(r.options) ? r.options : []) as { bytes?: unknown; fits?: unknown }[];
    const sized = options.filter((o) => num(o.bytes) > 0).sort((a, b) => num(a.bytes) - num(b.bytes));
    const smallest = sized[0];
    return {
      repo: r.id as string,
      downloads: num(r.downloads),
      have: Array.isArray(r.downloaded) ? r.downloaded.filter((f): f is string => typeof f === 'string') : [],
      smallest: smallest ? num(smallest.bytes) : null,
      smallestFit: smallest && typeof smallest.fits === 'boolean' ? (smallest.fits ? 'fits' : 'oom') : null,
    };
  });
}

/** What the server read from a finished model's card (its README, generation_config.json and chat template): the sampling it recommends, its kind. */
export interface CardFacts { sampling: Record<string, number>; kind: string | null; chatTemplate: boolean | null; contextLength: number | null }
/** One auto-tune waiting for the owner's OK (it never starts by itself), running, or finished. */
export interface QueuedTune { id: string; model: string; repo: string; file: string; state: 'waiting' | 'running' | 'done' | 'failed'; reason: string | null; card: CardFacts | null }

const STATES = ['waiting', 'running', 'done', 'failed'] as const;
function cardOf(raw: unknown): CardFacts | null {
  if (!raw || typeof raw !== 'object') return null;
  const c = raw as Record<string, unknown>;
  const sampling: Record<string, number> = {};
  if (c.sampling && typeof c.sampling === 'object') {
    for (const [k, val] of Object.entries(c.sampling as Record<string, unknown>)) if (typeof val === 'number' && Number.isFinite(val)) sampling[k] = val;
  }
  return {
    sampling,
    kind: typeof c.kind === 'string' && c.kind ? c.kind : null,
    chatTemplate: typeof c.chatTemplate === 'boolean' ? c.chatTemplate : null,
    contextLength: typeof c.contextLength === 'number' && c.contextLength > 0 ? c.contextLength : null,
  };
}

/** GET /api/models/autotune/queue. Null when the server has no queue yet (404): the tray then shows downloads only. */
export async function fetchTuneQueue(): Promise<QueuedTune[] | null> {
  const r = await apiFetch('/api/models/autotune/queue');
  if (r.status === 404) return null;
  if (!r.ok) throw new GetModelError(r.status);
  const v = (await r.json().catch(() => ({}))) as { items?: unknown };
  const items = Array.isArray(v.items) ? v.items : [];
  return items.filter((i): i is Record<string, unknown> => !!i && typeof i === 'object' && typeof (i as { id?: unknown }).id === 'string').map((i) => ({
    id: i.id as string,
    model: typeof i.model === 'string' ? i.model : '',
    repo: typeof i.repo === 'string' ? i.repo : '',
    file: typeof i.file === 'string' ? i.file : '',
    state: (STATES as readonly unknown[]).includes(i.state) ? (i.state as QueuedTune['state']) : 'waiting',
    reason: typeof i.reason === 'string' && i.reason ? i.reason : null,
    card: cardOf(i.card),
  }));
}

/** The owner's OK for one queued auto-tune: POST /api/models/autotune/queue/{id}/start (local chat pauses while it runs, which the button says). */
export async function startQueuedTune(id: string): Promise<void> {
  const r = await apiFetch(`/api/models/autotune/queue/${encodeURIComponent(id)}/start`, { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify({ confirmPause: true }) });
  if (!r.ok) throw new GetModelError(r.status);
}
