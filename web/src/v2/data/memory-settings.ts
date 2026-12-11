import { apiFetch } from '../../shared/api';
import '../i18n/account';
import { t } from '../i18n';

// The account's Brain memory switches (GET and PUT /api/memory/settings). Any signed-in account reads and changes its own
// record; no other account can. This page only stores the choice: nothing in the client reads it to decide anything.

export const MEMORY_FLAGS = ['master', 'paused', 'chats', 'projects', 'agents', 'diary', 'cloudOk'] as const;
export type MemoryFlag = (typeof MEMORY_FLAGS)[number];
export type MemorySettings = Record<MemoryFlag, boolean> & { unreadable: boolean };

/** Anything that is not a plain `true` reads as off, so a damaged answer never shows a switch on. */
export function parseMemorySettings(value: unknown): MemorySettings {
  const v = (value && typeof value === 'object' ? value : {}) as Record<string, unknown>;
  const out = { unreadable: v.unreadable === true } as MemorySettings;
  for (const k of MEMORY_FLAGS) out[k] = v[k] === true;
  return out;
}

async function failure(r: Response): Promise<Error> {
  const body = (await r.json().catch(() => ({}))) as { error?: unknown };
  return new Error(typeof body.error === 'string' && body.error ? body.error : t('account.brain.saveFailed'));
}

export async function fetchMemorySettings(): Promise<MemorySettings> {
  const r = await apiFetch('/api/memory/settings');
  if (!r.ok) throw new Error(t('account.brain.loadFailed'));
  return parseMemorySettings(await r.json());
}

/** One switch at a time: the PUT names only that key and answers the whole record, which is what the page then shows. */
export async function saveMemoryFlag(flag: MemoryFlag, value: boolean): Promise<MemorySettings> {
  const r = await apiFetch('/api/memory/settings', { method: 'PUT', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify({ [flag]: value }) });
  if (!r.ok) throw await failure(r);
  return parseMemorySettings(await r.json());
}
