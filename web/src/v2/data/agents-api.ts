import { useCallback, useEffect, useRef, useState } from 'react';
import { apiFetch } from '../../api';
import {
  describeAgentsError, parseAudit, parseFeed, parseRuns, parseSettings, parseSummary, sinceToSend,
  type ParsedAuditEntry, type ParsedFeedItem, type ParsedRun, type ParsedSettings, type ParsedSummary,
} from './agents-parse';

export type AgentsSummary = ParsedSummary;
export type ApiFeedItemBase = ParsedFeedItem;
export type ApiAgentRun = ParsedRun;
export type AgentsSettings = ParsedSettings;
export type AgentsAuditEntry = ParsedAuditEntry;
export type ApprovalState = 'open' | 'approved' | 'rejected' | 'expired';

export interface AgentsFeedResponse { items: ApiFeedItemBase[]; next: number | null }
export interface AgentsRunsResponse { runs: ApiAgentRun[] }

export class AgentsApiError extends Error {
  status: number;
  code?: string;

  constructor(message: string, status: number, code?: string) {
    super(message);
    this.name = 'AgentsApiError';
    this.status = status;
    this.code = code;
  }
}

/** Every call goes through the app's apiFetch, which adds the CSRF header to POST/PUT. A 404 means "off or not allowed" (S1 contract). */
async function agentsFetch(
  path: string,
  init: RequestInit & { json?: unknown; allow404?: boolean } = {},
): Promise<unknown | null> {
  const { json, allow404, headers: initHeaders, ...rest } = init;
  const headers = new Headers(initHeaders);
  let body = rest.body;
  if (json !== undefined) {
    if (!headers.has('Content-Type')) headers.set('Content-Type', 'application/json');
    body = JSON.stringify(json);
  }
  const res = await apiFetch(path, { ...rest, headers, body });
  if (allow404 && res.status === 404) return null;

  let payload: Record<string, unknown> | null = null;
  const ct = res.headers.get('content-type') || '';
  if (ct.includes('application/json')) {
    try {
      payload = (await res.json()) as Record<string, unknown>;
    } catch {
      payload = null;
    }
  }
  if (!res.ok) {
    const code = typeof payload?.code === 'string' ? payload.code : undefined;
    const serverText = typeof payload?.error === 'string' ? payload.error : undefined;
    throw new AgentsApiError(describeAgentsError(res.status, code, serverText), res.status, code);
  }
  return payload ?? {};
}

function buildQuery(params: Record<string, string | number | undefined>): string {
  const qs = new URLSearchParams();
  for (const [k, v] of Object.entries(params)) {
    if (v !== undefined && v !== '') qs.set(k, String(v));
  }
  const s = qs.toString();
  return s ? `?${s}` : '';
}

/** null = the backend answered 404 (off, or this account is not allowed): the page falls back to Sample data. */
export async function fetchAgentsSummary(since?: number): Promise<AgentsSummary | null> {
  const raw = await agentsFetch(`/api/agents/summary${buildQuery({ since })}`, { allow404: true });
  return raw === null ? null : parseSummary(raw);
}

export async function fetchAgentsFeed(params: { channel?: string; before?: number; limit?: number } = {}): Promise<AgentsFeedResponse | null> {
  const raw = await agentsFetch(
    `/api/agents/feed${buildQuery({ channel: params.channel, before: params.before, limit: params.limit ?? 50 })}`,
    { allow404: true },
  );
  return raw === null ? null : parseFeed(raw);
}

export async function markFeedRead(id: string): Promise<void> {
  await agentsFetch(`/api/agents/feed/${encodeURIComponent(id)}/read`, { method: 'POST', json: {} });
}

export async function dismissFeedItem(id: string): Promise<void> {
  await agentsFetch(`/api/agents/feed/${encodeURIComponent(id)}/dismiss`, { method: 'POST', json: {} });
}

export async function fetchAgentsRuns(params: { state?: string; archived?: '0' | '1' | 'all'; limit?: number } = {}): Promise<AgentsRunsResponse | null> {
  const raw = await agentsFetch(
    `/api/agents/runs${buildQuery({ state: params.state, archived: params.archived, limit: params.limit })}`,
    { allow404: true },
  );
  return raw === null ? null : { runs: parseRuns(raw) };
}

export async function startBriefRun(): Promise<{ runId: string }> {
  const raw = (await agentsFetch('/api/agents/runs', { method: 'POST', json: { kind: 'brief' } })) as { runId?: unknown };
  return { runId: typeof raw?.runId === 'string' ? raw.runId : '' };
}

