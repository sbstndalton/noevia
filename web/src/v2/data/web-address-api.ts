import { apiFetch } from '../../shared/api';

// G15 Web address: the requests of classic's Settings > Web address (components/web-address/WebAddressSettings.tsx), on the
// same /api/admin/web-address routes with the same bodies. Administrators only (the server answers 403 to anyone else).

export interface WebAddress { origin: string; source: 'settings' | 'environment' | 'setup' | 'none'; previous: string[]; rpId: string }

/** A refusal keeps the server's own words and whether it was only that the address could not be reached (then "save anyway" is offered). */
export class WebAddressError extends Error {
  constructor(message: string, readonly status: number, readonly unreachable: boolean) { super(message); }
}

async function call(url: string, body?: unknown): Promise<WebAddress> {
  const r = await apiFetch(url, body === undefined ? {} : { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify(body) });
  // A successful answer that is not readable JSON must fail rather than be treated as a saved address (as in classic).
  const parsed = (await r.json().catch(() => (r.ok ? null : {}))) as (Partial<WebAddress> & { error?: string; unreachable?: boolean }) | null;
  if (!r.ok) throw new WebAddressError(typeof parsed?.error === 'string' ? parsed.error : `HTTP ${r.status}`, r.status, parsed?.unreachable === true);
  if (!parsed || typeof parsed.origin !== 'string') throw new WebAddressError('HTTP 200 unreadable', r.status, false);
  return { origin: parsed.origin, source: parsed.source ?? 'none', previous: Array.isArray(parsed.previous) ? parsed.previous.filter((p): p is string => typeof p === 'string') : [], rpId: parsed.rpId ?? '' };
}

export const fetchWebAddress = () => call('/api/admin/web-address');
/** Classic's own normalisation: trimmed, no trailing slash, https:// when no scheme was typed. */
export const normalizeOrigin = (typed: string) => typed.trim().replace(/\/+$/, '').replace(/^(?!https?:\/\/)/, 'https://');
export const saveWebAddress = (origin: string, force: boolean) => call('/api/admin/web-address', { origin, force });
export const removeEarlierAddress = (origin: string) => call('/api/admin/web-address/remove', { origin });
