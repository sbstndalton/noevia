// sbstndalton/noevia#2580: a chat open in a second tab (or window) while a tool waits for approval in the tab
// that started the turn. Only that tab's stream carries the card, so this one cannot show it; it asks the
// server (GET /api/tool-approvals?chat=, the account's own open questions in that chat: ids and kinds, no
// card content) and says the chat is waiting there. Once nothing is open any more, the chat's saved copy is
// read again so the result shows without a reload. Only fetchOpenApprovals touches the network.
// #2936, #2490: a turn now waits on its open card after its tab goes away (reload, closed window), and the server
// returns what the card shows (`card`); the chat then shows that card again here, and it can be answered here.
import { apiFetch } from './api';
import type { ToolCallView, ToolProvenance } from './types';
import { declinedOnStop } from './stop-approvals';

export interface OpenApproval { id: string; kind: 'write' | 'route'; card?: ToolCallView }

/** How often a tab that is not running the chat's reply asks (the questions wait up to five minutes). */
export const OPEN_APPROVALS_POLL_MS = 4000;

/** The server's answer; anything malformed reads as nothing open. */
export function parseOpenApprovals(body: unknown): OpenApproval[] {
  const list = body && typeof body === 'object' ? (body as { pending?: unknown }).pending : null;
  if (!Array.isArray(list)) return [];
  return list.flatMap((q): OpenApproval[] => {
    if (!q || typeof q !== 'object') return [];
    const { id, kind, card } = q as { id?: unknown; kind?: unknown; card?: unknown };
    if (typeof id !== 'string' || !id || (kind !== 'write' && kind !== 'route')) return [];
    // A question this tab declined on Stop is not offered again while the server's own list still has it.
    if (declinedOnStop.has(id)) return [];
    const shown = kind === 'write' ? parseCard(id, card) : null;
    return [shown ? { id, kind, card: shown } : { id, kind }];
  });
}

/** A write card the server kept (the turn's `tool_pending` fields), as the pending call the chat shows; null when it
 *  is missing or not a card for this question. */
export function parseCard(id: string, card: unknown): ToolCallView | null {
  if (!card || typeof card !== 'object') return null;
  const c = card as Record<string, unknown>;
  if (c.id !== id || typeof c.name !== 'string' || !c.name) return null;
  const view: ToolCallView = { name: c.name, args: typeof c.args === 'string' ? c.args : '', status: 'pending', approvalId: id };
  if (typeof c.target === 'string' && c.target) view.target = c.target;
  if (c.targetKind === 'drive' || c.targetKind === 'drive-new') view.targetKind = c.targetKind;
  if (typeof c.server === 'string' && c.server) view.server = c.server;
  if (c.repeatOf === true) view.repeatOf = true;
  if (c.once === true) view.once = true;
  if (Array.isArray(c.provenance)) view.provenance = c.provenance.filter((p): p is ToolProvenance => !!p && typeof p === 'object');
  return view;
}

/** The cards to show again from a read (write questions whose content the server kept). */
export function restoredCards(open: readonly OpenApproval[] | null): ToolCallView[] {
  return (open ?? []).flatMap((q) => (q.card ? [q.card] : []));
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