export async function cancelAgentRun(id: string): Promise<{ state: string }> {
  const raw = (await agentsFetch(`/api/agents/runs/${encodeURIComponent(id)}/cancel`, { method: 'POST', json: {} })) as { state?: unknown };
  return { state: typeof raw?.state === 'string' ? raw.state : 'cancelled' };
}

export async function archiveAgentRun(id: string, archived = true): Promise<{ archived: boolean }> {
  const raw = (await agentsFetch(`/api/agents/runs/${encodeURIComponent(id)}/archive`, { method: 'POST', json: { archived } })) as { archived?: unknown };
  return { archived: typeof raw?.archived === 'boolean' ? raw.archived : archived };
}

/** Approvals do not exist in S1: the route 404s, and the caller must show "not available yet" and leave the card alone. */
export async function decideAgentApproval(id: string, choice: 'approve' | 'reject'): Promise<{ state: ApprovalState }> {
  try {
    const raw = (await agentsFetch(`/api/agents/approvals/${encodeURIComponent(id)}`, { method: 'POST', json: { choice } })) as { state?: unknown };
    const s = raw?.state;
    if (s === 'approved' || s === 'rejected' || s === 'expired' || s === 'open') return { state: s };
    throw new AgentsApiError('The server did not confirm that decision.', 502);
  } catch (e) {
    if (e instanceof AgentsApiError && e.status === 404) throw new AgentsApiError('Approvals are not available yet.', 404, 'approvals_unavailable');
    throw e;
  }
}

export async function fetchAgentsSettings(): Promise<AgentsSettings | null> {
  const raw = await agentsFetch('/api/agents/settings', { allow404: true });
  return raw === null ? null : parseSettings(raw);
}

export async function putAgentsSettings(patch: { paused?: boolean; dailyTokenCap?: number }): Promise<AgentsSettings> {
  const raw = await agentsFetch('/api/agents/settings', { method: 'PUT', json: patch });
  const parsed = parseSettings(raw);
  if (!parsed) throw new AgentsApiError('The server did not confirm that change.', 502);
  return parsed;
}

export async function stopAllAgents(): Promise<{ paused: boolean; cancelled: number }> {
  const raw = (await agentsFetch('/api/agents/stop', { method: 'POST', json: {} })) as { paused?: unknown; cancelled?: unknown };
  return { paused: raw?.paused === true, cancelled: typeof raw?.cancelled === 'number' ? raw.cancelled : 0 };
}

export async function fetchAgentsAudit(params: { before?: number; limit?: number } = {}): Promise<AgentsAuditEntry[]> {
  const raw = await agentsFetch(`/api/agents/audit${buildQuery({ before: params.before, limit: params.limit ?? 50 })}`);
  return parseAudit(raw);
}

const SUMMARY_POLL_MS = 30_000;
const SEEN_KEY = 'noevia.v2.agents.feedSeenAt';

function readSeenAt(): number | undefined {
  try { return sinceToSend(window.localStorage.getItem(SEEN_KEY), Date.now()); } catch { return undefined; }
}
function writeSeenAt(): void {
  try { window.localStorage.setItem(SEEN_KEY, String(Date.now())); } catch { /* storage may be blocked: the server default (now - 12 h) applies */ }
}

export interface AgentsBackendState {
  available: boolean;
  loading: boolean;
  error: string | null;
  summary: AgentsSummary | null;
  settings: AgentsSettings | null;
  feed: ApiFeedItemBase[];
  runs: ApiAgentRun[];
  refresh: () => Promise<void>;
  decideApproval: (approvalId: string, choice: 'approve' | 'reject') => Promise<ApprovalState>;
  markRead: (ids: string[]) => Promise<void>;
  dismissFeed: (id: string) => Promise<void>;
  cancelRun: (id: string) => Promise<void>;
  archiveRun: (id: string, archived?: boolean) => Promise<void>;
  startBrief: () => Promise<{ runId: string }>;
  setPaused: (paused: boolean) => Promise<void>;
  stopAll: () => Promise<{ cancelled: number }>;
}

/**
 * Polls the agents routes every 30 s while the Agents surface is mounted and the tab is visible (S1 has no event stream).
 * A 404 on any read means the backend is off or this account is not allowed: `available: false`, no error, Sample data.
 * `since` sent to /summary is the time the feed was last shown (kept in localStorage; the server defaults to now - 12 h).
 */
