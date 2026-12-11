import { apiFetch } from '../../shared/api';
import { fetchFeatureFlags } from '../../shared/features/api';
import { listDevices, revokeDevice, type SignedInDevice } from '../../shared/device-api';

// B11 app passwords and "Connect a device", B10 signed-in native apps: the requests of classic's AppPasswords.tsx, ConnectDevice.tsx
// and SignedInDevices.tsx, on the same routes with the same bodies (GET/POST /api/profile/app-passwords, DELETE .../:id,
// GET/PUT /api/profile/sharing, GET /api/profile, GET /api/auth/devices). The native-app calls are classic's own device-api module.
// A password the server returns is handed to the caller once and is never stored here.

export { listDevices, revokeDevice, type SignedInDevice };

export type Scope = 'lan' | 'public';
export interface Sharing { available: boolean; reason?: string; reasonId?: string; scope: 'off' | Scope; endpointScope?: Scope; cleartext: boolean; url: string; eligible: boolean }
export interface AppPassword { id: string; name: string; scope: Scope; createdAt: number; lastUsedAt: number | null }
export interface MadeAppPassword { id: string; password: string }

/** A failed call keeps the server's own sentence when it sent one; the screen words it with plainError and a fixed fallback. */
async function fail(r: Response, fallback: string): Promise<never> {
  const body = (await r.json().catch(() => ({}))) as { error?: unknown };
  throw new Error(typeof body.error === 'string' && body.error ? body.error : `${fallback} (${r.status})`);
}

export async function fetchSharing(): Promise<Sharing> {
  const r = await apiFetch('/api/profile/sharing');
  if (!r.ok) return fail(r, 'sharing');
  const v = (await r.json().catch(() => null)) as Partial<Sharing> | null;
  if (!v || typeof v.available !== 'boolean') throw new Error('sharing unreadable');
  return { available: v.available, reason: v.reason, reasonId: v.reasonId, scope: v.scope ?? 'off', endpointScope: v.endpointScope, cleartext: v.cleartext === true, url: typeof v.url === 'string' ? v.url : '', eligible: v.eligible === true };
}

/** Turns file sharing on at the operator's own scope (classic's PUT, with the plain-HTTP acknowledgement when it applies). */
export async function enableSharing(scope: Scope, acknowledgeCleartext: boolean): Promise<Sharing> {
  const r = await apiFetch('/api/profile/sharing', { method: 'PUT', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify({ scope, acknowledgeCleartext }) });
  if (!r.ok) return fail(r, 'sharing');
  const v = (await r.json().catch(() => null)) as Sharing | null;
  if (!v) throw new Error('sharing unreadable');
  return v;
}

/** Turns file sharing off (the same PUT with scope off, as classic's selector sends). Nothing in the Diary is changed or deleted. */
export async function disableSharing(): Promise<Sharing> {
  const r = await apiFetch('/api/profile/sharing', { method: 'PUT', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify({ scope: 'off', acknowledgeCleartext: false }) });
  if (!r.ok) return fail(r, 'sharing');
  const v = (await r.json().catch(() => null)) as Sharing | null;
  if (!v) throw new Error('sharing unreadable');
  return v;
}

export async function listAppPasswords(): Promise<AppPassword[]> {
  const r = await apiFetch('/api/profile/app-passwords');
  if (!r.ok) return fail(r, 'app passwords');
  const body = (await r.json().catch(() => null)) as { appPasswords?: unknown } | null;
  if (!Array.isArray(body?.appPasswords)) throw new Error('app passwords unreadable');
  return body.appPasswords as AppPassword[];
}

export async function createAppPassword(name: string, scope: Scope): Promise<MadeAppPassword> {
  const r = await apiFetch('/api/profile/app-passwords', { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify({ name, scope }) });
  if (!r.ok) return fail(r, 'app password');
  const v = (await r.json().catch(() => null)) as { id?: unknown; password?: unknown } | null;
  if (!v || typeof v.password !== 'string' || !v.password) throw new Error('app password unreadable');
  return { id: typeof v.id === 'string' ? v.id : '', password: v.password };
}

/** A 404 means it is already gone, which is what was asked for (classic treats it the same). */
export async function revokeAppPassword(id: string): Promise<void> {
  const r = await apiFetch(`/api/profile/app-passwords/${id}`, { method: 'DELETE' });
  if (!r.ok && r.status !== 404) await fail(r, 'revoke');
}

/** The sign-in name the device needs next to the app password (classic reads it from GET /api/profile, then falls back to the address). */
export async function fetchUsername(sharingUrl: string): Promise<string> {
  try {
    const p = await apiFetch('/api/profile');
    const profile = p.ok ? ((await p.json().catch(() => null)) as { user?: { username?: string } } | null) : null;
    if (profile?.user?.username) return profile.user.username;
  } catch { /* fall back to the address below */ }
  try { return decodeURIComponent(sharingUrl.replace(/\/+$/, '').split('/').pop() ?? ''); } catch { return ''; }
}

/** Whether native-app sign-ins exist on this server. Classic only draws its list while this flag is on; with it off nothing else is asked. */
export async function nativeAppsOn(): Promise<boolean> {
  try { return (await fetchFeatureFlags()).nativeClientAuth === true; } catch { return false; }
}
