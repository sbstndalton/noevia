// sbstndalton/noevia#2580: a chat open in a second tab (or window) while a tool waits for approval in the tab
// that started the turn. Only that tab's stream carries the card, so this one cannot show it; it asks the
// server (GET /api/tool-approvals?chat=, the account's own open questions in that chat: ids and kinds, no
// card content) and says the chat is waiting there. Once nothing is open any more, the chat's saved copy is
// read again so the result shows without a reload. Only fetchOpenApprovals touches the network.
import { apiFetch } from './api';

export interface OpenApproval { id: string; kind: 'write' | 'route' }

/** How often a tab that is not running the chat's reply asks (the questions wait up to five minutes). */
export const OPEN_APPROVALS_POLL_MS = 4000;

/** The server's answer; anything malformed reads as nothing open. */
export function parseOpenApprovals(body: unknown): OpenApproval[] {
  const list = body && typeof body === 'object' ? (body as { pending?: unknown }).pending : null;
  if (!Array.isArray(list)) return [];
  return list.flatMap((q): OpenApproval[] => {
    if (!q || typeof q !== 'object') return [];
    const { id, kind } = q as { id?: unknown; kind?: unknown };
    return typeof id === 'string' && id && (kind === 'write' || kind === 'route') ? [{ id, kind }] : [];
  });
}

/** The account's open questions in `chatId`; null when they could not be read (offline, or a server
 *  without the route), which the caller treats as "nothing to say". */
export async function fetchOpenApprovals(chatId: string): Promise<OpenApproval[] | null> {
  try {
    const r = await apiFetch(`/api/tool-approvals?chat=${encodeURIComponent(chatId)}`);
    return r.ok ? parseOpenApprovals(await r.json()) : null;
  } catch { return null; }
}

/** What a read changes: whether the chat says it is waiting, and whether the saved copy should be read again
 *  now (something was open and is not any more: answered, declined, timed out or stopped). An unreadable
 *  answer changes nothing. */
export function nextElsewhere(waiting: boolean, open: readonly OpenApproval[] | null): { waiting: boolean; reload: boolean } {
  if (open === null) return { waiting, reload: false };
  const now = open.length > 0;
  return { waiting: now, reload: waiting && !now };
}