export function useAgentsBackend(): AgentsBackendState {
  const [available, setAvailable] = useState(false);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);
  const [summary, setSummary] = useState<AgentsSummary | null>(null);
  const [settings, setSettings] = useState<AgentsSettings | null>(null);
  const [feed, setFeed] = useState<ApiFeedItemBase[]>([]);
  const [runs, setRuns] = useState<ApiAgentRun[]>([]);
  const availableRef = useRef<boolean | null>(null);
  const mountedRef = useRef(true);
  const sinceRef = useRef<number | undefined>(undefined);
  const sinceReadRef = useRef(false);
  if (!sinceReadRef.current) { sinceReadRef.current = true; sinceRef.current = readSeenAt(); }

  const goUnavailable = useCallback(() => {
    availableRef.current = false;
    setAvailable(false);
    setSummary(null);
    setSettings(null);
    setFeed([]);
    setRuns([]);
    setError(null);
  }, []);

  const loadAll = useCallback(async () => {
    try {
      const s = await fetchAgentsSummary(sinceRef.current);
      if (!mountedRef.current) return;
      if (s === null) { goUnavailable(); return; }
      const [feedRes, runsRes, settingsRes] = await Promise.all([
        fetchAgentsFeed({ limit: 50 }),
        fetchAgentsRuns({ archived: 'all', limit: 100 }),
        fetchAgentsSettings().catch(() => null),
      ]);
      if (!mountedRef.current) return;
      if (feedRes === null || runsRes === null) { goUnavailable(); return; }
      availableRef.current = true;
      setAvailable(true);
      setSummary(s);
      setSettings(settingsRes);
      setFeed(feedRes.items);
      setRuns(runsRes.runs);
      setError(null);
    } catch (e) {
      if (!mountedRef.current) return;
      setError(e instanceof Error ? e.message : 'Could not load agents data.');
    } finally {
      if (mountedRef.current) setLoading(false);
    }
  }, [goUnavailable]);

  const refreshSummary = useCallback(async () => {
    try {
      const s = await fetchAgentsSummary(sinceRef.current);
      if (mountedRef.current && s) setSummary(s);
    } catch { /* the next poll reports a real outage */ }
  }, []);

  useEffect(() => {
    mountedRef.current = true;
    void loadAll();
    const tick = () => {
      if (document.visibilityState === 'visible' && availableRef.current !== false) {
        void loadAll();
      }
    };
    const timer = window.setInterval(tick, SUMMARY_POLL_MS);
    const onHide = () => { if (availableRef.current) writeSeenAt(); };
    document.addEventListener('visibilitychange', tick);
    window.addEventListener('pagehide', onHide);
    return () => {
      mountedRef.current = false;
      window.clearInterval(timer);
      document.removeEventListener('visibilitychange', tick);
      window.removeEventListener('pagehide', onHide);
      onHide();
    };
  }, [loadAll]);

  const decideApproval = useCallback(
    async (approvalId: string, choice: 'approve' | 'reject'): Promise<ApprovalState> => {
      // Throws on failure (404 in S1), so the card is never flipped by a failed call.
      const res = await decideAgentApproval(approvalId, choice);
      setFeed((prev) =>
        prev.map((item) =>
          item.approval?.id === approvalId ? { ...item, approval: { ...item.approval, state: res.state } } : item,
        ),
      );
      void loadAll();
      return res.state;
    },
    [loadAll],
  );

  const markRead = useCallback(
    async (ids: string[]) => {
      const done: string[] = [];
      for (const id of ids) {
        try { await markFeedRead(id); done.push(id); } catch { /* silent: it stays unread and is retried on the next view */ }
      }
      if (done.length === 0 || !mountedRef.current) return;
      const at = Date.now();
      setFeed((prev) => prev.map((item) => (done.includes(item.id) && !item.readAt ? { ...item, readAt: at } : item)));
      void refreshSummary();
    },
    [refreshSummary],
  );

  const dismissFeed = useCallback(
    async (id: string) => {
      await dismissFeedItem(id);
      setFeed((prev) => prev.filter((item) => item.id !== id));
      void refreshSummary();
    },
    [refreshSummary],
  );

  const cancelRun = useCallback(
    async (id: string) => {
      await cancelAgentRun(id);
      await loadAll();
    },
    [loadAll],
  );

  const archiveRun = useCallback(
    async (id: string, archived = true) => {
      await archiveAgentRun(id, archived);
      await loadAll();
    },
    [loadAll],
  );

  const startBrief = useCallback(async () => {
    const res = await startBriefRun();
    await loadAll();
    return res;
  }, [loadAll]);

  const setPaused = useCallback(
    async (paused: boolean) => {
      const next = await putAgentsSettings({ paused });
      if (mountedRef.current) setSettings(next);
      await loadAll();
    },
    [loadAll],
  );

  const stopAll = useCallback(async () => {
    const res = await stopAllAgents();
    await loadAll();
    return { cancelled: res.cancelled };
  }, [loadAll]);

  return {
    available, loading, error, summary, settings, feed, runs,
    refresh: loadAll, decideApproval, markRead, dismissFeed, cancelRun, archiveRun, startBrief, setPaused, stopAll,
  };
}
