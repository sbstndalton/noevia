// #2579: a bare `/` returns to the saved last place (last-view.ts), and that can be a new chat nobody has written in yet. Two tabs
// opened on `/` would both adopt that chat's id, send into one chat and answer each other's history save with a 409. A tab showing
// an empty new chat leases its id here (a heartbeat per chat id, one localStorage key each, shared by the tabs of one browser); a tab that loads
// while another tab holds the lease on the saved chat starts its own new chat instead, and remembers it for its own reloads
// (sessionStorage, which belongs to the tab). A tab gives its lease up when it leaves (reload included) or the chat gets a message,
// and a crashed tab's lease runs out by itself.
// One storage key per chat id (a lease is read, written and removed alone): a renewal by one tab can never write back another tab's
// older entry, as it could when every lease lived in one JSON value (#2691).
const PREFIX = 'noevia:fresh-chat-lease:';
const OLD_KEY = 'noevia:fresh-chat-leases';
const OWN_KEY = 'noevia:tab-new-chat';
export const LEASE_MS = 10_000;
export const LEASE_BEAT_MS = 3_000;
const TAB = `${Date.now().toString(36)}-${Math.random().toString(36).slice(2, 8)}`;

type Lease = { tab: string; at: number };

/** The live lease on `chatId`: unreadable storage, a malformed entry and an expired one read as no lease. */
function read(chatId: string, now: number): Lease | null {
  try {
    const e = JSON.parse(localStorage.getItem(PREFIX + chatId) || 'null') as { tab?: unknown; at?: unknown } | null;
    if (e && typeof e.tab === 'string' && typeof e.at === 'number' && e.at <= now && now - e.at < LEASE_MS) return { tab: e.tab, at: e.at };
  } catch { /* nothing leased */ }
  return null;
}

/** Entries of tabs that crashed would pile up under their own keys: drop every malformed or expired one (and the old single-value lease).
 *  An entry stamped a moment ahead of this tab's clock is another tab's fresh renewal and stays. */
function sweep(now: number): void {
  try {
    localStorage.removeItem(OLD_KEY);
    for (let i = localStorage.length - 1; i >= 0; i--) {
      const key = localStorage.key(i);
      if (!key?.startsWith(PREFIX)) continue;
      let at: unknown;
      try { at = (JSON.parse(localStorage.getItem(key) || 'null') as { at?: unknown } | null)?.at; } catch { at = undefined; }
      if (typeof at !== 'number' || now - at >= LEASE_MS) localStorage.removeItem(key);
    }
  } catch { /* storage blocked */ }
}

/** True while another tab of this browser is showing `chatId` as an empty new chat. */
export function leasedByAnotherTab(chatId: string, now = Date.now()): boolean {
  const lease = read(chatId, now);
  return !!lease && lease.tab !== TAB;
}

/** This tab shows `chatId` as an empty new chat: take the lease, or renew it. */
export function holdFreshChat(chatId: string, now = Date.now()): void {
  try { localStorage.setItem(PREFIX + chatId, JSON.stringify({ tab: TAB, at: now })); } catch { /* storage blocked: tabs share the place as before */ }
  sweep(now);
}

/** Give the lease on `chatId` up if this tab holds it (the chat has a message, or the tab is leaving). */
export function releaseFreshChat(chatId: string, now = Date.now()): void {
  if (read(chatId, now)?.tab !== TAB) return;
  try { localStorage.removeItem(PREFIX + chatId); } catch { /* it runs out by itself */ }
}

/** The new chat this tab started because another tab held the saved one: kept for this tab's reloads only. */
export function ownNewChat(): string | null {
  try { return sessionStorage.getItem(OWN_KEY); } catch { return null; }
}
export function rememberOwnNewChat(chatId: string | null): void {
  try { if (chatId) sessionStorage.setItem(OWN_KEY, chatId); else sessionStorage.removeItem(OWN_KEY); } catch { /* the reload starts another chat */ }
}
